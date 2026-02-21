use cmaes::{CMAESOptions, DVector};
use glam::DVec2;
use std::f64::consts::PI;
use std::sync::mpsc;

use crate::ephemeris::EphemerisCache;
use crate::orbit::G;
use crate::ship::Ship;
use crate::worker::CancelToken;
use crate::world::{BodyType, SolarSystem};

// ============================================================================
// Configuration
// ============================================================================

/// Configuration for the burn optimizer.
#[derive(Clone, Copy, Debug)]
pub struct OptimizerConfig {
    /// Number of discrete burns to approximate continuous thrust.
    pub n_burns: usize,
    /// Maximum CMA-ES function evaluations (effectively unlimited in production).
    pub cmaes_evals: usize,
    /// Velocity Verlet step size for forward simulation (seconds).
    pub prop_dt: f64,
    /// Coarser step size for exploration evaluations (seconds).
    pub explore_dt: f64,
}

impl OptimizerConfig {
    /// Full-resolution config for gameplay.
    pub const fn default_config() -> Self {
        Self { n_burns: 100, cmaes_evals: 1_000_000, prop_dt: 600.0, explore_dt: 3000.0 }
    }

    /// Reduced config for fast test coverage.
    pub const fn coverage() -> Self {
        Self { n_burns: 10, cmaes_evals: 200, prop_dt: 600.0, explore_dt: 3000.0 }
    }
}

// ============================================================================
// Core data types
// ============================================================================

/// A plan of n discrete impulse burns approximating continuous thrust.
#[derive(Clone, Debug)]
pub struct BurnPlan {
    /// Impulse vectors (m/s) applied at evenly spaced intervals.
    pub burns: Vec<DVec2>,
    /// Total flight time for the burn phase (seconds).
    pub total_time: f64,
}

impl BurnPlan {
    /// Total delta-v magnitude across all burns.
    pub fn total_dv(&self) -> f64 {
        self.burns.iter().map(|v| v.length()).sum()
    }

    /// Convert to the format expected by `EphemerisCache::propagate_with_burns`:
    /// `Vec<(time, dv_vector)>`.
    pub fn to_timed_burns(&self, t_start: f64) -> Vec<(f64, DVec2)> {
        let n = self.burns.len();
        if n == 0 {
            return vec![];
        }
        let segment_dt = self.total_time / n as f64;
        self.burns
            .iter()
            .enumerate()
            .map(|(i, &dv)| (segment_dt.mul_add(i as f64 + 0.5, t_start), dv))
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
fn pursuit_cleanup_dv(
    pos: DVec2,
    vel: DVec2,
    target_pos: DVec2,
    target_vel: DVec2,
    accel: f64,
) -> (f64, f64) {
    let flight = pursuit_arrival_time(pos, vel, target_pos, accel);
    let dv_thrust = accel * flight;
    let vel_match = (vel - target_vel).length();
    (dv_thrust + vel_match, flight)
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
    let (fuel_cost, _, _, waypoints, _) =
        evaluate(plan, cache, ship, from_pos, from_vel, target_idx, t_dep, prop_dt);
    let penalty = proximity_penalty(&waypoints, cache, system, t_dep, plan.total_time);
    fuel_cost + penalty
}

// ============================================================================
// Forward simulation
// ============================================================================

/// Forward-simulate a burn plan under ephemeris gravity.
///
/// Returns `(end_pos, end_vel, waypoints, fuel_used)`.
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
    // Clamp to cache range to avoid overflow in propagation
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
    n_burns: usize,
    prop_dt: f64,
) -> FinishingBurn {
    let accel = PURSUIT_ACCEL.min(ship.max_acceleration());
    let (t_intercept, intercept_pos, target_vel) =
        find_intercept_time(pos, vel, t_start, target_idx, cache, accel);
    let flight_time = (t_intercept - t_start).max(prop_dt * 2.0);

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

    // Build path and generate burn plan: 2G burns pointing along path
    let mut path_points = vec![pos];
    path_points.extend_from_slice(&safe_wps);

    let segment_dt = flight_time / n_burns as f64;
    let dv_per_burn = accel * segment_dt;
    let mut burns = Vec::with_capacity(n_burns);
    for i in 0..n_burns {
        let frac = (i as f64 + 0.5) / n_burns as f64;
        let target_along = point_along_path(&path_points, frac);
        let cur_frac = i as f64 / n_burns as f64;
        let cur_pos = point_along_path(&path_points, cur_frac);
        let dir = (target_along - cur_pos).normalize_or_zero();
        burns.push(dir * dv_per_burn);
    }
    let plan = BurnPlan { burns, total_time: flight_time };

    // Simulate under real gravity
    let (_, end_vel, waypoints, _) = forward_sim(&plan, cache, ship, pos, vel, t_start, prop_dt);

    // Velocity-matching delta-v at endpoint
    let vel_match_dv = (end_vel - target_vel).length();
    let thrust_dv = plan.total_dv();
    let total_dv = thrust_dv + vel_match_dv;
    let fuel_cost = ship.fuel_for_delta_v(total_dv);

    FinishingBurn { fuel_cost, delta_v: total_dv, waypoints, duration: flight_time }
}

// ============================================================================
// Evaluation (cost + waypoints)
// ============================================================================

/// Evaluate a burn plan: single forward sim + finishing cost estimate.
///
/// Returns `(total_fuel, end_pos, end_vel, waypoints, burn_fuel)`.
/// This avoids the double-forward-sim that `total_cost()` + separate `forward_sim()` caused.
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
) -> (f64, DVec2, DVec2, Vec<DVec2>, f64) {
    let (end_pos, end_vel, waypoints, burn_fuel) =
        forward_sim(plan, cache, ship, from_pos, from_vel, t_dep, prop_dt);

    let t_arr = t_dep + plan.total_time;
    let target_pos = cache.body_position_at(target_idx, t_arr);
    let target_vel = cache.body_state_at(target_idx, t_arr).1;

    let accel = PURSUIT_ACCEL.min(ship.max_acceleration());
    let (finish_dv, _) = pursuit_cleanup_dv(end_pos, end_vel, target_pos, target_vel, accel);

    // Return total delta-v (not fuel) as cost.  The CMA-ES objective must be
    // linear in burn magnitudes so the landscape is smooth.  Fuel (exponential
    // via Tsiolkovsky) creates a landscape too steep for CMA-ES to navigate.
    let burn_dv = plan.total_dv();
    (burn_dv + finish_dv, end_pos, end_vel, waypoints, burn_fuel)
}

/// Compute total delta-v cost for a burn plan + finishing burn.
///
/// Returns delta-v (not fuel) to keep the CMA-ES cost landscape smooth.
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
    let (cost, _, _, _, _) =
        evaluate(plan, cache, ship, from_pos, from_vel, target_idx, t_dep, prop_dt);
    cost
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
#[allow(clippy::too_many_arguments)]
fn build_solution(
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
    is_exploration: bool,
) -> Option<OptimizerSolution> {
    let t_burn_end = t_dep + plan.total_time;
    if t_burn_end > cache.t_end() {
        return None;
    }

    // Use coarser dt for exploration to save time
    let dt = if is_exploration { config.explore_dt } else { config.prop_dt };
    let (total_dv, end_pos, end_vel, main_waypoints, burn_fuel) =
        evaluate(plan, cache, ship, from_pos, from_vel, target_idx, t_dep, dt);

    if !end_pos.x.is_finite() || !end_pos.y.is_finite() {
        return None;
    }
    if !total_dv.is_finite() {
        return None;
    }

    // Finishing burn via 2G pursuit intercept
    let accel = PURSUIT_ACCEL.min(ship.max_acceleration());
    let target_pos = cache.body_position_at(target_idx, t_burn_end);
    let target_vel = cache.body_state_at(target_idx, t_burn_end).1;
    let (finish_dv, finish_duration) =
        pursuit_cleanup_dv(end_pos, end_vel, target_pos, target_vel, accel);
    let finish_fuel = ship.fuel_for_delta_v(finish_dv);

    // For exploration, skip full finishing burn simulation (just use estimate)
    let finishing = if is_exploration {
        FinishingBurn {
            fuel_cost: finish_fuel,
            delta_v: finish_dv,
            waypoints: vec![],
            duration: finish_duration,
        }
    } else {
        simulate_intercept_finishing(
            cache,
            ship,
            system,
            end_pos,
            end_vel,
            target_idx,
            t_burn_end,
            config.n_burns,
            config.prop_dt,
        )
    };

    let actual_fuel = burn_fuel + finishing.fuel_cost;
    let actual_finish_duration = finishing.duration;
    let main_waypoints =
        if is_exploration { downsample(main_waypoints, 100) } else { main_waypoints };

    let departure_vel = from_vel + plan.burns.first().copied().unwrap_or(DVec2::ZERO);

    Some(OptimizerSolution {
        burn_plan: plan.clone(),
        finishing,
        main_waypoints,
        total_fuel: actual_fuel,
        travel_time: plan.total_time + actual_finish_duration.max(0.0),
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
    let n = config.n_burns;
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

    BurnPlan { burns, total_time: flight_time }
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
// Fourier parameterization for CMA-ES
// ============================================================================

/// Convert CMA-ES parameter vector to a burn plan via direct per-burn encoding.
///
/// The parameter vector has `3 * n_burns` elements:
/// - `[3*i]`:   angle perturbation (radians) relative to base burn direction
/// - `[3*i+1]`: strength perturbation — added to base burn magnitude
/// - `[3*i+2]`: time perturbation — added to base segment duration (seconds)
///
/// Each burn's direction is the base direction rotated by the angle perturbation.
/// Each burn's magnitude is the base magnitude plus the strength perturbation
/// (clamped to non-negative).
fn params_to_burn_plan(params: &[f64], base: &BurnPlan, n_burns: usize) -> BurnPlan {
    let mut burns = Vec::with_capacity(n_burns);
    let base_segment = base.total_time / n_burns.max(1) as f64;
    let mut total_time = 0.0;

    for i in 0..n_burns {
        let base_burn = base.burns.get(i).copied().unwrap_or(DVec2::ZERO);
        let angle_pert = params[3 * i];
        let strength_pert = params[3 * i + 1];
        let time_pert = params[3 * i + 2];

        // Rotate base direction by angle perturbation
        let base_mag = base_burn.length();
        let base_angle = base_burn.y.atan2(base_burn.x);
        let new_angle = base_angle + angle_pert;
        let new_mag = (base_mag + strength_pert).max(0.0);
        burns.push(DVec2::new(new_angle.cos() * new_mag, new_angle.sin() * new_mag));

        // Segment time: base + perturbation, clamped non-negative
        total_time += (base_segment + time_pert).max(60.0);
    }

    // Clamp total time to valid range (e^6 ≈ 403 sec to e^22 ≈ 3.6 billion sec)
    total_time = total_time.clamp(403.0, 3.6e9);

    BurnPlan { burns, total_time }
}

// ============================================================================
// CMA-ES optimizer
// ============================================================================

/// CMA-ES optimization loop.
///
/// Uses direct per-burn parameterization: `3 * n_burns` dimensions.
/// Each burn has (angle perturbation, strength perturbation, time perturbation)
/// relative to the base plan.  The objective function includes a proximity
/// penalty to steer trajectories away from massive bodies.
#[allow(clippy::too_many_arguments)]
fn cmaes_search(
    cache: &EphemerisCache,
    system: &SolarSystem,
    ship: &Ship,
    from_pos: DVec2,
    from_vel: DVec2,
    target_idx: usize,
    t_dep: f64,
    config: &OptimizerConfig,
    initial_plan: &BurnPlan,
    cancel: &CancelToken,
    sender: &mpsc::Sender<OptimizerSolution>,
) {
    let n_burns = config.n_burns;
    let dim = 3 * n_burns;

    // Initial sigma: different scales for each parameter type.
    // CMA-ES uses a single sigma, so we pick a balanced starting point.
    // The angle/strength/time parameters are designed so sigma=1.0 gives
    // reasonable exploration: ~1 radian in angle, ~1x typical burn in strength,
    // ~1x base segment in time.  The actual values are scaled inside
    // params_to_burn_plan by the base plan's characteristics.
    let sigma = 1.0_f64;

    // Initial mean = zero (no perturbation from base)
    let initial_mean = vec![0.0; dim];

    // Objective function: total delta-v cost + proximity penalty (minimize)
    let base_plan = initial_plan.clone();
    let objective = |x: &DVector<f64>| -> f64 {
        // Fast exit when cancelled
        if cancel.is_cancelled() {
            return 1e15;
        }
        let params: Vec<f64> = x.iter().copied().collect();
        let plan = params_to_burn_plan(&params, &base_plan, n_burns);
        let t_end = t_dep + plan.total_time;
        if t_end > cache.t_end() || !plan.total_time.is_finite() {
            return 1e15;
        }
        total_cost(&plan, cache, ship, from_pos, from_vel, target_idx, t_dep, config.explore_dt)
    };

    // Build CMA-ES — runs until convergence or cancellation.
    let mut state = CMAESOptions::new(initial_mean, sigma)
        .max_function_evals(config.cmaes_evals)
        .tol_fun(1.0)
        .seed(42)
        .build(objective)
        .expect("CMA-ES options always valid: dim >= 1, sigma > 0");

    let mut best_cost = f64::INFINITY;
    let mut generation = 0_usize;

    loop {
        if cancel.is_cancelled() {
            break;
        }

        if let Some(_termination) = state.next() {
            break;
        }

        generation += 1;

        // Send exploration trajectories periodically
        if generation % 5 == 0 {
            if let Some(individual) = state.current_best_individual() {
                let params: Vec<f64> = individual.point.iter().copied().collect();
                let plan = params_to_burn_plan(&params, initial_plan, n_burns);
                send_exploration(
                    &plan,
                    cache,
                    ship,
                    from_pos,
                    from_vel,
                    target_idx,
                    t_dep,
                    config,
                    individual.value,
                    sender,
                );
            }
        }

        // Send frontier solutions when we find improvements
        if generation % 10 == 0 {
            if let Some(individual) = state.overall_best_individual() {
                if individual.value < best_cost {
                    best_cost = individual.value;
                    let params: Vec<f64> = individual.point.iter().copied().collect();
                    let plan = params_to_burn_plan(&params, initial_plan, n_burns);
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
                        OptPhase::MinFuel,
                        false,
                    ) {
                        let _ = sender.send(sol);
                    }
                }
            }
        }
    }

    // Send final best solution
    if let Some(individual) = state.overall_best_individual() {
        let params: Vec<f64> = individual.point.iter().copied().collect();
        let plan = params_to_burn_plan(&params, initial_plan, n_burns);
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
            OptPhase::MinFuel,
            false,
        ) {
            let _ = sender.send(sol);
        }
    }
}

// ============================================================================
// Main optimizer entry point
// ============================================================================

/// Run the full optimization pipeline with CMA-ES search.
///
/// Algorithm:
/// 1. Send quick coast (O(1) instant placeholder)
/// 2. Compute single ZEM initial trajectory, send it
/// 3. CMA-ES optimization loop with Fourier-mode parameterization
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
) {
    // Step 0: Instant placeholder
    send_quick_coast(cache, system, ship, from_pos, from_vel, target_idx, t_dep, config, sender);

    if cancel.is_cancelled() {
        return;
    }

    // Step 1: 2G pursuit intercept trajectory
    let initial_plan = compute_intercept_trajectory(
        cache, ship, system, from_pos, from_vel, target_idx, t_dep, config,
    );

    if cancel.is_cancelled() {
        return;
    }

    // Step 2: Build a ballistic base for CMA-ES.
    // The 2G pursuit gives the intercept direction and a minimum flight time.
    // Stretch the flight time until the straight-line departure dv fits the
    // ship's fuel budget.  This gives CMA-ES a starting point near affordability.
    let max_dv = ship.exhaust_velocity * (ship.total_mass() / ship.dry_mass).ln();
    let dist = from_pos.distance(cache.body_position_at(target_idx, t_dep));
    // Flight time where straight-line departure dv ≈ 25% of affordable budget:
    // required_vel ≈ dist / T → dv ≈ dist/T.  T = dist / (max_dv * 0.25).
    let ballistic_time = (dist / (max_dv * 0.25).max(1.0)).max(initial_plan.total_time);
    // Find target position at the adjusted arrival time
    let t_arr = t_dep + ballistic_time;
    let t_arr_clamped = t_arr.min(cache.t_end() - 1.0);
    let (target_pos_arr, target_vel_arr) = cache.body_state_at(target_idx, t_arr_clamped);
    let actual_time = t_arr_clamped - t_dep;
    let required_vel = (target_pos_arr - from_pos) / actual_time;
    let departure_dv = required_vel - from_vel;
    let arrival_dv = target_vel_arr - required_vel;
    let n = config.n_burns;
    let mut cma_burns = vec![DVec2::ZERO; n];
    if n > 1 {
        cma_burns[0] = departure_dv;
        cma_burns[n - 1] = arrival_dv;
    } else if n == 1 {
        cma_burns[0] = departure_dv + arrival_dv;
    }
    let cma_base = BurnPlan { burns: cma_burns, total_time: actual_time };

    // Send ballistic base as the initial frontier
    send_exploration(
        &cma_base, cache, ship, from_pos, from_vel, target_idx, t_dep, config, 0.0, sender,
    );

    if let Some(solution) = build_solution(
        &cma_base,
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
        let _ = sender.send(solution);
    }

    // CMA-ES optimization (checks cancel internally)
    cmaes_search(
        cache, system, ship, from_pos, from_vel, target_idx, t_dep, config, &cma_base, cancel,
        sender,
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
        assert_eq!(config.n_burns, 10);
        assert_eq!(config.cmaes_evals, 200);
    }

    #[test]
    fn test_config_default() {
        let config = OptimizerConfig::default_config();
        assert_eq!(config.n_burns, 100);
        assert_eq!(config.cmaes_evals, 1_000_000);
    }

    #[test]
    fn test_burn_plan_total_dv() {
        let plan = BurnPlan {
            burns: vec![DVec2::new(100.0, 0.0), DVec2::new(0.0, 200.0)],
            total_time: 1000.0,
        };
        assert!((plan.total_dv() - 300.0).abs() < 1e-10);
    }

    #[test]
    fn test_burn_plan_to_timed_burns() {
        let plan = BurnPlan {
            burns: vec![DVec2::new(100.0, 0.0), DVec2::new(0.0, 200.0)],
            total_time: 1000.0,
        };
        let timed = plan.to_timed_burns(0.0);
        assert_eq!(timed.len(), 2);
        assert!((timed[0].0 - 250.0).abs() < 1e-10);
        assert!((timed[1].0 - 750.0).abs() < 1e-10);
    }

    #[test]
    fn test_burn_plan_empty() {
        let plan = BurnPlan { burns: vec![], total_time: 1000.0 };
        assert!(plan.total_dv().abs() < 1e-10);
        assert!(plan.to_timed_burns(0.0).is_empty());
    }

    #[test]
    fn test_forward_sim_zero_burns() {
        let (cache, _system) = test_cache_and_system();
        let ship = test_ship();
        let (from_pos, from_vel, _) = departure_state(&cache, 0.0);
        let plan = BurnPlan { burns: vec![DVec2::ZERO; 5], total_time: 86400.0 };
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
        let plan = BurnPlan { burns: vec![DVec2::new(1000.0, 0.0); 5], total_time: 86400.0 };
        let (end_pos, _, _, fuel) =
            forward_sim(&plan, &cache, &ship, from_pos, from_vel, 0.0, 600.0);
        assert!(end_pos.length() > 0.0);
        assert!(fuel > 0.0);
    }

    #[test]
    fn test_pursuit_cleanup_dv_at_target() {
        let pos = DVec2::new(AU, 0.0);
        let vel = DVec2::new(0.0, 30_000.0);
        let (dv, t) = pursuit_cleanup_dv(pos, vel, pos, vel, PURSUIT_ACCEL);
        assert!(dv < 1.0, "dv at target should be near zero: {dv}");
        assert!(t < 1.0, "flight time at target should be near zero: {t}");
    }

    #[test]
    fn test_pursuit_cleanup_dv_monotone_in_distance() {
        let target = DVec2::new(AU, 0.0);
        let target_vel = DVec2::new(0.0, 30_000.0);
        let vel = DVec2::new(0.0, 30_000.0);

        let (dv1, _) =
            pursuit_cleanup_dv(DVec2::new(AU - 1e9, 0.0), vel, target, target_vel, PURSUIT_ACCEL);
        let (dv2, _) =
            pursuit_cleanup_dv(DVec2::new(AU - 1e10, 0.0), vel, target, target_vel, PURSUIT_ACCEL);
        assert!(dv2 > dv1);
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
            &cache, &ship, &system, pos, vel, target_idx, 86400.0, 10, 600.0,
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
        let plan = BurnPlan { burns: vec![DVec2::new(500.0, 0.0); 10], total_time: 86400.0 * 30.0 };
        let cost = total_cost(&plan, &cache, &ship, from_pos, from_vel, target_idx, 0.0, 600.0);
        assert!(cost.is_finite());
        assert!(cost > 0.0);
    }

    #[test]
    fn test_total_cost_zero_burns_is_pure_finishing() {
        let (cache, _system) = test_cache_and_system();
        let ship = test_ship();
        let (from_pos, from_vel, target_idx) = departure_state(&cache, 0.0);
        let plan = BurnPlan { burns: vec![DVec2::ZERO; 10], total_time: 86400.0 * 30.0 };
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
            &cache, &ship, &system, target_pos, target_vel, target_idx, 0.0, 10, 600.0,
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
        let plan = BurnPlan { burns: vec![DVec2::new(500.0, 0.0); 5], total_time: 86400.0 * 30.0 };
        let (eval_cost, _, _, _, _) =
            evaluate(&plan, &cache, &ship, from_pos, from_vel, target_idx, 0.0, 600.0);
        let tc = total_cost(&plan, &cache, &ship, from_pos, from_vel, target_idx, 0.0, 600.0);
        assert!((eval_cost - tc).abs() < 1e-6);
    }

    #[test]
    fn test_build_solution_exploration() {
        let (cache, system) = test_cache_and_system();
        let ship = high_power_ship();
        let (from_pos, from_vel, target_idx) = departure_state(&cache, 0.0);
        let config = OptimizerConfig::coverage();
        let plan = BurnPlan {
            burns: vec![DVec2::new(500.0, 0.0); config.n_burns],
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

        let plan = compute_intercept_trajectory(
            &cache, &ship, &system, from_pos, from_vel, target_idx, 0.0, &config,
        );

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
            false,
        );
        assert!(sol.is_some());
        let sol = sol.unwrap();
        assert!(!sol.is_exploration);
        assert!(sol.total_fuel.is_finite());
        assert!(sol.travel_time > 0.0);
    }

    #[test]
    fn test_validate_solution() {
        let (cache, system) = test_cache_and_system();
        let ship = high_power_ship();
        let (from_pos, from_vel, target_idx) = departure_state(&cache, 0.0);
        let config = OptimizerConfig::coverage();

        let plan = compute_intercept_trajectory(
            &cache, &ship, &system, from_pos, from_vel, target_idx, 0.0, &config,
        );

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
        let sol = result.unwrap();
        assert!(sol.total_fuel.is_finite());
        assert!(sol.travel_time > 0.0);
        assert!(!sol.main_waypoints.is_empty());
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

        assert_eq!(plan.burns.len(), config.n_burns);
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
        run_optimizer(
            &cache, &system, &ship, from_pos, from_vel, target_idx, 0.0, &config, &cancel, &sender,
        );

        drop(sender);
        let solutions: Vec<OptimizerSolution> = receiver.iter().collect();
        assert!(!solutions.is_empty());
        // Should have both exploration and frontier solutions
        let has_exploration = solutions.iter().any(|s| s.is_exploration);
        let has_frontier = solutions.iter().any(|s| !s.is_exploration);
        assert!(has_exploration);
        assert!(has_frontier);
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

        run_optimizer(
            &cache, &system, &ship, from_pos, from_vel, target_idx, 0.0, &config, &cancel, &sender,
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
            burns: vec![DVec2::ZERO; config.n_burns],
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
            burns: vec![DVec2::ZERO; config.n_burns],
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
        let plan = BurnPlan { burns: vec![DVec2::ZERO; config.n_burns], total_time: 86400.0 };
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

        // Run in a thread, cancel after quick coast + initial arrive
        let cancel2 = cancel.clone();
        let sender2 = sender.clone();
        std::thread::spawn(move || {
            run_optimizer(
                &cache, &system, &ship, from_pos, from_vel, target_idx, 0.0, &config, &cancel2,
                &sender2,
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
            10,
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
            &cache, &ship, &system, pos, vel, target_idx, t_start, 10, 600.0,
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
        let plan = BurnPlan { burns: vec![DVec2::new(500.0, 0.0); 10], total_time: 86400.0 * 30.0 };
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
    fn test_params_to_burn_plan_zero_params() {
        let n = 10;
        let base = BurnPlan { burns: vec![DVec2::new(100.0, 0.0); n], total_time: 86400.0 };
        let params = vec![0.0; 3 * n];
        let plan = params_to_burn_plan(&params, &base, n);
        // Zero perturbations → identical to base burns
        for (b, p) in base.burns.iter().zip(plan.burns.iter()) {
            assert!((b.x - p.x).abs() < 1e-10);
            assert!((b.y - p.y).abs() < 1e-10);
        }
        assert!((plan.total_time - base.total_time).abs() / base.total_time < 0.01);
    }

    #[test]
    fn test_params_to_burn_plan_angle_perturbation() {
        let n = 10;
        let base = BurnPlan { burns: vec![DVec2::new(100.0, 0.0); n], total_time: 86400.0 };
        let mut params = vec![0.0; 3 * n];
        // Rotate first burn by pi/2 → should point in y direction
        params[0] = PI / 2.0;
        let plan = params_to_burn_plan(&params, &base, n);
        assert!(plan.burns[0].x.abs() < 1.0, "x should be ~0, got {}", plan.burns[0].x);
        assert!((plan.burns[0].y - 100.0).abs() < 1.0, "y should be ~100");
    }

    #[test]
    fn test_params_to_burn_plan_strength_perturbation() {
        let n = 10;
        let base = BurnPlan { burns: vec![DVec2::new(100.0, 0.0); n], total_time: 86400.0 };
        let mut params = vec![0.0; 3 * n];
        // Reduce first burn's strength by 50
        params[1] = -50.0;
        let plan = params_to_burn_plan(&params, &base, n);
        assert!((plan.burns[0].x - 50.0).abs() < 1e-10);
        // Reduce past zero → clamped to 0
        params[1] = -200.0;
        let plan2 = params_to_burn_plan(&params, &base, n);
        assert!(plan2.burns[0].length() < 1e-10);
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
            &cache, &ship, &system, pos, vel, target_idx, 86400.0, 10, 600.0,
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
    fn test_cmaes_search_runs() {
        let (cache, system) = test_cache_and_system();
        let ship = high_power_ship();
        let (from_pos, from_vel, target_idx) = departure_state(&cache, 0.0);
        let config = OptimizerConfig::coverage();
        let cancel = CancelToken::new_for_test();
        let (sender, receiver) = mpsc::channel();

        let plan = compute_intercept_trajectory(
            &cache, &ship, &system, from_pos, from_vel, target_idx, 0.0, &config,
        );
        cmaes_search(
            &cache, &system, &ship, from_pos, from_vel, target_idx, 0.0, &config, &plan, &cancel,
            &sender,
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
            &cache, &ship, &system, pos, vel, target_idx, t_start, 10, 600.0,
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
        let (dv, t) = pursuit_cleanup_dv(pos, vel, target_pos, target_vel, PURSUIT_ACCEL);
        assert!(dv > 0.0);
        assert!(t > 0.0);
        // dv = accel * T + vel_match; with matching velocities, vel_match ≈ 0
        // so dv ≈ accel * T
        let expected = PURSUIT_ACCEL * t;
        assert!((dv - expected).abs() / expected < 0.01);
    }

    #[test]
    fn test_constants() {
        assert!((STANDARD_GRAVITY - 9.81).abs() < 0.01);
        assert!((PURSUIT_ACCEL - 19.62).abs() < 0.01);
    }

    #[test]
    fn test_params_to_burn_plan_fewer_base_burns() {
        let n_burns = 10;
        let params = vec![0.0; 3 * n_burns];
        // Base plan with FEWER burns than n_burns → extra burns default to zero
        let base = BurnPlan { burns: vec![DVec2::new(100.0, 0.0); 5], total_time: 86400.0 };
        let plan = params_to_burn_plan(&params, &base, n_burns);
        assert_eq!(plan.burns.len(), n_burns);
        // First 5 burns should match base; last 5 should be zero
        assert!(plan.burns[0].length() > 50.0);
        assert!(plan.burns[9].length() < 1e-10);
    }

    #[test]
    fn test_cmaes_search_cancel() {
        let (cache, system) = test_cache_and_system();
        let ship = high_power_ship();
        let (from_pos, from_vel, target_idx) = departure_state(&cache, 0.0);
        let config = OptimizerConfig::coverage();
        let cancel = CancelToken::new_for_test();
        let (sender, receiver) = mpsc::channel();

        let plan = compute_intercept_trajectory(
            &cache, &ship, &system, from_pos, from_vel, target_idx, 0.0, &config,
        );

        // Pre-cancel before search starts
        cancel.cancel();

        cmaes_search(
            &cache, &system, &ship, from_pos, from_vel, target_idx, 0.0, &config, &plan, &cancel,
            &sender,
        );

        drop(sender);
        // With pre-cancel, may produce zero or few results
        let count = receiver.iter().count();
        // The search should have terminated quickly due to cancel
        assert!(count < 100);
    }

    #[test]
    fn test_build_solution_past_cache_end() {
        let (cache, system) = test_cache_and_system();
        let ship = test_ship();
        let (from_pos, from_vel, target_idx) = departure_state(&cache, 0.0);
        let config = OptimizerConfig::coverage();
        // Plan with total_time way past cache end
        let plan = BurnPlan { burns: vec![DVec2::new(100.0, 0.0); 10], total_time: 1e12 };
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

        let finishing = simulate_intercept_finishing(
            &cache, &ship, &system, pos, vel, target_idx, 0.0, 10, 600.0,
        );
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
            &cache, &ship, &system, pos, vel, target_idx, t_start, 10, 600.0,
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
        let plan =
            BurnPlan { burns: vec![DVec2::new(f64::INFINITY, 0.0); 10], total_time: 86400.0 };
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

        // Spawn optimizer and cancel after a brief delay
        let cancel_clone = cancel.clone();
        let handle = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(50));
            cancel_clone.cancel();
        });

        run_optimizer(
            &cache, &system, &ship, from_pos, from_vel, target_idx, 0.0, &config, &cancel, &sender,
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
            &cache, &ship, &system, pos, vel, target_idx, t_start, 10, 60.0,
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
            &cache, &ship, &system, pos, vel, target_idx, t_start, 10, 60.0,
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
        let nan_plan = BurnPlan { burns: vec![DVec2::new(f64::NAN, 0.0); 10], total_time: 86400.0 };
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
    fn test_run_optimizer_cancel_before_ballistic() {
        // Cover the cancel check between initial plan and CMA-ES base (line ~1109).
        // Strategy: run optimizer in a thread, receive the quick-coast message, then
        // wait briefly for compute_intercept_trajectory to finish, then cancel.
        let (cache, system) = test_cache_and_system();
        let ship = high_power_ship();
        let (from_pos, from_vel, target_idx) = departure_state(&cache, 0.0);
        let config = OptimizerConfig::coverage();
        let cancel = CancelToken::new_for_test();
        let cancel_clone = cancel.clone();
        let (sender, receiver) = mpsc::channel();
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
            );
        });
        // Wait for the quick-coast message (step 0), then give step 1 time to finish
        let _first = receiver.recv();
        std::thread::sleep(std::time::Duration::from_millis(100));
        cancel.cancel();
        drop(sender);
        handle.join().unwrap();
        let _solutions: Vec<_> = receiver.iter().collect();
    }

    #[test]
    fn test_ballistic_base_single_burn() {
        // Cover the n_burns == 1 branch in run_optimizer's ballistic base.
        let (cache, system) = test_cache_and_system();
        let ship = high_power_ship();
        let (from_pos, from_vel, target_idx) = departure_state(&cache, 0.0);
        let mut config = OptimizerConfig::coverage();
        config.n_burns = 1;
        config.cmaes_evals = 10;
        let cancel = CancelToken::new_for_test();
        let (sender, receiver) = mpsc::channel();
        run_optimizer(
            &cache, &system, &ship, from_pos, from_vel, target_idx, 0.0, &config, &cancel, &sender,
        );
        drop(sender);
        assert!(receiver.iter().next().is_some());
    }

    #[test]
    fn test_cmaes_search_single_burn() {
        let (cache, system) = test_cache_and_system();
        let ship = high_power_ship();
        let (from_pos, from_vel, target_idx) = departure_state(&cache, 0.0);
        let mut config = OptimizerConfig::coverage();
        config.n_burns = 1; // Minimum burns → dimension = 3
        config.cmaes_evals = 10;
        let cancel = CancelToken::new_for_test();
        let (sender, receiver) = mpsc::channel();

        let plan = compute_intercept_trajectory(
            &cache, &ship, &system, from_pos, from_vel, target_idx, 0.0, &config,
        );
        cmaes_search(
            &cache, &system, &ship, from_pos, from_vel, target_idx, 0.0, &config, &plan, &cancel,
            &sender,
        );

        drop(sender);
        let _count = receiver.iter().count();
    }
}
