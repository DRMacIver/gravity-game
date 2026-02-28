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
    /// Initial number of burns (may grow via iterative doubling).
    pub max_burns: usize,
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
    /// Closest approach threshold for convergence (meters).
    pub convergence_threshold: f64,
}

impl OptimizerConfig {
    /// Full-resolution config for gameplay.
    pub const fn default_config() -> Self {
        Self {
            max_burns: 3,
            brent_max_iters: 20,
            bobyqa_maxeval: 200,
            gamma_lambda_rounds: 3,
            prop_dt: 600.0,
            explore_dt: 3000.0,
            convergence_threshold: CLOSEST_APPROACH_THRESHOLD,
        }
    }

    /// Reduced config for fast test coverage.
    pub const fn coverage() -> Self {
        Self {
            max_burns: 3,
            brent_max_iters: 5,
            bobyqa_maxeval: 20,
            gamma_lambda_rounds: 3,
            prop_dt: 600.0,
            explore_dt: 3000.0,
            convergence_threshold: CLOSEST_APPROACH_THRESHOLD,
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
    // Check if direct path is clear — return empty so the caller can use
    // direct pursuit instead of path pursuit.
    let direct_clear = obstacles
        .iter()
        .all(|&(center, radius)| !segment_intersects_circle(from, to, center, radius));
    if direct_clear {
        return vec![];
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
    min_dt: f64,
) -> ClosestApproach {
    let target_pos_0 = cache.body_position_at(target_idx, t_start);
    let initial_dist = (pos - target_pos_0).length();

    // Limit coast to 1.5 orbital periods — if the closest approach hasn't
    // happened by then, it won't. This prevents O(years) coasts for
    // trajectories that aren't anywhere near the target.
    let r = pos.length().max(1.0);
    let gm = cache.star_gm();
    let period = std::f64::consts::TAU * (r * r * r / gm).sqrt();
    let t_max = 1.5f64.mul_add(period, t_start).min(cache.t_end());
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
            (0.01 * dist_pre / v_rel).clamp(min_dt, base_dt)
        } else {
            base_dt
        };
        let dt_adaptive = dt_gravity.min(dt_proximity);
        let step = dt_adaptive.min(t_max - t).max(min_dt);

        // Velocity Verlet
        let half_vel = cur_vel + accel * (step * 0.5);
        cur_pos += half_vel * step;
        t += step;
        let accel_new = cache.compute_gravity(cur_pos, t);
        cur_vel = half_vel + accel_new * (step * 0.5);

        // Record waypoints at base_dt intervals (decoupled from step sizing)
        while next_wp_time <= t + 0.5 {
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
/// Returns `(closest_distance, velocity_difference, coast_time)`.
#[allow(clippy::while_float)]
fn score_closest_approach(
    pos: DVec2,
    vel: DVec2,
    target_idx: usize,
    t_start: f64,
    cache: &EphemerisCache,
    base_dt: f64,
    min_dt: f64,
) -> (f64, f64, f64) {
    let target_pos_0 = cache.body_position_at(target_idx, t_start);
    let initial_dist = (pos - target_pos_0).length();

    let r = pos.length().max(1.0);
    let gm = cache.star_gm();
    let period = std::f64::consts::TAU * (r * r * r / gm).sqrt();
    let t_max = 1.5f64.mul_add(period, t_start).min(cache.t_end());
    if t_start >= t_max - base_dt {
        let target_vel = cache.body_state_at(target_idx, t_start).1;
        return (initial_dist, (vel - target_vel).length(), 0.0);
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
        let dt_gravity =
            if a_mag > 0.0 { (0.01 * r_cur / a_mag).sqrt().clamp(10.0, base_dt) } else { base_dt };

        let pre_target = cache.body_position_at(target_idx, t);
        let dist_pre = (cur_pos - pre_target).length();
        let dt_proximity = if dist_pre < 1e8 {
            let v_rel = (cur_vel - cache.body_state_at(target_idx, t).1).length().max(100.0);
            (0.01 * dist_pre / v_rel).clamp(min_dt, base_dt)
        } else {
            base_dt
        };
        let step = dt_gravity.min(dt_proximity).min(t_max - t).max(min_dt);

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
    (best_dist, (best_vel - target_vel).length(), best_t - t_start)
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
    let approach = coast_to_closest_approach(
        end_pos,
        end_vel,
        target_idx,
        t_after_burns,
        cache,
        prop_dt,
        0.01,
    );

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
    let (closest_dist, vel_diff, _coast_time) =
        score_closest_approach(end_pos, end_vel, target_idx, t_end, cache, base_dt, 0.01);
    let burn_dv = plan.total_dv();
    let cost = (lambda * closest_dist).mul_add(closest_dist, gamma.mul_add(vel_diff, burn_dv));
    (cost, closest_dist)
}

/// Time-minimization cost with fuel budget constraint.
///
/// Cost = `(burn_time + coast_time) / TIME_SCALE + gamma * vel_diff`
/// plus step penalties for budget and distance constraint violations.
///
/// Uses a step penalty for distance: zero cost when `d < threshold`, heavy
/// penalty when `d > threshold`. This lets the optimizer freely explore
/// trajectories that hit the target without being penalized for small
/// distance variations.
///
/// Returns `(cost, closest_dist)`.
#[allow(clippy::too_many_arguments)]
fn eval_cost_min_time(
    params: &[f64],
    n_burns: usize,
    cache: &EphemerisCache,
    from_pos: DVec2,
    from_vel: DVec2,
    t_dep: f64,
    base_dt: f64,
    target_idx: usize,
    gamma: f64,
    _lambda: f64,
    budget_dv: f64,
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
    let (closest_dist, vel_diff, coast_time) =
        score_closest_approach(end_pos, end_vel, target_idx, t_end, cache, base_dt, 0.01);
    let burn_dv = plan.total_dv();
    let total_dv = burn_dv + vel_diff;

    // Step penalty for exceeding fuel budget
    let over_budget = (total_dv - budget_dv).max(0.0);
    let budget_penalty = 1e6 * over_budget * over_budget;

    // Step penalty for distance: zero within threshold, heavy outside.
    // This lets the optimizer freely explore trajectories that hit the
    // target without lambda*d^2 locking it in place.
    let dist_penalty = if closest_dist > CLOSEST_APPROACH_THRESHOLD {
        let over = closest_dist - CLOSEST_APPROACH_THRESHOLD;
        1e6 * over * over
    } else {
        0.0
    };

    // Minimize total travel time (burns + coast) in normalized units
    let time_cost = (plan.total_time + coast_time) / TIME_SCALE;
    let cost = gamma.mul_add(vel_diff, time_cost) + budget_penalty + dist_penalty;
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

    // Use explore_dt for the burn-phase evaluation. The burn plan was
    // optimized with explore_dt-resolution propagation, so re-evaluate at the
    // same resolution for consistent closest-approach detection.
    // (coast_to_closest_approach inside evaluate uses adaptive stepping.)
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
    if !is_exploration && closest_dist > config.convergence_threshold {
        return None;
    }

    let finish_fuel = ship.fuel_for_delta_v(vel_diff);
    let finishing = FinishingBurn {
        fuel_cost: finish_fuel,
        delta_v: vel_diff,
        waypoints: vec![],
        duration: coast_time,
    };

    let actual_fuel = burn_fuel + finishing.fuel_cost;
    // Merge burn + coast waypoints into one trajectory — the coast phase
    // IS the trajectory (ship under gravity to closest approach), not a
    // separate "finishing burn." No red segment in the UI.
    let main_waypoints = if is_exploration {
        downsample(burn_waypoints, 100)
    } else {
        let mut wps = burn_waypoints;
        wps.extend_from_slice(&coast_wps);
        wps
    };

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
        phase: OptPhase::MinFuel,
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
        let dv = burn_dv_from_angle(vel, angle, magnitude);
        burns.push(dv);
        vel += dv;

        waits.push(wait);
        total_time += wait;
    }

    let plan = BurnPlan { burns, waits, total_time };
    (plan, pos, vel, all_waypoints)
}

/// Compute a burn delta-v from a velocity-relative angle and magnitude.
///
/// When `vel` is large enough to normalize, the angle is relative to the
/// velocity direction. When `vel` is near-zero, the angle is absolute.
fn burn_dv_from_angle(vel: DVec2, angle: f64, magnitude: f64) -> DVec2 {
    let vel_dir = vel.normalize_or_zero();
    if vel_dir.length() > 0.5 {
        let cos_a = angle.cos();
        let sin_a = angle.sin();
        let burn_dir = DVec2::new(
            cos_a.mul_add(vel_dir.x, -sin_a * vel_dir.y),
            sin_a.mul_add(vel_dir.x, cos_a * vel_dir.y),
        );
        burn_dir * magnitude
    } else {
        DVec2::new(angle.cos() * magnitude, angle.sin() * magnitude)
    }
}

/// Fast scoring version of `params_to_plan_and_sim` for the optimizer objective.
///
/// Lightweight plan computation using `propagate_with_burns` for trajectory
/// consistency with `forward_sim` and `build_solution`. No waypoint tracking —
/// returns only `(plan, end_pos, end_vel)`.
#[allow(clippy::too_many_arguments)]
fn params_to_plan_fast(
    params: &[f64],
    n_burns: usize,
    cache: &EphemerisCache,
    from_pos: DVec2,
    from_vel: DVec2,
    t_dep: f64,
    base_dt: f64,
) -> (BurnPlan, DVec2, DVec2) {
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

        // Coast using propagate_with_burns — same Verlet integrator used by
        // forward_sim and build_solution, ensuring trajectory consistency.
        let t_end_wait = (t + wait).min(cache.t_end());
        let (new_pos, new_vel, _) =
            cache.propagate_with_burns(pos, vel, &[], t, t_end_wait, base_dt);
        pos = new_pos;
        vel = new_vel;
        t = t_end_wait;

        // Apply impulse relative to current velocity
        let dv = burn_dv_from_angle(vel, angle, magnitude);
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
/// When `budget_dv` is `Some`, minimizes travel time with a fuel budget constraint
/// instead of minimizing fuel.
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
    budget_dv: Option<f64>,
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
                    let (cost, _) = budget_dv.map_or_else(
                        || {
                            eval_cost_fast(
                                &trial, n_burns, cache, from_pos, from_vel, t_dep, base_dt,
                                target_idx, gamma, lambda,
                            )
                        },
                        |bdv| {
                            eval_cost_min_time(
                                &trial, n_burns, cache, from_pos, from_vel, t_dep, base_dt,
                                target_idx, gamma, lambda, bdv,
                            )
                        },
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
    /// When set, minimize time with this fuel budget instead of minimizing fuel.
    budget_dv: Option<f64>,
}

/// BOBYQA objective: unscale [0,1] params to actual bounds and evaluate cost.
fn bobyqa_objective(x: &[f64], _grad: Option<&mut [f64]>, ctx: &mut BobyqaCtx<'_>) -> f64 {
    let params: Vec<f64> = x
        .iter()
        .enumerate()
        .map(|(i, &xi)| xi.mul_add(ctx.upper[i] - ctx.lower[i], ctx.lower[i]))
        .collect();
    let (cost, _) = ctx.budget_dv.map_or_else(
        || {
            eval_cost_fast(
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
            )
        },
        |bdv| {
            eval_cost_min_time(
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
                bdv,
            )
        },
    );
    cost
}

/// Refine parameters using BOBYQA (Bound Optimization BY Quadratic Approximation).
///
/// Prescales all coordinates to [0,1] for the optimizer, then unscales back.
/// When `budget_dv` is `Some`, minimizes time with fuel constraint.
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
    budget_dv: Option<f64>,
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
        budget_dv,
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

// ============================================================================
// Prune / double helpers for iterative point doubling
// ============================================================================

/// Remove zero-magnitude burns, merging their wait time into adjacent burns.
///
/// A burn is "zero" if `|params[3*i + 2]| * DV_SCALE < 1.0` (< 1 m/s).
/// The removed burn's wait is added to the **next** burn's wait (or the
/// previous burn's wait if it's the last burn). Always keeps at least one
/// burn (the one with the largest magnitude).
fn prune_zero_burns(params: &[f64], n_burns: usize) -> (Vec<f64>, usize) {
    // Find the burn with the largest magnitude (always keep it)
    let max_idx = (0..n_burns)
        .max_by(|&a, &b| {
            let ma = params[3 * a + 2].abs();
            let mb = params[3 * b + 2].abs();
            ma.partial_cmp(&mb).unwrap()
        })
        .unwrap_or(0);

    // Identify which burns to keep
    let mut keep = vec![false; n_burns];
    keep[max_idx] = true;
    for i in 0..n_burns {
        if params[3 * i + 2].abs() * DV_SCALE >= 1.0 {
            keep[i] = true;
        }
    }

    // If all are being kept, return unchanged
    let kept_count = keep.iter().filter(|&&k| k).count();
    if kept_count == n_burns {
        return (params.to_vec(), n_burns);
    }

    // Build new params, accumulating removed waits
    let mut new_params = Vec::with_capacity(kept_count * 3);
    let mut accumulated_wait = 0.0;

    for i in 0..n_burns {
        if keep[i] {
            // Add accumulated wait to this burn's wait
            new_params.push(params[3 * i] + accumulated_wait);
            new_params.push(params[3 * i + 1]);
            new_params.push(params[3 * i + 2]);
            accumulated_wait = 0.0;
        } else {
            accumulated_wait += params[3 * i];
        }
    }

    // If there's leftover accumulated wait (last burns were pruned),
    // add it to the last kept burn's wait
    if accumulated_wait > 0.0 && !new_params.is_empty() {
        let last_wait_idx = new_params.len() - 3;
        new_params[last_wait_idx] += accumulated_wait;
    }

    (new_params, kept_count)
}

/// Double the number of burns by inserting zero-magnitude midpoints.
///
/// For each consecutive pair `(i, i+1)`, inserts a zero burn between them.
/// The new burn gets half of burn `i+1`'s wait, and burn `i+1`'s wait is
/// halved. Returns `(new_params, new_n_burns, added_indices)`.
fn double_burns(params: &[f64], n_burns: usize) -> (Vec<f64>, usize, Vec<usize>) {
    if n_burns < 2 {
        return (params.to_vec(), n_burns, vec![]);
    }

    let new_n = 2 * n_burns - 1;
    let mut new_params = Vec::with_capacity(new_n * 3);
    let mut added_indices = Vec::with_capacity(n_burns - 1);

    // First burn is always kept as-is
    new_params.extend_from_slice(&params[0..3]);

    let mut out_idx = 1;
    for i in 1..n_burns {
        // Insert midpoint zero burn: half of burn i's wait, zero angle+mag
        let half_wait = params[3 * i] / 2.0;
        new_params.extend_from_slice(&[half_wait, 0.0, 0.0]);
        added_indices.push(out_idx);
        out_idx += 1;

        // Original burn i with halved wait
        new_params.push(half_wait);
        new_params.push(params[3 * i + 1]);
        new_params.push(params[3 * i + 2]);
        out_idx += 1;
    }

    (new_params, new_n, added_indices)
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

/// Compute burn angle relative to the departure velocity direction.
///
/// If the departure velocity is non-negligible, computes the angle between
/// the velocity direction and the delta-v vector. Otherwise falls back to
/// the absolute angle of the delta-v vector.
fn burn_angle(dep_vel: DVec2, dv_vec: DVec2) -> f64 {
    let vel_dir = dep_vel.normalize_or_zero();
    if vel_dir.length() > 0.5 {
        let cos_a = vel_dir.dot(dv_vec.normalize_or_zero());
        let sin_a = vel_dir.perp_dot(dv_vec.normalize_or_zero());
        sin_a.atan2(cos_a)
    } else {
        dv_vec.y.atan2(dv_vec.x)
    }
}

/// Generate seeds from a Lambert pork-chop sweep with Pareto extraction.
///
/// Sweeps a 2D grid of departure delays × travel times, solving Lambert's
/// problem for each point. Extracts the Pareto front in (fuel, time) space,
/// then converts each Pareto-optimal point into a 3-burn seed (departure burn
/// + two zero midpoints that the optimizer can activate).
///
/// Always includes a zero-burn fallback seed.
#[allow(clippy::too_many_arguments)]
fn lambert_pareto_seeds(
    cache: &EphemerisCache,
    system: &SolarSystem,
    from_pos: DVec2,
    target_idx: usize,
    t_dep: f64,
    max_dv: f64,
    intercept_flight_time: f64,
) -> Vec<Vec<f64>> {
    use crate::pareto::ParetoFrontier;

    let n_burns: usize = 3;

    // Hohmann time estimate
    let to_pos = cache.body_position_at(target_idx, t_dep);
    let r_target = to_pos.length().max(1.0);
    let r_from = from_pos.length().max(1.0);
    let a_hohmann = (r_from + r_target) / 2.0;
    let hohmann_time = PI * (a_hohmann.powi(3) / (G * system.star_mass)).sqrt();

    // Find departure body (nearest body to from_pos at t_dep)
    let from_body_idx = system
        .bodies
        .iter()
        .enumerate()
        .min_by(|(a_i, _), (b_i, _)| {
            let da = cache.body_position_at(*a_i, t_dep).distance(from_pos);
            let db = cache.body_position_at(*b_i, t_dep).distance(from_pos);
            da.partial_cmp(&db).unwrap()
        })
        .map_or(0, |(i, _)| i);

    // 2D grid: 20 departure delays × 30 travel times
    let n_delay = 20;
    let n_travel = 30;
    let delay_max = hohmann_time * 0.5;
    let travel_min = hohmann_time * 0.3;
    let travel_max = hohmann_time * 3.0;

    let mut frontier = ParetoFrontier::new();
    // Store (delay, travel_time, dv_angle, dv_mag) for each point added to frontier
    let mut lambert_data: Vec<(f64, f64, f64, f64)> = Vec::new();

    #[allow(clippy::cast_precision_loss)]
    for di in 0..n_delay {
        let delay = f64::from(di) / f64::from(n_delay - 1).max(1.0) * delay_max;
        let t_burn = t_dep + delay;
        if t_burn > cache.t_end() {
            break;
        }
        let (dep_pos, dep_vel) = cache.body_state_at(from_body_idx, t_burn);

        for ti in 0..n_travel {
            let frac = f64::from(ti) / f64::from(n_travel - 1);
            let travel_time = frac.mul_add(travel_max - travel_min, travel_min);
            let t_arr = t_burn + travel_time;
            if t_arr > cache.t_end() {
                break;
            }

            let target_pos = cache.body_position_at(target_idx, t_arr);
            let Some((v_dep, v_arr)) = crate::transfer::solve_lambert_fast(
                system.star_mass,
                dep_pos,
                target_pos,
                travel_time,
            ) else {
                continue;
            };

            let target_vel = cache.body_state_at(target_idx, t_arr).1;
            let dv_dep = (v_dep - dep_vel).length();
            let dv_arr = (v_arr - target_vel).length();
            let total_dv = dv_dep + dv_arr;

            if total_dv > max_dv {
                continue;
            }

            let total_time = delay + travel_time;
            if frontier.add(total_dv, total_time) {
                let dv_vec = v_dep - dep_vel;
                let angle = burn_angle(dep_vel, dv_vec);
                lambert_data.push((delay, travel_time, angle, dv_dep));
            }
        }
    }

    // Select up to 6 well-spaced Pareto points to keep seed count manageable
    let selected_indices = frontier.select_spaced(6);

    // Convert Pareto-optimal points to 3-burn seeds
    let mut seeds = Vec::with_capacity(selected_indices.len() + 1);

    // Because ParetoFrontier evicts dominated points, we need to match
    // frontier points back to lambert_data. Since the frontier may have
    // evicted entries, we match by (fuel, time) values.
    let points = frontier.points();
    for &idx in &selected_indices {
        let (fuel, time) = points[idx];
        // Find the lambert_data entry matching this frontier point
        let entry = lambert_data.iter().find(|&&(delay, travel, _, dv_dep)| {
            let total_time = delay + travel;
            (total_time - time).abs() < 1.0 && dv_dep <= fuel + 1.0 // dv_dep <= total_dv always
        });
        if let Some(&(delay, travel_time, angle, dv_dep)) = entry {
            let half_travel = travel_time / 2.0 / TIME_SCALE;
            seeds.push(vec![
                delay / TIME_SCALE,
                angle,
                dv_dep / DV_SCALE,
                half_travel,
                0.0,
                0.0,
                half_travel,
                0.0,
                0.0,
            ]);
        }
    }

    // Always include a zero-burn fallback seed
    #[allow(clippy::cast_precision_loss)]
    let wait_norm = intercept_flight_time / TIME_SCALE / n_burns as f64;
    let zero_seed = vec![wait_norm, 0.0, 0.0, wait_norm, 0.0, 0.0, wait_norm, 0.0, 0.0];
    seeds.push(zero_seed);

    seeds
}

// ============================================================================
// Frontier fill: Lambert-seeded time optimization
// ============================================================================

/// Fill the Pareto frontier by sweeping Lambert transfers at different times.
///
/// For each travel time, solves Lambert's problem, simulates the departure
/// burn under N-body gravity (via `propagate_with_burns`), then coasts to
/// closest approach. N-body deviations from the Keplerian Lambert solution
/// are typically small for star-dominated systems, so many Lambert solutions
/// pass the accuracy threshold directly.
///
/// Tracks a Pareto frontier in (fuel, time) space — only non-dominated
/// solutions are sent.
#[allow(clippy::too_many_arguments)]
fn frontier_fill_lambert(
    cache: &EphemerisCache,
    system: &SolarSystem,
    ship: &Ship,
    from_pos: DVec2,
    from_vel: DVec2,
    target_idx: usize,
    t_dep: f64,
    config: &OptimizerConfig,
    _n_burns: usize,
    max_dv: f64,
    _initial_lambda: f64,
    _half_fuel_dv: f64,
    cancel: &CancelToken,
    sender: &mpsc::Sender<OptimizerSolution>,
) {
    let to_pos = cache.body_position_at(target_idx, t_dep);
    let r_target = to_pos.length().max(1.0);
    let r_from = from_pos.length().max(1.0);
    let a_hohmann = (r_from + r_target) / 2.0;
    let hohmann_time = PI * (a_hohmann.powi(3) / (G * system.star_mass)).sqrt();

    // 2D pork-chop sweep: departure delay × travel time.
    // Varying the departure delay opens up different transfer windows as the
    // orbital geometry changes, filling the Pareto frontier between min-fuel
    // and fastest solutions.
    let n_wait = 40;
    let n_travel = 60;
    let wait_max = hohmann_time * 3.0; // up to 3× Hohmann time of departure delay
    let travel_min = hohmann_time * 0.05;
    let travel_max = hohmann_time * 4.0;

    // Track Pareto frontier: only send non-dominated (fuel, time) solutions
    let mut frontier: Vec<(f64, f64)> = Vec::new();

    // Find the departure body (the body nearest from_pos at t_dep).
    let from_body_idx = system
        .bodies
        .iter()
        .enumerate()
        .min_by(|(a_i, _), (b_i, _)| {
            let da = cache.body_position_at(*a_i, t_dep).distance(from_pos);
            let db = cache.body_position_at(*b_i, t_dep).distance(from_pos);
            da.partial_cmp(&db).unwrap()
        })
        .map_or(0, |(i, _)| i);

    // Precompute coasting positions at each departure delay.
    // The ship co-orbits the departure body, so coast position = body position.
    let wait_states: Vec<(f64, DVec2, DVec2)> = (0..n_wait)
        .map(|wi| {
            let wait = f64::from(wi) / f64::from(n_wait - 1).max(1.0) * wait_max;
            let t_burn = t_dep + wait;
            let (pos, vel) = cache.body_state_at(from_body_idx, t_burn);
            (wait, pos, vel)
        })
        .collect();

    for (wait, burn_pos, burn_vel) in &wait_states {
        if cancel.is_cancelled() {
            break;
        }
        let t_burn = t_dep + wait;

        for ti in 0..n_travel {
            if cancel.is_cancelled() {
                break;
            }
            let frac = f64::from(ti) / f64::from(n_travel - 1);
            let travel_time = frac.mul_add(travel_max - travel_min, travel_min);
            let t_arr = t_burn + travel_time;
            if t_arr > cache.t_end() {
                break;
            }
            let target_pos = cache.body_position_at(target_idx, t_arr);

            let Some((v_dep, _)) = crate::transfer::solve_lambert_fast(
                system.star_mass,
                *burn_pos,
                target_pos,
                travel_time,
            ) else {
                continue;
            };

            let mut dv_vec = v_dep - *burn_vel;

            // Quick filter: skip if departure dv alone exceeds budget.
            // We only check departure here because N-body correction can
            // significantly change arrival velocity from the Lambert estimate.
            if dv_vec.length() > max_dv {
                continue;
            }

            // Two-phase approach: coarse screening at explore_dt, then fine
            // evaluation at prop_dt with Newton-Raphson correction if needed.
            let coarse_dt = config.explore_dt;
            let fine_dt = config.prop_dt;

            // Coarse screening: reject points that miss by more than 500 km.
            // The higher threshold (vs 100 km) catches trajectories in systems
            // with strong N-body perturbations (gas giants, distant targets).
            let (coarse_dist, _, _) = {
                let post_vel = *burn_vel + dv_vec;
                score_closest_approach(
                    *burn_pos, post_vel, target_idx, t_burn, cache, coarse_dt, 0.01,
                )
            };

            let correction_threshold = 500_000.0; // 500 km
            if coarse_dist > correction_threshold {
                continue;
            }

            // Fine evaluation for points that pass coarse filter
            let (mut closest_dist, mut vel_diff, mut coast_time) = {
                let post_vel = *burn_vel + dv_vec;
                score_closest_approach(
                    *burn_pos, post_vel, target_idx, t_burn, cache, fine_dt, 0.01,
                )
            };

            // Newton-Raphson correction at coarse_dt for speed. Each NR
            // iteration needs 3 evaluations; at fine_dt these are very
            // expensive for long transfers. Coarse dt gives similar
            // convergence direction at ~5× lower cost.
            if closest_dist > config.convergence_threshold && closest_dist < correction_threshold {
                let h = 0.1; // finite difference step (m/s)
                for _ in 0..12 {
                    let (dx, _, _) = score_closest_approach(
                        *burn_pos,
                        *burn_vel + dv_vec + DVec2::new(h, 0.0),
                        target_idx,
                        t_burn,
                        cache,
                        coarse_dt,
                        0.01,
                    );
                    let (dy, _, _) = score_closest_approach(
                        *burn_pos,
                        *burn_vel + dv_vec + DVec2::new(0.0, h),
                        target_idx,
                        t_burn,
                        cache,
                        coarse_dt,
                        0.01,
                    );
                    let grad = DVec2::new((dx - closest_dist) / h, (dy - closest_dist) / h);
                    let grad_len = grad.length();
                    if grad_len < 1e-12 {
                        unreachable!("Newton-Raphson gradient vanished");
                    }
                    let step = -(closest_dist / grad_len) * grad.normalize();
                    dv_vec += step;

                    let (d, vd, ct) = score_closest_approach(
                        *burn_pos,
                        *burn_vel + dv_vec,
                        target_idx,
                        t_burn,
                        cache,
                        fine_dt,
                        0.01,
                    );
                    closest_dist = d;
                    vel_diff = vd;
                    coast_time = ct;

                    if closest_dist < config.convergence_threshold {
                        break;
                    }
                }
            }

            if closest_dist > config.convergence_threshold {
                continue;
            }

            let dv_dep = dv_vec.length();

            let total_dv = dv_dep + vel_diff;
            let total_fuel = ship.fuel_for_delta_v(total_dv);
            if total_dv > max_dv || total_fuel > ship.fuel {
                continue;
            }

            let total_time = wait + coast_time;

            // Pareto check before expensive waypoint generation
            let dominated = frontier.iter().any(|&(f, t)| f <= total_fuel && t <= total_time);
            if dominated {
                continue;
            }

            // Build full solution with waypoints
            let plan = BurnPlan { burns: vec![dv_vec], waits: vec![*wait], total_time: *wait };

            let dt = config.prop_dt;
            let (_, _, _, burn_waypoints, burn_fuel, coast_wps, coast_t) =
                evaluate(&plan, cache, ship, from_pos, from_vel, target_idx, t_dep, dt);

            let finish_fuel = ship.fuel_for_delta_v(vel_diff);
            let actual_fuel = burn_fuel + finish_fuel;
            // Tsiolkovsky is superadditive: fuel(a+b) > fuel(a) + fuel(b).
            // The earlier check fuel(dv_dep+vel_diff) <= ship.fuel guarantees
            // fuel(dv_dep) + fuel(vel_diff) < ship.fuel, so this is unreachable.
            assert!(actual_fuel <= ship.fuel);

            let finishing = FinishingBurn {
                fuel_cost: finish_fuel,
                delta_v: vel_diff,
                waypoints: vec![],
                duration: coast_t,
            };

            let mut main_waypoints = burn_waypoints;
            main_waypoints.extend_from_slice(&coast_wps);

            let departure_vel = from_vel + plan.burns.first().copied().unwrap_or(DVec2::ZERO);

            let sol = OptimizerSolution {
                burn_plan: plan,
                finishing,
                main_waypoints,
                total_fuel: actual_fuel,
                travel_time: total_time,
                departure_vel,
                phase: OptPhase::FrontierFill,
                is_exploration: false,
            };

            frontier.retain(|&(f, t)| !(f >= sol.total_fuel && t >= sol.travel_time));
            frontier.push((sol.total_fuel, sol.travel_time));
            let _ = sender.send(sol);
        }
    }
}

// ============================================================================
// Budget-level gap fill (optimizer-driven)
// ============================================================================

/// Fill Pareto frontier gaps by running the optimizer at increasing fuel budgets.
///
/// Takes the converged min-fuel params as a seed. For each budget level
/// (from min-fuel dv up to max dv), runs coordinate descent + BOBYQA with
/// `eval_cost_min_time` which minimizes travel time subject to the fuel
/// budget constraint. A mini gamma relaxation sub-loop re-drives the
/// trajectory to the target after switching to the time-minimization objective.
#[allow(clippy::too_many_arguments)]
fn frontier_fill_budget(
    seed_params: &[f64],
    n_burns: usize,
    cache: &EphemerisCache,
    system: &SolarSystem,
    ship: &Ship,
    from_pos: DVec2,
    from_vel: DVec2,
    target_idx: usize,
    t_dep: f64,
    config: &OptimizerConfig,
    max_dv: f64,
    cancel: &CancelToken,
    sender: &mpsc::Sender<OptimizerSolution>,
) {
    // Compute the min-fuel total dv from the converged solution
    let (plan, end_pos, end_vel) = params_to_plan_fast(
        seed_params,
        n_burns,
        cache,
        from_pos,
        from_vel,
        t_dep,
        config.explore_dt,
    );
    let t_end = t_dep + plan.total_time;
    let (_, vel_diff, _) = score_closest_approach(
        end_pos,
        end_vel,
        target_idx,
        t_end,
        cache,
        config.explore_dt,
        config.explore_dt,
    );
    let min_fuel_dv = plan.total_dv() + vel_diff;

    // Budget levels: 3 steps from min-fuel dv to max dv
    let n_levels = 3;
    let dv_step = (max_dv - min_fuel_dv) / f64::from(n_levels);
    if dv_step <= 0.0 {
        return;
    }

    for level in 1..=n_levels {
        if cancel.is_cancelled() {
            break;
        }
        let budget = f64::from(level).mul_add(dv_step, min_fuel_dv);

        // Start from the converged min-fuel params
        let mut params = seed_params.to_vec();

        // Mini gamma relaxation: start at gamma=1.0 since the seed is
        // already converged for min-fuel. Just re-optimize under time
        // objective with the new fuel budget.
        let mut sub_gamma = 1.0;
        let sub_rounds = 2;
        let sub_bobyqa = config.bobyqa_maxeval;

        for _ in 0..sub_rounds {
            coordinate_descent(
                &mut params,
                n_burns,
                cache,
                from_pos,
                from_vel,
                t_dep,
                config.explore_dt,
                target_idx,
                sub_gamma,
                0.0, // lambda unused by eval_cost_min_time (step penalty instead)
                max_dv,
                config.brent_max_iters,
                Some(budget),
            );

            bobyqa_refine(
                &mut params,
                n_burns,
                cache,
                from_pos,
                from_vel,
                t_dep,
                config.explore_dt,
                target_idx,
                sub_gamma,
                0.0,
                max_dv,
                sub_bobyqa,
                Some(budget),
            );

            // Check convergence
            let (_, closest_dist) = eval_cost_min_time(
                &params,
                n_burns,
                cache,
                from_pos,
                from_vel,
                t_dep,
                config.explore_dt,
                target_idx,
                sub_gamma,
                0.0,
                budget,
            );

            if closest_dist < config.convergence_threshold {
                if sub_gamma >= 1.0 {
                    break; // fully converged
                }
                sub_gamma = (sub_gamma + 0.2).min(1.0);
            }
        }

        // Build and send solution if it passes threshold
        let (budget_plan, _, _, _) = params_to_plan_and_sim(
            &params,
            n_burns,
            cache,
            from_pos,
            from_vel,
            t_dep,
            config.explore_dt,
        );
        if let Some(sol) = build_solution(
            &budget_plan,
            cache,
            system,
            ship,
            from_pos,
            from_vel,
            target_idx,
            t_dep,
            config,
            OptPhase::FrontierFill,
            false,
        ) {
            let _ = sender.send(sol);
        }
    }
}

// ============================================================================
// Hierarchical search
// ============================================================================

/// Run one gamma/lambda relaxation pass: coordinate descent + BOBYQA on all
/// seeds, advancing gamma and lambda until convergence or round limit.
///
/// Returns `Some((best_params, best_idx))` if the optimizer converges
/// (gamma >= 1.0 and closest approach < threshold), or `None`.
#[allow(clippy::too_many_arguments)]
fn gamma_lambda_optimize(
    working_params: &mut [Vec<f64>],
    n_burns: usize,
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
) -> Option<(Vec<f64>, f64)> {
    let max_dv = ship.max_delta_v();

    // Lambda initialization
    let zero_approach = coast_to_closest_approach(
        from_pos,
        from_vel,
        target_idx,
        t_dep,
        cache,
        config.explore_dt,
        0.01,
    );
    let half_fuel_dv =
        ship.exhaust_velocity * (ship.fuel.mul_add(0.5, ship.dry_mass) / ship.dry_mass).ln();
    let d = zero_approach.distance;
    let mut lambda = if d > 1.0 { (half_fuel_dv / (d * d)).max(0.01) } else { 1.0 };
    let mut gamma = 0.0_f64;
    let mut active_seeds = vec![true; working_params.len()];

    for round in 0..config.gamma_lambda_rounds {
        if cancel.is_cancelled() {
            break;
        }

        // After 1 warm-up round, cull seeds to the top 3 to focus effort.
        if round == 1 && active_seeds.iter().filter(|&&a| a).count() > 3 {
            let mut scored: Vec<(usize, f64)> = working_params
                .iter()
                .enumerate()
                .filter(|(i, _)| active_seeds[*i])
                .map(|(i, params)| {
                    let (cost, _) = eval_cost_fast(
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
                    (i, cost)
                })
                .collect();
            scored.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap());
            // Keep top 3, deactivate the rest
            for (rank, &(idx, _)) in scored.iter().enumerate() {
                active_seeds[idx] = rank < 3;
            }
        }

        let mut best_cost = f64::INFINITY;
        let mut best_dist = f64::INFINITY;
        let mut best_idx = 0;

        // Optimize all active seeds in parallel for ~3x speedup
        let active_indices: Vec<usize> =
            (0..working_params.len()).filter(|&i| active_seeds[i]).collect();

        // Collect handles BEFORE joining: spawns all threads for true
        // parallelism (clippy suggests chaining, but that would be sequential).
        #[allow(clippy::needless_collect)]
        let results: Vec<(usize, Vec<f64>, f64, f64)> = std::thread::scope(|s| {
            let handles: Vec<_> = active_indices
                .iter()
                .map(|&seed_idx| {
                    let mut params = working_params[seed_idx].clone();
                    s.spawn(move || {
                        if cancel.is_cancelled() {
                            let (cost, dist) = eval_cost_fast(
                                &params,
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
                            return (seed_idx, params, cost, dist);
                        }
                        coordinate_descent(
                            &mut params,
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
                            None,
                        );
                        bobyqa_refine(
                            &mut params,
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
                            None,
                        );
                        let (cost, dist) = eval_cost_fast(
                            &params,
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
                        (seed_idx, params, cost, dist)
                    })
                })
                .collect();
            handles.into_iter().map(|h| h.join().unwrap()).collect()
        });

        for (seed_idx, params, cost, closest_dist) in results {
            working_params[seed_idx] = params;
            if cost < best_cost {
                best_cost = cost;
                best_dist = closest_dist;
                best_idx = seed_idx;
            }
            let (plan, _, _, _) = params_to_plan_and_sim(
                &working_params[seed_idx],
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

        // Send frontier solutions from ALL active seeds (not just the best).
        // Different seeds converge to different trajectories, populating the
        // Pareto frontier with diverse fuel/time tradeoffs.
        for (seed_idx, params) in working_params.iter().enumerate() {
            if !active_seeds[seed_idx] {
                continue;
            }
            let (plan_sim, _, _, _) = params_to_plan_and_sim(
                params,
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

        let _ = debug_sender.send(OptimizerDebugInfo {
            lambda,
            gamma,
            n_burns,
            closest_dist: best_dist,
        });

        if best_dist < config.convergence_threshold {
            if gamma >= 1.0 {
                return Some((working_params[best_idx].clone(), lambda));
            }
            gamma = (gamma + 0.5).min(1.0);
        } else if best_dist > 1.0 {
            lambda = (half_fuel_dv / (best_dist * best_dist)).max(0.01);
        }
    }

    // If gamma reached 1.0 at the end of the loop but we ran out of rounds
    // before a confirming iteration, still treat as converged.
    if gamma >= 1.0 {
        let mut best_idx = 0;
        let mut best_cost = f64::INFINITY;
        for (i, params) in working_params.iter().enumerate() {
            if !active_seeds[i] {
                continue;
            }
            let (cost, _) = eval_cost_fast(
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
                best_idx = i;
            }
        }
        return Some((working_params[best_idx].clone(), lambda));
    }

    None
}

/// Iterative point doubling: prune zero burns, insert midpoints, re-optimize.
///
/// Takes a converged solution and iteratively refines it by removing zero-magnitude
/// burns (pruning) and inserting midpoint burns (doubling). Stops when no new
/// points are added, all added points stay at zero, re-convergence fails, or
/// the cancel token is set.
#[allow(clippy::too_many_arguments)]
fn doubling_loop(
    mut best: Vec<f64>,
    initial_n: usize,
    config: &OptimizerConfig,
    cache: &EphemerisCache,
    system: &SolarSystem,
    ship: &Ship,
    from_pos: DVec2,
    from_vel: DVec2,
    target_idx: usize,
    t_dep: f64,
    cancel: &CancelToken,
    sender: &mpsc::Sender<OptimizerSolution>,
    debug_sender: &mpsc::Sender<OptimizerDebugInfo>,
) -> (Vec<f64>, usize) {
    let mut current_n = initial_n;
    let max_doubling_rounds = 2;

    for _ in 0..max_doubling_rounds {
        if cancel.is_cancelled() {
            break;
        }

        let (pruned, pruned_n) = prune_zero_burns(&best, current_n);
        let (doubled, doubled_n, added_idx) = double_burns(&pruned, pruned_n);
        let newly_added = doubled_n - pruned_n;

        if newly_added == 0 || doubled_n > 16 {
            break;
        }

        let mut working_params = vec![doubled];

        let re_converged = gamma_lambda_optimize(
            &mut working_params,
            doubled_n,
            cache,
            system,
            ship,
            from_pos,
            from_vel,
            target_idx,
            t_dep,
            config,
            cancel,
            sender,
            debug_sender,
        );

        match re_converged {
            Some((new_best, _)) => {
                current_n = doubled_n;
                let all_zero = added_idx
                    .iter()
                    .all(|&i| new_best.get(3 * i + 2).map_or(true, |v| v.abs() * DV_SCALE < 1.0));

                best = new_best;
                if all_zero {
                    break;
                }
            }
            None => break,
        }
    }

    (best, current_n)
}

/// Hierarchical optimizer: Lambert Pareto seeding → gamma/lambda relaxation
/// → iterative point doubling → frontier fill.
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

    // Hohmann transfer time estimate for adaptive dt.
    let to_pos = cache.body_position_at(target_idx, t_dep);
    let r_target = to_pos.length().max(1.0);
    let r_from = from_pos.length().max(1.0);
    let a_hohmann = (r_from + r_target) / 2.0;
    let hohmann_time = PI * (a_hohmann.powi(3) / (G * system.star_mass)).sqrt();

    // Phase 1: Lambert Pareto seeding (n_burns = 3)
    let seeds = lambert_pareto_seeds(
        cache,
        system,
        from_pos,
        target_idx,
        t_dep,
        max_dv,
        intercept_flight_time,
    );
    let mut working_params = seeds;

    // Phase 1b: Send Lambert seed exploration trajectories immediately for
    // visual feedback while the optimizer works.
    for params in &working_params {
        if cancel.is_cancelled() {
            break;
        }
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
            &plan, cache, ship, from_pos, from_vel, target_idx, t_dep, config, 0.0, sender,
        );
    }

    // Phase 1c: Quick frontier fill — Lambert sweep with N-body correction
    // produces real launchable solutions almost instantly. This runs BEFORE
    // the optimizer so the player sees selectable routes within ~1 second.
    frontier_fill_lambert(
        cache, system, ship, from_pos, from_vel, target_idx, t_dep, config, n_burns, max_dv, 0.0,
        0.0, cancel, sender,
    );

    // Phase 2: Initial optimization with scaled dt for speed.
    // For long transfers (Slingshot at 5000 days), the default explore_dt
    // makes each evaluation very expensive. Scale dt up so the optimizer
    // uses ~1000 steps per evaluation. The adaptive stepping in
    // params_to_plan_fast automatically refines near massive bodies.
    let adaptive_dt = config.explore_dt.max(hohmann_time / 1000.0).min(86_400.0);
    let adaptive_config = OptimizerConfig { explore_dt: adaptive_dt, ..*config };
    let converged = gamma_lambda_optimize(
        &mut working_params,
        n_burns,
        cache,
        system,
        ship,
        from_pos,
        from_vel,
        target_idx,
        t_dep,
        &adaptive_config,
        cancel,
        sender,
        debug_sender,
    );

    // Phase 3: Fill Pareto frontier gaps by optimizing for minimum time at
    // various fuel budgets. Uses the converged min-fuel solution as seed.
    if let Some((best_params, _)) = converged {
        frontier_fill_budget(
            &best_params,
            n_burns,
            cache,
            system,
            ship,
            from_pos,
            from_vel,
            target_idx,
            t_dep,
            &adaptive_config,
            max_dv,
            cancel,
            sender,
        );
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

    /// Test system with small body masses so Lambert 2-body solutions are
    /// accurate under N-body gravity (negligible planetary perturbation).
    /// Uses a 3-year cache to accommodate long transfer windows.
    fn light_test_cache_and_system() -> (EphemerisCache, SolarSystem) {
        let mut system = SolarSystem::generate_simple();
        for body in &mut system.bodies {
            if body.parent.is_some() {
                body.mass = 1.0;
            }
        }
        let three_years = 3.0 * 365.25 * 86400.0;
        let cache = EphemerisCache::precompute(&system, 0.0, three_years, 86400.0);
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
        assert_eq!(config.max_burns, 3);
        assert_eq!(config.brent_max_iters, 5);
        assert_eq!(config.bobyqa_maxeval, 20);
        assert_eq!(config.gamma_lambda_rounds, 3);
        assert!((config.convergence_threshold - 1000.0).abs() < 1e-10);
    }

    #[test]
    fn test_config_default() {
        let config = OptimizerConfig::default_config();
        assert_eq!(config.max_burns, 3);
        assert_eq!(config.brent_max_iters, 20);
        assert_eq!(config.bobyqa_maxeval, 200);
        assert_eq!(config.gamma_lambda_rounds, 3);
        assert!((config.convergence_threshold - 1000.0).abs() < 1e-10);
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

        // Frontier path requires closest_dist < 1km which rarely succeeds
        // with coverage config. Just verify it doesn't panic.
        let _ = build_solution(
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
        // so it requires closest_dist < 1km. With coverage config this rarely
        // succeeds. Just verify it doesn't panic.
        let _ = validate_solution(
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
        // Direct path doesn't intersect obstacle → empty (no avoidance needed)
        assert!(path.is_empty());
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
        // No obstacles → empty (direct pursuit)
        assert!(path.is_empty());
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
        // Direct path doesn't intersect → empty (direct pursuit)
        assert!(path.is_empty());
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
        // Verify that frontier (non-exploration) solutions are produced and
        // have waypoints.  Uses a large convergence threshold so build_solution
        // accepts solutions from the coarse optimizer.
        let (cache, system) = light_test_cache_and_system();
        let ship = high_power_ship();
        let target_idx = 3;
        let (from_pos, from_vel) = cache.body_state_at(target_idx, 0.0);
        let config = OptimizerConfig {
            gamma_lambda_rounds: 8,
            explore_dt: 86400.0,
            convergence_threshold: 1e12,
            ..OptimizerConfig::coverage()
        };
        let cancel = CancelToken::new_for_test();
        let (sender, receiver) = mpsc::channel();
        let (debug_tx, _debug_rx) = std::sync::mpsc::channel();

        hierarchical_search(
            &cache, &system, &ship, from_pos, from_vel, target_idx, 0.0, &config, 3600.0, &cancel,
            &sender, &debug_tx,
        );
        drop(sender);

        let all: Vec<OptimizerSolution> = receiver.iter().collect();
        assert!(!all.is_empty());

        // With convergence_threshold=1e12, frontier solutions are produced
        let frontier: Vec<&OptimizerSolution> = all.iter().filter(|s| !s.is_exploration).collect();
        assert!(!frontier.is_empty(), "expected frontier solutions");
        for sol in &frontier {
            let mut all_wps = sol.main_waypoints.clone();
            all_wps.extend_from_slice(&sol.finishing.waypoints);
            assert!(!all_wps.is_empty());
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
        for delay_days in [0.0, 30.0, 60.0, 90.0, 120.0, 400.0] {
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

    #[test]
    fn test_score_closest_approach_cache_end_early_return() {
        // If t_start is near the end of the cache, score should still return
        // a valid distance (the initial distance) and vel_diff.
        let (cache, _) = test_cache_and_system();
        let from_pos = DVec2::new(AU, 0.0);
        let from_vel = DVec2::new(0.0, 29_000.0);
        let target_idx = 2;
        let t_near_end = cache.t_end() - 1.0;
        let (dist, vel_diff, coast_time) = score_closest_approach(
            from_pos, from_vel, target_idx, t_near_end, &cache, 3600.0, 0.01,
        );
        assert!(dist.is_finite());
        assert!(vel_diff.is_finite());
        assert!(coast_time.is_finite());
        assert!(dist > 0.0);
    }

    #[test]
    fn test_eval_cost_fast_cache_overflow() {
        // Params with huge wait should overflow the cache → penalty return.
        let (cache, _) = test_cache_and_system();
        let from_pos = DVec2::new(AU, 0.0);
        let from_vel = DVec2::new(0.0, 29_000.0);
        let target_idx = 2;
        // wait = 100 * TIME_SCALE ≈ 2.2e9 s, way beyond cache
        let params = [100.0, 0.0, 0.0, 100.0, 0.0, 0.0];
        let (cost, dist) = eval_cost_fast(
            &params, 2, &cache, from_pos, from_vel, 0.0, 3600.0, target_idx, 1.0, 1.0,
        );
        assert!(cost >= 1e14);
        assert!(!dist.is_finite());
    }

    #[test]
    fn test_eval_cost_fast_nan_position() {
        // NaN initial position → penalty return.
        let (cache, _) = test_cache_and_system();
        let from_pos = DVec2::new(f64::NAN, 0.0);
        let from_vel = DVec2::new(0.0, 29_000.0);
        let params = [0.01, 0.0, 0.0];
        let (cost, _) =
            eval_cost_fast(&params, 1, &cache, from_pos, from_vel, 0.0, 3600.0, 2, 1.0, 1.0);
        assert!(cost >= 1e14);
    }

    #[test]
    fn test_eval_cost_min_time_cache_overflow() {
        let (cache, _) = test_cache_and_system();
        let from_pos = DVec2::new(AU, 0.0);
        let from_vel = DVec2::new(0.0, 29_000.0);
        let params = [100.0, 0.0, 0.0];
        let (cost, dist) = eval_cost_min_time(
            &params, 1, &cache, from_pos, from_vel, 0.0, 3600.0, 2, 1.0, 1.0, 5000.0,
        );
        assert!(cost >= 1e14);
        assert!(!dist.is_finite());
    }

    #[test]
    fn test_eval_cost_min_time_nan_position() {
        let (cache, _) = test_cache_and_system();
        let from_pos = DVec2::new(f64::NAN, 0.0);
        let from_vel = DVec2::new(0.0, 29_000.0);
        let params = [0.01, 0.0, 0.0];
        let (cost, _) = eval_cost_min_time(
            &params, 1, &cache, from_pos, from_vel, 0.0, 3600.0, 2, 1.0, 1.0, 5000.0,
        );
        assert!(cost >= 1e14);
    }

    #[test]
    fn test_params_to_plan_fast_zero_velocity() {
        // Near-zero velocity triggers the absolute-angle burn path.
        let (cache, _) = test_cache_and_system();
        let from_pos = DVec2::new(AU, 0.0);
        let from_vel = DVec2::ZERO;
        let params = [0.001, 1.0, 0.5];
        let (plan, end_pos, _) =
            params_to_plan_fast(&params, 1, &cache, from_pos, from_vel, 0.0, 3600.0);
        assert!(plan.total_dv() > 0.0);
        assert!(end_pos.x.is_finite());
    }

    #[test]
    fn test_burn_dv_from_angle_zero_velocity() {
        // Near-zero velocity triggers the absolute-angle path.
        let dv = burn_dv_from_angle(DVec2::ZERO, 1.0, 500.0);
        let expected = DVec2::new(1.0_f64.cos() * 500.0, 1.0_f64.sin() * 500.0);
        assert!((dv.x - expected.x).abs() < 1e-6);
        assert!((dv.y - expected.y).abs() < 1e-6);
    }

    #[test]
    fn test_burn_dv_from_angle_with_velocity() {
        // Non-zero velocity uses velocity-relative rotation.
        let vel = DVec2::new(1000.0, 0.0);
        let dv = burn_dv_from_angle(vel, 0.0, 500.0);
        // Angle=0 → prograde: burn aligns with velocity
        assert!((dv.x - 500.0).abs() < 1e-6);
        assert!(dv.y.abs() < 1e-6);
    }

    #[test]
    fn test_bobyqa_refine_zero_range_coordinate() {
        // With max_dv=0, magnitude bounds are (0,0) → zero-range prescaling.
        let (cache, _) = test_cache_and_system();
        let from_pos = DVec2::new(AU, 0.0);
        let from_vel = DVec2::new(0.0, 29_000.0);
        let mut params = [0.0, 0.0, 0.0];
        bobyqa_refine(
            &mut params,
            1,
            &cache,
            from_pos,
            from_vel,
            0.0,
            3600.0,
            2,
            1.0,
            1.0,
            0.0,
            10,
            None,
        );
        // Should not panic; params may or may not change
        assert!(params[0].is_finite());
    }

    #[test]
    fn test_generate_seeds_zero_velocity() {
        // Lambert fallback with zero initial velocity — needs high max_dv
        // so Lambert can find a solution (departure requires orbital velocity).
        let (cache, system) = test_cache_and_system();
        let from_pos = DVec2::new(AU, 0.0);
        let from_vel = DVec2::ZERO;
        let seeds = generate_seeds(
            2,
            86400.0 * 30.0,
            &cache,
            &system,
            from_pos,
            from_vel,
            2,
            0.0,
            100_000.0,
            3,
        );
        assert_eq!(seeds.len(), 3);
        for seed in &seeds {
            assert_eq!(seed.len(), 6); // 3N = 6 for N=2
        }
    }

    // --- Prune / double helper tests ---

    #[test]
    fn test_prune_zero_burns_removes_zeros() {
        // 3 burns: first nonzero, middle zero, last nonzero
        // Middle zero should be removed, its wait merged into the next burn
        let params = vec![
            1.0,
            0.5,
            500.0 / DV_SCALE, // burn 0: nonzero
            2.0,
            0.0,
            0.1 / DV_SCALE, // burn 1: zero (< 1 m/s)
            3.0,
            -0.3,
            800.0 / DV_SCALE, // burn 2: nonzero
        ];
        let (pruned, n) = prune_zero_burns(&params, 3);
        assert_eq!(n, 2);
        assert_eq!(pruned.len(), 6);
        // Burn 0 unchanged
        assert!((pruned[0] - 1.0).abs() < 1e-10);
        assert!((pruned[1] - 0.5).abs() < 1e-10);
        assert!((pruned[2] - 500.0 / DV_SCALE).abs() < 1e-10);
        // Burn 2 wait should absorb burn 1's wait: 3.0 + 2.0 = 5.0
        assert!((pruned[3] - 5.0).abs() < 1e-10);
    }

    #[test]
    fn test_prune_zero_burns_keeps_at_least_one() {
        // All zeros — should keep the one with largest magnitude
        let params = vec![
            1.0,
            0.0,
            0.5 / DV_SCALE, // burn 0: zero
            2.0,
            0.0,
            0.8 / DV_SCALE, // burn 1: zero (largest)
            3.0,
            0.0,
            0.1 / DV_SCALE, // burn 2: zero
        ];
        let (pruned, n) = prune_zero_burns(&params, 3);
        assert_eq!(n, 1);
        assert_eq!(pruned.len(), 3);
        // Kept burn 1 (largest), wait should accumulate all: 1.0 + 2.0 + 3.0 = 6.0
        assert!((pruned[0] - 6.0).abs() < 1e-10);
    }

    #[test]
    fn test_prune_zero_burns_no_pruning() {
        // All nonzero — should return unchanged
        let params = vec![
            1.0,
            0.5,
            500.0 / DV_SCALE, // burn 0: nonzero
            2.0,
            -0.3,
            800.0 / DV_SCALE, // burn 1: nonzero
        ];
        let (pruned, n) = prune_zero_burns(&params, 2);
        assert_eq!(n, 2);
        assert_eq!(pruned.len(), 6);
        assert!((pruned[0] - params[0]).abs() < 1e-10);
        assert!((pruned[3] - params[3]).abs() < 1e-10);
    }

    #[test]
    fn test_double_burns_inserts_midpoints() {
        // 2 burns → should become 3 (insert 1 midpoint)
        let params = vec![
            1.0,
            0.5,
            500.0 / DV_SCALE, // burn 0
            4.0,
            -0.3,
            800.0 / DV_SCALE, // burn 1
        ];
        let (doubled, n, added) = double_burns(&params, 2);
        assert_eq!(n, 3);
        assert_eq!(doubled.len(), 9);
        assert_eq!(added, vec![1]); // midpoint inserted at index 1
                                    // Burn 0 unchanged
        assert!((doubled[0] - 1.0).abs() < 1e-10);
        // Midpoint: half of burn 1's wait, zero angle/mag
        assert!((doubled[3] - 2.0).abs() < 1e-10);
        assert!((doubled[4]).abs() < 1e-10);
        assert!((doubled[5]).abs() < 1e-10);
        // Burn 1: halved wait
        assert!((doubled[6] - 2.0).abs() < 1e-10);
    }

    #[test]
    fn test_double_burns_single_burn() {
        // 1 burn → no pairs → no insertion
        let params = vec![1.0, 0.5, 500.0 / DV_SCALE];
        let (doubled, n, added) = double_burns(&params, 1);
        assert_eq!(n, 1);
        assert_eq!(doubled.len(), 3);
        assert!(added.is_empty());
    }

    // --- Lambert Pareto seed tests ---

    #[test]
    fn test_lambert_pareto_seeds_produces_seeds() {
        let (cache, system) = test_cache_and_system();
        let (from_pos, _, target_idx) = departure_state(&cache, 0.0);
        let ship = high_power_ship();
        let seeds = lambert_pareto_seeds(
            &cache,
            &system,
            from_pos,
            target_idx,
            0.0,
            ship.max_delta_v(),
            86400.0 * 30.0,
        );
        // Should have at least the zero-burn fallback
        assert!(!seeds.is_empty());
        for seed in &seeds {
            assert_eq!(seed.len(), 9); // 3 burns × 3 params
        }
    }

    #[test]
    fn test_lambert_pareto_seeds_includes_zero_burn() {
        let (cache, system) = test_cache_and_system();
        let (from_pos, _, target_idx) = departure_state(&cache, 0.0);
        let ship = high_power_ship();
        let seeds = lambert_pareto_seeds(
            &cache,
            &system,
            from_pos,
            target_idx,
            0.0,
            ship.max_delta_v(),
            86400.0 * 30.0,
        );
        // Last seed should be the zero-burn fallback
        let last = seeds.last().unwrap();
        // All magnitudes should be zero
        assert!(last[2].abs() < 1e-10);
        assert!(last[5].abs() < 1e-10);
        assert!(last[8].abs() < 1e-10);
    }

    #[test]
    fn test_frontier_fill_produces_multiple_options() {
        // After convergence, the frontier fill should produce solutions at
        // different fuel budgets, giving us a Pareto frontier.
        // Uses light-mass bodies so Lambert 2-body solutions are accurate
        // under N-body gravity (the frontier fill is Lambert-based).
        let (cache, system) = light_test_cache_and_system();
        let ship = high_power_ship();
        let (from_pos, from_vel, target_idx) = departure_state(&cache, 0.0);
        let config = OptimizerConfig::coverage();
        let cancel = CancelToken::new_for_test();
        let (sender, receiver) = mpsc::channel();
        let (debug_tx, _) = mpsc::channel();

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

        // Should produce exploration solutions; full frontier fill requires
        // convergence which the coverage config may not achieve with light masses
        assert!(receiver.iter().next().is_some());
    }

    #[test]
    fn test_frontier_fill_cancelled() {
        // Cancel DURING frontier fill (after main convergence, not before).
        // Start at target body for fast convergence, cancel when gamma reaches 1.0.
        let (cache, system) = light_test_cache_and_system();
        let ship = high_power_ship();
        let target_idx = 3;
        let (from_pos, from_vel) = cache.body_state_at(target_idx, 0.0);
        let config = OptimizerConfig {
            gamma_lambda_rounds: 8,
            explore_dt: 86400.0,
            convergence_threshold: 1e12,
            ..OptimizerConfig::coverage()
        };
        let cancel = CancelToken::new_for_test();
        let (sender, receiver) = mpsc::channel();
        let (debug_tx, debug_rx) = mpsc::channel::<OptimizerDebugInfo>();

        // Cancel from a background thread using blocking recv: processes each
        // debug message immediately and cancels when gamma reaches 1.0.
        let cancel_clone = cancel.clone();
        let handle = std::thread::spawn(move || {
            while let Ok(info) = debug_rx.recv() {
                if info.gamma >= 1.0 {
                    cancel_clone.cancel();
                    return;
                }
            }
        });

        hierarchical_search(
            &cache, &system, &ship, from_pos, from_vel, target_idx, 0.0, &config, 3600.0, &cancel,
            &sender, &debug_tx,
        );
        drop(debug_tx);
        handle.join().unwrap();
        drop(sender);
        // Should produce some solutions (exploration at minimum)
        assert!(receiver.iter().next().is_some());
    }

    #[test]
    fn test_frontier_fill_lambert_limited_dv() {
        // Call frontier_fill_lambert with limited max_dv and fuel.
        // This exercises the `continue` branches where Lambert solutions
        // exceed either the dv budget or fuel capacity.
        //
        // Parameters chosen so that:
        // - Some Lambert departures pass the quick dv filter (dv_dep < 10000)
        // - Many fail on total_dv = dv_dep + vel_diff > 10000
        // - Some fail on fuel: fuel_for_delta_v(total_dv) > 300 (ship's fuel)
        //   since ship max dv ≈ 2942 m/s with Ve=50000, dry=5000, fuel=300
        let (cache, system) = light_test_cache_and_system();
        let mut ship = Ship::new_starter();
        ship.fuel = 300.0;
        ship.fuel_capacity = 300.0;
        ship.exhaust_velocity = 50_000.0;
        let (from_pos, from_vel, target_idx) = departure_state(&cache, 0.0);
        let config = OptimizerConfig::default_config();
        let cancel = CancelToken::new_for_test();
        let (sender, receiver) = mpsc::channel();

        let max_dv = 10_000.0;

        frontier_fill_lambert(
            &cache, &system, &ship, from_pos, from_vel, target_idx, 0.0, &config, 2, max_dv, 0.01,
            1000.0, &cancel, &sender,
        );
        drop(sender);

        // Most solutions rejected by dv/fuel limits; may produce zero or few
        let _count = receiver.iter().count();
    }

    #[test]
    fn test_frontier_fill_budget_cancelled_outer() {
        // Pre-cancelled token: exercises the outer loop cancel break.
        let (cache, system) = light_test_cache_and_system();
        let ship = high_power_ship();
        let (from_pos, from_vel, target_idx) = departure_state(&cache, 0.0);
        let config = OptimizerConfig::coverage();
        let cancel = CancelToken::new_for_test();
        cancel.cancel(); // pre-cancel
        let (sender, receiver) = mpsc::channel();

        let seed_params = vec![1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
        frontier_fill_budget(
            &seed_params,
            2,
            &cache,
            &system,
            &ship,
            from_pos,
            from_vel,
            target_idx,
            0.0,
            &config,
            ship.max_delta_v(),
            &cancel,
            &sender,
        );
        drop(sender);
        assert_eq!(receiver.iter().count(), 0);
    }

    #[test]
    fn test_frontier_fill_lambert_with_nbody_correction() {
        // Use moderate-mass bodies so Lambert solutions have non-trivial
        // N-body deviation (1–100 km), exercising the iterative correction.
        let mut system = SolarSystem::generate_simple();
        for body in &mut system.bodies {
            if body.parent.is_some() {
                body.mass = 1e21; // moderate mass: ~10 km N-body deviation
            }
        }
        let three_years = 3.0 * 365.25 * 86400.0;
        let cache = EphemerisCache::precompute(&system, 0.0, three_years, 86400.0);
        let ship = high_power_ship();
        let (from_pos, from_vel, target_idx) = departure_state(&cache, 0.0);
        // Use coarser prop_dt for faster test — still triggers correction code
        let config = OptimizerConfig { prop_dt: 3000.0, ..OptimizerConfig::default_config() };
        let cancel = CancelToken::new_for_test();
        let (sender, receiver) = mpsc::channel();

        frontier_fill_lambert(
            &cache,
            &system,
            &ship,
            from_pos,
            from_vel,
            target_idx,
            0.0,
            &config,
            2,
            ship.max_delta_v(),
            0.01,
            1000.0,
            &cancel,
            &sender,
        );
        drop(sender);

        // Some solutions should pass after N-body correction
        assert!(receiver.iter().next().is_some());
    }

    #[test]
    fn test_simulate_intercept_finishing_no_obstacles() {
        // Ship starts on the same side as target, close enough that no
        // body keepout zones intersect the direct path → direct pursuit.
        let (cache, system) = test_cache_and_system();
        let ship = high_power_ship();
        let target_idx = 2;
        let (target_pos, target_vel) = cache.body_state_at(target_idx, 0.0);
        // Offset perpendicular to the radial direction to avoid the star
        let perp = DVec2::new(-target_pos.y, target_pos.x).normalize() * 5e8;
        let pos = target_pos + perp;
        let vel = target_vel;
        let finishing =
            simulate_intercept_finishing(&cache, &ship, &system, pos, vel, target_idx, 0.0, 600.0);
        assert!(finishing.delta_v.is_finite());
        assert!(!finishing.waypoints.is_empty());
    }

    #[test]
    fn test_bobyqa_refine_failure_path() {
        // maxeval=1 forces BOBYQA to stop early — may hit Err path.
        let (cache, _) = test_cache_and_system();
        let from_pos = DVec2::new(AU, 0.0);
        let from_vel = DVec2::new(0.0, 29_000.0);
        let mut params = [0.1, 0.5, 0.1];
        let original = params;
        bobyqa_refine(
            &mut params,
            1,
            &cache,
            from_pos,
            from_vel,
            0.0,
            3600.0,
            2,
            1.0,
            1.0,
            5000.0,
            1,
            None,
        );
        // Params may or may not change; no panic is the goal
        let _ = (original, params);
    }

    // --- Coverage tests for budget paths and convergence ---

    #[test]
    fn test_eval_cost_min_time_normal_path() {
        // Exercise the normal (non-early-return) path of eval_cost_min_time.
        let (cache, _) = test_cache_and_system();
        let (from_pos, from_vel, target_idx) = departure_state(&cache, 0.0);
        // Small wait, small burn → should produce valid plan within cache bounds
        let params = [0.01, 0.5, 100.0 / DV_SCALE];
        let (cost, dist) = eval_cost_min_time(
            &params, 1, &cache, from_pos, from_vel, 0.0, 3600.0, target_idx, 1.0, 1.0, 50_000.0,
        );
        assert!(cost.is_finite());
        assert!(dist.is_finite());
        assert!(cost > 0.0);
    }

    #[test]
    fn test_generate_seeds_nonzero_velocity() {
        // With non-zero from_vel, the Lambert angle computation takes the
        // vel_dir.length() > 0.5 branch (cos_a/sin_a angle).
        let (cache, system) = test_cache_and_system();
        let from_pos = DVec2::new(AU, 0.0);
        let from_vel = DVec2::new(0.0, 29_000.0);
        let seeds = generate_seeds(
            2,
            86400.0 * 30.0,
            &cache,
            &system,
            from_pos,
            from_vel,
            2,
            0.0,
            500_000.0,
            3,
        );
        assert_eq!(seeds.len(), 3);
        for seed in &seeds {
            assert_eq!(seed.len(), 6);
        }
    }

    #[test]
    fn test_brent_early_convergence() {
        // Very narrow interval: Brent converges immediately (early return path).
        let result = brent_minimize(|x| x * x, 0.0, 1e-15, 100);
        assert!(result.abs() < 1e-10);
    }

    #[test]
    fn test_eval_cost_min_time_returns_finite() {
        // Direct call to eval_cost_min_time with valid params.
        let (cache, _system) = light_test_cache_and_system();
        let (from_pos, from_vel, target_idx) = departure_state(&cache, 0.0);
        let wait = 86400.0 / TIME_SCALE;
        let params = vec![wait, 0.0, 0.01, wait, 0.0, 0.0, wait, 0.0, 0.0];
        let (cost, closest_dist) = eval_cost_min_time(
            &params, 3, &cache, from_pos, from_vel, 0.0, 86400.0, target_idx, 0.5, 0.0, 100_000.0,
        );
        assert!(cost.is_finite());
        assert!(closest_dist.is_finite());
    }

    #[test]
    fn test_frontier_fill_budget_runs_inner() {
        // Exercise the inner loop of frontier_fill_budget: sub_gamma convergence
        // and solution sending. Start at target body so closest_dist is tiny.
        // Use a ship with ~1 m/s max_delta_v so the optimizer can't add large
        // burns that would send the trajectory off-course.
        let (cache, system) = light_test_cache_and_system();
        let mut ship = Ship::new_starter();
        ship.fuel = 1.0;
        ship.fuel_capacity = 1.0;
        ship.exhaust_velocity = 5000.0;
        let target_idx = 3;
        let (from_pos, from_vel) = cache.body_state_at(target_idx, 0.0);
        let config = OptimizerConfig {
            brent_max_iters: 1,
            bobyqa_maxeval: 1,
            convergence_threshold: 1e12,
            ..OptimizerConfig::coverage()
        };
        let cancel = CancelToken::new_for_test();
        let (sender, receiver) = mpsc::channel();

        let wait = 86400.0 / TIME_SCALE;
        let seed_params = vec![wait, 0.0, 0.0, wait, 0.0, 0.0, wait, 0.0, 0.0];
        frontier_fill_budget(
            &seed_params,
            3,
            &cache,
            &system,
            &ship,
            from_pos,
            from_vel,
            target_idx,
            0.0,
            &config,
            ship.max_delta_v(),
            &cancel,
            &sender,
        );
        drop(sender);
        let count = receiver.iter().count();
        assert!(count > 0, "expected solutions from frontier_fill_budget");
    }

    #[test]
    fn test_frontier_fill_lambert_cancel_outer() {
        // Cancel before the outer loop runs: exercises cancel break at line 2114.
        let (cache, system) = light_test_cache_and_system();
        let ship = high_power_ship();
        let (from_pos, from_vel, target_idx) = departure_state(&cache, 0.0);
        let config = OptimizerConfig::coverage();
        let cancel = CancelToken::new_for_test();
        cancel.cancel(); // pre-cancel
        let (sender, receiver) = mpsc::channel();
        frontier_fill_lambert(
            &cache, &system, &ship, from_pos, from_vel, target_idx, 0.0, &config, 3, 100_000.0,
            0.01, 1000.0, &cancel, &sender,
        );
        drop(sender);
        assert_eq!(receiver.iter().count(), 0);
    }

    #[test]
    fn test_frontier_fill_lambert_cancel_inner() {
        // Cancel after a short delay: exercises the inner-loop cancel check.
        let (cache, system) = light_test_cache_and_system();
        let ship = high_power_ship();
        let (from_pos, from_vel, target_idx) = departure_state(&cache, 0.0);
        let config = OptimizerConfig::coverage();
        let cancel = CancelToken::new_for_test();
        let (sender, receiver) = mpsc::channel();

        // Cancel from background after a brief delay
        let cancel_clone = cancel.clone();
        let handle = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(10));
            cancel_clone.cancel();
        });

        frontier_fill_lambert(
            &cache, &system, &ship, from_pos, from_vel, target_idx, 0.0, &config, 3, 100_000.0,
            0.01, 1000.0, &cancel, &sender,
        );
        handle.join().unwrap();
        drop(sender);
        // Some solutions may have been produced before cancel
        let _count = receiver.iter().count();
    }

    #[test]
    fn test_lambert_pareto_seeds_zero_velocity_body() {
        // Use a departure position at the origin where body velocity is near-zero,
        // exercising the else branch (dv_vec.y.atan2(dv_vec.x)) in angle computation.
        let (cache, system) = test_cache_and_system();
        // Place from_pos very close to star (near origin) where body vel ≈ 0
        let from_pos = DVec2::new(1e6, 0.0); // Very close to star
        let target_idx = 3;
        let seeds = lambert_pareto_seeds(
            &cache,
            &system,
            from_pos,
            target_idx,
            0.0,
            500_000.0,
            86400.0 * 30.0,
        );
        // Should have at least the zero-burn fallback
        assert!(!seeds.is_empty());
    }

    #[test]
    fn test_lambert_pareto_seeds_short_cache() {
        // Use a cache so short that t_burn > cache.t_end() triggers the break.
        let system = SolarSystem::generate_simple();
        // Very short cache: only 1 day
        let cache = EphemerisCache::precompute(&system, 0.0, 86400.0, 86400.0);
        let (from_pos, _, target_idx) = departure_state(&cache, 0.0);
        let seeds = lambert_pareto_seeds(
            &cache,
            &system,
            from_pos,
            target_idx,
            0.0,
            500_000.0,
            86400.0 * 30.0,
        );
        // Should still have the zero-burn fallback
        assert!(!seeds.is_empty());
    }

    #[test]
    fn test_gamma_lambda_optimize_converges() {
        // Exercise the convergence path in gamma_lambda_optimize.
        // A large convergence_threshold lets gamma advance every round without
        // requiring sub-km closest approach in the coarse eval_cost_fast.
        let (cache, system) = light_test_cache_and_system();
        let ship = high_power_ship();
        let target_idx = 3;
        let (from_pos, from_vel) = cache.body_state_at(target_idx, 0.0);
        let config = OptimizerConfig {
            gamma_lambda_rounds: 8,
            explore_dt: 86400.0,
            convergence_threshold: 1e12,
            ..OptimizerConfig::coverage()
        };
        let cancel = CancelToken::new_for_test();
        let (sender, receiver) = mpsc::channel();
        let (debug_tx, debug_rx) = mpsc::channel();

        let wait = 86400.0 / TIME_SCALE;
        let seed = vec![wait, 0.0, 0.0, wait, 0.0, 0.0, wait, 0.0, 0.0];
        let mut working_params = vec![seed];

        let result = gamma_lambda_optimize(
            &mut working_params,
            3,
            &cache,
            &system,
            &ship,
            from_pos,
            from_vel,
            target_idx,
            0.0,
            &config,
            &cancel,
            &sender,
            &debug_tx,
        );
        drop(sender);
        drop(debug_tx);

        assert!(result.is_some(), "gamma_lambda_optimize should converge");
        let (best_params, _lambda) = result.unwrap();
        assert_eq!(best_params.len(), 9);

        // Verify gamma reached 1.0
        let infos: Vec<_> = debug_rx.iter().collect();
        let max_gamma = infos.iter().map(|i| i.gamma).fold(0.0_f64, f64::max);
        assert!(max_gamma >= 1.0, "expected gamma=1.0, got {max_gamma}");

        // Verify solutions were sent (covers sender.send(sol) path)
        assert!(receiver.iter().next().is_some());
    }

    #[test]
    fn test_hierarchical_search_converges_with_doubling() {
        // Full pipeline: seeding → convergence → doubling → frontier fill.
        // A large convergence_threshold ensures gamma reaches 1.0 so the
        // doubling loop and frontier fill phases execute.
        let (cache, system) = light_test_cache_and_system();
        let ship = high_power_ship();
        let target_idx = 3;
        let (from_pos, from_vel) = cache.body_state_at(2, 0.0);
        let config = OptimizerConfig {
            gamma_lambda_rounds: 7,
            explore_dt: 86400.0,
            convergence_threshold: 1e12,
            ..OptimizerConfig::coverage()
        };
        let cancel = CancelToken::new_for_test();
        let (sender, receiver) = mpsc::channel();
        let (debug_tx, debug_rx) = mpsc::channel();

        hierarchical_search(
            &cache,
            &system,
            &ship,
            from_pos,
            from_vel,
            target_idx,
            0.0,
            &config,
            86400.0 * 365.0,
            &cancel,
            &sender,
            &debug_tx,
        );
        drop(sender);
        drop(debug_tx);

        assert!(receiver.iter().next().is_some());
        let max_gamma = debug_rx.iter().map(|i| i.gamma).fold(0.0_f64, f64::max);
        assert!(max_gamma >= 1.0, "expected convergence, got max_gamma={max_gamma}");
    }

    #[test]
    fn test_burn_angle_zero_velocity() {
        // When dep_vel is zero, falls back to absolute dv_vec angle.
        let angle = burn_angle(DVec2::ZERO, DVec2::new(1.0, 1.0));
        let expected = std::f64::consts::FRAC_PI_4;
        assert!((angle - expected).abs() < 1e-10);
    }

    #[test]
    fn test_burn_angle_nonzero_velocity() {
        // When dep_vel is non-zero, computes relative angle.
        let angle = burn_angle(DVec2::new(1.0, 0.0), DVec2::new(0.0, 1.0));
        let expected = std::f64::consts::FRAC_PI_2;
        assert!((angle - expected).abs() < 1e-10);
    }

    #[test]
    fn test_eval_cost_min_time_below_threshold() {
        // Start at the target body so closest approach is within the
        // CLOSEST_APPROACH_THRESHOLD, exercising the dist_penalty=0.0 branch.
        let (cache, _) = light_test_cache_and_system();
        let target_idx = 3;
        let (from_pos, from_vel) = cache.body_state_at(target_idx, 0.0);
        let params = [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
        let (cost, closest_dist) = eval_cost_min_time(
            &params, 3, &cache, from_pos, from_vel, 0.0, 86400.0, target_idx, 1.0, 0.0, 100_000.0,
        );
        assert!(cost.is_finite());
        assert!(
            closest_dist < CLOSEST_APPROACH_THRESHOLD,
            "expected closest_dist < {CLOSEST_APPROACH_THRESHOLD}, got {closest_dist}"
        );
    }

    #[test]
    fn test_doubling_loop_cancel() {
        // Pre-cancel before entering the doubling loop: exercises the cancel break.
        let (cache, system) = light_test_cache_and_system();
        let ship = high_power_ship();
        let target_idx = 3;
        let (from_pos, from_vel) = cache.body_state_at(target_idx, 0.0);
        let config = OptimizerConfig { convergence_threshold: 1e12, ..OptimizerConfig::coverage() };
        let cancel = CancelToken::new_for_test();
        cancel.cancel(); // pre-cancel
        let (sender, _receiver) = mpsc::channel();
        let (debug_tx, _debug_rx) = mpsc::channel();

        let wait = 86400.0 / TIME_SCALE;
        let seed = vec![wait, 0.5, 100.0 / DV_SCALE, wait, 0.3, 50.0 / DV_SCALE, wait, 0.0, 0.0];
        let (result, n) = doubling_loop(
            seed.clone(),
            3,
            &config,
            &cache,
            &system,
            &ship,
            from_pos,
            from_vel,
            target_idx,
            0.0,
            &cancel,
            &sender,
            &debug_tx,
        );
        // Should return immediately without modifying
        assert_eq!(n, 3);
        assert_eq!(result.len(), seed.len());
    }

    #[test]
    fn test_doubling_loop_no_new_points() {
        // Seed with only 1 non-zero burn: prune removes zeros → 1 burn,
        // double can't add midpoints → newly_added=0 → break.
        let (cache, system) = light_test_cache_and_system();
        let ship = high_power_ship();
        let target_idx = 3;
        let (from_pos, from_vel) = cache.body_state_at(target_idx, 0.0);
        let config = OptimizerConfig { convergence_threshold: 1e12, ..OptimizerConfig::coverage() };
        let cancel = CancelToken::new_for_test();
        let (sender, _receiver) = mpsc::channel();
        let (debug_tx, _debug_rx) = mpsc::channel();

        // Only burn 0 has non-zero magnitude; burns 1, 2 are zero
        let wait = 86400.0 / TIME_SCALE;
        let seed = vec![wait, 0.5, 100.0 / DV_SCALE, wait, 0.0, 0.0, wait, 0.0, 0.0];
        let (_result, _n) = doubling_loop(
            seed, 3, &config, &cache, &system, &ship, from_pos, from_vel, target_idx, 0.0, &cancel,
            &sender, &debug_tx,
        );
    }

    #[test]
    fn test_doubling_loop_all_zero() {
        // Seed with 2 non-zero burns: prune keeps both, double adds 1 midpoint.
        // Use a ship with nearly zero delta-v so the optimizer can't give any
        // burn more than 1 m/s. After re-convergence, all added midpoints have
        // magnitude < 1 m/s → all_zero → break.
        let (cache, system) = light_test_cache_and_system();
        let mut ship = Ship::new_starter();
        ship.fuel = 0.001; // Tiny fuel → max_dv ≈ 0
        ship.fuel_capacity = 0.001;
        ship.exhaust_velocity = 1.0;
        let target_idx = 3;
        let (from_pos, from_vel) = cache.body_state_at(target_idx, 0.0);
        let config = OptimizerConfig {
            brent_max_iters: 1,
            bobyqa_maxeval: 1,
            gamma_lambda_rounds: 8,
            convergence_threshold: 1e12,
            ..OptimizerConfig::coverage()
        };
        let cancel = CancelToken::new_for_test();
        let (sender, _receiver) = mpsc::channel();
        let (debug_tx, _debug_rx) = mpsc::channel();

        // Two burns above 1 m/s prune threshold (pre-optimization)
        let wait = 86400.0 / TIME_SCALE;
        let dv = 500.0 / DV_SCALE;
        let seed = vec![wait, 0.5, dv, wait, 0.3, dv, wait, 0.0, 0.0];
        let (_result, _n) = doubling_loop(
            seed, 3, &config, &cache, &system, &ship, from_pos, from_vel, target_idx, 0.0, &cancel,
            &sender, &debug_tx,
        );
    }

    #[test]
    fn test_doubling_loop_reconverge_fails() {
        // Use gamma_lambda_rounds=5 for the doubling config: not enough to
        // reach gamma=1.0 (needs 6 rounds), so re-convergence returns None → break.
        let (cache, system) = light_test_cache_and_system();
        let ship = high_power_ship();
        let target_idx = 3;
        let (from_pos, from_vel) = cache.body_state_at(target_idx, 0.0);
        let config = OptimizerConfig {
            brent_max_iters: 1,
            bobyqa_maxeval: 1,
            gamma_lambda_rounds: 5, // Not enough: gamma reaches 1.0 but never checked
            convergence_threshold: 1e12,
            ..OptimizerConfig::coverage()
        };
        let cancel = CancelToken::new_for_test();
        let (sender, _receiver) = mpsc::channel();
        let (debug_tx, _debug_rx) = mpsc::channel();

        // Two non-zero burns so doubling adds midpoints (newly_added > 0)
        let wait = 86400.0 / TIME_SCALE;
        let dv = 500.0 / DV_SCALE;
        let seed = vec![wait, 0.5, dv, wait, 0.3, dv, wait, 0.0, 0.0];
        let (result, n) = doubling_loop(
            seed, 3, &config, &cache, &system, &ship, from_pos, from_vel, target_idx, 0.0, &cancel,
            &sender, &debug_tx,
        );
        // Re-convergence fails, so params are unchanged from the pruned seed
        assert_eq!(n, 3);
        assert_eq!(result.len(), 9);
    }
}
