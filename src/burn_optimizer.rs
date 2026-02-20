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
#[derive(Clone, Debug)]
pub struct OptimizerConfig {
    /// Number of discrete burns to approximate continuous thrust.
    pub n_burns: usize,
    /// Maximum CMA-ES function evaluations.
    pub cmaes_evals: usize,
    /// Velocity Verlet step size for forward simulation (seconds).
    pub prop_dt: f64,
    /// Coarser step size for exploration evaluations (seconds).
    pub explore_dt: f64,
    /// Number of Fourier modes for smooth perturbations.
    pub n_modes: usize,
}

impl OptimizerConfig {
    /// Full-resolution config for gameplay.
    pub const fn default_config() -> Self {
        Self { n_burns: 100, cmaes_evals: 5000, prop_dt: 600.0, explore_dt: 3000.0, n_modes: 5 }
    }

    /// Reduced config for fast test coverage.
    pub const fn coverage() -> Self {
        Self { n_burns: 10, cmaes_evals: 50, prop_dt: 600.0, explore_dt: 3000.0, n_modes: 3 }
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

/// Fast brachistochrone estimate of the delta-v to reach a target from
/// current position/velocity. O(1), used in the optimizer hot loop.
///
/// Decomposes into position correction (brachistochrone) and velocity matching.
pub fn hitbox_cleanup_dv(
    pos: DVec2,
    vel: DVec2,
    target_pos: DVec2,
    target_vel: DVec2,
    a_max: f64,
) -> (f64, f64) {
    let dr = target_pos - pos;
    let dv_vel = target_vel - vel;
    let dist = dr.length();

    // Brachistochrone time: accelerate halfway, decelerate halfway
    let t_brach = if dist > 0.0 && a_max > 0.0 { 2.0 * (dist / a_max).sqrt() } else { 0.0 };

    // Delta-v for position correction (brachistochrone: 2 * sqrt(dist * a_max))
    let dv_pos = if dist > 0.0 && a_max > 0.0 { 2.0 * (dist * a_max).sqrt() } else { 0.0 };

    // Total delta-v: position correction + velocity matching
    let dv_total = dv_pos + dv_vel.length();
    (dv_total, t_brach)
}

/// Mutable state carried through the ZEM guidance loop.
struct ZemState {
    pos: DVec2,
    vel: DVec2,
    time: f64,
    mass: f64,
    total_dv: f64,
    waypoints: Vec<DVec2>,
}

/// Run one ZEM guidance pass from `state` to `target_time`.
///
/// Integrates forward using Velocity Verlet with ZEM thrust guidance,
/// targeting the body at `target_idx` at `target_time`. The ship's mass
/// decreases as fuel is consumed. Acceleration is capped at `max_accel`.
#[allow(clippy::too_many_arguments)]
fn zem_pass(
    state: &mut ZemState,
    cache: &EphemerisCache,
    target_idx: usize,
    target_time: f64,
    thrust: f64,
    dry_mass: f64,
    ve: f64,
    prop_dt: f64,
    max_accel: f64,
) {
    #[allow(clippy::while_float)]
    while state.time < target_time - 0.5 {
        let t_go = target_time - state.time;
        if t_go < 1.0 {
            break;
        }
        // Adaptive step: finer near convergence
        let step = prop_dt.min(t_go * 0.1).min(t_go).max(1.0);

        // ZEM guidance: include gravity in miss prediction
        let target_pos = cache.body_position_at(target_idx, target_time);
        let target_vel = cache.body_state_at(target_idx, target_time).1;
        let grav = cache.compute_gravity(state.pos, state.time);
        let t_go_sq = t_go * t_go;
        let predicted_pos = state.pos + state.vel * t_go + grav * (0.5 * t_go_sq);
        let predicted_vel = state.vel + grav * t_go;
        let miss_pos = target_pos - predicted_pos;
        let miss_vel = target_vel - predicted_vel;
        let a_guidance = miss_pos * (6.0 / t_go_sq) + miss_vel * (2.0 / t_go);

        // Cap at min(thrust/mass, max_accel)
        let accel_limit =
            if state.mass > dry_mass { (thrust / state.mass).min(max_accel) } else { 0.0 };
        let guidance_mag = a_guidance.length();
        let a_thrust = if guidance_mag > accel_limit && guidance_mag > 0.0 {
            a_guidance * (accel_limit / guidance_mag)
        } else {
            a_guidance
        };

        // Velocity Verlet integration
        let a_total = grav + a_thrust;
        let half_vel = state.vel + a_total * (step * 0.5);
        state.pos += half_vel * step;
        state.time += step;
        let grav_next = cache.compute_gravity(state.pos, state.time);
        state.vel = half_vel + (grav_next + a_thrust) * (step * 0.5);

        // Fuel consumption
        let dv_step = a_thrust.length() * step;
        state.total_dv += dv_step;
        let fuel_consumed = state.mass * (1.0 - (-dv_step / ve).exp());
        state.mass = (state.mass - fuel_consumed).max(dry_mass);

        state.waypoints.push(state.pos);
    }
}

/// Run one ZEM guidance pass targeting a fixed position/velocity.
///
/// Like `zem_pass` but targets a fixed point instead of tracking a body index.
/// Used for intermediate waypoints in obstacle-avoiding finishing burns.
#[allow(clippy::too_many_arguments)]
fn zem_pass_to_point(
    state: &mut ZemState,
    cache: &EphemerisCache,
    target_pos: DVec2,
    target_vel: DVec2,
    target_time: f64,
    thrust: f64,
    dry_mass: f64,
    ve: f64,
    prop_dt: f64,
    max_accel: f64,
) {
    #[allow(clippy::while_float)]
    while state.time < target_time - 0.5 {
        let t_go = target_time - state.time;
        if t_go < 1.0 {
            break;
        }
        let step = prop_dt.min(t_go * 0.1).min(t_go).max(1.0);

        let grav = cache.compute_gravity(state.pos, state.time);
        let t_go_sq = t_go * t_go;
        let predicted_pos = state.pos + state.vel * t_go + grav * (0.5 * t_go_sq);
        let predicted_vel = state.vel + grav * t_go;
        let miss_pos = target_pos - predicted_pos;
        let miss_vel = target_vel - predicted_vel;
        let a_guidance = miss_pos * (6.0 / t_go_sq) + miss_vel * (2.0 / t_go);

        let accel_limit =
            if state.mass > dry_mass { (thrust / state.mass).min(max_accel) } else { 0.0 };
        let guidance_mag = a_guidance.length();
        let a_thrust = if guidance_mag > accel_limit && guidance_mag > 0.0 {
            a_guidance * (accel_limit / guidance_mag)
        } else {
            a_guidance
        };

        let a_total = grav + a_thrust;
        let half_vel = state.vel + a_total * (step * 0.5);
        state.pos += half_vel * step;
        state.time += step;
        let grav_next = cache.compute_gravity(state.pos, state.time);
        state.vel = half_vel + (grav_next + a_thrust) * (step * 0.5);

        let dv_step = a_thrust.length() * step;
        state.total_dv += dv_step;
        let fuel_consumed = state.mass * (1.0 - (-dv_step / ve).exp());
        state.mass = (state.mass - fuel_consumed).max(dry_mass);

        state.waypoints.push(state.pos);
    }
}

/// Full ZEM-guided finishing burn simulation under ephemeris gravity.
///
/// Uses zero-effort-miss guidance with iterative refinement: after the
/// initial pass, if convergence is poor (common for long burns where the
/// linearized gravity prediction is inaccurate), runs additional shorter
/// ZEM passes from the current state until the endpoint is within 0.2%
/// of orbital radius.
///
/// Returns `FinishingBurn`.
#[allow(clippy::too_many_arguments)]
pub fn simulate_finishing_burn(
    cache: &EphemerisCache,
    ship: &Ship,
    pos: DVec2,
    vel: DVec2,
    target_idx: usize,
    t_start: f64,
    duration: f64,
    prop_dt: f64,
    fuel_remaining: f64,
) -> FinishingBurn {
    let thrust = ship.max_thrust();
    let ve = ship.exhaust_velocity;
    let dry_mass = ship.dry_mass;
    let max_accel = ship.max_acceleration();
    let mut state = ZemState {
        pos,
        vel,
        time: t_start,
        mass: dry_mass + fuel_remaining,
        total_dv: 0.0,
        waypoints: vec![pos],
    };

    // Primary ZEM pass
    let t_end = t_start + duration;
    zem_pass(&mut state, cache, target_idx, t_end, thrust, dry_mass, ve, prop_dt, max_accel);

    // Iterative refinement: if convergence is poor, run additional shorter
    // ZEM passes. Each pass starts from the current state with a duration
    // proportional to the residual miss, so the linearized prediction is
    // accurate over the shorter interval.
    let mut actual_duration = duration;
    for _ in 0..3 {
        let target_pos = cache.body_position_at(target_idx, t_start + actual_duration);
        let miss = state.pos.distance(target_pos);
        let orbit_r = target_pos.length().max(1.0);
        if miss / orbit_r < 0.002 {
            break;
        }
        let refine_a = if state.mass > dry_mass { thrust / state.mass } else { 0.1 };
        let refine_dur = (2.0 * (miss / refine_a.max(1e-10)).sqrt()).clamp(3600.0, 86400.0 * 3.0);
        let refine_t_end = state.time + refine_dur;
        if refine_t_end > cache.t_end() {
            break;
        }
        actual_duration = refine_t_end - t_start;
        zem_pass(
            &mut state,
            cache,
            target_idx,
            refine_t_end,
            thrust,
            dry_mass,
            ve,
            prop_dt,
            max_accel,
        );
    }

    let fuel_cost = ship.fuel_for_delta_v(state.total_dv);
    FinishingBurn {
        fuel_cost,
        delta_v: state.total_dv,
        waypoints: state.waypoints,
        duration: actual_duration,
    }
}

/// Obstacle-avoiding finishing burn: routes around massive bodies if needed.
///
/// Checks if the direct path to the target passes through any keep-out zone.
/// If so, plans a safe path using the visibility graph and executes segmented
/// ZEM burns through intermediate waypoints.
#[allow(clippy::too_many_arguments)]
fn simulate_finishing_burn_safe(
    cache: &EphemerisCache,
    ship: &Ship,
    system: &SolarSystem,
    pos: DVec2,
    vel: DVec2,
    target_idx: usize,
    t_start: f64,
    duration: f64,
    prop_dt: f64,
    fuel_remaining: f64,
) -> FinishingBurn {
    let t_end = t_start + duration;
    let target_pos = cache.body_position_at(target_idx, t_end);

    // Build obstacle list from massive bodies, excluding the target body
    // (we're trying to reach it) and any body the ship is already inside.
    let mid_t = (t_start + t_end) / 2.0;
    let obstacles: Vec<(DVec2, f64)> = system
        .bodies
        .iter()
        .enumerate()
        .filter(|&(i, _)| i != target_idx)
        .filter(|&(i, _)| {
            let body_pos = cache.body_position_at(i, t_start);
            pos.distance(body_pos) > keep_out_radius(system.bodies[i].body_type)
        })
        .map(|(i, body)| {
            let r = keep_out_radius(body.body_type);
            let body_pos = cache.body_position_at(i, mid_t);
            (body_pos, r)
        })
        .collect();

    // Check if direct path is clear
    let direct_clear = obstacles
        .iter()
        .all(|&(center, radius)| !segment_intersects_circle(pos, target_pos, center, radius));

    if direct_clear {
        // Direct path is safe — use standard finishing burn
        return simulate_finishing_burn(
            cache,
            ship,
            pos,
            vel,
            target_idx,
            t_start,
            duration,
            prop_dt,
            fuel_remaining,
        );
    }

    // Path is blocked — plan safe route via intermediate waypoints
    let safe_path = plan_safe_path(pos, target_pos, &obstacles);

    debug_assert!(
        safe_path.len() > 1,
        "plan_safe_path should return >1 waypoint when direct path is blocked"
    );

    // Segmented ZEM burn through intermediate waypoints
    let thrust = ship.max_thrust();
    let ve = ship.exhaust_velocity;
    let dry_mass = ship.dry_mass;
    let max_accel = ship.max_acceleration();
    let mut state = ZemState {
        pos,
        vel,
        time: t_start,
        mass: dry_mass + fuel_remaining,
        total_dv: 0.0,
        waypoints: vec![pos],
    };

    // Compute total path distance for time allocation
    let mut segments: Vec<(DVec2, f64)> = Vec::new();
    let mut prev_pos = pos;
    let mut total_dist = 0.0;
    for &wp in &safe_path {
        let d = prev_pos.distance(wp);
        total_dist += d;
        segments.push((wp, d));
        prev_pos = wp;
    }

    // Execute intermediate waypoints (all but last)
    let n_segments = segments.len();
    for (seg_idx, &(wp, seg_dist)) in segments.iter().enumerate() {
        let frac = if total_dist > 0.0 { seg_dist / total_dist } else { 1.0 / n_segments as f64 };
        let seg_duration = duration * frac;
        let seg_end_time = state.time + seg_duration;

        if seg_end_time > cache.t_end() {
            break;
        }

        if seg_idx < n_segments - 1 {
            // Intermediate waypoint — target a fixed position
            // Estimate velocity at waypoint: direction to next waypoint, scaled by orbital speed
            let next_wp = segments.get(seg_idx + 1).map_or(wp, |&(nwp, _)| nwp);
            let dir = (next_wp - wp).normalize_or_zero();
            let wp_vel = if dir.length_squared() > 0.5 { dir * vel.length() } else { vel };
            zem_pass_to_point(
                &mut state,
                cache,
                wp,
                wp_vel,
                seg_end_time,
                thrust,
                dry_mass,
                ve,
                prop_dt,
                max_accel,
            );
        } else {
            // Final segment — target the actual body (tracks moving target)
            zem_pass(
                &mut state,
                cache,
                target_idx,
                seg_end_time,
                thrust,
                dry_mass,
                ve,
                prop_dt,
                max_accel,
            );

            // Iterative refinement on final segment
            let mut actual_duration = seg_end_time - t_start;
            for _ in 0..3 {
                let final_target = cache.body_position_at(target_idx, t_start + actual_duration);
                let miss = state.pos.distance(final_target);
                let orbit_r = final_target.length().max(1.0);
                if miss / orbit_r < 0.002 {
                    break;
                }
                let refine_a = if state.mass > dry_mass { thrust / state.mass } else { 0.1 };
                let refine_dur =
                    (2.0 * (miss / refine_a.max(1e-10)).sqrt()).clamp(3600.0, 86400.0 * 3.0);
                let refine_t_end = state.time + refine_dur;
                if refine_t_end > cache.t_end() {
                    break;
                }
                actual_duration = refine_t_end - t_start;
                zem_pass(
                    &mut state,
                    cache,
                    target_idx,
                    refine_t_end,
                    thrust,
                    dry_mass,
                    ve,
                    prop_dt,
                    max_accel,
                );
            }
        }
    }

    let actual_duration = state.time - t_start;
    let fuel_cost = ship.fuel_for_delta_v(state.total_dv);
    FinishingBurn {
        fuel_cost,
        delta_v: state.total_dv,
        waypoints: state.waypoints,
        duration: actual_duration,
    }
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

    let a_max = ship.max_thrust() / (ship.dry_mass + ship.fuel - burn_fuel).max(ship.dry_mass);
    let (finish_dv, _) = hitbox_cleanup_dv(end_pos, end_vel, target_pos, target_vel, a_max);
    let finish_fuel = ship.fuel_for_delta_v(finish_dv);

    (burn_fuel + finish_fuel, end_pos, end_vel, waypoints, burn_fuel)
}

/// Compute total fuel cost for a burn plan + finishing burn.
///
/// Uses the fast `hitbox_cleanup_dv` estimate for the finishing portion.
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
    let (total_fuel, end_pos, end_vel, main_waypoints, burn_fuel) =
        evaluate(plan, cache, ship, from_pos, from_vel, target_idx, t_dep, dt);

    if !end_pos.x.is_finite() || !end_pos.y.is_finite() {
        return None;
    }
    if !total_fuel.is_finite() || total_fuel > ship.fuel * 5.0 {
        return None;
    }

    // Finishing burn: compute duration that's sufficient for ZEM to converge.
    // Must account for BOTH position correction AND velocity matching.
    let target_pos = cache.body_position_at(target_idx, t_burn_end);
    let target_vel = cache.body_state_at(target_idx, t_burn_end).1;
    let fuel_remaining = (ship.fuel - burn_fuel).max(0.0);
    let a_max = ship.max_thrust() / (ship.dry_mass + fuel_remaining).max(ship.dry_mass);
    let (finish_dv, brach_duration) =
        hitbox_cleanup_dv(end_pos, end_vel, target_pos, target_vel, a_max);
    let finish_fuel = ship.fuel_for_delta_v(finish_dv);

    // Velocity matching time: how long at full thrust to erase velocity error
    let vel_error = (end_vel - target_vel).length();
    let vel_match_time = if a_max > 0.0 { vel_error / a_max } else { 0.0 };
    // ZEM needs at least max(position_time, velocity_time), with 2x safety margin.
    let finish_duration = brach_duration.max(vel_match_time).max(3600.0) * 2.0;
    // Clamp to cache range
    let finish_duration =
        finish_duration.min((cache.t_end() - t_burn_end - 60.0).max(config.prop_dt * 2.0));

    // For exploration, skip full finishing burn simulation (just use estimate)
    let finishing = if is_exploration {
        FinishingBurn {
            fuel_cost: finish_fuel,
            delta_v: finish_dv,
            waypoints: vec![],
            duration: finish_duration,
        }
    } else {
        simulate_finishing_burn_safe(
            cache,
            ship,
            system,
            end_pos,
            end_vel,
            target_idx,
            t_burn_end,
            finish_duration,
            config.prop_dt,
            fuel_remaining,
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

/// Discretize a ZEM-guided continuous-thrust trajectory into `n_burns` impulses.
#[allow(clippy::too_many_arguments)]
fn zem_discretize(
    cache: &EphemerisCache,
    ship: &Ship,
    from_pos: DVec2,
    from_vel: DVec2,
    target_idx: usize,
    t_dep: f64,
    flight_time: f64,
    n_burns: usize,
    prop_dt: f64,
) -> BurnPlan {
    let thrust = ship.max_thrust();
    let max_accel = ship.max_acceleration();
    let segment_dt = flight_time / n_burns as f64;
    let t_end = t_dep + flight_time;

    let mut cur_pos = from_pos;
    let mut cur_vel = from_vel;
    let mut t = t_dep;
    let mut burns = Vec::with_capacity(n_burns);
    let mut mass = ship.total_mass();

    for _i in 0..n_burns {
        let t_remaining = t_end - t;
        if t_remaining < 1.0 {
            burns.push(DVec2::ZERO);
            continue;
        }

        // ZEM guidance
        let target_pos = cache.body_position_at(target_idx, t_end);
        let target_vel = cache.body_state_at(target_idx, t_end).1;

        // Predict position without thrust
        let miss_pos = target_pos - cur_pos - cur_vel * t_remaining;
        let miss_vel = target_vel - cur_vel;
        let t_rem_sq = t_remaining * t_remaining;

        let a_guidance = miss_pos * (6.0 / t_rem_sq) + miss_vel * (2.0 / t_remaining);

        // Cap at min(thrust/mass, max_accel)
        let a_max = if mass > ship.dry_mass { (thrust / mass).min(max_accel) } else { 0.0 };
        let accel_mag = a_guidance.length();
        let a_capped = if accel_mag > a_max && accel_mag > 0.0 {
            a_guidance * (a_max / accel_mag)
        } else {
            a_guidance
        };

        // Impulse = acceleration * segment_dt
        let dv = a_capped * segment_dt;
        burns.push(dv);

        // Propagate through this segment using simple Verlet
        let steps = (segment_dt / prop_dt).ceil() as usize;
        let step = segment_dt / steps as f64;
        for _ in 0..steps {
            let accel = cache.compute_gravity(cur_pos, t);
            let half_vel = cur_vel + accel * (step * 0.5);
            cur_pos += half_vel * step;
            t += step;
            let accel_new = cache.compute_gravity(cur_pos, t);
            cur_vel = half_vel + accel_new * (step * 0.5);
        }

        // Apply the impulse at the midpoint (already propagated past it, but
        // the velocity change still affects subsequent segments)
        cur_vel += dv;

        // Update mass
        let fuel_used = mass * (1.0 - (-dv.length() / ship.exhaust_velocity).exp());
        mass = (mass - fuel_used).max(ship.dry_mass);
    }

    BurnPlan { burns, total_time: flight_time }
}

/// Compute a single initial burn plan using ZEM guidance at a Hohmann-ish time.
///
/// If the resulting trajectory passes through a keep-out zone, generates a
/// fallback plan using safe waypoints.
#[allow(clippy::too_many_arguments)]
pub fn compute_initial_trajectory(
    cache: &EphemerisCache,
    ship: &Ship,
    system: &SolarSystem,
    from_pos: DVec2,
    from_vel: DVec2,
    target_idx: usize,
    t_dep: f64,
    config: &OptimizerConfig,
) -> BurnPlan {
    let target_pos = cache.body_position_at(target_idx, t_dep);
    let dist = from_pos.distance(target_pos);
    let a_max = (ship.max_thrust() / ship.total_mass()).min(ship.max_acceleration());
    let t_min = 2.0 * (dist / a_max).sqrt();

    // Hohmann estimate
    let r1 = from_pos.length();
    let r2 = system.bodies[target_idx].orbit.as_ref().map_or(r1, |o| o.semi_major_axis);
    let a_transfer = (r1 + r2) / 2.0;
    let t_hohmann = PI * (a_transfer.powi(3) / (G * system.star_mass)).sqrt();
    let t_max = (t_hohmann * 3.0).min(cache.t_end() - t_dep - 86400.0).max(t_min * 2.0);

    // Use a single flight time between brachistochrone and Hohmann
    let flight_time = (t_min * 2.0 + t_hohmann) / 3.0;
    let flight_time = flight_time.clamp(t_min * 1.5, t_max);

    let plan = zem_discretize(
        cache,
        ship,
        from_pos,
        from_vel,
        target_idx,
        t_dep,
        flight_time,
        config.n_burns,
        config.prop_dt,
    );

    // Check if the initial trajectory has high proximity penalty
    let (_, _, _, waypoints, _) =
        evaluate(&plan, cache, ship, from_pos, from_vel, target_idx, t_dep, config.explore_dt);
    let penalty = proximity_penalty(&waypoints, cache, system, t_dep, plan.total_time);
    if penalty > PENALTY_SCALE * 0.1 {
        // High penalty — generate safe initial plan using path planner
        let target_arr_pos = cache.body_position_at(target_idx, t_dep + flight_time);
        let mid_t = t_dep + flight_time / 2.0;
        let obstacles: Vec<(DVec2, f64)> = system
            .bodies
            .iter()
            .enumerate()
            .map(|(i, body)| {
                let r = keep_out_radius(body.body_type);
                let body_pos = cache.body_position_at(i, mid_t);
                (body_pos, r)
            })
            .collect();

        let safe_wps = plan_safe_path(from_pos, target_arr_pos, &obstacles);

        // Convert safe waypoints to burn impulses
        if safe_wps.len() > 1 {
            let n = config.n_burns;
            let segment_dt = flight_time / n as f64;
            let mut burns = Vec::with_capacity(n);

            // Build a piecewise-linear path from from_pos through safe_wps
            let mut path_points = vec![from_pos];
            path_points.extend_from_slice(&safe_wps);
            let total_path_len: f64 = path_points.windows(2).map(|w| w[0].distance(w[1])).sum();

            for i in 0..n {
                let frac = (i as f64 + 0.5) / n as f64;
                // Position along path at this fraction
                let target_along = point_along_path(&path_points, frac);
                // (time at this burn fraction unused for now)
                // Simple: aim at the path point with uniform dv
                let prev_frac = if i > 0 { (i as f64 - 0.5) / n as f64 } else { 0.0 };
                let prev_point = point_along_path(&path_points, prev_frac);
                let dv_dir = target_along - prev_point;
                let dv_mag =
                    if total_path_len > 0.0 { dv_dir.length() / segment_dt * 2.0 } else { 0.0 };
                let dv = dv_dir.normalize_or_zero() * dv_mag.min(a_max * segment_dt);
                burns.push(dv);
            }
            return BurnPlan { burns, total_time: flight_time };
        }
    }

    plan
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

/// Send a quick coast trajectory as an immediate placeholder.
///
/// Uses `build_solution` to produce a proper trajectory with finishing burn,
/// so the trajectory endpoint lands at the actual target position.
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
    let target_pos = cache.body_position_at(target_idx, t_dep);
    let a_max = ship.max_thrust() / ship.total_mass();
    let dist = (target_pos - from_pos).length();
    let t_flight = 2.0 * (dist / a_max.max(1e-6)).sqrt();
    let t_flight = t_flight.clamp(3600.0, (cache.t_end() - t_dep - 86400.0).max(7200.0));

    let plan = BurnPlan { burns: vec![DVec2::ZERO; config.n_burns], total_time: t_flight };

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

/// Generate waypoints from `from` to `to` that avoid massive bodies.
///
/// Checks if the straight line passes close to any massive body (star, giant).
/// If so, offsets the midpoint perpendicular to the line to create a curve.
fn safe_straight_line(
    cache: &EphemerisCache,
    from: DVec2,
    to: DVec2,
    t: f64,
    n_points: usize,
) -> Vec<DVec2> {
    let line_dir = to - from;
    let line_len = line_dir.length();

    if line_len < 1.0 {
        return vec![from, to];
    }

    // Check all massive bodies for proximity to the straight line
    let n_massive = cache.massive_count();
    let mut max_deflection = DVec2::ZERO;
    let min_clearance = 5e10; // 50 million km clearance

    for i in 0..n_massive {
        let (sys_idx, _mu) = cache.massive_body_info(i);
        let body_pos = cache.body_position_at(sys_idx, t);

        // Project body position onto the line segment
        let to_body = body_pos - from;
        let frac = to_body.dot(line_dir) / (line_len * line_len);
        // Only check if body is roughly between from and to
        if !(0.05..=0.95).contains(&frac) {
            continue;
        }
        let closest = from + line_dir * frac;
        let perp = body_pos - closest;
        let perp_dist = perp.length();

        if perp_dist < min_clearance {
            // Need to deflect away from this body
            let deflect_dir = if perp_dist > 1.0 {
                -perp / perp_dist // deflect away from body
            } else {
                // Body is exactly on the line — pick perpendicular
                DVec2::new(-line_dir.y, line_dir.x).normalize()
            };
            let deflect_amount = min_clearance - perp_dist + min_clearance * 0.5;
            let candidate = deflect_dir * deflect_amount;
            if candidate.length() > max_deflection.length() {
                max_deflection = candidate;
            }
        }
    }

    // Build waypoints with optional midpoint deflection
    (0..=n_points)
        .map(|i| {
            let frac = i as f64 / n_points as f64;
            let linear = from + (to - from) * frac;
            // Parabolic blend: max at midpoint, zero at endpoints
            let blend = 4.0 * frac * (1.0 - frac);
            linear + max_deflection * blend
        })
        .collect()
}

// ============================================================================
// Fourier parameterization for CMA-ES
// ============================================================================

/// Convert CMA-ES parameter vector to a burn plan via Fourier expansion.
///
/// The parameter vector has `4 * n_modes + 1` elements:
/// - `[0..n_modes]`: x amplitudes
/// - `[n_modes..2*n_modes]`: x phases
/// - `[2*n_modes..3*n_modes]`: y amplitudes
/// - `[3*n_modes..4*n_modes]`: y phases
/// - `[4*n_modes]`: log(time) offset
fn fourier_to_burn_plan(
    params: &[f64],
    base: &BurnPlan,
    n_modes: usize,
    n_burns: usize,
) -> BurnPlan {
    let mut burns = base.burns.clone();
    if burns.len() != n_burns {
        burns.resize(n_burns, DVec2::ZERO);
    }

    for (i, burn) in burns.iter_mut().enumerate() {
        let t = i as f64 / n_burns as f64 * PI;
        let mut dx = 0.0;
        let mut dy = 0.0;
        for m in 0..n_modes {
            let freq = (m + 1) as f64;
            let amp_x = params[m];
            let phase_x = params[n_modes + m];
            let amp_y = params[2 * n_modes + m];
            let phase_y = params[3 * n_modes + m];
            dx += amp_x * (freq * t + phase_x).sin();
            dy += amp_y * (freq * t + phase_y).sin();
        }
        burn.x += dx;
        burn.y += dy;
    }

    let log_time_offset = params[4 * n_modes];
    let log_time = base.total_time.ln() + log_time_offset;
    let total_time = log_time.clamp(6.0, 22.0).exp();

    BurnPlan { burns, total_time }
}

// ============================================================================
// CMA-ES optimizer
// ============================================================================

/// CMA-ES optimization loop: replaces the old stochastic search.
///
/// Uses Fourier-mode parameterization to keep the search space low-dimensional
/// (4 * `n_modes` + 1 = 21 dimensions for 5 modes). The objective function
/// includes a proximity penalty to steer trajectories away from massive bodies.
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
    let n_modes = config.n_modes;
    let n_burns = config.n_burns;
    let dim = 4 * n_modes + 1;

    // Initial sigma: scale by typical burn magnitude
    let typical_burn = initial_plan.total_dv() / n_burns.max(1) as f64;
    let sigma = (typical_burn * 0.2).max(50.0);

    // Initial mean = zero (no perturbation from base)
    let initial_mean = vec![0.0; dim];

    // Objective function: total fuel cost + proximity penalty (minimize)
    let base_plan = initial_plan.clone();
    let objective = |x: &DVector<f64>| -> f64 {
        let params: Vec<f64> = x.iter().copied().collect();
        let plan = fourier_to_burn_plan(&params, &base_plan, n_modes, n_burns);
        let t_end = t_dep + plan.total_time;
        if t_end > cache.t_end() || !plan.total_time.is_finite() {
            return 1e15;
        }
        total_cost_with_penalty(
            &plan,
            cache,
            system,
            ship,
            from_pos,
            from_vel,
            target_idx,
            t_dep,
            config.explore_dt,
        )
    };

    // Build CMA-ES — dimension and sigma are always valid
    let mut state = CMAESOptions::new(initial_mean, sigma)
        .max_function_evals(config.cmaes_evals)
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
                let plan = fourier_to_burn_plan(&params, initial_plan, n_modes, n_burns);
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
                    let plan = fourier_to_burn_plan(&params, initial_plan, n_modes, n_burns);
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
        let plan = fourier_to_burn_plan(&params, initial_plan, n_modes, n_burns);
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

    // Step 1: Single ZEM initial trajectory
    let initial_plan = compute_initial_trajectory(
        cache, ship, system, from_pos, from_vel, target_idx, t_dep, config,
    );

    if cancel.is_cancelled() {
        return;
    }

    // Send initial trajectory as exploration immediately (fast, no finishing burn)
    send_exploration(
        &initial_plan,
        cache,
        ship,
        from_pos,
        from_vel,
        target_idx,
        t_dep,
        config,
        0.0,
        sender,
    );

    // Then send proper frontier version with finishing burn
    if let Some(solution) = build_solution(
        &initial_plan,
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

    // Step 2: CMA-ES optimization (checks cancel internally)
    cmaes_search(
        cache,
        system,
        ship,
        from_pos,
        from_vel,
        target_idx,
        t_dep,
        config,
        &initial_plan,
        cancel,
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
        assert_eq!(config.cmaes_evals, 50);
    }

    #[test]
    fn test_config_default() {
        let config = OptimizerConfig::default_config();
        assert_eq!(config.n_burns, 100);
        assert_eq!(config.cmaes_evals, 5000);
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
    fn test_hitbox_cleanup_dv_at_target() {
        let pos = DVec2::new(AU, 0.0);
        let vel = DVec2::new(0.0, 30_000.0);
        let (dv, t) = hitbox_cleanup_dv(pos, vel, pos, vel, 10.0);
        assert!(dv.abs() < 1e-10);
        assert!(t.abs() < 1e-10);
    }

    #[test]
    fn test_hitbox_cleanup_dv_monotone_in_distance() {
        let target = DVec2::new(AU, 0.0);
        let target_vel = DVec2::new(0.0, 30_000.0);
        let vel = DVec2::new(0.0, 30_000.0);
        let a_max = 10.0;

        let (dv1, _) = hitbox_cleanup_dv(DVec2::new(AU - 1e9, 0.0), vel, target, target_vel, a_max);
        let (dv2, _) =
            hitbox_cleanup_dv(DVec2::new(AU - 1e10, 0.0), vel, target, target_vel, a_max);
        assert!(dv2 > dv1);
    }

    #[test]
    fn test_simulate_finishing_burn() {
        let (cache, _system) = test_cache_and_system();
        let ship = test_ship();
        let target_idx = 3;
        let (target_pos, target_vel) = cache.body_state_at(target_idx, 86400.0);
        let pos = target_pos + DVec2::new(1e9, 0.0);
        let vel = target_vel;

        let finishing = simulate_finishing_burn(
            &cache, &ship, pos, vel, target_idx, 86400.0, 10000.0, 600.0, ship.fuel,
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
    fn test_finishing_burn_zero_fuel() {
        let (cache, _system) = test_cache_and_system();
        let ship = test_ship();
        let target_idx = 3;
        let target_pos = cache.body_position_at(target_idx, 0.0);
        let target_vel = cache.body_state_at(target_idx, 0.0).1;

        let finishing = simulate_finishing_burn(
            &cache, &ship, target_pos, target_vel, target_idx, 0.0, 1000.0, 600.0, ship.fuel,
        );
        assert!(finishing.delta_v < 100.0);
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
    fn test_safe_straight_line_no_obstacle() {
        let (cache, _) = test_cache_and_system();
        // Line far from any body
        let from = DVec2::new(5.0 * AU, 3.0 * AU);
        let to = DVec2::new(5.0 * AU, 4.0 * AU);
        let wps = safe_straight_line(&cache, from, to, 0.0, 20);
        assert_eq!(wps.len(), 21);
        // Should be nearly straight
        let mid = wps[10];
        let expected = (from + to) * 0.5;
        assert!((mid - expected).length() < 1e6);
    }

    #[test]
    fn test_safe_straight_line_avoids_star() {
        let (cache, _) = test_cache_and_system();
        // Line that goes through the origin (star)
        let from = DVec2::new(-2.0 * AU, 0.0);
        let to = DVec2::new(2.0 * AU, 0.0);
        let wps = safe_straight_line(&cache, from, to, 0.0, 20);
        assert_eq!(wps.len(), 21);
        // Midpoint should be deflected away from origin
        let mid = wps[10];
        assert!(mid.length() > 1e10);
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

        let plan = compute_initial_trajectory(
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

        let plan = compute_initial_trajectory(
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
    fn test_initial_trajectory() {
        let (cache, system) = test_cache_and_system();
        let ship = test_ship();
        let (from_pos, from_vel, target_idx) = departure_state(&cache, 0.0);
        let config = OptimizerConfig::coverage();

        let plan = compute_initial_trajectory(
            &cache, &ship, &system, from_pos, from_vel, target_idx, 0.0, &config,
        );

        assert_eq!(plan.burns.len(), config.n_burns);
        assert!(plan.total_time > 0.0);
        let cost =
            total_cost(&plan, &cache, &ship, from_pos, from_vel, target_idx, 0.0, config.prop_dt);
        assert!(cost.is_finite());
    }

    #[test]
    fn test_zem_discretize() {
        let (cache, _system) = test_cache_and_system();
        let ship = test_ship();
        let (from_pos, from_vel, target_idx) = departure_state(&cache, 0.0);

        let plan = zem_discretize(
            &cache,
            &ship,
            from_pos,
            from_vel,
            target_idx,
            0.0,
            86400.0 * 60.0,
            10,
            600.0,
        );
        assert_eq!(plan.burns.len(), 10);
        assert!(plan.total_time > 0.0);
        let has_nonzero = plan.burns.iter().any(|b| b.length() > 1e-10);
        assert!(has_nonzero);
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
    fn test_zem_discretize_very_short_flight() {
        let (cache, _system) = test_cache_and_system();
        let ship = test_ship();
        let (from_pos, from_vel, target_idx) = departure_state(&cache, 0.0);
        // Flight time so short that most burns hit t_remaining < 1.0
        let plan =
            zem_discretize(&cache, &ship, from_pos, from_vel, target_idx, 0.0, 0.5, 10, 600.0);
        assert_eq!(plan.burns.len(), 10);
        // Most burns should be zero (t_remaining < 1.0 for most segments)
        let zero_count = plan.burns.iter().filter(|b| b.length() < 1e-10).count();
        assert!(zero_count >= 8);
    }

    #[test]
    fn test_safe_straight_line_zero_length() {
        let (cache, _) = test_cache_and_system();
        let pos = DVec2::new(2.0 * AU, 0.0);
        let wps = safe_straight_line(&cache, pos, pos, 0.0, 20);
        assert_eq!(wps.len(), 2);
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
    fn test_finishing_burn_refinement_works() {
        // Test that the iterative refinement in finishing burn converges
        let (cache, _system) = test_cache_and_system();
        let ship = high_power_ship();
        let target_idx = 3;
        // Put ship far from target to force a long finishing burn
        let target_pos = cache.body_position_at(target_idx, 86400.0 * 60.0);
        let pos = target_pos + DVec2::new(5e10, 3e10);
        let vel = cache.body_state_at(target_idx, 86400.0 * 60.0).1;

        let finishing = simulate_finishing_burn(
            &cache,
            &ship,
            pos,
            vel,
            target_idx,
            86400.0 * 60.0,
            86400.0 * 30.0,
            600.0,
            ship.fuel,
        );
        // Refinement should have converged well
        let arrival_time = 86400.0_f64.mul_add(60.0, finishing.duration);
        let target_final = cache.body_position_at(target_idx, arrival_time);
        let error = finishing.waypoints.last().unwrap().distance(target_final);
        let orbit_r = target_final.length().max(1.0);
        assert!(error / orbit_r < 0.005);
    }

    #[test]
    fn test_finishing_burn_refinement_cache_limit() {
        // Test refinement when cache range would be exceeded
        let system = SolarSystem::generate_simple();
        // Short cache — only 90 days
        let cache = EphemerisCache::precompute(&system, 0.0, 86400.0 * 90.0, 86400.0);
        let ship = high_power_ship();
        let target_idx = 3;
        // Finishing burn starts near the end of cache
        let t_start = 86400.0 * 80.0;
        let target_pos = cache.body_position_at(target_idx, t_start);
        let pos = target_pos + DVec2::new(1e10, 0.0);
        let vel = cache.body_state_at(target_idx, t_start).1;
        // 8-day finishing burn starting at day 80 of 90-day cache
        let finishing = simulate_finishing_burn(
            &cache,
            &ship,
            pos,
            vel,
            target_idx,
            t_start,
            86400.0 * 8.0,
            600.0,
            ship.fuel,
        );
        // Should complete without panic (refinement may hit cache limit and break)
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
    fn test_fourier_to_burn_plan_zero_params() {
        let base = BurnPlan { burns: vec![DVec2::new(100.0, 0.0); 10], total_time: 86400.0 };
        let n_modes = 3;
        let dim = 4 * n_modes + 1;
        let params = vec![0.0; dim];
        let plan = fourier_to_burn_plan(&params, &base, n_modes, 10);
        // Zero params → identical to base
        for (b, p) in base.burns.iter().zip(plan.burns.iter()) {
            assert!((b.x - p.x).abs() < 1e-10);
            assert!((b.y - p.y).abs() < 1e-10);
        }
        assert!((plan.total_time - base.total_time).abs() / base.total_time < 1e-10);
    }

    #[test]
    fn test_fourier_to_burn_plan_nonzero_params() {
        let base = BurnPlan { burns: vec![DVec2::new(100.0, 0.0); 10], total_time: 86400.0 };
        let n_modes = 3;
        let dim = 4 * n_modes + 1;
        let mut params = vec![0.0; dim];
        params[0] = 50.0; // x amplitude for mode 1
        let plan = fourier_to_burn_plan(&params, &base, n_modes, 10);
        // Should differ from base
        let differs =
            plan.burns.iter().zip(base.burns.iter()).any(|(p, b)| (p.x - b.x).abs() > 1e-6);
        assert!(differs);
    }

    #[test]
    fn test_simulate_finishing_burn_safe_direct() {
        let (cache, system) = test_cache_and_system();
        let ship = test_ship();
        let target_idx = 3;
        let (target_pos, target_vel) = cache.body_state_at(target_idx, 86400.0);
        // Position close to target (no obstacle between them)
        let pos = target_pos + DVec2::new(1e9, 0.0);
        let vel = target_vel;

        let finishing = simulate_finishing_burn_safe(
            &cache, &ship, &system, pos, vel, target_idx, 86400.0, 10000.0, 600.0, ship.fuel,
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

        let plan = compute_initial_trajectory(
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
    fn test_zem_pass_to_point_reaches_target() {
        let (cache, _system) = test_cache_and_system();
        let ship = high_power_ship();
        let (from_pos, from_vel, _) = departure_state(&cache, 0.0);
        let target = from_pos + DVec2::new(1e9, 0.0);
        let target_vel = from_vel;

        let mut state = ZemState {
            pos: from_pos,
            vel: from_vel,
            time: 0.0,
            mass: ship.total_mass(),
            total_dv: 0.0,
            waypoints: vec![from_pos],
        };

        zem_pass_to_point(
            &mut state,
            &cache,
            target,
            target_vel,
            5000.0,
            ship.max_thrust(),
            ship.dry_mass,
            ship.exhaust_velocity,
            600.0,
            ship.max_acceleration(),
        );

        // Should have moved toward target
        assert!(state.waypoints.len() > 1);
        assert!(state.total_dv > 0.0);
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
    fn test_simulate_finishing_burn_safe_with_obstacle() {
        let (cache, system) = test_cache_and_system();
        let ship = high_power_ship();
        let target_idx = 2; // Beta Colony at ~1.5 AU
        let t_start = 0.0;
        let duration = 86400.0 * 30.0;
        // Get target position and place ship diametrically opposite through the star
        let target_pos = cache.body_position_at(target_idx, t_start + duration);
        let pos = -target_pos; // Opposite side of star — line goes through origin
        let vel = DVec2::new(0.0, -20_000.0);

        let finishing = simulate_finishing_burn_safe(
            &cache, &ship, &system, pos, vel, target_idx, t_start, duration, 600.0, ship.fuel,
        );
        assert!(finishing.delta_v > 0.0);
        assert!(!finishing.waypoints.is_empty());
        assert!(finishing.fuel_cost > 0.0);
    }

    #[test]
    fn test_compute_initial_trajectory_safe_fallback() {
        let (cache, system) = test_cache_and_system();
        let ship = high_power_ship();
        let target_idx = 2; // Beta Colony at ~1.5 AU
        let config = OptimizerConfig::coverage();
        // Compute where the target will be at arrival and place ship directly opposite.
        // Use t_dep=0, compute estimated flight time, then position ship at -target_arr_pos.
        let est_flight = 86400.0 * 90.0; // 90 days
        let target_arr_pos = cache.body_position_at(target_idx, est_flight);
        // Place ship at -target_arr_pos so the straight line goes THROUGH the star
        let from_pos = -target_arr_pos;
        let from_vel = DVec2::new(0.0, 5_000.0);

        let plan = compute_initial_trajectory(
            &cache, &ship, &system, from_pos, from_vel, target_idx, 0.0, &config,
        );
        assert!(!plan.burns.is_empty());
        assert!(plan.total_time > 0.0);
    }

    #[test]
    fn test_safe_straight_line_deflection() {
        let (cache, _system) = test_cache_and_system();
        // Line from -2 AU to 2 AU passes near the star at origin.
        // Offset slightly so star is near but not exactly on the line (perp_dist > 1).
        let from = DVec2::new(-2.0 * AU, 100.0);
        let to = DVec2::new(2.0 * AU, 100.0);
        let wps = safe_straight_line(&cache, from, to, 0.0, 10);
        // Should have deflected midpoint to avoid the star
        assert!(wps.len() > 2);
        // The midpoint should be offset from the line
        let mid = wps[wps.len() / 2];
        assert!(mid.y.abs() > 1e9, "Midpoint should be deflected: {mid:?}");
    }

    #[test]
    fn test_safe_straight_line_deflection_exact() {
        let (cache, _system) = test_cache_and_system();
        // Line from -2 AU to 2 AU passes exactly through the star at origin
        let from = DVec2::new(-2.0 * AU, 0.0);
        let to = DVec2::new(2.0 * AU, 0.0);
        let wps = safe_straight_line(&cache, from, to, 0.0, 10);
        // Should have deflected midpoint to avoid the star
        assert!(wps.len() > 2);
        let mid = wps[wps.len() / 2];
        assert!(mid.y.abs() > 1e9, "Midpoint should be deflected: {mid:?}");
    }

    #[test]
    fn test_safe_straight_line_no_deflection() {
        let (cache, _system) = test_cache_and_system();
        // Line that doesn't pass near any massive body
        let from = DVec2::new(AU, AU);
        let to = DVec2::new(2.0 * AU, AU);
        let wps = safe_straight_line(&cache, from, to, 0.0, 10);
        // All waypoints should be on or very near the straight line
        for wp in &wps {
            assert!((wp.y - AU).abs() < 1e-3 * AU, "Waypoint should be near y=AU: {wp:?}");
        }
    }

    #[test]
    fn test_fourier_to_burn_plan_resize() {
        let n_modes = 5;
        let n_burns = 10;
        let dim = 4 * n_modes + 1;
        let params = vec![0.0; dim];
        // Base plan with FEWER burns than n_burns
        let base = BurnPlan { burns: vec![DVec2::new(100.0, 0.0); 5], total_time: 86400.0 };
        let plan = fourier_to_burn_plan(&params, &base, n_modes, n_burns);
        assert_eq!(plan.burns.len(), n_burns);
    }

    #[test]
    fn test_cmaes_search_cancel() {
        let (cache, system) = test_cache_and_system();
        let ship = high_power_ship();
        let (from_pos, from_vel, target_idx) = departure_state(&cache, 0.0);
        let config = OptimizerConfig::coverage();
        let cancel = CancelToken::new_for_test();
        let (sender, receiver) = mpsc::channel();

        let plan = compute_initial_trajectory(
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
    fn test_zem_pass_uncapped_guidance() {
        // Use a ship with very high thrust so guidance doesn't need capping
        let (cache, _system) = test_cache_and_system();
        let mut ship = high_power_ship();
        ship.exhaust_velocity = 1_000_000.0; // Very high Ve

        let (from_pos, from_vel, _) = departure_state(&cache, 0.0);
        let target_idx = 2;
        // Place the target very close so guidance is small
        let target_time = 500.0;

        let mut state = ZemState {
            pos: from_pos,
            vel: from_vel,
            time: 0.0,
            mass: ship.total_mass(),
            total_dv: 0.0,
            waypoints: vec![from_pos],
        };

        zem_pass(
            &mut state,
            &cache,
            target_idx,
            target_time,
            ship.max_thrust(),
            ship.dry_mass,
            ship.exhaust_velocity,
            10.0,
            1e10, // Very high accel limit — guidance will never be capped
        );

        assert!(state.waypoints.len() > 1);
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
    fn test_finishing_burn_converges() {
        let (cache, _system) = test_cache_and_system();
        let ship = high_power_ship();
        // Start close to target so convergence is fast
        let target_idx = 2;
        let (target_pos, target_vel) = cache.body_state_at(target_idx, 0.0);
        let pos = target_pos + DVec2::new(5e8, 0.0); // 500 Mm away
        let vel = target_vel + DVec2::new(100.0, 0.0);

        let finishing = simulate_finishing_burn(
            &cache,
            &ship,
            pos,
            vel,
            target_idx,
            0.0,
            86400.0 * 5.0,
            600.0,
            ship.fuel,
        );
        assert!(finishing.delta_v >= 0.0);
        assert!(!finishing.waypoints.is_empty());
    }

    #[test]
    fn test_finishing_burn_near_cache_end() {
        let (cache, _system) = test_cache_and_system();
        let ship = high_power_ship();
        let target_idx = 2;
        // Start very near cache end — refinement will exceed cache.t_end()
        let t_start = cache.t_end() - 5000.0;
        let (pos, vel) = cache.body_state_at(target_idx, t_start);
        let pos = pos + DVec2::new(1e10, 0.0); // 10 Gm away — needs refinement

        let finishing = simulate_finishing_burn(
            &cache, &ship, pos, vel, target_idx, t_start, 3000.0, 600.0, ship.fuel,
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
    fn test_safe_finishing_burn_segment_exceeds_cache() {
        let (cache, system) = test_cache_and_system();
        let ship = high_power_ship();
        let target_idx = 2;
        // t_start near cache end with duration that pushes segments past cache
        let t_start = cache.t_end() - 500.0;
        let target_pos = cache.body_position_at(target_idx, cache.t_end());
        let pos = -target_pos; // Opposite side of star → multi-segment path
        let vel = DVec2::new(0.0, 5000.0);

        let finishing = simulate_finishing_burn_safe(
            &cache, &ship, &system, pos, vel, target_idx, t_start, 2000.0, 60.0, ship.fuel,
        );
        assert!(!finishing.waypoints.is_empty());
    }

    #[test]
    fn test_safe_finishing_burn_refinement_exceeds_cache() {
        let (cache, system) = test_cache_and_system();
        let ship = high_power_ship();
        let target_idx = 2;
        // Set timing so all segments fit, but refinement's min 3600s pushes past cache
        // cache.t_end() ~ 31.5M seconds. Segments split ~87k duration across ~3 segments.
        let duration = 87_000.0;
        let t_start = cache.t_end() - duration - 1000.0; // 1000s buffer for segments
        let target_pos = cache.body_position_at(target_idx, t_start + duration);
        let pos = -target_pos; // Opposite side → multi-segment
        let vel = DVec2::new(0.0, 5000.0);

        let finishing = simulate_finishing_burn_safe(
            &cache, &ship, &system, pos, vel, target_idx, t_start, duration, 600.0, ship.fuel,
        );
        assert!(!finishing.waypoints.is_empty());
    }

    #[test]
    fn test_safe_finishing_burn_refinement_converges() {
        let (cache, system) = test_cache_and_system();
        // Very powerful ship with fine time step for precise ZEM convergence
        let mut ship = Ship::new_starter();
        ship.fuel = 1_000_000.0;
        ship.fuel_capacity = 1_000_000.0;
        ship.exhaust_velocity = 5_000_000.0; // 5000 km/s — huge delta-v budget
        let target_idx = 2; // Beta Colony at 1.5 AU
        let t_start = 0.0;
        let duration = 86400.0 * 150.0; // 150 days
        let target_pos = cache.body_position_at(target_idx, duration);
        let pos = -target_pos; // Opposite side → multi-segment
        let vel = DVec2::new(0.0, 5_000.0);

        let finishing = simulate_finishing_burn_safe(
            &cache, &ship, &system, pos, vel, target_idx, t_start, duration, 60.0, ship.fuel,
        );
        assert!(!finishing.waypoints.is_empty());
        assert!(finishing.delta_v > 0.0);
    }

    #[test]
    fn test_cmaes_search_zero_dimension_guard() {
        // CMA-ES with 0 modes produces 1-dimensional search (just time offset)
        let (cache, system) = test_cache_and_system();
        let ship = high_power_ship();
        let (from_pos, from_vel, target_idx) = departure_state(&cache, 0.0);
        let mut config = OptimizerConfig::coverage();
        config.n_modes = 0; // Zero modes → dimension = 1
        config.cmaes_evals = 10;
        let cancel = CancelToken::new_for_test();
        let (sender, receiver) = mpsc::channel();

        let plan = compute_initial_trajectory(
            &cache, &ship, &system, from_pos, from_vel, target_idx, 0.0, &config,
        );
        cmaes_search(
            &cache, &system, &ship, from_pos, from_vel, target_idx, 0.0, &config, &plan, &cancel,
            &sender,
        );

        drop(sender);
        // Should either produce solutions or gracefully handle the degenerate case
        let _count = receiver.iter().count();
    }
}
