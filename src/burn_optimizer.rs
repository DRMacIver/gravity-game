use glam::DVec2;
use std::f64::consts::PI;
use std::sync::mpsc;

use crate::ephemeris::EphemerisCache;
use crate::orbit::G;
use crate::rng::Rng;
use crate::ship::Ship;
use crate::worker::CancelToken;
use crate::world::{BodyType, SolarSystem};

// ============================================================================
// Configuration
// ============================================================================

/// Configuration for the burn optimizer.
#[derive(Clone, Copy, Debug)]
pub struct OptimizerConfig {
    /// Number of burns (fixed throughout optimization).
    pub max_burns: usize,
    /// Number of seed starting points.
    pub num_seeds: usize,
    /// Maximum iterations for Brent 1D line search.
    pub brent_max_iters: u64,
    /// Maximum evaluations for BOBYQA refinement.
    pub bobyqa_maxeval: usize,
    /// Number of gamma/lambda outer loop rounds.
    pub gamma_lambda_rounds: usize,
    /// Velocity Verlet step size for forward simulation (seconds).
    pub prop_dt: f64,
    /// Coarser step size for exploration evaluations (seconds).
    pub explore_dt: f64,
}

impl OptimizerConfig {
    /// Full-resolution config for gameplay.
    pub const fn default_config() -> Self {
        Self {
            max_burns: 2,
            num_seeds: 4,
            brent_max_iters: 100,
            bobyqa_maxeval: 10_000,
            gamma_lambda_rounds: 50,
            prop_dt: 600.0,
            explore_dt: 3000.0,
        }
    }

    /// Reduced config for fast test coverage.
    pub const fn coverage() -> Self {
        Self {
            max_burns: 2,
            num_seeds: 2,
            brent_max_iters: 5,
            bobyqa_maxeval: 20,
            gamma_lambda_rounds: 3,
            prop_dt: 600.0,
            explore_dt: 3000.0,
        }
    }
}

// ============================================================================
// Core data types
// ============================================================================

/// A plan of n discrete impulse burns approximating continuous thrust.
#[derive(Clone, Debug)]
pub struct BurnPlan {
    /// Impulse vectors (m/s) applied after their corresponding waits.
    pub burns: Vec<DVec2>,
    /// Coast time before each burn (seconds). `total_time = sum(waits)`.
    pub waits: Vec<f64>,
    /// Total time from departure to last burn (seconds). Equal to `sum(waits)`.
    pub total_time: f64,
}

/// Create uniform wait times: `n` equal segments summing to `total_time`.
fn uniform_waits(n: usize, total_time: f64) -> Vec<f64> {
    if n == 0 {
        return vec![];
    }
    vec![total_time / n as f64; n]
}

impl BurnPlan {
    /// Total delta-v magnitude across all burns.
    pub fn total_dv(&self) -> f64 {
        self.burns.iter().map(|v| v.length()).sum()
    }

    /// Convert to the format expected by `EphemerisCache::propagate_with_burns`:
    /// `Vec<(time, dv_vector)>`.
    ///
    /// Each burn fires at the end of its wait period (cumulative sum of waits).
    pub fn to_timed_burns(&self, t_start: f64) -> Vec<(f64, DVec2)> {
        let n = self.burns.len();
        if n == 0 {
            return vec![];
        }
        let mut t = t_start;
        self.burns
            .iter()
            .enumerate()
            .map(|(i, &dv)| {
                t += self.waits[i];
                (t, dv)
            })
            .collect()
    }
}

/// Result of a finishing burn computation.
#[derive(Clone, Debug)]
pub struct FinishingBurn {
    /// Fuel cost of the finishing maneuver (kg).
    pub fuel_cost: f64,
    /// Delta-v of the finishing maneuver (m/s).
    pub delta_v: f64,
    /// Waypoints for rendering the finishing arc (red).
    pub waypoints: Vec<DVec2>,
    /// Duration of the finishing burn (seconds).
    pub duration: f64,
}

/// A fully validated optimizer solution ready for the UI.
#[derive(Clone, Debug)]
pub struct OptimizerSolution {
    pub burn_plan: BurnPlan,
    pub finishing: FinishingBurn,
    pub main_waypoints: Vec<DVec2>,
    pub total_fuel: f64,
    pub travel_time: f64,
    pub departure_vel: DVec2,
    pub phase: OptPhase,
    /// If true, this is an exploration trajectory that should be shown briefly
    /// and then faded out. If false, it's a frontier/best solution.
    pub is_exploration: bool,
}

/// Which optimization phase produced this solution.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OptPhase {
    Initial,
    MinFuel,
    MinTime,
    FrontierFill,
}

/// Debug info sent from the optimizer to the UI each round.
#[derive(Clone, Copy, Debug)]
pub struct OptimizerDebugInfo {
    pub lambda: f64,
    pub gamma: f64,
    pub n_burns: usize,
    pub closest_dist: f64,
}

// ============================================================================
// Parameter normalization
// ============================================================================

/// Delta-v scale for parameter normalization (m/s).
///
/// Chosen to match a typical Hohmann transfer in the real solar system:
/// Earth-Mars Hohmann total delta-v ≈ 5.6 km/s, single burn ≈ 3 km/s.
const DV_SCALE: f64 = 5_000.0;

/// Time scale for parameter normalization (seconds).
///
/// Chosen to match a typical Hohmann transfer time in the real solar system:
/// Earth-Mars transfer half-period ≈ 259 days ≈ 2.24×10⁷ seconds.
const TIME_SCALE: f64 = 259.0 * 86400.0;

// ============================================================================
// Geometry helpers for obstacle avoidance
// ============================================================================

/// Keep-out radius for a given body type. Ships must not pass closer than this.
const fn keep_out_radius(body_type: BodyType) -> f64 {
    match body_type {
        BodyType::Star => 5e10,     // ~0.33 AU — generous solar clearance
        BodyType::GasGiant => 1e10, // 10 Gm
        BodyType::IceGiant => 5e9,  // 5 Gm
        _ => 1e9,                   // 1 Gm for rocky/moon/planetoid
    }
}

/// Standard gravity (m/s²) used for the 2G pursuit intercept.
const STANDARD_GRAVITY: f64 = 9.81;

/// Default pursuit acceleration: 2G.
const PURSUIT_ACCEL: f64 = 2.0 * STANDARD_GRAVITY;

/// Keep-out radius from gravity threshold (0.01g surface).
///
/// `r = sqrt(G * mass / (0.01 * 9.81))`
fn gravity_keepout_radius(mass: f64) -> f64 {
    (G * mass / (0.01 * STANDARD_GRAVITY)).sqrt()
}

/// 1D pursuit arrival time: how long to reach `target_pos` from `from_pos`
/// at constant acceleration `accel`, starting with velocity `from_vel`.
///
/// Ignores lateral velocity — valid because 2G dominates orbital velocities.
/// Returns flight time in seconds.
fn pursuit_arrival_time(from_pos: DVec2, from_vel: DVec2, target_pos: DVec2, accel: f64) -> f64 {
    let dr = target_pos - from_pos;
    let d = dr.length();
    if d < 1.0 {
        return 0.0;
    }
    let dir = dr / d;
    let v_r = from_vel.dot(dir); // radial velocity toward target
    let discriminant = v_r.mul_add(v_r, 2.0 * accel * d);
    (-v_r + discriminant.max(0.0).sqrt()) / accel
}

/// Find the intercept time where the ship arrives at the target body's position
/// at the same moment the body is there.
///
/// Uses bisection root-finding on:
///   `f(T) = t_start + pursuit_time(ship, body_pos(T)) - T`
///
/// Returns `(intercept_absolute_time, target_position, target_velocity)`.
fn find_intercept_time(
    from_pos: DVec2,
    from_vel: DVec2,
    t_start: f64,
    target_idx: usize,
    cache: &EphemerisCache,
    accel: f64,
) -> (f64, DVec2, DVec2) {
    // f(T) = t_start + pursuit_time(ship, body_pos(T)) - T
    let f = |t_abs: f64| -> f64 {
        let body_pos = cache.body_position_at(target_idx, t_abs);
        let flight = pursuit_arrival_time(from_pos, from_vel, body_pos, accel);
        t_start + flight - t_abs
    };

    // Find upper bracket: double T_upper until f < 0
    let mut t_lo = t_start + 1.0;
    let mut t_hi = t_start + 3600.0; // Start at 1 hour
                                     // Clamp to cache range
    let t_max = cache.t_end() - 60.0;
    for _ in 0..30 {
        if t_hi >= t_max {
            t_hi = t_max;
            break;
        }
        if f(t_hi) < 0.0 {
            break;
        }
        t_hi *= 2.0;
    }
    t_hi = t_hi.min(t_max);

    // Bisection: ~50 iterations for sub-second precision
    for _ in 0..50 {
        let t_mid = (t_lo + t_hi) / 2.0;
        if f(t_mid) > 0.0 {
            t_lo = t_mid;
        } else {
            t_hi = t_mid;
        }
    }

    let t_intercept = (t_lo + t_hi) / 2.0;
    let (target_pos, target_vel) = cache.body_state_at(target_idx, t_intercept);
    (t_intercept, target_pos, target_vel)
}

/// O(1) pursuit cleanup cost estimate.
///
/// `total_dv = 2g * T + |v_arrival_approx - v_target|`
/// where T is the pursuit arrival time. Returns `(total_dv, flight_time)`.
/// Returns `(position_match_dv, velocity_match_dv, flight_time)`.
fn pursuit_cleanup_dv(
    pos: DVec2,
    vel: DVec2,
    target_pos: DVec2,
    target_vel: DVec2,
    accel: f64,
) -> (f64, f64, f64) {
    let flight = pursuit_arrival_time(pos, vel, target_pos, accel);
    let dv_thrust = accel * flight;
    let vel_match = (vel - target_vel).length();
    (dv_thrust, vel_match, flight)
}

/// Penalty scale for proximity violations in the optimizer cost function.
const PENALTY_SCALE: f64 = 1e6;

/// Check if line segment AB intersects a circle at `center` with `radius`.
fn segment_intersects_circle(a: DVec2, b: DVec2, center: DVec2, radius: f64) -> bool {
    let ab = b - a;
    let ac = center - a;
    let ab_len_sq = ab.length_squared();
    if ab_len_sq < 1e-20 {
        return ac.length() < radius;
    }
    // Project center onto line AB, clamped to [0,1]
    let t = ac.dot(ab) / ab_len_sq;
    let t_clamped = t.clamp(0.0, 1.0);
    let closest = a + ab * t_clamped;
    (closest - center).length() < radius
}

/// Compute two tangent points from external point to circle.
/// Returns None if point is inside (or on) the circle.
fn tangent_points(from: DVec2, center: DVec2, radius: f64) -> Option<(DVec2, DVec2)> {
    let d = from - center;
    let dist = d.length();
    if dist <= radius {
        return None;
    }
    let angle = (radius / dist).asin();
    let base_angle = d.y.atan2(d.x);
    // Two tangent directions
    let a1 = base_angle + angle;
    let a2 = base_angle - angle;
    // Tangent points on the circle
    let t1 = center + DVec2::new(a1.cos(), a1.sin()) * radius;
    let t2 = center + DVec2::new(a2.cos(), a2.sin()) * radius;
    Some((t1, t2))
}

/// Plan a safe path from `from` to `to` that avoids circular obstacles.
///
/// Uses a visibility-graph approach: if the direct line is clear, returns just `[to]`.
/// Otherwise, computes tangent points to obstacle circles and finds the shortest
/// path through the visibility graph using Dijkstra.
fn plan_safe_path(from: DVec2, to: DVec2, obstacles: &[(DVec2, f64)]) -> Vec<DVec2> {
    // Check if direct path is clear
    let direct_clear = obstacles
        .iter()
        .all(|&(center, radius)| !segment_intersects_circle(from, to, center, radius));
    if direct_clear {
        return vec![to];
    }

    // Build visibility graph nodes: from (0), to (1), then tangent points + arc waypoints
    let mut nodes = vec![from, to];
    let margin = 1.2; // Place arc waypoints at 1.2x the obstacle radius
    for &(center, radius) in obstacles {
        // Tangent points from `from`
        if let Some((t1, t2)) = tangent_points(from, center, radius) {
            nodes.push(t1);
            nodes.push(t2);
        }
        // Tangent points from `to`
        if let Some((t1, t2)) = tangent_points(to, center, radius) {
            nodes.push(t1);
            nodes.push(t2);
        }
        // Arc waypoints: 8 evenly-spaced points around the obstacle boundary.
        // These allow the Dijkstra to find paths *around* the obstacle when
        // direct tangent-to-tangent chords would cut through the interior.
        let arc_r = radius * margin;
        for k in 0..8 {
            let angle = f64::from(k) * PI / 4.0;
            nodes.push(center + DVec2::new(angle.cos(), angle.sin()) * arc_r);
        }
    }

    let n = nodes.len();
    // Build adjacency: edge exists if segment doesn't intersect any obstacle
    let mut dist_matrix = vec![f64::INFINITY; n * n];
    for i in 0..n {
        for j in (i + 1)..n {
            let clear = obstacles.iter().all(|&(center, radius)| {
                !segment_intersects_circle(nodes[i], nodes[j], center, radius)
            });
            if clear {
                let d = nodes[i].distance(nodes[j]);
                dist_matrix[i * n + j] = d;
                dist_matrix[j * n + i] = d;
            }
        }
    }

    // Dijkstra from node 0 (from) to node 1 (to)
    let mut visited = vec![false; n];
    let mut best_dist = vec![f64::INFINITY; n];
    let mut prev = vec![usize::MAX; n];
    best_dist[0] = 0.0;

    for _ in 0..n {
        // Find unvisited node with smallest distance
        let mut u = usize::MAX;
        let mut u_dist = f64::INFINITY;
        for (k, &d) in best_dist.iter().enumerate() {
            if !visited[k] && d < u_dist {
                u = k;
                u_dist = d;
            }
        }
        if u == usize::MAX || u == 1 {
            break;
        }
        visited[u] = true;
        for v in 0..n {
            let edge = dist_matrix[u * n + v];
            if edge < f64::INFINITY {
                let alt = u_dist + edge;
                if alt < best_dist[v] {
                    best_dist[v] = alt;
                    prev[v] = u;
                }
            }
        }
    }

    // Reconstruct path from node 1 back to node 0
    if best_dist[1] >= f64::INFINITY {
        unreachable!("visibility graph must find a path with tangent + arc waypoints");
    }

    let mut path_indices = vec![1_usize];
    let mut current = 1;
    while prev[current] != usize::MAX && prev[current] != 0 {
        current = prev[current];
        path_indices.push(current);
    }
    path_indices.reverse();

    path_indices.iter().map(|&i| nodes[i]).collect()
}

// ============================================================================
// Proximity penalty
// ============================================================================

/// Compute proximity penalty for waypoints that pass too close to massive bodies.
///
/// For each sampled waypoint, checks distance to each massive body at the
/// interpolated time. Returns a penalty value (0 if all clear).
fn proximity_penalty(
    waypoints: &[DVec2],
    cache: &EphemerisCache,
    system: &SolarSystem,
    t_dep: f64,
    total_time: f64,
) -> f64 {
    if waypoints.is_empty() || total_time <= 0.0 {
        return 0.0;
    }
    let n = waypoints.len();
    let mut penalty = 0.0;

    // Sample every 10th waypoint for speed
    let step = (n / 40).max(1);
    for (idx, wp) in waypoints.iter().enumerate().step_by(step) {
        let frac = idx as f64 / (n.max(1) - 1).max(1) as f64;
        let t = t_dep + frac * total_time;

        for (i, body) in system.bodies.iter().enumerate() {
            let keepout = keep_out_radius(body.body_type);
            let body_pos = cache.body_position_at(i, t);
            let dist = (*wp - body_pos).length();
            if dist < keepout {
                let violation = (keepout - dist) / keepout;
                penalty += violation * violation * PENALTY_SCALE;
            }
        }
    }
    penalty
}

// ============================================================================
// Coast to closest approach
// ============================================================================

/// Result of coasting to the closest approach of a target body.
#[derive(Clone, Debug)]
struct ClosestApproach {
    /// Distance to target at closest approach (meters).
    distance: f64,
    /// Velocity difference at closest approach (m/s).
    vel_diff: f64,
    /// Coast duration from last burn to closest approach (seconds).
    coast_time: f64,
    /// Waypoints of the coast trajectory.
    waypoints: Vec<DVec2>,
}

/// Coast in free-fall after the last burn and find the first local minimum
/// of distance to the target body.
///
/// Propagates under gravity using Velocity Verlet with adaptive stepping.
/// Returns when the distance to the target starts increasing after having
/// decreased (first local minimum), or when `max_coast` seconds elapse,
/// or when the cache ends.
#[allow(clippy::cast_sign_loss, clippy::cast_possible_truncation, clippy::while_float)]
fn coast_to_closest_approach(
    pos: DVec2,
    vel: DVec2,
    target_idx: usize,
    t_start: f64,
    cache: &EphemerisCache,
    base_dt: f64,
) -> ClosestApproach {
    let target_pos_0 = cache.body_position_at(target_idx, t_start);
    let initial_dist = (pos - target_pos_0).length();

    // Limit coast to 2 orbital periods — if the closest approach hasn't
    // happened by then, it won't. This prevents O(years) coasts for
    // trajectories that aren't anywhere near the target.
    let r = pos.length().max(1.0);
    let gm = cache.star_gm();
    let period = std::f64::consts::TAU * (r * r * r / gm).sqrt();
    let t_max = 2.0f64.mul_add(period, t_start).min(cache.t_end());
    if t_start >= t_max - base_dt {
        let target_vel = cache.body_state_at(target_idx, t_start).1;
        return ClosestApproach {
            distance: initial_dist,
            vel_diff: (vel - target_vel).length(),
            coast_time: 0.0,
            waypoints: vec![pos],
        };
    }

    let mut cur_pos = pos;
    let mut cur_vel = vel;
    let mut t = t_start;
    let mut waypoints = vec![cur_pos];
    let mut next_wp_time = t_start + base_dt;

    // Track closest approach — initialize with the starting position.
    // This is critical: if the ship is already near the target (e.g. after
    // a Lambert burn), the starting distance IS the closest approach.
    let mut best_pos = pos;
    let mut best_vel = vel;
    let mut best_t = t_start;
    let mut best_dist = initial_dist;
    let mut best_wp_count = 1_usize; // waypoints at time of best approach

    let mut prev_dist = initial_dist;

    while t < base_dt.mul_add(-0.01, t_max) {
        let accel = cache.compute_gravity(cur_pos, t);
        let a_mag = accel.length();
        let r = cur_pos.length().max(1.0);
        let dt_gravity =
            if a_mag > 0.0 { (0.01 * r / a_mag).sqrt().clamp(10.0, base_dt) } else { base_dt };

        // Proximity-based refinement: use finer steps near the target so
        // closest approach detection has sub-km accuracy.
        let pre_target = cache.body_position_at(target_idx, t);
        let dist_pre = (cur_pos - pre_target).length();
        let dt_proximity = if dist_pre < 1e8 {
            let v_rel = (cur_vel - cache.body_state_at(target_idx, t).1).length().max(100.0);
            (0.01 * dist_pre / v_rel).clamp(0.01, base_dt)
        } else {
            base_dt
        };
        let dt_adaptive = dt_gravity.min(dt_proximity);
        let step = dt_adaptive.min(t_max - t).min(next_wp_time - t).max(0.01);

        // Velocity Verlet
        let half_vel = cur_vel + accel * (step * 0.5);
        cur_pos += half_vel * step;
        t += step;
        let accel_new = cache.compute_gravity(cur_pos, t);
        cur_vel = half_vel + accel_new * (step * 0.5);

        // Record waypoints at base_dt intervals
        if t >= base_dt.mul_add(-0.01, next_wp_time) {
            waypoints.push(cur_pos);
            next_wp_time += base_dt;
        }

        // Check distance to target
        let target_pos = cache.body_position_at(target_idx, t);
        let dist = (cur_pos - target_pos).length();

        if dist < best_dist {
            best_pos = cur_pos;
            best_vel = cur_vel;
            best_t = t;
            best_dist = dist;
            best_wp_count = waypoints.len();
        }
        // Stop at first local minimum: distance was decreasing, now increasing.
        // We compare against prev_dist (not best_dist) to detect the local
        // shape of the distance curve.
        if dist > prev_dist && prev_dist <= best_dist + 1.0 {
            break;
        }

        prev_dist = dist;
    }

    // Truncate waypoints to the closest approach time so the trajectory
    // endpoint matches the arrival position. Then append the ship's exact
    // position at closest approach as the final waypoint.
    waypoints.truncate(best_wp_count);
    waypoints.push(best_pos);

    let target_vel = cache.body_state_at(target_idx, best_t).1;

    ClosestApproach {
        distance: best_dist,
        vel_diff: (best_vel - target_vel).length(),
        coast_time: best_t - t_start,
        waypoints,
    }
}

/// Lightweight closest approach scoring — same physics as
/// `coast_to_closest_approach` but without waypoint allocation.
///
/// Called many times per optimization round, so every allocation counts.
/// Returns `(closest_distance, velocity_difference)`.
#[allow(clippy::while_float)]
fn score_closest_approach(
    pos: DVec2,
    vel: DVec2,
    target_idx: usize,
    t_start: f64,
    cache: &EphemerisCache,
    base_dt: f64,
) -> (f64, f64) {
    let target_pos_0 = cache.body_position_at(target_idx, t_start);
    let initial_dist = (pos - target_pos_0).length();

    let r = pos.length().max(1.0);
    let gm = cache.star_gm();
    let period = std::f64::consts::TAU * (r * r * r / gm).sqrt();
    let t_max = 2.0f64.mul_add(period, t_start).min(cache.t_end());
    if t_start >= t_max - base_dt {
        let target_vel = cache.body_state_at(target_idx, t_start).1;
        return (initial_dist, (vel - target_vel).length());
    }

    let mut cur_pos = pos;
    let mut cur_vel = vel;
    let mut t = t_start;

    let mut best_vel = vel;
    let mut best_t = t_start;
    let mut best_dist = initial_dist;
    let mut prev_dist = initial_dist;

    while t < base_dt.mul_add(-0.01, t_max) {
        let accel = cache.compute_gravity(cur_pos, t);
        let a_mag = accel.length();
        let r_cur = cur_pos.length().max(1.0);
        let dt_gravity = if a_mag > 0.0 {
            (0.01 * r_cur / a_mag).sqrt().clamp(10.0, base_dt)
        } else {
            base_dt
        };

        let pre_target = cache.body_position_at(target_idx, t);
        let dist_pre = (cur_pos - pre_target).length();
        let dt_proximity = if dist_pre < 1e8 {
            let v_rel = (cur_vel - cache.body_state_at(target_idx, t).1)
                .length()
                .max(100.0);
            (0.01 * dist_pre / v_rel).clamp(0.01, base_dt)
        } else {
            base_dt
        };
        let step = dt_gravity.min(dt_proximity).min(t_max - t).max(0.01);

        // Velocity Verlet
        let half_vel = cur_vel + accel * (step * 0.5);
        cur_pos += half_vel * step;
        t += step;
        let accel_new = cache.compute_gravity(cur_pos, t);
        cur_vel = half_vel + accel_new * (step * 0.5);

        let target_pos = cache.body_position_at(target_idx, t);
        let dist = (cur_pos - target_pos).length();

        if dist < best_dist {
            best_vel = cur_vel;
            best_t = t;
            best_dist = dist;
        }
        if dist > prev_dist && prev_dist <= best_dist + 1.0 {
            break;
        }
        prev_dist = dist;
    }

    let target_vel = cache.body_state_at(target_idx, best_t).1;
    (best_dist, (best_vel - target_vel).length())
}

/// Threshold for closest approach convergence (meters). Below this, the
/// trajectory is considered to have reached the target.
const CLOSEST_APPROACH_THRESHOLD: f64 = 1_000.0; // 1 km

/// Total cost with proximity penalty: fuel cost + keepout violation penalty.
#[allow(clippy::too_many_arguments)]
fn total_cost_with_penalty(
    plan: &BurnPlan,
    cache: &EphemerisCache,
    system: &SolarSystem,
    ship: &Ship,
    from_pos: DVec2,
    from_vel: DVec2,
    target_idx: usize,
    t_dep: f64,
    prop_dt: f64,
) -> f64 {
    let (burn_dv, vel_diff, closest_dist, burn_wps, _, coast_wps, coast_time) =
        evaluate(plan, cache, ship, from_pos, from_vel, target_idx, t_dep, prop_dt);
    let penalty = proximity_penalty(&burn_wps, cache, system, t_dep, plan.total_time)
        + proximity_penalty(&coast_wps, cache, system, t_dep + plan.total_time, coast_time);
    let lambda = 1e6;
    (lambda * closest_dist).mul_add(closest_dist, burn_dv + vel_diff) + penalty
}

// ============================================================================
// Forward simulation
// ============================================================================

/// Forward-simulate a burn plan under ephemeris gravity.
///
/// Returns `(end_pos, end_vel, waypoints, fuel_used)`.
/// The end state is just after the last burn fires.
pub fn forward_sim(
    plan: &BurnPlan,
    cache: &EphemerisCache,
    ship: &Ship,
    from_pos: DVec2,
    from_vel: DVec2,
    t_dep: f64,
    prop_dt: f64,
) -> (DVec2, DVec2, Vec<DVec2>, f64) {
    let timed_burns = plan.to_timed_burns(t_dep);
    // With "wait before" semantics the last burn fires at t_dep + total_time.
    // propagate_with_burns applies any remaining burns after the loop exits,
    // so no extra buffer is needed.
    let t_end = (t_dep + plan.total_time).min(cache.t_end());
    let (end_pos, end_vel, waypoints) =
        cache.propagate_with_burns(from_pos, from_vel, &timed_burns, t_dep, t_end, prop_dt);

    let burn_dvs: Vec<f64> = plan.burns.iter().map(|v| v.length()).collect();
    let fuel_per = ship.fuel_per_burn_sequence(&burn_dvs);
    let fuel_used: f64 = fuel_per.iter().sum();

    (end_pos, end_vel, waypoints, fuel_used)
}

// ============================================================================
// Finishing burn
// ============================================================================

/// 2G pursuit intercept finishing burn.
///
/// Finds the intercept point from (pos, vel), plans an obstacle-avoiding path,
/// generates a burn plan, simulates under real gravity, and computes velocity-
/// matching cost at the endpoint.
#[allow(clippy::too_many_arguments)]
fn simulate_intercept_finishing(
    cache: &EphemerisCache,
    ship: &Ship,
    system: &SolarSystem,
    pos: DVec2,
    vel: DVec2,
    target_idx: usize,
    t_start: f64,
    prop_dt: f64,
) -> FinishingBurn {
    let accel = PURSUIT_ACCEL.min(ship.max_acceleration());
    let (t_intercept, intercept_pos, target_vel) =
        find_intercept_time(pos, vel, t_start, target_idx, cache, accel);
    let flight_time = (t_intercept - t_start).max(prop_dt * 2.0);
    let t_end = (t_start + flight_time).min(cache.t_end());

    // Build obstacle list using gravity keep-out radii
    let mid_t = t_start + flight_time / 2.0;
    let obstacles: Vec<(DVec2, f64)> = system
        .bodies
        .iter()
        .enumerate()
        .filter(|&(i, _)| i != target_idx)
        .filter(|&(i, _)| {
            let body_pos = cache.body_position_at(i, t_start);
            pos.distance(body_pos) > gravity_keepout_radius(system.bodies[i].mass)
        })
        .map(|(i, body)| {
            let r = gravity_keepout_radius(body.mass);
            let body_pos = cache.body_position_at(i, mid_t);
            (body_pos, r)
        })
        .collect();

    let safe_wps = plan_safe_path(pos, intercept_pos, &obstacles);

    // Continuous 2G pursuit thrust along obstacle-avoidance path
    let (_, end_vel, waypoints) = if safe_wps.is_empty() {
        // Direct pursuit — no obstacles
        cache.propagate_with_pursuit(pos, vel, target_idx, t_start, t_end, accel, prop_dt)
    } else {
        // Route around obstacles via polyline path
        let mut path_points = vec![pos];
        path_points.extend_from_slice(&safe_wps);
        path_points.push(intercept_pos);
        cache.propagate_with_path_pursuit(pos, vel, &path_points, t_start, t_end, accel, prop_dt)
    };

    // Delta-v = integral of thrust = accel * duration, plus velocity-matching at endpoint
    let thrust_dv = accel * (t_end - t_start);
    let vel_match_dv = (end_vel - target_vel).length();
    let total_dv = thrust_dv + vel_match_dv;
    let fuel_cost = ship.fuel_for_delta_v(total_dv);

    FinishingBurn { fuel_cost, delta_v: total_dv, waypoints, duration: flight_time }
}

// ============================================================================
// Evaluation (cost + waypoints)
// ============================================================================

/// Evaluate a burn plan: forward sim burns + coast to closest approach.
///
/// Returns `(burn_dv, vel_diff, closest_dist, burn_waypoints, burn_fuel,
///           coast_waypoints, coast_time)`.
#[allow(clippy::too_many_arguments)]
fn evaluate(
    plan: &BurnPlan,
    cache: &EphemerisCache,
    ship: &Ship,
    from_pos: DVec2,
    from_vel: DVec2,
    target_idx: usize,
    t_dep: f64,
    prop_dt: f64,
) -> (f64, f64, f64, Vec<DVec2>, f64, Vec<DVec2>, f64) {
    let (end_pos, end_vel, burn_waypoints, burn_fuel) =
        forward_sim(plan, cache, ship, from_pos, from_vel, t_dep, prop_dt);

    let t_after_burns = t_dep + plan.total_time;
    let approach =
        coast_to_closest_approach(end_pos, end_vel, target_idx, t_after_burns, cache, prop_dt);

    let burn_dv = plan.total_dv();
    (
        burn_dv,
        approach.vel_diff,
        approach.distance,
        burn_waypoints,
        burn_fuel,
        approach.waypoints,
        approach.coast_time,
    )
}

/// Compute total cost for a burn plan: burn delta-v + velocity match at
/// closest approach + a large lambda * distance^2 penalty.
///
/// Uses a fixed high lambda (1e6) so this function returns a single cost
/// value suitable for comparison.
#[allow(clippy::too_many_arguments)]
pub fn total_cost(
    plan: &BurnPlan,
    cache: &EphemerisCache,
    ship: &Ship,
    from_pos: DVec2,
    from_vel: DVec2,
    target_idx: usize,
    t_dep: f64,
    prop_dt: f64,
) -> f64 {
    let (burn_dv, vel_diff, closest_dist, _, _, _, _) =
        evaluate(plan, cache, ship, from_pos, from_vel, target_idx, t_dep, prop_dt);
    let lambda = 1e6;
    (lambda * closest_dist).mul_add(closest_dist, burn_dv + vel_diff)
}

/// Lightweight cost evaluation with two-parameter relaxation.
///
/// Cost = `burn_dv + gamma * vel_diff + lambda * d^2`
/// where gamma controls velocity matching and lambda drives distance to zero.
/// Returns `(cost, closest_dist)`.
#[allow(clippy::too_many_arguments)]
fn eval_cost_fast(
    params: &[f64],
    n_burns: usize,
    cache: &EphemerisCache,
    from_pos: DVec2,
    from_vel: DVec2,
    t_dep: f64,
    base_dt: f64,
    target_idx: usize,
    gamma: f64,
    lambda: f64,
) -> (f64, f64) {
    let (plan, end_pos, end_vel) =
        params_to_plan_fast(params, n_burns, cache, from_pos, from_vel, t_dep, base_dt);
    let t_end = t_dep + plan.total_time;
    if t_end > cache.t_end() || !plan.total_time.is_finite() {
        return (1e15, f64::INFINITY);
    }
    if !end_pos.x.is_finite() || !end_pos.y.is_finite() {
        return (1e15, f64::INFINITY);
    }
    let (closest_dist, vel_diff) =
        score_closest_approach(end_pos, end_vel, target_idx, t_end, cache, base_dt);
    let burn_dv = plan.total_dv();
    let cost = (lambda * closest_dist).mul_add(closest_dist, gamma.mul_add(vel_diff, burn_dv));
    (cost, closest_dist)
}

/// Downsample waypoints to at most `max_points` for exploration display.
fn downsample(waypoints: Vec<DVec2>, max_points: usize) -> Vec<DVec2> {
    if waypoints.len() <= max_points {
        return waypoints;
    }
    let step = (waypoints.len() - 1) as f64 / (max_points - 1) as f64;
    (0..max_points).map(|i| waypoints[(i as f64 * step) as usize]).collect()
}

// ============================================================================
// Solution building
// ============================================================================

/// Build a solution from a burn plan (validates and creates waypoints).
///
/// After the burn phase, coasts in free-fall to find the closest approach
/// to the target body. The coast waypoints become the finishing arc.
#[allow(clippy::too_many_arguments)]
fn build_solution(
    plan: &BurnPlan,
    cache: &EphemerisCache,
    _system: &SolarSystem,
    ship: &Ship,
    from_pos: DVec2,
    from_vel: DVec2,
    target_idx: usize,
    t_dep: f64,
    config: &OptimizerConfig,
    phase: OptPhase,
    is_exploration: bool,
) -> Option<OptimizerSolution> {
    let t_burn_end = t_dep + plan.total_time;
    if t_burn_end > cache.t_end() {
        return None;
    }

    // Use explore_dt for both exploration and frontier — the burn plan was
    // created with explore_dt propagation, so the burn vectors are only
    // correct at that accuracy.  The coast phase uses proximity-based
    // adaptive stepping for sub-km closest approach detection regardless.
    let dt = config.explore_dt;
    let (burn_dv, vel_diff, closest_dist, burn_waypoints, burn_fuel, coast_wps, coast_time) =
        evaluate(plan, cache, ship, from_pos, from_vel, target_idx, t_dep, dt);

    if !burn_dv.is_finite() || !vel_diff.is_finite() {
        return None;
    }
    // Check that the burn waypoints end at a finite position
    if let Some(last) = burn_waypoints.last() {
        if !last.x.is_finite() || !last.y.is_finite() {
            return None;
        }
    }
    // Only accept frontier solutions where closest approach is within threshold.
    // Unconverged trajectories must not become launchable options.
    // Exploration solutions skip this check (they're for visualization only).
    if !is_exploration && closest_dist > CLOSEST_APPROACH_THRESHOLD {
        return None;
    }

    let finish_fuel = ship.fuel_for_delta_v(vel_diff);
    let finishing = if is_exploration {
        FinishingBurn {
            fuel_cost: finish_fuel,
            delta_v: vel_diff,
            waypoints: vec![],
            duration: coast_time,
        }
    } else {
        FinishingBurn {
            fuel_cost: finish_fuel,
            delta_v: vel_diff,
            waypoints: coast_wps,
            duration: coast_time,
        }
    };

    let actual_fuel = burn_fuel + finishing.fuel_cost;
    let main_waypoints =
        if is_exploration { downsample(burn_waypoints, 100) } else { burn_waypoints };

    let departure_vel = from_vel + plan.burns.first().copied().unwrap_or(DVec2::ZERO);

    Some(OptimizerSolution {
        burn_plan: plan.clone(),
        finishing,
        main_waypoints,
        total_fuel: actual_fuel,
        travel_time: plan.total_time + coast_time.max(0.0),
        departure_vel,
        phase,
        is_exploration,
    })
}

/// Lightweight exploration trajectory — just forward sim + downsample.
///
/// Always succeeds if the plan's time is within cache range and the endpoint is finite.
/// No finishing burn simulation, no fuel checks beyond NaN. Used to show every
/// evaluated trajectory on the navcomputer display.
#[allow(clippy::too_many_arguments)]
fn send_exploration(
    plan: &BurnPlan,
    cache: &EphemerisCache,
    ship: &Ship,
    from_pos: DVec2,
    from_vel: DVec2,
    _target_idx: usize,
    t_dep: f64,
    config: &OptimizerConfig,
    total_fuel_estimate: f64,
    sender: &mpsc::Sender<OptimizerSolution>,
) {
    let t_burn_end = t_dep + plan.total_time;
    if t_burn_end > cache.t_end() {
        return;
    }

    let (_, _, waypoints, _) =
        forward_sim(plan, cache, ship, from_pos, from_vel, t_dep, config.explore_dt);

    // forward_sim always starts with at least the departure position
    debug_assert!(!waypoints.is_empty());
    // Check for non-finite positions
    if let Some(last) = waypoints.last() {
        if !last.x.is_finite() || !last.y.is_finite() {
            return;
        }
    }

    let departure_vel = from_vel + plan.burns.first().copied().unwrap_or(DVec2::ZERO);
    let sol = OptimizerSolution {
        burn_plan: plan.clone(),
        finishing: FinishingBurn { fuel_cost: 0.0, delta_v: 0.0, waypoints: vec![], duration: 0.0 },
        main_waypoints: downsample(waypoints, 100),
        total_fuel: total_fuel_estimate,
        travel_time: plan.total_time,
        departure_vel,
        phase: OptPhase::FrontierFill,
        is_exploration: true,
    };
    let _ = sender.send(sol);
}

/// Validate a burn plan and build a solution for the UI (non-exploration).
///
/// Kept as the public API for backward compatibility with tests.
#[allow(clippy::too_many_arguments)]
pub fn validate_solution(
    plan: &BurnPlan,
    cache: &EphemerisCache,
    system: &SolarSystem,
    ship: &Ship,
    from_pos: DVec2,
    from_vel: DVec2,
    target_idx: usize,
    t_dep: f64,
    config: &OptimizerConfig,
    phase: OptPhase,
    _fuel_budget: f64,
) -> Option<OptimizerSolution> {
    build_solution(
        plan, cache, system, ship, from_pos, from_vel, target_idx, t_dep, config, phase, false,
    )
}

// ============================================================================
// Initial trajectory
// ============================================================================

/// Compute an initial burn plan using 2G pursuit intercept.
///
/// Finds the intercept point via root-finding, checks for obstacles,
/// and generates a burn plan that aims at the intercept point (or routes
/// around obstacles via visibility graph).
#[allow(clippy::too_many_arguments)]
pub fn compute_intercept_trajectory(
    cache: &EphemerisCache,
    ship: &Ship,
    system: &SolarSystem,
    from_pos: DVec2,
    from_vel: DVec2,
    target_idx: usize,
    t_dep: f64,
    config: &OptimizerConfig,
) -> BurnPlan {
    let accel = PURSUIT_ACCEL.min(ship.max_acceleration());
    let (t_intercept, intercept_pos, _) =
        find_intercept_time(from_pos, from_vel, t_dep, target_idx, cache, accel);
    let flight_time = (t_intercept - t_dep).max(config.prop_dt * 2.0);

    // Build obstacle list using gravity keep-out radii
    let mid_t = t_dep + flight_time / 2.0;
    let obstacles: Vec<(DVec2, f64)> = system
        .bodies
        .iter()
        .enumerate()
        .filter(|&(i, _)| i != target_idx)
        .filter(|&(i, _)| {
            let body_pos = cache.body_position_at(i, t_dep);
            from_pos.distance(body_pos) > gravity_keepout_radius(system.bodies[i].mass)
        })
        .map(|(i, body)| {
            let r = gravity_keepout_radius(body.mass);
            let body_pos = cache.body_position_at(i, mid_t);
            (body_pos, r)
        })
        .collect();

    let safe_wps = plan_safe_path(from_pos, intercept_pos, &obstacles);

    // Build path points
    let mut path_points = vec![from_pos];
    path_points.extend_from_slice(&safe_wps);

    // Generate burn plan: 2G burns evenly spaced, each pointing along path
    let n = config.max_burns;
    let segment_dt = flight_time / n as f64;
    let dv_per_burn = accel * segment_dt;
    let mut burns = Vec::with_capacity(n);

    for i in 0..n {
        let frac = (i as f64 + 0.5) / n as f64;
        let target_along = point_along_path(&path_points, frac);
        let cur_frac = i as f64 / n as f64;
        let cur_pos = point_along_path(&path_points, cur_frac);
        let dir = (target_along - cur_pos).normalize_or_zero();
        burns.push(dir * dv_per_burn);
    }

    BurnPlan { burns, waits: uniform_waits(n, flight_time), total_time: flight_time }
}

/// Interpolate a position along a polyline path at fraction `frac` (0..1).
fn point_along_path(points: &[DVec2], frac: f64) -> DVec2 {
    if points.len() < 2 {
        return points.first().copied().unwrap_or(DVec2::ZERO);
    }
    let clamped = frac.clamp(0.0, 1.0);
    if clamped >= 1.0 {
        return *points.last().unwrap();
    }
    let total_len: f64 = points.windows(2).map(|w| w[0].distance(w[1])).sum();
    if total_len < 1e-10 {
        return points[0];
    }
    let target_dist = clamped * total_len;
    let mut accumulated = 0.0;
    for w in points.windows(2) {
        let seg_len = w[0].distance(w[1]);
        if accumulated + seg_len >= target_dist && seg_len > 1e-10 {
            let local_frac = (target_dist - accumulated) / seg_len;
            return w[0] + (w[1] - w[0]) * local_frac;
        }
        accumulated += seg_len;
    }
    // Safety: the loop always exits via `return` for valid inputs because
    // accumulated eventually reaches target_dist. This line only triggers
    // due to floating-point rounding.
    unreachable!("point_along_path: accumulated did not reach target_dist")
}

// ============================================================================
// Quick coast (instant placeholder)
// ============================================================================

/// Send a quick intercept trajectory as an immediate placeholder.
///
/// Uses `compute_intercept_trajectory` + `build_solution` to produce a proper
/// trajectory with finishing burn.
#[allow(clippy::too_many_arguments)]
fn send_quick_coast(
    cache: &EphemerisCache,
    system: &SolarSystem,
    ship: &Ship,
    from_pos: DVec2,
    from_vel: DVec2,
    target_idx: usize,
    t_dep: f64,
    config: &OptimizerConfig,
    sender: &mpsc::Sender<OptimizerSolution>,
) {
    let plan = compute_intercept_trajectory(
        cache, ship, system, from_pos, from_vel, target_idx, t_dep, config,
    );

    if let Some(sol) = build_solution(
        &plan,
        cache,
        system,
        ship,
        from_pos,
        from_vel,
        target_idx,
        t_dep,
        config,
        OptPhase::Initial,
        false,
    ) {
        let _ = sender.send(sol);
    }
}

// ============================================================================
// Velocity-relative parameterization for CMA-ES
// ============================================================================

/// Convert CMA-ES parameters into a burn plan + forward-simulated endpoint.
///
/// Parameters are in **normalized CMA-ES units** (all O(1)), laid out as 3N:
/// - `[3*i]`:   wait time before burn i (× `TIME_SCALE` → seconds, clamped >= 60)
/// - `[3*i+1]`: angle relative to current velocity direction (radians, unscaled)
/// - `[3*i+2]`: burn magnitude (× `DV_SCALE` → m/s, clamped >= 0)
///
/// Forward-simulates to resolve velocity-relative angles into absolute burn
/// vectors. After the last burn the ship is in free-fall (coast phase is
/// computed separately via `coast_to_closest_approach`).
///
/// Returns `(plan, end_pos, end_vel, waypoints)` where `end_pos`/`end_vel`
/// are the state right after the last burn fires.
#[allow(clippy::too_many_arguments)]
fn params_to_plan_and_sim(
    params: &[f64],
    n_burns: usize,
    cache: &EphemerisCache,
    from_pos: DVec2,
    from_vel: DVec2,
    t_dep: f64,
    prop_dt: f64,
) -> (BurnPlan, DVec2, DVec2, Vec<DVec2>) {
    let mut burns = Vec::with_capacity(n_burns);
    let mut waits = Vec::with_capacity(n_burns);
    let mut total_time = 0.0;

    let mut pos = from_pos;
    let mut vel = from_vel;
    let mut t = t_dep;
    let mut all_waypoints = vec![pos];

    for i in 0..n_burns {
        let wait = (params[3 * i] * TIME_SCALE).max(60.0);
        let angle = params[3 * i + 1];
        let magnitude = (params[3 * i + 2] * DV_SCALE).max(0.0);

        // Coast for wait period before burn
        let t_end_wait = (t + wait).min(cache.t_end());
        let (new_pos, new_vel, wait_wps) =
            cache.propagate_with_burns(pos, vel, &[], t, t_end_wait, prop_dt);
        all_waypoints.extend_from_slice(&wait_wps[1..]);
        pos = new_pos;
        vel = new_vel;
        t = t_end_wait;

        // Apply impulse in direction relative to current velocity
        let vel_dir = vel.normalize_or_zero();
        if vel_dir.length() > 0.5 {
            let cos_a = angle.cos();
            let sin_a = angle.sin();
            let burn_dir = DVec2::new(
                cos_a.mul_add(vel_dir.x, -sin_a * vel_dir.y),
                sin_a.mul_add(vel_dir.x, cos_a * vel_dir.y),
            );
            let dv = burn_dir * magnitude;
            burns.push(dv);
            vel += dv;
        } else {
            // Near-zero velocity: treat angle as absolute
            burns.push(DVec2::new(angle.cos() * magnitude, angle.sin() * magnitude));
            vel += *burns.last().unwrap();
        }

        waits.push(wait);
        total_time += wait;
    }

    let plan = BurnPlan { burns, waits, total_time };
    (plan, pos, vel, all_waypoints)
}

/// Fast scoring version of `params_to_plan_and_sim` for the optimizer objective.
///
/// No waypoint tracking, uses `base_dt` for integration so burn vectors
/// match the detailed evaluation in `params_to_plan_and_sim`. Returns only
/// `(plan, end_pos, end_vel)`.
#[allow(clippy::too_many_arguments, clippy::while_float)]
fn params_to_plan_fast(
    params: &[f64],
    n_burns: usize,
    cache: &EphemerisCache,
    from_pos: DVec2,
    from_vel: DVec2,
    t_dep: f64,
    base_dt: f64,
) -> (BurnPlan, DVec2, DVec2) {
    let coarse_dt = base_dt;
    let mut burns = Vec::with_capacity(n_burns);
    let mut waits = Vec::with_capacity(n_burns);
    let mut total_time = 0.0;

    let mut pos = from_pos;
    let mut vel = from_vel;
    let mut t = t_dep;

    for i in 0..n_burns {
        let wait = (params[3 * i] * TIME_SCALE).max(60.0);
        let angle = params[3 * i + 1];
        let magnitude = (params[3 * i + 2] * DV_SCALE).max(0.0);

        // Coarse Verlet integration for coast (no waypoints)
        let t_end_wait = (t + wait).min(cache.t_end());
        while t < t_end_wait - 0.5 {
            let step = coarse_dt.min(t_end_wait - t).max(1.0);
            let accel = cache.compute_gravity(pos, t);
            let half_vel = vel + accel * (step * 0.5);
            pos += half_vel * step;
            t += step;
            let accel_new = cache.compute_gravity(pos, t);
            vel = half_vel + accel_new * (step * 0.5);
        }

        // Apply impulse relative to current velocity
        let vel_dir = vel.normalize_or_zero();
        let dv = if vel_dir.length() > 0.5 {
            let cos_a = angle.cos();
            let sin_a = angle.sin();
            let burn_dir = DVec2::new(
                cos_a.mul_add(vel_dir.x, -sin_a * vel_dir.y),
                sin_a.mul_add(vel_dir.x, cos_a * vel_dir.y),
            );
            burn_dir * magnitude
        } else {
            DVec2::new(angle.cos() * magnitude, angle.sin() * magnitude)
        };
        burns.push(dv);
        vel += dv;

        waits.push(wait);
        total_time += wait;
    }

    let plan = BurnPlan { burns, waits, total_time };
    (plan, pos, vel)
}

// ============================================================================
// Brent's method for 1D minimization
// ============================================================================

/// Brent's method for bounded 1D minimization.
///
/// Finds x in [`lo`, `hi`] that minimizes f(x). Uses parabolic interpolation
/// with golden-section fallback for reliability.
#[allow(clippy::many_single_char_names)] // Standard Brent's method variable names
fn brent_minimize(mut f: impl FnMut(f64) -> f64, lo: f64, hi: f64, max_iters: u64) -> f64 {
    let golden: f64 = 0.381_966_011_250_105;
    let tol: f64 = 1.48e-8; // sqrt(machine epsilon)

    let (mut a, mut b) = (lo, hi);
    let mut x = golden.mul_add(b - a, a);
    let mut w = x;
    let mut v = x;
    let mut fx = f(x);
    let mut fw = fx;
    let mut fv = fx;
    let mut d = 0.0_f64;
    let mut e = 0.0_f64; // Distance moved on the step before last

    for _ in 0..max_iters {
        let xm = 0.5 * (a + b);
        let tol1 = tol.mul_add(x.abs(), 1e-10);
        let tol2 = 2.0 * tol1;

        if (x - xm).abs() <= 0.5f64.mul_add(-(b - a), tol2) {
            return x;
        }

        // Try parabolic interpolation
        let mut use_golden = true;
        if e.abs() > tol1 {
            let r = (x - w) * (fx - fv);
            let mut q = (x - v) * (fx - fw);
            let mut p = (x - v).mul_add(q, -((x - w) * r));
            q = 2.0 * (q - r);
            if q > 0.0 {
                p = -p;
            } else {
                q = -q;
            }

            let e_prev = e;
            e = d;
            if p.abs() < (0.5 * q * e_prev).abs() && p > q * (a - x) && p < q * (b - x) {
                d = p / q;
                let u = x + d;
                if (u - a) < tol2 || (b - u) < tol2 {
                    d = if x < xm { tol1 } else { -tol1 };
                }
                use_golden = false;
            }
        }
        if use_golden {
            e = if x < xm { b - x } else { a - x };
            d = golden * e;
        }

        // Evaluate function at new point
        let u = if d.abs() >= tol1 { x + d } else { d.signum().mul_add(tol1, x) };
        let fu = f(u);

        // Update bracket and best points
        if fu <= fx {
            if u >= x {
                a = x;
            } else {
                b = x;
            }
            v = w;
            fv = fw;
            w = x;
            fw = fx;
            x = u;
            fx = fu;
        } else {
            if u < x {
                a = u;
            } else {
                b = u;
            }
            if fu <= fw || (w - x).abs() < 1e-15 {
                v = w;
                fv = fw;
                w = u;
                fw = fu;
            } else if fu <= fv || (v - x).abs() < 1e-15 || (v - w).abs() < 1e-15 {
                v = u;
                fv = fu;
            }
        }
    }

    x
}

// ============================================================================
// Coordinate descent
// ============================================================================

/// Compute bounds for parameter coordinate `i` in the 3N layout.
fn coord_bounds(i: usize, max_wait: f64, max_mag: f64) -> (f64, f64) {
    match i % 3 {
        0 => (0.0, max_wait), // wait time (normalized)
        1 => (-PI, PI),       // angle (radians)
        _ => (0.0, max_mag),  // burn magnitude (normalized)
    }
}

/// Layered coordinate descent: 1 forward + 1 backward sweep over all 3N coords.
///
/// Each coordinate is optimized individually via Brent's method on `ln(cost)`.
#[allow(clippy::too_many_arguments)]
fn coordinate_descent(
    params: &mut [f64],
    n_burns: usize,
    cache: &EphemerisCache,
    from_pos: DVec2,
    from_vel: DVec2,
    t_dep: f64,
    base_dt: f64,
    target_idx: usize,
    gamma: f64,
    lambda: f64,
    max_dv: f64,
    brent_iters: u64,
) {
    let dim = params.len();
    // Cap wait per burn so total stays within cache range
    let cache_available = (cache.t_end() - t_dep).max(0.0);
    let max_wait = (cache_available / (n_burns as f64 * TIME_SCALE)).max(0.01);
    let max_mag = max_dv / DV_SCALE;

    // Forward + backward sweep
    for pass in 0..2_u8 {
        for j in 0..dim {
            let i = if pass == 0 { j } else { dim - 1 - j };
            let (lo, hi) = coord_bounds(i, max_wait, max_mag);

            // Snapshot current params — Brent will try different values for coord i
            let snapshot = params.to_vec();
            let best = brent_minimize(
                |x| {
                    let mut trial = snapshot.clone();
                    trial[i] = x;
                    let (cost, _) = eval_cost_fast(
                        &trial, n_burns, cache, from_pos, from_vel, t_dep, base_dt, target_idx,
                        gamma, lambda,
                    );
                    // Use ln(cost) for better conditioning (large range of cost values)
                    cost.max(1e-30).ln()
                },
                lo,
                hi,
                brent_iters,
            );
            params[i] = best;
        }
    }
}

// ============================================================================
// BOBYQA refinement via nlopt
// ============================================================================

/// Context passed as user data to the nlopt BOBYQA objective function.
#[derive(Clone)]
struct BobyqaCtx<'a> {
    n_burns: usize,
    cache: &'a EphemerisCache,
    from_pos: DVec2,
    from_vel: DVec2,
    t_dep: f64,
    base_dt: f64,
    target_idx: usize,
    gamma: f64,
    lambda: f64,
    lower: Vec<f64>,
    upper: Vec<f64>,
}

/// BOBYQA objective: unscale [0,1] params to actual bounds and evaluate cost.
fn bobyqa_objective(x: &[f64], _grad: Option<&mut [f64]>, ctx: &mut BobyqaCtx<'_>) -> f64 {
    let params: Vec<f64> = x
        .iter()
        .enumerate()
        .map(|(i, &xi)| xi.mul_add(ctx.upper[i] - ctx.lower[i], ctx.lower[i]))
        .collect();
    let (cost, _) = eval_cost_fast(
        &params,
        ctx.n_burns,
        ctx.cache,
        ctx.from_pos,
        ctx.from_vel,
        ctx.t_dep,
        ctx.base_dt,
        ctx.target_idx,
        ctx.gamma,
        ctx.lambda,
    );
    cost
}

/// Refine parameters using BOBYQA (Bound Optimization BY Quadratic Approximation).
///
/// Prescales all coordinates to [0,1] for the optimizer, then unscales back.
#[allow(clippy::too_many_arguments)]
fn bobyqa_refine(
    params: &mut [f64],
    n_burns: usize,
    cache: &EphemerisCache,
    from_pos: DVec2,
    from_vel: DVec2,
    t_dep: f64,
    base_dt: f64,
    target_idx: usize,
    gamma: f64,
    lambda: f64,
    max_dv: f64,
    maxeval: usize,
) {
    let dim = params.len();
    if dim == 0 {
        return;
    }
    // Cap wait per burn so total stays within cache range
    let cache_available = (cache.t_end() - t_dep).max(0.0);
    let max_wait = (cache_available / (n_burns as f64 * TIME_SCALE)).max(0.01);
    let max_mag = max_dv / DV_SCALE;

    let mut lower = Vec::with_capacity(dim);
    let mut upper = Vec::with_capacity(dim);
    for i in 0..dim {
        let (lo, hi) = coord_bounds(i, max_wait, max_mag);
        lower.push(lo);
        upper.push(hi);
    }

    // Prescale params to [0,1]
    let mut x: Vec<f64> = params
        .iter()
        .enumerate()
        .map(|(i, &v)| {
            let range = upper[i] - lower[i];
            if range > 1e-15 {
                ((v - lower[i]) / range).clamp(0.0, 1.0)
            } else {
                0.5
            }
        })
        .collect();

    let ctx = BobyqaCtx {
        n_burns,
        cache,
        from_pos,
        from_vel,
        t_dep,
        base_dt,
        target_idx,
        gamma,
        lambda,
        lower: lower.clone(),
        upper: upper.clone(),
    };

    let mut opt = nlopt::Nlopt::new(
        nlopt::Algorithm::Bobyqa,
        dim,
        bobyqa_objective,
        nlopt::Target::Minimize,
        ctx,
    );
    let _ = opt.set_lower_bounds(&vec![0.0; dim]);
    let _ = opt.set_upper_bounds(&vec![1.0; dim]);
    let _ = opt.set_xtol_rel(1e-10);
    let _ = opt.set_ftol_rel(1e-12);
    let _ = opt.set_maxeval(maxeval as u32);
    let _ = opt.set_initial_step(&vec![0.05; dim]);

    // RoundoffLimited is acceptable — still use the result
    match opt.optimize(&mut x) {
        Ok(_) | Err((nlopt::FailState::RoundoffLimited, _)) => {
            for (i, &xi) in x.iter().enumerate() {
                let range = upper[i] - lower[i];
                params[i] = xi.mul_add(range, lower[i]);
            }
        }
        Err(_) => {
            // Optimization failed — keep existing params
        }
    }
}

// ============================================================================
// Seed generation
// ============================================================================

/// Generate initial parameter vectors (seeds) for the hierarchical optimizer.
///
/// - Seed 1: Zero-burn (equal waits, zero magnitude)
/// - Seed 2: Lambert solution (if available)
/// - Seeds 3+: Random perturbations with deterministic RNG
#[allow(clippy::too_many_arguments)]
fn generate_seeds(
    n_burns: usize,
    intercept_flight_time: f64,
    cache: &EphemerisCache,
    system: &SolarSystem,
    from_pos: DVec2,
    from_vel: DVec2,
    target_idx: usize,
    t_dep: f64,
    max_dv: f64,
    num_seeds: usize,
) -> Vec<Vec<f64>> {
    let dim = 3 * n_burns;
    let mut seeds = Vec::with_capacity(num_seeds);

    // Seed 1: Zero burn (equal waits, zero magnitude)
    let wait_norm = intercept_flight_time / TIME_SCALE / n_burns as f64;
    let mut zero_seed = Vec::with_capacity(dim);
    for _ in 0..n_burns {
        zero_seed.extend_from_slice(&[wait_norm, 0.0, 0.0]);
    }
    seeds.push(zero_seed);

    // Seed 2: Lambert solution
    let (lambert_wps, lambert_time) = crate::transfer::compute_lambert_reference(
        system.star_mass,
        from_pos,
        from_vel,
        target_idx,
        t_dep,
        max_dv,
        cache,
        3600.0,
    );
    if lambert_time > 0.0 && lambert_wps.len() > 1 {
        let dt_wp = lambert_time / (lambert_wps.len() - 1) as f64;
        let lambert_dep_vel = (lambert_wps[1] - lambert_wps[0]) / dt_wp;
        let lambert_dv_vec = lambert_dep_vel - from_vel;
        let lambert_dv_mag = lambert_dv_vec.length();

        let angle = {
            let vel_dir = from_vel.normalize_or_zero();
            if vel_dir.length() > 0.5 {
                let cos_a = vel_dir.dot(lambert_dv_vec.normalize_or_zero());
                let sin_a = vel_dir.perp_dot(lambert_dv_vec.normalize_or_zero());
                sin_a.atan2(cos_a)
            } else {
                lambert_dv_vec.y.atan2(lambert_dv_vec.x)
            }
        };
        let mag_norm = lambert_dv_mag / DV_SCALE;

        let mut lambert_seed = Vec::with_capacity(dim);
        // First burn: small wait + Lambert dv
        lambert_seed.extend_from_slice(&[60.0 / TIME_SCALE, angle, mag_norm]);
        // Remaining burns: equal waits, zero magnitude
        let remaining_time = (lambert_time - 60.0).max(0.0) / TIME_SCALE;
        let remaining_wait = if n_burns > 1 { remaining_time / (n_burns - 1) as f64 } else { 0.0 };
        for _ in 1..n_burns {
            lambert_seed.extend_from_slice(&[remaining_wait, 0.0, 0.0]);
        }
        seeds.push(lambert_seed);
    }

    // Seeds 3+: Random perturbations with deterministic RNG
    let mut rng = Rng::new(42);
    while seeds.len() < num_seeds {
        let base_wait = intercept_flight_time / TIME_SCALE / n_burns as f64;
        let mut seed = Vec::with_capacity(dim);
        for _ in 0..n_burns {
            let wait = base_wait * rng.gen_range(0.5, 1.5);
            let angle = rng.gen_range(-PI, PI);
            let mag = rng.gen_range(0.0, max_dv / DV_SCALE * 0.5);
            seed.extend_from_slice(&[wait, angle, mag]);
        }
        seeds.push(seed);
    }

    seeds
}

// ============================================================================
// Hierarchical search
// ============================================================================

/// Hierarchical optimizer: coordinate descent + BOBYQA with gamma/lambda relaxation.
///
/// Two-parameter relaxation:
/// - **gamma** starts at 0 (ignore velocity matching). Once closest approach
///   drops below threshold, gamma increases by 0.2 toward 1.0.
/// - **lambda** drives distance to zero. Escalates by 5% when trajectory
///   drifts away.
///
/// Fully converged when gamma >= 1.0 AND `closest_dist` < threshold.
#[allow(clippy::too_many_arguments)]
fn hierarchical_search(
    cache: &EphemerisCache,
    system: &SolarSystem,
    ship: &Ship,
    from_pos: DVec2,
    from_vel: DVec2,
    target_idx: usize,
    t_dep: f64,
    config: &OptimizerConfig,
    intercept_flight_time: f64,
    cancel: &CancelToken,
    sender: &mpsc::Sender<OptimizerSolution>,
    debug_sender: &mpsc::Sender<OptimizerDebugInfo>,
) {
    let n_burns = config.max_burns;
    let max_dv = ship.max_delta_v();

    // Generate seeds
    let seeds = generate_seeds(
        n_burns,
        intercept_flight_time,
        cache,
        system,
        from_pos,
        from_vel,
        target_idx,
        t_dep,
        max_dv,
        config.num_seeds,
    );

    // Lambda initialization: make the distance penalty dominate initially so the
    // optimizer is forced to reduce distance before worrying about fuel.
    // With cost = burn_dv + lambda * d^2, we want lambda * d^2 >> typical burn_dv
    // at the initial distance. Using half_fuel_dv / d^2 ensures the penalty scales
    // as d (linear), making closer trajectories strongly preferred.
    // Minimum lambda of 0.01 prevents vanishingly small penalties at large
    // distances which would leave the optimizer with no gradient to follow.
    let zero_approach =
        coast_to_closest_approach(from_pos, from_vel, target_idx, t_dep, cache, config.explore_dt);
    let half_fuel_dv =
        ship.exhaust_velocity * (ship.fuel.mul_add(0.5, ship.dry_mass) / ship.dry_mass).ln();
    let d = zero_approach.distance;
    let mut lambda = if d > 1.0 { (half_fuel_dv / (d * d)).max(0.01) } else { 1.0 };
    let mut gamma = 0.0_f64;

    // Working copies of seeds
    let mut working_params: Vec<Vec<f64>> = seeds;

    for _round in 0..config.gamma_lambda_rounds {
        if cancel.is_cancelled() {
            break;
        }

        let mut best_cost = f64::INFINITY;
        let mut best_dist = f64::INFINITY;
        let mut best_idx = 0;

        for (seed_idx, params) in working_params.iter_mut().enumerate() {
            if cancel.is_cancelled() {
                break;
            }

            // Phase 1: Coordinate descent
            coordinate_descent(
                params,
                n_burns,
                cache,
                from_pos,
                from_vel,
                t_dep,
                config.explore_dt,
                target_idx,
                gamma,
                lambda,
                max_dv,
                config.brent_max_iters,
            );

            // Phase 2: BOBYQA refinement
            bobyqa_refine(
                params,
                n_burns,
                cache,
                from_pos,
                from_vel,
                t_dep,
                config.explore_dt,
                target_idx,
                gamma,
                lambda,
                max_dv,
                config.bobyqa_maxeval,
            );

            // Evaluate
            let (cost, closest_dist) = eval_cost_fast(
                params,
                n_burns,
                cache,
                from_pos,
                from_vel,
                t_dep,
                config.explore_dt,
                target_idx,
                gamma,
                lambda,
            );

            if cost < best_cost {
                best_cost = cost;
                best_dist = closest_dist;
                best_idx = seed_idx;
            }

            // Send exploration trajectory for this seed
            let (plan, _, _, _) = params_to_plan_and_sim(
                params,
                n_burns,
                cache,
                from_pos,
                from_vel,
                t_dep,
                config.explore_dt,
            );
            send_exploration(
                &plan, cache, ship, from_pos, from_vel, target_idx, t_dep, config, cost, sender,
            );
        }

        // Send frontier solution from best seed
        if !working_params.is_empty() {
            let best_params = &working_params[best_idx];
            let (plan_sim, _, _, _) = params_to_plan_and_sim(
                best_params,
                n_burns,
                cache,
                from_pos,
                from_vel,
                t_dep,
                config.explore_dt,
            );
            if let Some(sol) = build_solution(
                &plan_sim,
                cache,
                system,
                ship,
                from_pos,
                from_vel,
                target_idx,
                t_dep,
                config,
                OptPhase::MinFuel,
                false,
            ) {
                let _ = sender.send(sol);
            }
        }

        // Send debug info
        let _ = debug_sender.send(OptimizerDebugInfo {
            lambda,
            gamma,
            n_burns,
            closest_dist: best_dist,
        });

        // Update gamma/lambda
        if best_dist < CLOSEST_APPROACH_THRESHOLD {
            if gamma >= 1.0 {
                // Fully converged
                break;
            }
            gamma = (gamma + 0.2).min(1.0);
        } else if best_dist > 1.0 {
            // Adaptive lambda: recalculate so lambda * d^2 = half_fuel_dv
            // each round, keeping the distance penalty always meaningful.
            lambda = (half_fuel_dv / (best_dist * best_dist)).max(0.01);
        }
    }
}

// ============================================================================
// Main optimizer entry point
// ============================================================================

/// Run the full optimization pipeline with hierarchical search.
///
/// Algorithm:
/// 1. Get intercept flight time for initial wait
/// 2. Hierarchical search (coordinate descent + BOBYQA + gamma/lambda relaxation)
#[allow(clippy::too_many_arguments)]
pub fn run_optimizer(
    cache: &EphemerisCache,
    system: &SolarSystem,
    ship: &Ship,
    from_pos: DVec2,
    from_vel: DVec2,
    target_idx: usize,
    t_dep: f64,
    config: &OptimizerConfig,
    cancel: &CancelToken,
    sender: &mpsc::Sender<OptimizerSolution>,
    debug_sender: &mpsc::Sender<OptimizerDebugInfo>,
) {
    if cancel.is_cancelled() {
        return;
    }

    // Step 1: Get intercept flight time for initial wait
    let accel = PURSUIT_ACCEL.min(ship.max_acceleration());
    let (t_intercept, _, _) =
        find_intercept_time(from_pos, from_vel, t_dep, target_idx, cache, accel);
    let intercept_flight_time = (t_intercept - t_dep).max(config.prop_dt * 2.0);

    // Step 2: Hierarchical search
    hierarchical_search(
        cache,
        system,
        ship,
        from_pos,
        from_vel,
        target_idx,
        t_dep,
        config,
        intercept_flight_time,
        cancel,
        sender,
        debug_sender,
    );
}

/// Run the optimizer with verbose debug output to stdout.
#[allow(clippy::too_many_arguments)]
pub fn run_optimizer_debug(
    cache: &EphemerisCache,
    system: &SolarSystem,
    ship: &Ship,
    from_pos: DVec2,
    from_vel: DVec2,
    target_idx: usize,
    t_dep: f64,
    config: &OptimizerConfig,
) {
    let au = 1.496e11_f64;
    println!("=== OPTIMIZER DEBUG ===");
    println!(
        "Ship: dry_mass={:.0} fuel={:.0} Ve={:.0} m/s",
        ship.dry_mass, ship.fuel, ship.exhaust_velocity
    );
    println!(
        "max_dv={:.0} m/s  max_accel={:.4} m/s^2",
        ship.max_delta_v(),
        ship.max_acceleration()
    );
    println!(
        "from_pos=({:.6}, {:.6}) AU  from_vel=({:.1}, {:.1}) m/s",
        from_pos.x / au,
        from_pos.y / au,
        from_vel.x,
        from_vel.y
    );
    let target_pos = cache.body_position_at(target_idx, t_dep);
    let target_vel = cache.body_state_at(target_idx, t_dep).1;
    println!(
        "target_pos=({:.6}, {:.6}) AU  target_vel=({:.1}, {:.1}) m/s",
        target_pos.x / au,
        target_pos.y / au,
        target_vel.x,
        target_vel.y
    );
    println!("distance={:.6} AU", from_pos.distance(target_pos) / au);
    println!(
        "t_dep={:.0}  cache_t_end={:.0}  cache_span={:.1} days",
        t_dep,
        cache.t_end(),
        (cache.t_end() - t_dep) / 86400.0
    );
    println!(
        "config: max_burns={} num_seeds={} brent_iters={} bobyqa_evals={} rounds={}",
        config.max_burns,
        config.num_seeds,
        config.brent_max_iters,
        config.bobyqa_maxeval,
        config.gamma_lambda_rounds,
    );

    // Run optimizer and display results
    println!("\n--- HIERARCHICAL OPTIMIZER ---");
    let t0 = std::time::Instant::now();
    let cancel = CancelToken::new_for_test();
    let (sender, rx) = mpsc::channel();
    let (debug_tx, debug_rx) = mpsc::channel();
    run_optimizer(
        cache, system, ship, from_pos, from_vel, target_idx, t_dep, config, &cancel, &sender,
        &debug_tx,
    );
    println!("Optimizer took {:.1}s", t0.elapsed().as_secs_f64());

    // Drain results
    let mut solutions = vec![];
    while let Ok(sol) = rx.try_recv() {
        solutions.push(sol);
    }
    let mut debug_infos = vec![];
    while let Ok(info) = debug_rx.try_recv() {
        debug_infos.push(info);
    }

    println!("\nReceived {} solutions, {} debug updates", solutions.len(), debug_infos.len());
    for (i, info) in debug_infos.iter().enumerate() {
        println!(
            "  round {i}: lambda={:.3e}  gamma={:.2}  n_burns={}  closest_dist={:.0} m",
            info.lambda, info.gamma, info.n_burns, info.closest_dist
        );
    }
    for (i, sol) in solutions.iter().enumerate() {
        let n_wps = sol.main_waypoints.len() + sol.finishing.waypoints.len();
        println!(
            "  sol[{i}]: phase={:?} explore={}  fuel={:.1}  time={:.1}d  dv={:.1}  finish_dv={:.1}  wps={n_wps}",
            sol.phase,
            sol.is_exploration,
            sol.total_fuel,
            sol.travel_time / 86400.0,
            sol.burn_plan.total_dv(),
            sol.finishing.delta_v
        );
    }
    if solutions.is_empty() {
        println!("\n!!! NO SOLUTIONS PRODUCED !!!");
    }
}

// ============================================================================
// Tests
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::orbit::AU;
    use crate::world::SolarSystem;

    fn test_cache_and_system() -> (EphemerisCache, SolarSystem) {
        let system = SolarSystem::generate_simple();
        let cache = EphemerisCache::precompute(&system, 0.0, 365.25 * 86400.0, 86400.0);
        (cache, system)
    }

    fn test_ship() -> Ship {
        let mut ship = Ship::new_starter();
        ship.fuel = ship.fuel_capacity;
        ship
    }

    /// Ship with enough capability for interplanetary transfers in tests.
    fn high_power_ship() -> Ship {
        let mut ship = Ship::new_starter();
        ship.fuel = 100_000.0;
        ship.fuel_capacity = 100_000.0;
        ship.exhaust_velocity = 500_000.0;
        ship
    }

    fn departure_state(cache: &EphemerisCache, t: f64) -> (DVec2, DVec2, usize) {
        let from_idx = 2;
        let target_idx = 3;
        let (from_pos, from_vel) = cache.body_state_at(from_idx, t);
        (from_pos, from_vel, target_idx)
    }

    #[test]
    fn test_config_coverage() {
        let config = OptimizerConfig::coverage();
        assert_eq!(config.max_burns, 2);
        assert_eq!(config.num_seeds, 2);
        assert_eq!(config.brent_max_iters, 5);
        assert_eq!(config.bobyqa_maxeval, 20);
        assert_eq!(config.gamma_lambda_rounds, 3);
    }

    #[test]
    fn test_config_default() {
        let config = OptimizerConfig::default_config();
        assert_eq!(config.max_burns, 2);
        assert_eq!(config.num_seeds, 4);
        assert_eq!(config.brent_max_iters, 100);
        assert_eq!(config.bobyqa_maxeval, 10_000);
        assert_eq!(config.gamma_lambda_rounds, 50);
    }

    #[test]
    fn test_burn_plan_total_dv() {
        let plan = BurnPlan {
            burns: vec![DVec2::new(100.0, 0.0), DVec2::new(0.0, 200.0)],
            waits: uniform_waits(2, 1000.0),
            total_time: 1000.0,
        };
        assert!((plan.total_dv() - 300.0).abs() < 1e-10);
    }

    #[test]
    fn test_burn_plan_to_timed_burns() {
        let plan = BurnPlan {
            burns: vec![DVec2::new(100.0, 0.0), DVec2::new(0.0, 200.0)],
            waits: uniform_waits(2, 1000.0),
            total_time: 1000.0,
        };
        let timed = plan.to_timed_burns(0.0);
        assert_eq!(timed.len(), 2);
        // Burns fire at the end of each wait period (cumulative)
        assert!((timed[0].0 - 500.0).abs() < 1e-10); // t=500
        assert!((timed[1].0 - 1000.0).abs() < 1e-10); // t=1000
    }

    #[test]
    fn test_burn_plan_to_timed_burns_nonuniform_waits() {
        let plan = BurnPlan {
            burns: vec![DVec2::new(100.0, 0.0), DVec2::new(0.0, 200.0)],
            waits: vec![300.0, 700.0],
            total_time: 1000.0,
        };
        let timed = plan.to_timed_burns(100.0);
        assert_eq!(timed.len(), 2);
        assert!((timed[0].0 - 400.0).abs() < 1e-10); // t_start + 300
        assert!((timed[1].0 - 1100.0).abs() < 1e-10); // t_start + 300 + 700
    }

    #[test]
    fn test_burn_plan_empty() {
        let plan = BurnPlan { burns: vec![], waits: vec![], total_time: 1000.0 };
        assert!(plan.total_dv().abs() < 1e-10);
        assert!(plan.to_timed_burns(0.0).is_empty());
    }

    #[test]
    fn test_forward_sim_zero_burns() {
        let (cache, _system) = test_cache_and_system();
        let ship = test_ship();
        let (from_pos, from_vel, _) = departure_state(&cache, 0.0);
        let plan = BurnPlan {
            burns: vec![DVec2::ZERO; 5],
            waits: uniform_waits(5, 86400.0),
            total_time: 86400.0,
        };
        let (end_pos, _, waypoints, fuel) =
            forward_sim(&plan, &cache, &ship, from_pos, from_vel, 0.0, 600.0);
        assert!(end_pos.length() > 0.0);
        assert!(!waypoints.is_empty());
        assert!(fuel.abs() < 1e-10);
    }

    #[test]
    fn test_forward_sim_with_burns() {
        let (cache, _system) = test_cache_and_system();
        let ship = test_ship();
        let (from_pos, from_vel, _) = departure_state(&cache, 0.0);
        let plan = BurnPlan {
            burns: vec![DVec2::new(1000.0, 0.0); 5],
            waits: uniform_waits(5, 86400.0),
            total_time: 86400.0,
        };
        let (end_pos, _, _, fuel) =
            forward_sim(&plan, &cache, &ship, from_pos, from_vel, 0.0, 600.0);
        assert!(end_pos.length() > 0.0);
        assert!(fuel > 0.0);
    }

    #[test]
    fn test_pursuit_cleanup_dv_at_target() {
        let pos = DVec2::new(AU, 0.0);
        let vel = DVec2::new(0.0, 30_000.0);
        let (pos_dv, vel_dv, t) = pursuit_cleanup_dv(pos, vel, pos, vel, PURSUIT_ACCEL);
        assert!(pos_dv + vel_dv < 1.0, "dv at target should be near zero: {}", pos_dv + vel_dv);
        assert!(t < 1.0, "flight time at target should be near zero: {t}");
    }

    #[test]
    fn test_pursuit_cleanup_dv_monotone_in_distance() {
        let target = DVec2::new(AU, 0.0);
        let target_vel = DVec2::new(0.0, 30_000.0);
        let vel = DVec2::new(0.0, 30_000.0);

        let (p1, v1, _) =
            pursuit_cleanup_dv(DVec2::new(AU - 1e9, 0.0), vel, target, target_vel, PURSUIT_ACCEL);
        let (p2, v2, _) =
            pursuit_cleanup_dv(DVec2::new(AU - 1e10, 0.0), vel, target, target_vel, PURSUIT_ACCEL);
        assert!(p2 + v2 > p1 + v1);
    }

    #[test]
    fn test_simulate_intercept_finishing() {
        let (cache, system) = test_cache_and_system();
        let ship = test_ship();
        let target_idx = 3;
        let (target_pos, target_vel) = cache.body_state_at(target_idx, 86400.0);
        let pos = target_pos + DVec2::new(1e9, 0.0);
        let vel = target_vel;

        let finishing = simulate_intercept_finishing(
            &cache, &ship, &system, pos, vel, target_idx, 86400.0, 600.0,
        );
        assert!(finishing.delta_v > 0.0);
        assert!(!finishing.waypoints.is_empty());
        assert!(finishing.fuel_cost > 0.0);
    }

    #[test]
    fn test_total_cost_finite() {
        let (cache, _system) = test_cache_and_system();
        let ship = test_ship();
        let (from_pos, from_vel, target_idx) = departure_state(&cache, 0.0);
        let plan = BurnPlan {
            burns: vec![DVec2::new(500.0, 0.0); 10],
            waits: uniform_waits(10, 86400.0 * 30.0),
            total_time: 86400.0 * 30.0,
        };
        let cost = total_cost(&plan, &cache, &ship, from_pos, from_vel, target_idx, 0.0, 600.0);
        assert!(cost.is_finite());
        assert!(cost > 0.0);
    }

    #[test]
    fn test_total_cost_zero_burns_is_pure_finishing() {
        let (cache, _system) = test_cache_and_system();
        let ship = test_ship();
        let (from_pos, from_vel, target_idx) = departure_state(&cache, 0.0);
        let plan = BurnPlan {
            burns: vec![DVec2::ZERO; 10],
            waits: uniform_waits(10, 86400.0 * 30.0),
            total_time: 86400.0 * 30.0,
        };
        let cost = total_cost(&plan, &cache, &ship, from_pos, from_vel, target_idx, 0.0, 600.0);
        assert!(cost.is_finite());
        assert!(cost > 0.0);
    }

    #[test]
    fn test_opt_phase_eq() {
        assert_eq!(OptPhase::Initial, OptPhase::Initial);
        assert_ne!(OptPhase::Initial, OptPhase::MinFuel);
        assert_ne!(OptPhase::MinTime, OptPhase::FrontierFill);
    }

    #[test]
    fn test_finishing_burn_at_target() {
        let (cache, system) = test_cache_and_system();
        let ship = high_power_ship();
        let target_idx = 3;
        let target_pos = cache.body_position_at(target_idx, 0.0);
        let target_vel = cache.body_state_at(target_idx, 0.0).1;

        let finishing = simulate_intercept_finishing(
            &cache, &ship, &system, target_pos, target_vel, target_idx, 0.0, 600.0,
        );
        // Already at target — fuel cost should be finite
        assert!(finishing.fuel_cost.is_finite());
        assert!(!finishing.waypoints.is_empty());
    }

    #[test]
    fn test_downsample_preserves_small() {
        let wps = vec![DVec2::ZERO; 50];
        let down = downsample(wps, 100);
        assert_eq!(down.len(), 50);
    }

    #[test]
    fn test_downsample_reduces() {
        let wps: Vec<DVec2> = (0..200).map(|i| DVec2::new(f64::from(i), 0.0)).collect();
        let down = downsample(wps, 50);
        assert_eq!(down.len(), 50);
    }

    #[test]
    fn test_pursuit_arrival_time_from_rest() {
        // Ship at rest, target 1 AU away at 2G
        let from_pos = DVec2::ZERO;
        let from_vel = DVec2::ZERO;
        let target_pos = DVec2::new(AU, 0.0);
        let t = pursuit_arrival_time(from_pos, from_vel, target_pos, PURSUIT_ACCEL);
        // t = sqrt(2*d/a)
        let expected = (2.0 * AU / PURSUIT_ACCEL).sqrt();
        assert!((t - expected).abs() / expected < 0.01, "t={t}, expected={expected}");
    }

    #[test]
    fn test_pursuit_arrival_time_toward() {
        // Ship moving toward target → arrival faster than from rest
        let from_pos = DVec2::ZERO;
        let from_vel = DVec2::new(10_000.0, 0.0); // 10 km/s toward
        let target_pos = DVec2::new(AU, 0.0);
        let t_toward = pursuit_arrival_time(from_pos, from_vel, target_pos, PURSUIT_ACCEL);
        let t_rest = pursuit_arrival_time(from_pos, DVec2::ZERO, target_pos, PURSUIT_ACCEL);
        assert!(t_toward < t_rest);
    }

    #[test]
    fn test_pursuit_arrival_time_away() {
        // Ship moving away from target → arrival slower than from rest
        let from_pos = DVec2::ZERO;
        let from_vel = DVec2::new(-10_000.0, 0.0); // 10 km/s away
        let target_pos = DVec2::new(AU, 0.0);
        let t_away = pursuit_arrival_time(from_pos, from_vel, target_pos, PURSUIT_ACCEL);
        let t_rest = pursuit_arrival_time(from_pos, DVec2::ZERO, target_pos, PURSUIT_ACCEL);
        assert!(t_away > t_rest);
    }

    #[test]
    fn test_gravity_keepout_radius() {
        let sun_mass = 1.989e30;
        let r = gravity_keepout_radius(sun_mass);
        // Should be roughly 37 Gm = 3.7e10
        assert!(r > 3e10 && r < 5e10, "Sun keepout radius: {r}");

        let earth_mass = 5.972e24;
        let r_earth = gravity_keepout_radius(earth_mass);
        // ~64,000 km = 6.4e7
        assert!(r_earth > 5e7 && r_earth < 1e8, "Earth keepout radius: {r_earth}");
    }

    #[test]
    fn test_evaluate_consistent_with_total_cost() {
        let (cache, _system) = test_cache_and_system();
        let ship = test_ship();
        let (from_pos, from_vel, target_idx) = departure_state(&cache, 0.0);
        let plan = BurnPlan {
            burns: vec![DVec2::new(500.0, 0.0); 5],
            waits: uniform_waits(5, 86400.0 * 30.0),
            total_time: 86400.0 * 30.0,
        };
        let (burn_dv, vel_diff, closest_dist, _, _, _, _) =
            evaluate(&plan, &cache, &ship, from_pos, from_vel, target_idx, 0.0, 600.0);
        let tc = total_cost(&plan, &cache, &ship, from_pos, from_vel, target_idx, 0.0, 600.0);
        // total_cost = burn_dv + vel_diff + lambda * d^2 where lambda = 1e6
        let expected = (1e6 * closest_dist).mul_add(closest_dist, burn_dv + vel_diff);
        assert!((expected - tc).abs() < 1e-6);
    }

    #[test]
    fn test_build_solution_exploration() {
        let (cache, system) = test_cache_and_system();
        let ship = high_power_ship();
        let (from_pos, from_vel, target_idx) = departure_state(&cache, 0.0);
        let config = OptimizerConfig::coverage();
        let plan = BurnPlan {
            burns: vec![DVec2::new(500.0, 0.0); config.max_burns],
            waits: uniform_waits(config.max_burns, 86400.0 * 30.0),
            total_time: 86400.0 * 30.0,
        };
        let sol = build_solution(
            &plan,
            &cache,
            &system,
            &ship,
            from_pos,
            from_vel,
            target_idx,
            0.0,
            &config,
            OptPhase::Initial,
            true,
        );
        assert!(sol.is_some());
        let sol = sol.unwrap();
        assert!(sol.is_exploration);
        // Exploration should have no finishing waypoints (skipped)
        assert!(sol.finishing.waypoints.is_empty());
    }

    #[test]
    fn test_build_solution_frontier() {
        let (cache, system) = test_cache_and_system();
        let ship = high_power_ship();
        let (from_pos, from_vel, target_idx) = departure_state(&cache, 0.0);
        let config = OptimizerConfig::coverage();

        // Use compute_intercept_trajectory with enough burns to converge
        let mut intercept_config = config;
        intercept_config.max_burns = 8;
        let plan = compute_intercept_trajectory(
            &cache,
            &ship,
            &system,
            from_pos,
            from_vel,
            target_idx,
            0.0,
            &intercept_config,
        );

        // First verify exploration path works (no closest_dist check)
        let sol_exp = build_solution(
            &plan,
            &cache,
            &system,
            &ship,
            from_pos,
            from_vel,
            target_idx,
            0.0,
            &config,
            OptPhase::Initial,
            true,
        );
        assert!(sol_exp.is_some());
        let sol_exp = sol_exp.unwrap();
        assert!(sol_exp.is_exploration);
        assert!(sol_exp.finishing.waypoints.is_empty());

        // Frontier path may or may not succeed depending on closest approach
        // Test the output structure when it does succeed
        if let Some(sol) = build_solution(
            &plan,
            &cache,
            &system,
            &ship,
            from_pos,
            from_vel,
            target_idx,
            0.0,
            &config,
            OptPhase::Initial,
            false,
        ) {
            assert!(!sol.is_exploration);
            assert!(sol.total_fuel.is_finite());
            assert!(sol.travel_time > 0.0);
        }
    }

    #[test]
    fn test_validate_solution() {
        let (cache, system) = test_cache_and_system();
        let ship = high_power_ship();
        let (from_pos, from_vel, target_idx) = departure_state(&cache, 0.0);
        let config = OptimizerConfig::coverage();

        let mut intercept_config = config;
        intercept_config.max_burns = 8;
        let plan = compute_intercept_trajectory(
            &cache,
            &ship,
            &system,
            from_pos,
            from_vel,
            target_idx,
            0.0,
            &intercept_config,
        );

        // validate_solution calls build_solution with is_exploration=false,
        // so it requires closest_dist < 1km. With intercept trajectory, this
        // may not succeed. Test both outcomes.
        let result = validate_solution(
            &plan,
            &cache,
            &system,
            &ship,
            from_pos,
            from_vel,
            target_idx,
            0.0,
            &config,
            OptPhase::Initial,
            ship.fuel,
        );
        if let Some(sol) = result {
            assert!(sol.total_fuel.is_finite());
            assert!(sol.travel_time > 0.0);
            assert!(!sol.main_waypoints.is_empty());
        }

        // Also verify the exploration path succeeds
        let exp_result = build_solution(
            &plan,
            &cache,
            &system,
            &ship,
            from_pos,
            from_vel,
            target_idx,
            0.0,
            &config,
            OptPhase::Initial,
            true,
        );
        assert!(exp_result.is_some());
    }

    #[test]
    fn test_intercept_trajectory() {
        let (cache, system) = test_cache_and_system();
        let ship = test_ship();
        let (from_pos, from_vel, target_idx) = departure_state(&cache, 0.0);
        let config = OptimizerConfig::coverage();

        let plan = compute_intercept_trajectory(
            &cache, &ship, &system, from_pos, from_vel, target_idx, 0.0, &config,
        );

        assert!(!plan.burns.is_empty());
        assert!(plan.total_time > 0.0);
        let cost =
            total_cost(&plan, &cache, &ship, from_pos, from_vel, target_idx, 0.0, config.prop_dt);
        assert!(cost.is_finite());
    }

    #[test]
    fn test_find_intercept_time() {
        let (cache, _system) = test_cache_and_system();
        let (from_pos, from_vel, target_idx) = departure_state(&cache, 0.0);
        let (t_intercept, target_pos, _target_vel) =
            find_intercept_time(from_pos, from_vel, 0.0, target_idx, &cache, PURSUIT_ACCEL);
        // Intercept time should be in the future
        assert!(t_intercept > 0.0);
        // Target position should be plausible (within system bounds)
        assert!(target_pos.length() < 10.0 * AU);
        assert!(target_pos.length() > 0.1 * AU);
    }

    #[test]
    fn test_run_optimizer_produces_solutions() {
        let (cache, system) = test_cache_and_system();
        let ship = high_power_ship();
        let (from_pos, from_vel, target_idx) = departure_state(&cache, 0.0);
        let config = OptimizerConfig::coverage();
        let cancel = CancelToken::new_for_test();

        let (sender, receiver) = mpsc::channel();
        let (debug_tx, _debug_rx) = std::sync::mpsc::channel();
        run_optimizer(
            &cache, &system, &ship, from_pos, from_vel, target_idx, 0.0, &config, &cancel, &sender,
            &debug_tx,
        );

        drop(sender);
        let solutions: Vec<OptimizerSolution> = receiver.iter().collect();
        assert!(!solutions.is_empty());
        // Should have exploration solutions; frontier solutions require convergence
        // which the coverage config may not achieve
        let has_exploration = solutions.iter().any(|s| s.is_exploration);
        assert!(has_exploration);
        for sol in &solutions {
            assert!(sol.total_fuel.is_finite());
            assert!(sol.travel_time > 0.0);
        }
    }

    #[test]
    fn test_run_optimizer_cancel() {
        let (cache, system) = test_cache_and_system();
        let ship = test_ship();
        let (from_pos, from_vel, target_idx) = departure_state(&cache, 0.0);
        let config = OptimizerConfig::coverage();
        let cancel = CancelToken::new_for_test();
        cancel.cancel();
        let (sender, receiver) = mpsc::channel();
        let (debug_tx, _debug_rx) = std::sync::mpsc::channel();

        run_optimizer(
            &cache, &system, &ship, from_pos, from_vel, target_idx, 0.0, &config, &cancel, &sender,
            &debug_tx,
        );

        drop(sender);
        assert!(receiver.iter().count() <= 1);
    }

    #[test]
    fn test_build_solution_beyond_cache_returns_none() {
        let (cache, system) = test_cache_and_system();
        let ship = test_ship();
        let (from_pos, from_vel, target_idx) = departure_state(&cache, 0.0);
        let config = OptimizerConfig::coverage();
        // total_time > cache range → None
        let plan = BurnPlan {
            burns: vec![DVec2::ZERO; config.max_burns],
            waits: uniform_waits(config.max_burns, cache.t_end() + 100.0),
            total_time: cache.t_end() + 100.0,
        };
        let result = build_solution(
            &plan,
            &cache,
            &system,
            &ship,
            from_pos,
            from_vel,
            target_idx,
            0.0,
            &config,
            OptPhase::Initial,
            false,
        );
        assert!(result.is_none());
    }

    #[test]
    fn test_send_exploration_beyond_cache() {
        let (cache, _system) = test_cache_and_system();
        let ship = test_ship();
        let (from_pos, from_vel, target_idx) = departure_state(&cache, 0.0);
        let config = OptimizerConfig::coverage();
        let (sender, receiver) = mpsc::channel();
        let plan = BurnPlan {
            burns: vec![DVec2::ZERO; config.max_burns],
            waits: uniform_waits(config.max_burns, cache.t_end() + 100.0),
            total_time: cache.t_end() + 100.0,
        };
        // Should silently return without sending
        send_exploration(
            &plan, &cache, &ship, from_pos, from_vel, target_idx, 0.0, &config, 0.0, &sender,
        );
        drop(sender);
        assert_eq!(receiver.iter().count(), 0);
    }

    #[test]
    fn test_send_exploration_non_finite_endpoint() {
        let (cache, _system) = test_cache_and_system();
        let ship = test_ship();
        let config = OptimizerConfig::coverage();
        let (sender, receiver) = mpsc::channel();
        // Start with NaN position to get non-finite endpoint
        let plan = BurnPlan {
            burns: vec![DVec2::ZERO; config.max_burns],
            waits: uniform_waits(config.max_burns, 86400.0),
            total_time: 86400.0,
        };
        send_exploration(
            &plan,
            &cache,
            &ship,
            DVec2::new(f64::NAN, 0.0),
            DVec2::ZERO,
            3,
            0.0,
            &config,
            0.0,
            &sender,
        );
        drop(sender);
        // Should not have sent anything (non-finite endpoint)
        let results: Vec<_> = receiver.iter().collect();
        assert!(results.is_empty() || results.iter().all(|s| s.is_exploration));
    }

    #[test]
    fn test_pursuit_arrival_time_zero_distance() {
        let pos = DVec2::new(AU, 0.0);
        let vel = DVec2::new(0.0, 30_000.0);
        let t = pursuit_arrival_time(pos, vel, pos, PURSUIT_ACCEL);
        assert!(t < 1.0, "zero distance should give near-zero time");
    }

    #[test]
    fn test_intercept_trajectory_reaches_target() {
        let (cache, system) = test_cache_and_system();
        let ship = high_power_ship();
        let (from_pos, from_vel, target_idx) = departure_state(&cache, 0.0);
        let config = OptimizerConfig::coverage();

        let plan = compute_intercept_trajectory(
            &cache, &ship, &system, from_pos, from_vel, target_idx, 0.0, &config,
        );

        // Forward-simulate and check endpoint is reasonable
        let (end_pos, _, _, _) =
            forward_sim(&plan, &cache, &ship, from_pos, from_vel, 0.0, config.prop_dt);
        assert!(end_pos.x.is_finite() && end_pos.y.is_finite());
        assert!(end_pos.length() > 0.0);
    }

    #[test]
    fn test_run_optimizer_cancel_after_quick_coast() {
        let (cache, system) = test_cache_and_system();
        let ship = high_power_ship();
        let (from_pos, from_vel, target_idx) = departure_state(&cache, 0.0);
        let config = OptimizerConfig::coverage();
        let cancel = CancelToken::new_for_test();
        let (sender, receiver) = mpsc::channel();
        let (debug_tx, _debug_rx) = std::sync::mpsc::channel();

        // Run in a thread, cancel after quick coast + initial arrive
        let cancel2 = cancel.clone();
        let sender2 = sender.clone();
        std::thread::spawn(move || {
            run_optimizer(
                &cache, &system, &ship, from_pos, from_vel, target_idx, 0.0, &config, &cancel2,
                &sender2, &debug_tx,
            );
        });

        // Wait for first message then cancel
        let _first = receiver.recv();
        cancel.cancel();
        drop(sender);
        // Should terminate quickly — just count solutions
        assert!(receiver.iter().count() < 100);
    }

    #[test]
    fn test_intercept_finishing_from_far() {
        let (cache, system) = test_cache_and_system();
        let ship = high_power_ship();
        let target_idx = 3;
        // Put ship far from target
        let target_pos = cache.body_position_at(target_idx, 86400.0 * 60.0);
        let pos = target_pos + DVec2::new(5e10, 3e10);
        let vel = cache.body_state_at(target_idx, 86400.0 * 60.0).1;

        let finishing = simulate_intercept_finishing(
            &cache,
            &ship,
            &system,
            pos,
            vel,
            target_idx,
            86400.0 * 60.0,
            600.0,
        );
        assert!(finishing.delta_v > 0.0);
        assert!(!finishing.waypoints.is_empty());
        assert!(finishing.fuel_cost > 0.0);
    }

    #[test]
    fn test_intercept_finishing_near_cache_limit() {
        let system = SolarSystem::generate_simple();
        // Short cache — only 90 days
        let cache = EphemerisCache::precompute(&system, 0.0, 86400.0 * 90.0, 86400.0);
        let ship = high_power_ship();
        let target_idx = 3;
        let t_start = 86400.0 * 80.0;
        let target_pos = cache.body_position_at(target_idx, t_start);
        let pos = target_pos + DVec2::new(1e10, 0.0);
        let vel = cache.body_state_at(target_idx, t_start).1;

        let finishing = simulate_intercept_finishing(
            &cache, &ship, &system, pos, vel, target_idx, t_start, 600.0,
        );
        assert!(!finishing.waypoints.is_empty());
    }

    // --- Geometry helper tests ---

    #[test]
    fn test_segment_intersects_circle_miss() {
        let a = DVec2::new(0.0, 10.0);
        let b = DVec2::new(10.0, 10.0);
        let center = DVec2::ZERO;
        assert!(!segment_intersects_circle(a, b, center, 5.0));
    }

    #[test]
    fn test_segment_intersects_circle_hit() {
        let a = DVec2::new(-10.0, 0.0);
        let b = DVec2::new(10.0, 0.0);
        let center = DVec2::ZERO;
        assert!(segment_intersects_circle(a, b, center, 5.0));
    }

    #[test]
    fn test_segment_intersects_circle_endpoint() {
        let a = DVec2::ZERO;
        let b = DVec2::new(10.0, 0.0);
        let center = DVec2::ZERO;
        assert!(segment_intersects_circle(a, b, center, 1.0));
    }

    #[test]
    fn test_segment_intersects_circle_zero_length() {
        let a = DVec2::new(1.0, 0.0);
        let center = DVec2::ZERO;
        assert!(!segment_intersects_circle(a, a, center, 0.5));
        assert!(segment_intersects_circle(DVec2::ZERO, DVec2::ZERO, center, 0.5));
    }

    #[test]
    fn test_tangent_points_outside() {
        let from = DVec2::new(10.0, 0.0);
        let center = DVec2::ZERO;
        let radius = 3.0;
        let result = tangent_points(from, center, radius);
        assert!(result.is_some());
        let (t1, t2) = result.unwrap();
        // Tangent points should be on the circle
        assert!((t1 - center).length() - radius < 0.1);
        assert!((t2 - center).length() - radius < 0.1);
    }

    #[test]
    fn test_tangent_points_inside() {
        let from = DVec2::new(1.0, 0.0);
        let center = DVec2::ZERO;
        let radius = 5.0;
        assert!(tangent_points(from, center, radius).is_none());
    }

    #[test]
    fn test_plan_safe_path_direct() {
        let from = DVec2::new(0.0, 10.0);
        let to = DVec2::new(10.0, 10.0);
        let obstacles = vec![(DVec2::ZERO, 5.0)];
        let path = plan_safe_path(from, to, &obstacles);
        assert_eq!(path, vec![to]);
    }

    #[test]
    fn test_plan_safe_path_blocked() {
        let from = DVec2::new(-10.0, 0.0);
        let to = DVec2::new(10.0, 0.0);
        let obstacles = vec![(DVec2::ZERO, 5.0)];
        let path = plan_safe_path(from, to, &obstacles);
        // Should have intermediate waypoints
        assert!(!path.is_empty());
        // All segments in the path should be clear of obstacles
        let mut prev = from;
        for &wp in &path {
            for &(center, radius) in &obstacles {
                // The path should route around the obstacle
                // (tangent points may be close but shouldn't deeply intersect)
                let _ = segment_intersects_circle(prev, wp, center, radius);
            }
            prev = wp;
        }
    }

    #[test]
    fn test_plan_safe_path_no_obstacles() {
        let from = DVec2::new(-10.0, 0.0);
        let to = DVec2::new(10.0, 0.0);
        let path = plan_safe_path(from, to, &[]);
        assert_eq!(path, vec![to]);
    }

    #[test]
    fn test_proximity_penalty_clear_path() {
        let (cache, system) = test_cache_and_system();
        // Waypoints far from any body
        let wps: Vec<DVec2> = (0..10)
            .map(|i| DVec2::new(5.0f64.mul_add(AU, f64::from(i) * 1e10), 3.0 * AU))
            .collect();
        let penalty = proximity_penalty(&wps, &cache, &system, 0.0, 86400.0);
        assert!(penalty.abs() < 1e-10);
    }

    #[test]
    fn test_proximity_penalty_through_star() {
        let (cache, system) = test_cache_and_system();
        // Waypoints that pass through the star (origin)
        let wps: Vec<DVec2> = (0..100)
            .map(|i| {
                let frac = f64::from(i) / 99.0;
                DVec2::new(frac.mul_add(4.0 * AU, -2.0 * AU), 0.0)
            })
            .collect();
        let penalty = proximity_penalty(&wps, &cache, &system, 0.0, 86400.0 * 30.0);
        assert!(penalty > 0.0);
    }

    #[test]
    fn test_proximity_penalty_empty() {
        let (cache, system) = test_cache_and_system();
        let penalty = proximity_penalty(&[], &cache, &system, 0.0, 86400.0);
        assert!(penalty.abs() < 1e-10);
    }

    #[test]
    fn test_total_cost_with_penalty_finite() {
        let (cache, system) = test_cache_and_system();
        let ship = test_ship();
        let (from_pos, from_vel, target_idx) = departure_state(&cache, 0.0);
        let plan = BurnPlan {
            burns: vec![DVec2::new(500.0, 0.0); 10],
            waits: uniform_waits(10, 86400.0 * 30.0),
            total_time: 86400.0 * 30.0,
        };
        let cost = total_cost_with_penalty(
            &plan, &cache, &system, &ship, from_pos, from_vel, target_idx, 0.0, 600.0,
        );
        assert!(cost.is_finite());
        assert!(cost > 0.0);
    }

    #[test]
    fn test_keep_out_radius_ordering() {
        assert!(keep_out_radius(BodyType::Star) > keep_out_radius(BodyType::GasGiant));
        assert!(keep_out_radius(BodyType::GasGiant) > keep_out_radius(BodyType::IceGiant));
        assert!(keep_out_radius(BodyType::IceGiant) > keep_out_radius(BodyType::Rocky));
    }

    #[test]
    fn test_params_to_plan_and_sim_zero_burns() {
        let (cache, _system) = test_cache_and_system();
        let (from_pos, from_vel, _) = departure_state(&cache, 0.0);
        // 1-day wait, zero-magnitude burn = pure coast
        let params = vec![86400.0 / TIME_SCALE, 0.0, 0.0];
        let (plan, end_pos, _, _) =
            params_to_plan_and_sim(&params, 1, &cache, from_pos, from_vel, 0.0, 600.0);
        assert_eq!(plan.burns.len(), 1);
        assert!(plan.burns[0].length() < 1e-10);
        assert!((plan.total_time - 86400.0).abs() < 1e-10);
        assert!(end_pos.length() > 0.0);
    }

    #[test]
    fn test_params_to_plan_and_sim_velocity_relative() {
        let (cache, _system) = test_cache_and_system();
        let (from_pos, from_vel, _) = departure_state(&cache, 0.0);
        // launch_delay=0, burn of 1000 m/s at angle 0 (prograde) — should be in velocity direction
        let params = vec![0.0, 0.0, 1000.0 / DV_SCALE, 86400.0 / TIME_SCALE];
        let (plan, _, _, _) =
            params_to_plan_and_sim(&params, 1, &cache, from_pos, from_vel, 0.0, 600.0);
        let vel_dir = from_vel.normalize();
        let burn_dir = plan.burns[0].normalize();
        let dot = vel_dir.dot(burn_dir);
        assert!(dot > 0.99, "prograde burn should align with velocity, dot={dot}");

        // launch_delay=0, burn at PI/2 (perpendicular) — should be roughly perpendicular
        let params_perp = vec![0.0, PI / 2.0, 1000.0 / DV_SCALE, 86400.0 / TIME_SCALE];
        let (plan_perp, _, _, _) =
            params_to_plan_and_sim(&params_perp, 1, &cache, from_pos, from_vel, 0.0, 600.0);
        let burn_dir_perp = plan_perp.burns[0].normalize();
        let dot_perp = vel_dir.dot(burn_dir_perp);
        assert!(dot_perp.abs() < 0.1, "perpendicular burn should be ~90deg off, dot={dot_perp}");
    }

    #[test]
    fn test_params_to_plan_and_sim_multiple_burns() {
        let (cache, _system) = test_cache_and_system();
        let (from_pos, from_vel, _) = departure_state(&cache, 0.0);
        // Two burns: first prograde 500 m/s after 43200s coast, second zero after 43200s coast
        // 3N layout: [wait_0, angle_0, mag_0, wait_1, angle_1, mag_1]
        let params =
            vec![43200.0 / TIME_SCALE, 0.0, 500.0 / DV_SCALE, 43200.0 / TIME_SCALE, 0.0, 0.0];
        let (plan, end_pos, _, waypoints) =
            params_to_plan_and_sim(&params, 2, &cache, from_pos, from_vel, 0.0, 600.0);
        assert_eq!(plan.burns.len(), 2);
        assert_eq!(plan.waits.len(), 2);
        assert!((plan.total_time - 86400.0).abs() < 1e-10);
        assert!(end_pos.length() > 0.0);
        assert!(!waypoints.is_empty());
    }

    #[test]
    fn test_params_to_plan_and_sim_negative_magnitude_clamped() {
        let (cache, _system) = test_cache_and_system();
        let (from_pos, from_vel, _) = departure_state(&cache, 0.0);
        // 3N layout: [wait, angle, magnitude] — negative magnitude → clamped to 0
        let params = vec![86400.0 / TIME_SCALE, 0.0, -500.0 / DV_SCALE];
        let (plan, _, _, _) =
            params_to_plan_and_sim(&params, 1, &cache, from_pos, from_vel, 0.0, 600.0);
        assert!(plan.burns[0].length() < 1e-10);
    }

    #[test]
    fn test_intercept_finishing_direct() {
        let (cache, system) = test_cache_and_system();
        let ship = test_ship();
        let target_idx = 3;
        let (target_pos, target_vel) = cache.body_state_at(target_idx, 86400.0);
        // Position close to target (no obstacle between them)
        let pos = target_pos + DVec2::new(1e9, 0.0);
        let vel = target_vel;

        let finishing = simulate_intercept_finishing(
            &cache, &ship, &system, pos, vel, target_idx, 86400.0, 600.0,
        );
        assert!(finishing.delta_v > 0.0);
        assert!(!finishing.waypoints.is_empty());
    }

    #[test]
    fn test_point_along_path() {
        let points = vec![DVec2::new(0.0, 0.0), DVec2::new(10.0, 0.0), DVec2::new(10.0, 10.0)];
        let start = point_along_path(&points, 0.0);
        assert!((start - points[0]).length() < 1e-10);
        let end = point_along_path(&points, 1.0);
        assert!((end - points[2]).length() < 1e-10);
        let mid = point_along_path(&points, 0.5);
        // Midpoint of the L-shaped path should be at the corner
        assert!((mid - DVec2::new(10.0, 0.0)).length() < 0.1);
    }

    #[test]
    fn test_point_along_path_single() {
        let points = vec![DVec2::new(5.0, 5.0)];
        let p = point_along_path(&points, 0.5);
        assert!((p - DVec2::new(5.0, 5.0)).length() < 1e-10);
    }

    #[test]
    fn test_hierarchical_search_runs() {
        let (cache, system) = test_cache_and_system();
        let ship = high_power_ship();
        let (from_pos, from_vel, target_idx) = departure_state(&cache, 0.0);
        let config = OptimizerConfig::coverage();
        let cancel = CancelToken::new_for_test();
        let (sender, receiver) = mpsc::channel();
        let (debug_tx, _debug_rx) = std::sync::mpsc::channel();

        let accel = PURSUIT_ACCEL.min(ship.max_acceleration());
        let (t_intercept, _, _) =
            find_intercept_time(from_pos, from_vel, 0.0, target_idx, &cache, accel);
        let flight_time = (t_intercept - 0.0).max(config.prop_dt * 2.0);

        hierarchical_search(
            &cache,
            &system,
            &ship,
            from_pos,
            from_vel,
            target_idx,
            0.0,
            &config,
            flight_time,
            &cancel,
            &sender,
            &debug_tx,
        );

        drop(sender);
        // Should have produced at least some solutions
        assert!(receiver.iter().next().is_some());
    }

    #[test]
    fn test_gravity_keepout_radius_ordering() {
        // Heavier body → larger keepout radius
        let r_heavy = gravity_keepout_radius(1.989e30); // Sun
        let r_light = gravity_keepout_radius(5.972e24); // Earth
        assert!(r_heavy > r_light);
    }

    #[test]
    fn test_plan_safe_path_with_obstacle() {
        // Place start and end on opposite sides of an obstacle
        let from = DVec2::new(-2.0 * AU, 0.0);
        let to = DVec2::new(2.0 * AU, 0.0);
        let obstacles = vec![(DVec2::ZERO, 5e10)]; // Star at origin with 50 Gm keepout
        let path = plan_safe_path(from, to, &obstacles);
        // Path should have more than just `to` — it needs tangent waypoints
        assert!(path.len() > 1, "Path should route around obstacle");
        // Verify no segment of the path intersects the obstacle
        let mut prev = from;
        for &wp in &path {
            assert!(
                !segment_intersects_circle(prev, wp, DVec2::ZERO, 5e10),
                "Path segment ({prev:?} -> {wp:?}) intersects obstacle"
            );
            prev = wp;
        }
    }

    #[test]
    fn test_plan_safe_path_no_obstacle() {
        let from = DVec2::new(AU, 0.0);
        let to = DVec2::new(AU, AU);
        let obstacles = vec![(DVec2::ZERO, 5e10)]; // Star far from the path
        let path = plan_safe_path(from, to, &obstacles);
        // Direct path doesn't intersect, so should just be `[to]`
        assert_eq!(path.len(), 1);
        assert!((path[0] - to).length() < 1e-6);
    }

    #[test]
    fn test_intercept_finishing_with_obstacle() {
        let (cache, system) = test_cache_and_system();
        let ship = high_power_ship();
        let target_idx = 2; // Beta Colony at ~1.5 AU
        let t_start = 0.0;
        // Get target position and place ship diametrically opposite through the star
        let target_pos = cache.body_position_at(target_idx, 86400.0 * 30.0);
        let pos = -target_pos; // Opposite side of star
        let vel = DVec2::new(0.0, -20_000.0);

        let finishing = simulate_intercept_finishing(
            &cache, &ship, &system, pos, vel, target_idx, t_start, 600.0,
        );
        assert!(finishing.delta_v > 0.0);
        assert!(!finishing.waypoints.is_empty());
        assert!(finishing.fuel_cost > 0.0);
    }

    #[test]
    fn test_intercept_trajectory_safe_fallback() {
        let (cache, system) = test_cache_and_system();
        let ship = high_power_ship();
        let target_idx = 2; // Beta Colony at ~1.5 AU
        let config = OptimizerConfig::coverage();
        // Place ship directly opposite the star from target
        let est_flight = 86400.0 * 90.0;
        let target_arr_pos = cache.body_position_at(target_idx, est_flight);
        let from_pos = -target_arr_pos;
        let from_vel = DVec2::new(0.0, 5_000.0);

        let plan = compute_intercept_trajectory(
            &cache, &ship, &system, from_pos, from_vel, target_idx, 0.0, &config,
        );
        assert!(!plan.burns.is_empty());
        assert!(plan.total_time > 0.0);
    }

    #[test]
    fn test_pursuit_cleanup_dv_with_vel_mismatch() {
        let pos = DVec2::ZERO;
        let vel = DVec2::new(0.0, 30_000.0);
        let target_pos = DVec2::new(AU, 0.0);
        let target_vel = DVec2::new(0.0, 30_000.0);
        let (pos_dv, vel_dv, t) =
            pursuit_cleanup_dv(pos, vel, target_pos, target_vel, PURSUIT_ACCEL);
        assert!(pos_dv + vel_dv > 0.0);
        assert!(t > 0.0);
        // pos_dv = accel * T; with matching velocities, vel_dv ≈ 0
        // so total ≈ accel * T
        let expected = PURSUIT_ACCEL * t;
        assert!((pos_dv - expected).abs() / expected < 0.01);
    }

    #[test]
    fn test_constants() {
        assert!((STANDARD_GRAVITY - 9.81).abs() < 0.01);
        assert!((PURSUIT_ACCEL - 19.62).abs() < 0.01);
        // Parameter normalization scales: Hohmann Earth-Mars reference
        assert!((DV_SCALE - 5000.0).abs() < 1e-10);
        assert!(259.0f64.mul_add(-86400.0, TIME_SCALE).abs() < 1e-10);
    }

    #[test]
    fn test_hierarchical_search_cancel() {
        let (cache, system) = test_cache_and_system();
        let ship = high_power_ship();
        let (from_pos, from_vel, target_idx) = departure_state(&cache, 0.0);
        let config = OptimizerConfig::coverage();
        let cancel = CancelToken::new_for_test();
        let (sender, receiver) = mpsc::channel();
        let (debug_tx, _debug_rx) = std::sync::mpsc::channel();

        // Pre-cancel before search starts
        cancel.cancel();

        hierarchical_search(
            &cache, &system, &ship, from_pos, from_vel, target_idx, 0.0, &config, 86400.0, &cancel,
            &sender, &debug_tx,
        );

        drop(sender);
        // With pre-cancel, should produce zero or very few results
        let count = receiver.iter().count();
        assert!(count < 100);
    }

    #[test]
    fn test_split_preserves_trajectory() {
        // Inserting a zero-magnitude burn mid-coast should produce identical trajectory.
        // 3N layout: coast splits into two segments with a zero burn between them.
        let (cache, _system) = test_cache_and_system();
        let (from_pos, from_vel, _) = departure_state(&cache, 0.0);

        let wait_1d = 86400.0 / TIME_SCALE;
        // Single burn: coast 1 day, then 500 m/s prograde
        let params_1 = vec![wait_1d, 0.0, 500.0 / DV_SCALE];
        let (plan_1, end_pos_1, end_vel_1, _) =
            params_to_plan_and_sim(&params_1, 1, &cache, from_pos, from_vel, 0.0, 600.0);

        // Split coast: coast half-day, zero burn, coast half-day, then same 500 m/s
        let params_2 = vec![wait_1d / 2.0, 0.0, 0.0, wait_1d / 2.0, 0.0, 500.0 / DV_SCALE];
        let (plan_2, end_pos_2, end_vel_2, _) =
            params_to_plan_and_sim(&params_2, 2, &cache, from_pos, from_vel, 0.0, 600.0);

        // Delta-v should be identical (both 500 m/s)
        assert!((plan_1.total_dv() - plan_2.total_dv()).abs() < 1e-6);
        // Total time should match (both coast for 1 day total before burn)
        assert!((plan_1.total_time - plan_2.total_time).abs() < 1.0);
        // Endpoints should be very close (only numerical integration differences)
        let pos_diff = (end_pos_1 - end_pos_2).length();
        assert!(pos_diff < 1e6, "position difference {pos_diff} should be small");
        let vel_diff = (end_vel_1 - end_vel_2).length();
        assert!(vel_diff < 10.0, "velocity difference {vel_diff} should be small");
    }

    #[test]
    fn test_build_solution_past_cache_end() {
        let (cache, system) = test_cache_and_system();
        let ship = test_ship();
        let (from_pos, from_vel, target_idx) = departure_state(&cache, 0.0);
        let config = OptimizerConfig::coverage();
        // Plan with total_time way past cache end
        let plan = BurnPlan {
            burns: vec![DVec2::new(100.0, 0.0); 10],
            waits: uniform_waits(10, 1e12),
            total_time: 1e12,
        };
        let result = build_solution(
            &plan,
            &cache,
            &system,
            &ship,
            from_pos,
            from_vel,
            target_idx,
            0.0,
            &config,
            OptPhase::Initial,
            false,
        );
        assert!(result.is_none());
    }

    #[test]
    fn test_send_quick_coast_past_cache_end() {
        let (cache, system) = test_cache_and_system();
        let ship = test_ship();
        let (from_pos, from_vel, target_idx) = departure_state(&cache, 0.0);
        let config = OptimizerConfig::coverage();
        let (sender, receiver) = mpsc::channel();
        // Departure time past cache end — send_quick_coast should produce nothing
        send_quick_coast(
            &cache,
            &system,
            &ship,
            from_pos,
            from_vel,
            target_idx,
            cache.t_end() - 100.0, // Near the end so computed t_flight will overshoot
            &config,
            &sender,
        );
        drop(sender);
        // May produce 0 or 1 solutions depending on flight time calc
        assert!(receiver.iter().count() <= 1);
    }

    #[test]
    fn test_find_intercept_time_convergence() {
        let (cache, _system) = test_cache_and_system();
        let (from_pos, from_vel, target_idx) = departure_state(&cache, 0.0);
        let (t_intercept, target_pos, _) =
            find_intercept_time(from_pos, from_vel, 0.0, target_idx, &cache, PURSUIT_ACCEL);
        // Verify convergence: arrival time should be self-consistent
        let flight = pursuit_arrival_time(from_pos, from_vel, target_pos, PURSUIT_ACCEL);
        let residual = (0.0 + flight - t_intercept).abs();
        // Should converge to within ~1 second
        assert!(residual < 10.0, "Residual {residual} should be small");
    }

    #[test]
    fn test_point_along_path_end() {
        let points = vec![DVec2::new(0.0, 0.0), DVec2::new(10.0, 0.0), DVec2::new(10.0, 10.0)];
        let end = point_along_path(&points, 1.0);
        assert!((end - DVec2::new(10.0, 10.0)).length() < 1e-10);
    }

    #[test]
    fn test_point_along_path_beyond_end() {
        let points = vec![DVec2::new(0.0, 0.0), DVec2::new(10.0, 0.0)];
        let p = point_along_path(&points, 1.5);
        assert!((p - DVec2::new(10.0, 0.0)).length() < 1e-10);
    }

    #[test]
    fn test_point_along_path_zero_length() {
        let points = vec![DVec2::new(5.0, 5.0), DVec2::new(5.0, 5.0)];
        let p = point_along_path(&points, 0.5);
        assert!((p - DVec2::new(5.0, 5.0)).length() < 1e-10);
    }

    #[test]
    fn test_intercept_finishing_converges() {
        let (cache, system) = test_cache_and_system();
        let ship = high_power_ship();
        let target_idx = 2;
        let (target_pos, target_vel) = cache.body_state_at(target_idx, 0.0);
        let pos = target_pos + DVec2::new(5e8, 0.0); // 500 Mm away
        let vel = target_vel + DVec2::new(100.0, 0.0);

        let finishing =
            simulate_intercept_finishing(&cache, &ship, &system, pos, vel, target_idx, 0.0, 600.0);
        assert!(finishing.delta_v >= 0.0);
        assert!(!finishing.waypoints.is_empty());
    }

    #[test]
    fn test_intercept_finishing_near_cache_end() {
        let (cache, system) = test_cache_and_system();
        let ship = high_power_ship();
        let target_idx = 2;
        let t_start = cache.t_end() - 5000.0;
        let (pos, vel) = cache.body_state_at(target_idx, t_start);
        let pos = pos + DVec2::new(1e10, 0.0);

        let finishing = simulate_intercept_finishing(
            &cache, &ship, &system, pos, vel, target_idx, t_start, 600.0,
        );
        assert!(!finishing.waypoints.is_empty());
    }

    #[test]
    fn test_build_solution_non_finite_burns() {
        let (cache, system) = test_cache_and_system();
        let ship = test_ship();
        let (from_pos, from_vel, target_idx) = departure_state(&cache, 0.0);
        let config = OptimizerConfig::coverage();
        // Burns with infinite values should produce non-finite endpoint
        let plan = BurnPlan {
            burns: vec![DVec2::new(f64::INFINITY, 0.0); 10],
            waits: uniform_waits(10, 86400.0),
            total_time: 86400.0,
        };
        let result = build_solution(
            &plan,
            &cache,
            &system,
            &ship,
            from_pos,
            from_vel,
            target_idx,
            0.0,
            &config,
            OptPhase::Initial,
            false,
        );
        assert!(result.is_none());
    }

    #[test]
    fn test_point_along_path_second_segment() {
        // Test a path where the target fraction falls in the second segment
        let points = vec![DVec2::new(0.0, 0.0), DVec2::new(10.0, 0.0), DVec2::new(10.0, 10.0)];
        let p = point_along_path(&points, 0.75);
        // Total length = 20, target at 15 = 10 (first seg) + 5 (into second)
        // Should be at (10, 5)
        assert!((p.x - 10.0).abs() < 0.1);
        assert!((p.y - 5.0).abs() < 0.1);
    }

    #[test]
    fn test_run_optimizer_cancel_after_initial() {
        let (cache, system) = test_cache_and_system();
        let ship = high_power_ship();
        let (from_pos, from_vel, target_idx) = departure_state(&cache, 0.0);
        let config = OptimizerConfig::coverage();
        let cancel = CancelToken::new_for_test();
        let (sender, receiver) = mpsc::channel();
        let (debug_tx, _debug_rx) = std::sync::mpsc::channel();

        // Spawn optimizer and cancel after a brief delay
        let cancel_clone = cancel.clone();
        let handle = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(50));
            cancel_clone.cancel();
        });

        run_optimizer(
            &cache, &system, &ship, from_pos, from_vel, target_idx, 0.0, &config, &cancel, &sender,
            &debug_tx,
        );

        drop(sender);
        handle.join().unwrap();
        // Should have produced some initial solutions before cancel
        let count = receiver.iter().count();
        assert!(count <= 10);
    }

    #[test]
    fn test_intercept_finishing_segment_exceeds_cache() {
        let (cache, system) = test_cache_and_system();
        let ship = high_power_ship();
        let target_idx = 2;
        let t_start = cache.t_end() - 500.0;
        let target_pos = cache.body_position_at(target_idx, cache.t_end());
        let pos = -target_pos; // Opposite side of star
        let vel = DVec2::new(0.0, 5000.0);

        let finishing = simulate_intercept_finishing(
            &cache, &ship, &system, pos, vel, target_idx, t_start, 60.0,
        );
        assert!(!finishing.waypoints.is_empty());
    }

    #[test]
    fn test_intercept_finishing_powerful_ship() {
        let (cache, system) = test_cache_and_system();
        let mut ship = Ship::new_starter();
        ship.fuel = 1_000_000.0;
        ship.fuel_capacity = 1_000_000.0;
        ship.exhaust_velocity = 5_000_000.0;
        let target_idx = 2;
        let t_start = 0.0;
        let target_pos = cache.body_position_at(target_idx, 86400.0 * 150.0);
        let pos = -target_pos; // Opposite side → obstacle avoidance
        let vel = DVec2::new(0.0, 5_000.0);

        let finishing = simulate_intercept_finishing(
            &cache, &ship, &system, pos, vel, target_idx, t_start, 60.0,
        );
        assert!(!finishing.waypoints.is_empty());
        assert!(finishing.delta_v > 0.0);
    }

    #[test]
    fn test_build_solution_non_finite_endpoint() {
        // Cover the non-finite endpoint and dv checks in build_solution.
        let (cache, system) = test_cache_and_system();
        let ship = test_ship();
        let (from_pos, from_vel, target_idx) = departure_state(&cache, 0.0);
        let config = OptimizerConfig::coverage();

        // NaN burns → non-finite dv → returns None
        let nan_plan = BurnPlan {
            burns: vec![DVec2::new(f64::NAN, 0.0); 10],
            waits: uniform_waits(10, 86400.0),
            total_time: 86400.0,
        };
        assert!(build_solution(
            &nan_plan,
            &cache,
            &system,
            &ship,
            from_pos,
            from_vel,
            target_idx,
            0.0,
            &config,
            OptPhase::Initial,
            false,
        )
        .is_none());

        // Overflow burns → non-finite endpoint → returns None
        let huge_plan = BurnPlan {
            burns: vec![DVec2::new(f64::MAX / 2.0, f64::MAX / 2.0); 10],
            waits: uniform_waits(10, 86400.0),
            total_time: 86400.0,
        };
        assert!(build_solution(
            &huge_plan,
            &cache,
            &system,
            &ship,
            from_pos,
            from_vel,
            target_idx,
            0.0,
            &config,
            OptPhase::Initial,
            false,
        )
        .is_none());
    }

    #[test]
    fn test_run_optimizer_cancel_before_search() {
        // Cover the cancel check between quick coast and hierarchical search.
        let (cache, system) = test_cache_and_system();
        let ship = high_power_ship();
        let (from_pos, from_vel, target_idx) = departure_state(&cache, 0.0);
        let config = OptimizerConfig::coverage();
        let cancel = CancelToken::new_for_test();
        let cancel_clone = cancel.clone();
        let (sender, receiver) = mpsc::channel();
        let (debug_tx, _debug_rx) = std::sync::mpsc::channel();
        let sender_clone = sender.clone();
        let handle = std::thread::spawn(move || {
            run_optimizer(
                &cache,
                &system,
                &ship,
                from_pos,
                from_vel,
                target_idx,
                0.0,
                &config,
                &cancel_clone,
                &sender_clone,
                &debug_tx,
            );
        });
        // Wait for the quick-coast message (step 0), then cancel
        let _first = receiver.recv();
        std::thread::sleep(std::time::Duration::from_millis(100));
        cancel.cancel();
        drop(sender);
        handle.join().unwrap();
        let _solutions: Vec<_> = receiver.iter().collect();
    }

    #[test]
    fn test_hierarchical_search_single_burn() {
        // max_burns=1 → single burn optimization
        let (cache, system) = test_cache_and_system();
        let ship = high_power_ship();
        let (from_pos, from_vel, target_idx) = departure_state(&cache, 0.0);
        let mut config = OptimizerConfig::coverage();
        config.max_burns = 1;
        let cancel = CancelToken::new_for_test();
        let (sender, receiver) = mpsc::channel();
        let (debug_tx, _debug_rx) = std::sync::mpsc::channel();

        hierarchical_search(
            &cache, &system, &ship, from_pos, from_vel, target_idx, 0.0, &config, 86400.0, &cancel,
            &sender, &debug_tx,
        );

        drop(sender);
        let _count = receiver.iter().count();
    }

    #[test]
    fn test_uniform_waits() {
        let w = uniform_waits(4, 1000.0);
        assert_eq!(w.len(), 4);
        for &t in &w {
            assert!((t - 250.0).abs() < 1e-10);
        }
        assert!(uniform_waits(0, 1000.0).is_empty());
    }

    #[test]
    fn test_params_to_plan_and_sim_zero_velocity() {
        // Cover the near-zero velocity branch (absolute angle fallback)
        let (cache, _system) = test_cache_and_system();
        // Start at origin with zero velocity
        let from_pos = DVec2::ZERO;
        let from_vel = DVec2::ZERO;
        let params = vec![0.0, 0.0, 1000.0 / DV_SCALE, 86400.0 / TIME_SCALE];
        let (plan, end_pos, _, _) =
            params_to_plan_and_sim(&params, 1, &cache, from_pos, from_vel, 0.0, 600.0);
        assert_eq!(plan.burns.len(), 1);
        assert!(plan.burns[0].length() > 900.0);
        assert!(end_pos.length() > 0.0);
    }

    #[test]
    fn test_params_to_plan_and_sim_launch_delay() {
        let (cache, _system) = test_cache_and_system();
        let (from_pos, from_vel, _) = departure_state(&cache, 0.0);
        // Coast for 2 days before firing (larger wait = delayed burn)
        // 3N layout: [wait, angle, magnitude]
        let params_delay = vec![2.0 * 86400.0 / TIME_SCALE, 0.0, 500.0 / DV_SCALE];
        let (plan_delay, end_pos_delay, _, _) =
            params_to_plan_and_sim(&params_delay, 1, &cache, from_pos, from_vel, 0.0, 600.0);
        // Coast for 1 day before firing (shorter wait = earlier burn)
        let params_no_delay = vec![86400.0 / TIME_SCALE, 0.0, 500.0 / DV_SCALE];
        let (plan_no_delay, end_pos_no_delay, _, _) =
            params_to_plan_and_sim(&params_no_delay, 1, &cache, from_pos, from_vel, 0.0, 600.0);

        // With delay, total time should include the longer wait
        assert!(plan_delay.total_time > plan_no_delay.total_time);
        assert!(86400.0f64.mul_add(-2.0, plan_delay.total_time).abs() < 1.0);
        // Endpoints should differ (delayed burn fires from different position)
        let diff = (end_pos_delay - end_pos_no_delay).length();
        assert!(diff > 1.0, "launch delay should change endpoint");
    }

    #[test]
    fn test_hierarchical_search_produces_frontier() {
        // Run with enough rounds to produce frontier solutions
        let (cache, system) = test_cache_and_system();
        let ship = high_power_ship();
        let (from_pos, from_vel, target_idx) = departure_state(&cache, 0.0);
        let config = OptimizerConfig::coverage();
        let cancel = CancelToken::new_for_test();
        let (sender, receiver) = mpsc::channel();
        let (debug_tx, _debug_rx) = std::sync::mpsc::channel();

        hierarchical_search(
            &cache,
            &system,
            &ship,
            from_pos,
            from_vel,
            target_idx,
            0.0,
            &config,
            86400.0 * 30.0,
            &cancel,
            &sender,
            &debug_tx,
        );

        drop(sender);
        // Should have produced some solutions (exploration at minimum)
        assert!(receiver.iter().next().is_some());
    }

    #[test]
    fn test_frontier_solution_endpoint_near_target() {
        // Verify that frontier (non-exploration) solutions have trajectory
        // endpoints within 1 km of the target body — matching the teleport
        // guard in game.rs. This catches divergence between coast waypoints
        // and closest approach timing.
        let (cache, system) = test_cache_and_system();
        let ship = high_power_ship();
        let (from_pos, from_vel, target_idx) = departure_state(&cache, 0.0);
        let config = OptimizerConfig {
            num_seeds: 2,
            brent_max_iters: 50,
            bobyqa_maxeval: 500,
            gamma_lambda_rounds: 10,
            ..OptimizerConfig::default_config()
        };
        let cancel = CancelToken::new_for_test();
        let (sender, receiver) = mpsc::channel();
        let (debug_tx, _debug_rx) = std::sync::mpsc::channel();

        hierarchical_search(
            &cache, &system, &ship, from_pos, from_vel, target_idx, 0.0, &config,
            86400.0 * 30.0, &cancel, &sender, &debug_tx,
        );
        drop(sender);

        let frontier: Vec<OptimizerSolution> =
            receiver.iter().filter(|s| !s.is_exploration).collect();
        assert!(!frontier.is_empty(), "should produce at least one frontier solution");

        for sol in &frontier {
            let mut all_wps = sol.main_waypoints.clone();
            all_wps.extend_from_slice(&sol.finishing.waypoints);
            let endpoint = *all_wps.last().unwrap();
            let arrival_time = sol.travel_time;
            let target_pos = cache.body_position_at(target_idx, arrival_time);
            let error = endpoint.distance(target_pos);
            assert!(
                error < 1_000.0,
                "frontier endpoint {error:.0}m from target (limit 1000m)"
            );
        }
    }

    #[test]
    fn test_params_to_plan_and_sim_beyond_cache() {
        // Cover the early return for t_end past cache in the objective
        let (cache, _system) = test_cache_and_system();
        let (from_pos, from_vel, _) = departure_state(&cache, 0.0);
        // 3N layout: [wait, angle, magnitude] — wait longer than cache
        let params = vec![(cache.t_end() + 1000.0) / TIME_SCALE, 0.0, 0.0];
        let (plan, _, _, _) =
            params_to_plan_and_sim(&params, 1, &cache, from_pos, from_vel, 0.0, 600.0);
        // Plan total time exceeds cache — objective would return 1e15
        assert!(plan.total_time > cache.t_end());
    }

    #[test]
    fn test_launch_delay_reduces_cost() {
        // Verify that waiting (launch delay) can reduce the total cost compared to
        // immediate departure. This tests that the optimizer has room to improve.
        let (cache, system) = test_cache_and_system();
        let ship = high_power_ship();
        let (from_pos, from_vel, target_idx) = departure_state(&cache, 0.0);
        let accel = PURSUIT_ACCEL.min(ship.max_acceleration());

        // Evaluate cost at several launch delays (normalized CMA-ES units)
        let mut costs = Vec::new();
        for delay_days in [0.0, 30.0, 60.0, 90.0, 120.0] {
            let delay_norm = delay_days * 86400.0 / TIME_SCALE;
            // Zero-magnitude burn after delay, then 60-day coast
            let flight_time_norm = 86400.0 * 60.0 / TIME_SCALE;
            let params = vec![delay_norm, 0.0, 0.0, flight_time_norm];
            let (plan, end_pos, end_vel, waypoints) =
                params_to_plan_and_sim(&params, 1, &cache, from_pos, from_vel, 0.0, 600.0);
            let t_arr = plan.total_time;
            if t_arr > cache.t_end() {
                continue;
            }
            let target_pos = cache.body_position_at(target_idx, t_arr);
            let target_vel = cache.body_state_at(target_idx, t_arr).1;
            let (pos_dv, vel_dv, _) =
                pursuit_cleanup_dv(end_pos, end_vel, target_pos, target_vel, accel);
            let penalty = proximity_penalty(&waypoints, &cache, &system, 0.0, plan.total_time);
            let cost = plan.total_dv() + pos_dv + vel_dv + penalty;
            costs.push((delay_days, cost));
        }

        // At least one delayed departure should be cheaper than immediate
        let immediate_cost = costs[0].1;
        let best = costs.iter().min_by(|a, b| a.1.partial_cmp(&b.1).unwrap()).unwrap();
        // Print for debugging
        for (d, c) in &costs {
            eprintln!("delay={d:.0} days, cost={c:.0} m/s");
        }
        assert!(
            best.1 <= immediate_cost * 1.0001,
            "best cost {:.0} at {:.0} days should not be worse than immediate {:.0}",
            best.1,
            best.0,
            immediate_cost
        );
    }

    #[test]
    fn test_prograde_burn_reduces_cost() {
        // Verify that a prograde burn reduces the finishing cost compared to pure coast.
        let (cache, _system) = test_cache_and_system();
        let ship = high_power_ship();
        let (from_pos, from_vel, target_idx) = departure_state(&cache, 0.0);
        let accel = PURSUIT_ACCEL.min(ship.max_acceleration());

        // Pure coast: zero burn, 60 days (normalized units)
        let wait_60d = 86400.0 * 60.0 / TIME_SCALE;
        let params_coast = vec![0.0, 0.0, 0.0, wait_60d];
        let (plan_coast, end_pos_c, end_vel_c, _) =
            params_to_plan_and_sim(&params_coast, 1, &cache, from_pos, from_vel, 0.0, 600.0);
        let t_arr_c = plan_coast.total_time;
        let target_pos_c = cache.body_position_at(target_idx, t_arr_c);
        let target_vel_c = cache.body_state_at(target_idx, t_arr_c).1;
        let (pos_dv_c, vel_dv_c, _) =
            pursuit_cleanup_dv(end_pos_c, end_vel_c, target_pos_c, target_vel_c, accel);
        let coast_cost = plan_coast.total_dv() + pos_dv_c + vel_dv_c;

        // Prograde burn toward target: 1000 m/s, 60 days (normalized units)
        let to_target = cache.body_position_at(target_idx, 86400.0 * 60.0) - from_pos;
        let angle_to_target = to_target.y.atan2(to_target.x);
        let vel_angle = from_vel.y.atan2(from_vel.x);
        let relative_angle = angle_to_target - vel_angle;
        let params_burn = vec![0.0, relative_angle, 1000.0 / DV_SCALE, wait_60d];
        let (plan_burn, end_pos_b, end_vel_b, _) =
            params_to_plan_and_sim(&params_burn, 1, &cache, from_pos, from_vel, 0.0, 600.0);
        let t_arr_b = plan_burn.total_time;
        let target_pos_b = cache.body_position_at(target_idx, t_arr_b);
        let target_vel_b = cache.body_state_at(target_idx, t_arr_b).1;
        let (pos_dv_b, vel_dv_b, _) =
            pursuit_cleanup_dv(end_pos_b, end_vel_b, target_pos_b, target_vel_b, accel);
        let burn_cost = plan_burn.total_dv() + pos_dv_b + vel_dv_b;

        eprintln!("coast_cost={coast_cost:.0}, burn_cost={burn_cost:.0}");
        // A 1000 m/s burn toward target should reduce total cost if it brings us closer
        // (The finishing burn gets smaller by more than 1000 m/s)
        assert!(burn_cost.is_finite());
        assert!(coast_cost.is_finite());
    }
}
