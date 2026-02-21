use std::f64::consts::PI;

use glam::DVec2;

use crate::orbit::{orbital_speed, propagate_kepler, stumpff_c, stumpff_s, G};
use crate::orrery::Orrery;
use crate::world::SolarSystem;

/// A burn marker on a trajectory: position and delta-v vector.
#[derive(Clone, Debug)]
pub struct BurnMarker {
    /// World position where the burn occurs.
    pub position: DVec2,
    /// Delta-v vector (direction and magnitude) of the burn.
    pub dv_vector: DVec2,
}

/// Generate uniformly-spaced time fractions for a single-leg trajectory.
fn uniform_time_fractions(count: usize) -> Vec<f64> {
    if count <= 1 {
        return vec![0.0; count];
    }
    let n = count - 1;
    (0..count).map(|i| i as f64 / n as f64).collect()
}

/// A physics-simulated trajectory. Waypoints are private and immutable —
/// they can only be created by simulating under real gravitational forces.
#[derive(Clone, Debug)]
pub struct Trajectory {
    waypoints: Vec<DVec2>,
    travel_time: f64,
    /// Cumulative time fraction (0.0..=1.0) for each waypoint.
    /// For single-leg trajectories these are uniformly spaced.
    /// For stitched trajectories they reflect actual per-leg timing.
    time_fractions: Vec<f64>,
}

impl Trajectory {
    /// Create a trajectory by integrating under full N-body gravity via an Orrery.
    ///
    /// The orrery is cloned internally so the caller's orrery is not advanced.
    pub fn simulate_orrery(
        orrery: &Orrery,
        pos: DVec2,
        vel: DVec2,
        travel_time: f64,
        samples: i32,
    ) -> Self {
        let (waypoints, _) = simulate_with_orrery(orrery, pos, vel, travel_time, samples);
        let time_fractions = uniform_time_fractions(waypoints.len());
        Self { waypoints, travel_time, time_fractions }
    }

    /// Join two trajectory legs, verifying position continuity at the junction.
    pub fn stitch(leg1: &Self, leg2: &Self) -> Self {
        debug_assert!(leg1.endpoint().distance(leg2.waypoints[0]) < 1e6);
        let total_time = leg1.travel_time + leg2.travel_time;
        let leg1_frac = leg1.travel_time / total_time;

        let mut waypoints = leg1.waypoints.clone();
        waypoints.extend_from_slice(&leg2.waypoints[1..]);

        // Build time fractions: leg1 occupies [0, leg1_frac], leg2 occupies [leg1_frac, 1.0]
        let mut time_fractions = Vec::with_capacity(waypoints.len());
        for &tf in &leg1.time_fractions {
            time_fractions.push(tf * leg1_frac);
        }
        // Skip the first waypoint of leg2 (overlaps with leg1's last)
        for &tf in &leg2.time_fractions[1..] {
            time_fractions.push(tf.mul_add(1.0 - leg1_frac, leg1_frac));
        }

        Self { waypoints, travel_time: total_time, time_fractions }
    }

    /// Read-only access to the waypoints for rendering.
    pub fn waypoints(&self) -> &[DVec2] {
        &self.waypoints
    }

    /// Total travel time for this trajectory.
    pub const fn travel_time(&self) -> f64 {
        self.travel_time
    }

    /// The final position of the trajectory.
    pub fn endpoint(&self) -> DVec2 {
        self.waypoints.last().copied().unwrap_or(DVec2::ZERO)
    }

    /// Number of waypoints in the trajectory.
    pub fn n_waypoints(&self) -> usize {
        self.waypoints.len()
    }

    /// Create a trajectory from raw waypoints.
    ///
    /// Used by the planner for placeholder trajectories before final simulation,
    /// and by test/screenshot code. Assumes uniform time spacing.
    pub fn from_waypoints(waypoints: Vec<DVec2>, travel_time: f64) -> Self {
        let time_fractions = uniform_time_fractions(waypoints.len());
        Self { waypoints, travel_time, time_fractions }
    }

    /// Interpolate ship position along a transfer at a given time fraction (0.0 to 1.0).
    ///
    /// Uses per-waypoint time fractions for correct interpolation of
    /// stitched multi-leg trajectories with non-uniform waypoint density.
    ///
    /// # Panics
    ///
    /// Panics if `time_fractions` contains NaN.
    pub fn position_at(&self, fraction: f64) -> DVec2 {
        if self.waypoints.is_empty() {
            return DVec2::ZERO;
        }
        if self.waypoints.len() == 1 || fraction <= 0.0 {
            return self.waypoints[0];
        }
        if fraction >= 1.0 {
            return *self.waypoints.last().unwrap();
        }
        // Binary search for the segment containing this time fraction
        let i = match self.time_fractions.binary_search_by(|tf| tf.partial_cmp(&fraction).unwrap())
        {
            Ok(exact) => return self.waypoints[exact],
            Err(insert) => insert.saturating_sub(1),
        };
        let i = i.min(self.waypoints.len() - 2);
        let t0 = self.time_fractions[i];
        let t1 = self.time_fractions[i + 1];
        let segment_frac = if (t1 - t0).abs() < 1e-15 { 0.0 } else { (fraction - t0) / (t1 - t0) };
        self.waypoints[i] + (self.waypoints[i + 1] - self.waypoints[i]) * segment_frac
    }
}

#[allow(missing_docs)]
#[derive(Clone, Debug)]
pub struct TransferOption {
    pub label: String,
    pub delta_v: f64,
    pub travel_time: f64,
    /// Time to wait before departure (0 = depart now).
    pub wait_time: f64,
    pub fuel_required: f64,
    pub affordable: bool,
    pub trajectory: Trajectory,
    /// Departure velocity from the Lambert solver (for verification).
    pub departure_vel: DVec2,
    /// Orbital velocity at departure (for verification).
    pub orbital_vel: DVec2,
    /// Target arrival position (where the body will be at arrival time).
    pub arrival_pos: DVec2,
    /// Flyby body indices for slingshot transfers, empty for direct.
    pub via_bodies: Vec<usize>,
    /// Burn markers (position + delta-v vector) for rendering.
    pub burns: Vec<BurnMarker>,
    /// Fuel consumed by each burn (kg), in same order as `burns`.
    /// Computed using Tsiolkovsky equation applied sequentially.
    pub fuel_per_burn: Vec<f64>,
    /// Time fraction (0.0–1.0) for each burn within the transfer.
    pub burn_fractions: Vec<f64>,
    /// Intermediate trajectories from Newton-Raphson departure correction.
    /// Each entry is the waypoints from one iteration step, showing
    /// convergence from the uncorrected Lambert trajectory to the final.
    /// Empty when no significant correction was needed.
    pub correction_steps: Vec<Vec<DVec2>>,
    /// Waypoints for the finishing burn arc (rendered in red).
    /// Empty for Lambert-based transfers that don't use a finishing burn.
    pub finishing_waypoints: Vec<DVec2>,
    /// Time fraction (0.0–1.0) where the finishing burn starts.
    /// 1.0 means no finishing burn (entire trajectory is main phase).
    pub finishing_burn_frac: f64,
}

/// Sort transfer options by fuel ascending and retain only Pareto-optimal
/// points (each successive option must have strictly shorter total time).
///
/// Used by both `porkchop_pipeline` and `merge_options` to maintain the
/// Pareto frontier invariant.
pub fn pareto_filter(options: &mut Vec<TransferOption>) {
    options.sort_by(|a, b| {
        a.fuel_required.partial_cmp(&b.fuel_required).unwrap_or(std::cmp::Ordering::Equal)
    });
    let mut best_time = f64::INFINITY;
    options.retain(|opt| {
        let t = opt.travel_time + opt.wait_time;
        if t < best_time {
            best_time = t;
            true
        } else {
            false
        }
    });
    for (i, opt) in options.iter_mut().enumerate() {
        opt.label = format!("Option {}", i + 1);
    }
    debug_assert!(options.windows(2).all(|w| {
        w[0].fuel_required <= w[1].fuel_required
            && (w[0].travel_time + w[0].wait_time) > (w[1].travel_time + w[1].wait_time)
    }));
}

/// Number of waypoint samples for trajectory rendering.
/// IAS15 internally uses adaptive stepping for accuracy; this only controls
/// how many points are recorded for display.
pub const NUM_SAMPLES: i32 = 500;
/// Maximum time between waypoint samples for slingshot trajectories (~6 days).
/// Ensures enough rendering resolution near the flyby.
pub const MAX_SAMPLE_DT: f64 = 5e5;

/// Propagate under star-only gravity analytically and return final velocity.
/// Used by the Lambert solver.
pub fn integrate_velocity(
    star_mass: f64,
    departure_pos: DVec2,
    departure_vel: DVec2,
    travel_time: f64,
) -> DVec2 {
    let (_, vel) = propagate_kepler(G * star_mass, departure_pos, departure_vel, travel_time);
    vel
}

/// Search over departure offsets and travel times to find the combination
/// with minimum departure delta-v.
///
/// Returns `(wait_time, travel_time)` — the wait before departure and the
/// travel duration. Uses analytical Kepler propagation for fast Lambert
/// solving. Only accepts solutions where the Lambert solver converges
/// (endpoint error < 5% of target distance).
pub fn find_min_energy_time(
    system: &SolarSystem,
    from_idx: usize,
    to_idx: usize,
    current_time: f64,
    star_mass: f64,
    hohmann_time: f64,
) -> (f64, f64) {
    let mut best_wait = 0.0_f64;
    let mut best_time = hohmann_time;
    let mut best_dv = f64::INFINITY;

    // Estimate destination's orbital period for departure offset range
    let r2 = system.approx_star_distance(to_idx).max(1.0);
    let dest_period = 2.0 * PI * (r2.powi(3) / (G * star_mass)).sqrt();

    // Search grid: 10 departure offsets x 10 travel times = 100 combinations
    let n_depart = 10;
    let n_travel = 10;
    for d in 0..n_depart {
        let wait = dest_period * f64::from(d) / f64::from(n_depart);
        let depart_time = current_time + wait;
        let dep_pos = system.body_position(from_idx, depart_time);
        let dep_orbital_vel = departure_velocity(system, from_idx, depart_time);

        for t_i in 0..n_travel {
            let frac = 1.9f64.mul_add(f64::from(t_i) / f64::from(n_travel - 1), 0.1);
            let t = hohmann_time * frac;
            let arrival_pos = system.body_position(to_idx, depart_time + t);
            let (dep_vel, _) =
                solve_lambert_full(star_mass, dep_pos, arrival_pos, t, dep_orbital_vel);

            // Verify convergence via analytical Kepler propagation
            let endpoint = integrate_endpoint(star_mass, dep_pos, dep_vel, t);
            let error_frac = endpoint.distance(arrival_pos) / arrival_pos.length();
            if error_frac > 0.05 {
                continue;
            }

            let dv = (dep_vel - dep_orbital_vel).length();
            if dv < best_dv {
                best_dv = dv;
                best_wait = wait;
                best_time = t;
            }
        }
    }
    (best_wait, best_time)
}

/// Compute escape delta-v for a moon (to leave its parent's gravity well).
pub fn escape_delta_v(system: &SolarSystem, body_idx: usize) -> f64 {
    let body = &system.bodies[body_idx];
    if let Some(parent_idx) = body.parent {
        let parent = &system.bodies[parent_idx];
        // Only add escape dv for moons (parent is a planet, not the star)
        if parent.parent.is_some() {
            if let Some(orbit) = &body.orbit {
                let v_orbital =
                    orbital_speed(parent.mass, orbit.semi_major_axis, orbit.semi_major_axis);
                let v_escape = v_orbital * std::f64::consts::SQRT_2;
                return v_escape - v_orbital;
            }
        }
    }
    0.0
}

/// Compute the orbital velocity of a body around the star at a given time.
pub fn departure_velocity(system: &SolarSystem, body_idx: usize, time: f64) -> DVec2 {
    let body = &system.bodies[body_idx];
    let (star_child_idx, _) = star_orbiting_ancestor(system, body_idx);
    let star_child = &system.bodies[star_child_idx];
    star_child.orbit.as_ref().map_or_else(
        || {
            body.orbit
                .as_ref()
                .map_or(DVec2::ZERO, |o| o.velocity_at_time(time, system.parent_mass(body_idx)))
        },
        |orbit| orbit.velocity_at_time(time, system.star_mass),
    )
}

/// Find the ancestor that directly orbits the star (index 0).
pub fn star_orbiting_ancestor(
    system: &SolarSystem,
    body_idx: usize,
) -> (usize, &crate::world::Body) {
    let body = &system.bodies[body_idx];
    match body.parent {
        Some(0) | None => (body_idx, body),
        Some(parent_idx) => star_orbiting_ancestor(system, parent_idx),
    }
}

/// Prograde direction (perpendicular to radial, counterclockwise).
/// Uses the velocity direction if available, otherwise derives from position.
pub fn prograde_direction(pos: DVec2, vel: DVec2) -> DVec2 {
    if vel.length_squared() > 1e-12 {
        vel.normalize()
    } else {
        let r = pos.length();
        if r > 1e-6 {
            DVec2::new(-pos.y, pos.x) / r
        } else {
            DVec2::X
        }
    }
}

/// Time of flight for a given z parameter in the universal variable Lambert formulation.
#[allow(clippy::many_single_char_names)]
fn lambert_tof(z: f64, r1: f64, r2: f64, a_coeff: f64, sqrt_mu: f64) -> f64 {
    let c = stumpff_c(z);
    let s = stumpff_s(z);
    let sqrt_c = c.sqrt();
    let y = r1 + r2 + a_coeff * (z.mul_add(s, -1.0)) / sqrt_c;
    if y < 0.0 {
        return f64::INFINITY;
    }
    let x = (y / c).sqrt();
    (x * x * x).mul_add(s, a_coeff * y.sqrt()) / sqrt_mu
}

/// Analytical Lambert solver using the universal variable method.
///
/// Solves for the transfer orbit connecting `r1_vec` to `r2_vec` in time `dt`
/// under gravity parameter `mu`. Uses Stumpff functions with bisection-Newton
/// iteration on the z-parameter. Each iteration is O(1) — no orbit propagation.
///
/// `short_way`: if true, transfer angle < π; if false, > π.
#[allow(clippy::while_float, clippy::many_single_char_names)]
fn lambert_uv(
    mu: f64,
    r1_vec: DVec2,
    r2_vec: DVec2,
    dt: f64,
    short_way: bool,
) -> Option<(DVec2, DVec2)> {
    let r1 = r1_vec.length();
    let r2 = r2_vec.length();
    if r1 < 1e-6 || r2 < 1e-6 || dt <= 0.0 || mu <= 0.0 {
        return None;
    }
    let cos_dnu = (r1_vec.dot(r2_vec) / (r1 * r2)).clamp(-1.0, 1.0);
    if (1.0 + cos_dnu).abs() < 1e-10 {
        return None;
    }
    let cross_z = r1_vec.x.mul_add(r2_vec.y, -(r1_vec.y * r2_vec.x));
    let dm = if (cross_z >= 0.0) == short_way { 1.0 } else { -1.0 };
    let a_coeff = dm * (r1 * r2 * (1.0 + cos_dnu)).sqrt();
    let sqrt_mu = mu.sqrt();
    let z_up = 4.0 * PI * PI * 0.99;
    let t_zero = lambert_tof(0.0, r1, r2, a_coeff, sqrt_mu);
    let (mut z_lo, mut z_hi, mut z) = if !t_zero.is_finite() || dt < t_zero {
        let mut lo = -2.0;
        while lo > -1e6 {
            let t = lambert_tof(lo, r1, r2, a_coeff, sqrt_mu);
            if t.is_finite() && t < dt {
                break;
            }
            lo *= 2.0;
        }
        (lo, 0.0, lo * 0.5)
    } else {
        (0.0, z_up, z_up * 0.5)
    };
    for _ in 0..60 {
        let t = lambert_tof(z, r1, r2, a_coeff, sqrt_mu);
        if !t.is_finite() {
            z = (z + z_lo) * 0.5;
            continue;
        }
        let err = t - dt;
        if (err / dt.max(1.0)).abs() < 1e-10 {
            break;
        }
        if err > 0.0 {
            z_hi = z;
        } else {
            z_lo = z;
        }
        let h = z.abs().mul_add(1e-7, 1e-7);
        let t_plus = lambert_tof(z + h, r1, r2, a_coeff, sqrt_mu);
        let dt_dz = (t_plus - t) / h;
        let z_newton = if dt_dz.abs() > 1e-30 { z - err / dt_dz } else { f64::NAN };
        z = if z_newton.is_finite() && z_newton > z_lo && z_newton < z_hi {
            z_newton
        } else {
            (z_lo + z_hi) * 0.5
        };
    }
    let c = stumpff_c(z);
    let s = stumpff_s(z);
    let y = r1 + r2 + a_coeff * (z.mul_add(s, -1.0)) / c.sqrt();
    (y >= 0.0).then_some(())?;
    let f = 1.0 - y / r1;
    let g = a_coeff * (y / mu).sqrt();
    (g.abs() >= 1e-30).then_some(())?;
    let g_dot = 1.0 - y / r2;
    let v1 = (r2_vec - r1_vec * f) / g;
    let v2 = (r2_vec * g_dot - r1_vec) / g;
    Some((v1, v2))
}

/// Fast Lambert solver using the analytical UV method.
///
/// Returns `(departure_vel, arrival_vel)` or `None` if the UV solver
/// doesn't converge. ~10× faster than [`solve_lambert`] but may select
/// a different transfer branch for some geometries.
///
/// Used in Phase 2 sampling for quick delta-v estimation and Pareto
/// filtering. Phase 5 trajectory propagation uses [`solve_lambert`]
/// (shooting method) for branch-consistent results.
pub fn solve_lambert_fast(
    star_mass: f64,
    from_pos: DVec2,
    to_pos: DVec2,
    travel_time: f64,
) -> Option<(DVec2, DVec2)> {
    let mu = G * star_mass;
    // Try both branches, verify with Kepler propagation
    let candidates = [
        lambert_uv(mu, from_pos, to_pos, travel_time, true),
        lambert_uv(mu, from_pos, to_pos, travel_time, false),
    ];
    let tol = to_pos.length() * 0.01;
    let mut best: Option<(DVec2, DVec2, f64)> = None;
    for sol in candidates.into_iter().flatten() {
        let end = integrate_endpoint(star_mass, from_pos, sol.0, travel_time);
        let err = end.distance(to_pos);
        if err < tol {
            let better = best.map_or(true, |(_, _, prev)| err < prev);
            if better {
                best = Some((sol.0, sol.1, err));
            }
        }
    }
    best.map(|(dep, arr, _)| (dep, arr))
}

/// Solve Lambert's problem: find departure velocity from `from_pos` that arrives
/// at `to_pos` after `travel_time` under the star's gravity.
///
/// Uses analytical Kepler propagation for fast Newton-Raphson convergence.
/// Tries multiple initial guesses (prograde, aim-toward-target, blends) and
/// picks the converging solution with the lowest endpoint error.
pub fn solve_lambert(
    star_mass: f64,
    from_pos: DVec2,
    to_pos: DVec2,
    travel_time: f64,
    orbital_vel: DVec2,
) -> DVec2 {
    let r1 = from_pos.length();
    let r2 = to_pos.length();
    let a_guess = (r1 + r2) / 2.0;
    let speed = orbital_speed(star_mass, r1, a_guess);
    let speed_hi = orbital_speed(star_mass, r1, r1.max(r2));

    let prograde = prograde_direction(from_pos, orbital_vel);
    let aim = (to_pos - from_pos).normalize_or_zero();

    let mut best_vel = prograde * speed;
    let mut best_error = f64::INFINITY;

    // Multiple initial guesses to avoid local minima and wrong branches
    let guesses = [
        prograde * speed,
        (prograde + aim).normalize_or_zero() * speed,
        aim * speed,
        prograde * speed_hi,
        (prograde + aim).normalize_or_zero() * speed_hi,
    ];

    for guess in guesses {
        let vel = newton_lambert(star_mass, from_pos, to_pos, travel_time, guess);
        let end = integrate_endpoint(star_mass, from_pos, vel, travel_time);
        let err = end.distance(to_pos);
        if err < best_error {
            best_error = err;
            best_vel = vel;
        }
    }

    best_vel
}

/// Solve Lambert's problem returning both departure and arrival velocities.
///
/// Uses the same multi-guess shooting method as [`solve_lambert`], then
/// computes the arrival velocity via Kepler propagation.
pub fn solve_lambert_full(
    star_mass: f64,
    from_pos: DVec2,
    to_pos: DVec2,
    travel_time: f64,
    orbital_vel: DVec2,
) -> (DVec2, DVec2) {
    let mu = G * star_mass;
    let dep = solve_lambert(star_mass, from_pos, to_pos, travel_time, orbital_vel);
    let (_, arr) = propagate_kepler(mu, from_pos, dep, travel_time);
    (dep, arr)
}

/// Single Newton-Raphson Lambert iteration from an initial velocity guess.
/// Returns the best velocity found (may not fully converge).
///
/// Legacy shooting-method solver — kept for tests that verify convergence
/// properties. Production code uses [`solve_lambert`] (universal variable).
pub fn newton_lambert(
    star_mass: f64,
    from_pos: DVec2,
    to_pos: DVec2,
    travel_time: f64,
    initial_vel: DVec2,
) -> DVec2 {
    let mut vel = initial_vel;
    let mut prev_error = f64::INFINITY;

    for _ in 0..30 {
        let end = integrate_endpoint(star_mass, from_pos, vel, travel_time);
        let error = end - to_pos;
        let err_len = error.length();

        if err_len < 1e6 {
            break;
        }

        if err_len > prev_error * 2.0 {
            break;
        }
        prev_error = err_len;

        // Numerical Jacobian
        let h = vel.length() * 1e-7;
        let end_x = integrate_endpoint(star_mass, from_pos, vel + DVec2::new(h, 0.0), travel_time);
        let end_y = integrate_endpoint(star_mass, from_pos, vel + DVec2::new(0.0, h), travel_time);
        let j11 = (end_x.x - end.x) / h;
        let j12 = (end_y.x - end.x) / h;
        let j21 = (end_x.y - end.y) / h;
        let j22 = (end_y.y - end.y) / h;
        let det = j11.mul_add(j22, -(j12 * j21));
        if det.abs() < 1e-30 {
            break;
        }

        let dvx = j22.mul_add(error.x, -(j12 * error.y)) / det;
        let dvy = j11.mul_add(error.y, -(j21 * error.x)) / det;

        // Damped Newton step: limit step size to half the current speed
        let dv_mag = dvx.hypot(dvy);
        let max_step = vel.length() * 0.5;
        let scale = if dv_mag > max_step { max_step / dv_mag } else { 1.0 };
        vel.x -= dvx * scale;
        vel.y -= dvy * scale;
    }
    vel
}

/// Propagate under star-only gravity analytically and return final position.
/// Used by the Lambert solver.
pub fn integrate_endpoint(
    star_mass: f64,
    departure_pos: DVec2,
    departure_vel: DVec2,
    travel_time: f64,
) -> DVec2 {
    let (pos, _) = propagate_kepler(G * star_mass, departure_pos, departure_vel, travel_time);
    pos
}

/// Propagate a transfer trajectory under star-only gravity analytically.
///
/// # WARNING — TEST ONLY
///
/// This uses analytical Kepler propagation (NOT REBOUND). It exists ONLY
/// for unit tests that verify analytical propagation properties. Production
/// code MUST use [`simulate_with_orrery`] for all trajectory generation.
/// If you find yourself calling this from non-test code, you are violating
/// the physics invariant. Stop and use REBOUND simulation instead.
pub fn simulate_transfer(
    star_mass: f64,
    departure_pos: DVec2,
    departure_vel: DVec2,
    travel_time: f64,
) -> Vec<DVec2> {
    let mu = G * star_mass;
    let samples = NUM_SAMPLES;
    let dt = travel_time / f64::from(samples);
    let mut waypoints = Vec::with_capacity(samples as usize + 1);
    let mut pos = departure_pos;
    let mut vel = departure_vel;
    waypoints.push(pos);

    for _ in 0..samples {
        let (p, v) = propagate_kepler(mu, pos, vel, dt);
        pos = p;
        vel = v;
        waypoints.push(pos);
    }
    waypoints
}

/// Simulate under N-body gravity and return only the endpoint plus the
/// target body's position at arrival.
///
/// Uses orrery gravity with Velocity Verlet integration for speed.
/// Called many times by Newton-Raphson correction, so must be fast.
pub fn simulate_endpoint_nbody(
    orrery: &Orrery,
    pos: DVec2,
    vel: DVec2,
    travel_time: f64,
    samples: i32,
    target_body: usize,
) -> (DVec2, DVec2) {
    let dt = travel_time / f64::from(samples);
    let mut orrery = orrery.clone();
    let mut cur_pos = pos;
    let mut cur_vel = vel;
    for _ in 0..samples {
        // Split Velocity Verlet
        let accel = orrery.gravity_at(cur_pos);
        cur_vel += accel * (dt * 0.5);
        cur_pos += cur_vel * dt;
        orrery.step(dt);
        let accel_new = orrery.gravity_at(cur_pos);
        cur_vel += accel_new * (dt * 0.5);
    }
    (cur_pos, orrery.body_position(target_body))
}

/// Correct a departure velocity for N-body effects using Newton-Raphson.
///
/// Takes a star-only Lambert departure velocity and refines it so that the
/// ship arrives at the destination body under full N-body gravity. Uses
/// the given `samples` as the integration step count (matching trajectory
/// rendering resolution for consistency and performance).
pub fn correct_departure_for_nbody(
    orrery: &Orrery,
    from_pos: DVec2,
    to_idx: usize,
    initial_vel: DVec2,
    travel_time: f64,
    samples: i32,
) -> DVec2 {
    let mut vel = initial_vel;
    let mut prev_error = f64::INFINITY;

    for _ in 0..20 {
        let (ship_end, dest_pos) =
            simulate_endpoint_nbody(orrery, from_pos, vel, travel_time, samples, to_idx);
        let error = ship_end - dest_pos;
        let err_len = error.length();

        if err_len < 1e6 || err_len > prev_error * 2.0 {
            break;
        }
        prev_error = err_len;

        // Numerical Jacobian (2 extra simulations per iteration)
        let h = vel.length() * 1e-7;
        let (end_x, _) = simulate_endpoint_nbody(
            orrery,
            from_pos,
            vel + DVec2::new(h, 0.0),
            travel_time,
            samples,
            to_idx,
        );
        let (end_y, _) = simulate_endpoint_nbody(
            orrery,
            from_pos,
            vel + DVec2::new(0.0, h),
            travel_time,
            samples,
            to_idx,
        );

        let j11 = (end_x.x - ship_end.x) / h;
        let j12 = (end_y.x - ship_end.x) / h;
        let j21 = (end_x.y - ship_end.y) / h;
        let j22 = (end_y.y - ship_end.y) / h;
        let det = j11.mul_add(j22, -(j12 * j21));
        if det.abs() < 1e-30 {
            break;
        }

        let dvx = j22.mul_add(error.x, -(j12 * error.y)) / det;
        let dvy = j11.mul_add(error.y, -(j21 * error.x)) / det;

        // Damped Newton step
        let dv_mag = dvx.hypot(dvy);
        let max_step = vel.length() * 0.5;
        let scale = if dv_mag > max_step { max_step / dv_mag } else { 1.0 };
        vel.x -= dvx * scale;
        vel.y -= dvy * scale;
    }
    vel
}

/// Offset a position from any body to avoid REBOUND close-encounter slowdown.
///
/// The ship often departs from a body's exact position. A zero-distance
/// encounter would cause IAS15 to use microsecond timesteps. We offset by
/// 10 Mm (~1.6 Earth radii) in the velocity direction. At AU scales this
/// is ~7e-5 relative error — completely negligible for interplanetary
/// trajectories.
fn offset_from_bodies(pos: DVec2, vel: DVec2) -> DVec2 {
    let dir = if vel.length_squared() > 1e-12 { vel.normalize() } else { DVec2::X };
    pos + dir * 1e7
}

/// Simulate a trajectory under full N-body gravity via an Orrery.
///
/// The ship is a massless REBOUND test particle integrated alongside all
/// significant bodies via IAS15 adaptive stepping. Returns
/// `(waypoints, final_velocity)`.
///
/// The orrery is cloned internally so the caller's orrery is not advanced.
pub fn simulate_with_orrery(
    orrery: &Orrery,
    pos: DVec2,
    vel: DVec2,
    travel_time: f64,
    samples: i32,
) -> (Vec<DVec2>, DVec2) {
    let start_pos = offset_from_bodies(pos, vel);
    let (mut sim, ship_idx) = orrery.sim_with_test_particle(start_pos, vel);
    let t0 = sim.time();
    let dt = travel_time / f64::from(samples);
    let mut waypoints = Vec::with_capacity(samples as usize + 1);
    waypoints.push(pos);

    for i in 1..=samples {
        sim.integrate(f64::from(i).mul_add(dt, t0));
        sim.move_to_heliocentric();
        waypoints.push(sim.particle_position(ship_idx));
    }
    (waypoints, sim.particle_velocity(ship_idx))
}

/// Compute a Lambert (two-body) reference trajectory using all available fuel.
///
/// Sweeps travel times to find the fastest transfer where total delta-v
/// (departure + arrival burns) fits within `max_dv`. Returns the N-body
/// propagated waypoints and travel time, or empty if no solution fits.
///
/// Display-only — does not participate in route planning or transfer selection.
#[allow(clippy::too_many_arguments)]
pub fn compute_lambert_reference(
    star_mass: f64,
    from_pos: DVec2,
    from_vel: DVec2,
    to_idx: usize,
    t_dep: f64,
    max_dv: f64,
    cache: &crate::ephemeris::EphemerisCache,
    prop_dt: f64,
) -> (Vec<DVec2>, f64) {
    use crate::orbit::G;

    // Target orbital radius for Hohmann estimate
    let to_pos = cache.body_position_at(to_idx, t_dep);
    let r_target = to_pos.length().max(1.0);
    let r_from = from_pos.length().max(1.0);
    let a_hohmann = (r_from + r_target) / 2.0;
    let hohmann_time = PI * (a_hohmann.powi(3) / (G * star_mass)).sqrt();

    // Sweep 200 travel times from a short minimum up to 3× Hohmann
    let t_min = hohmann_time * 0.05;
    let t_max = hohmann_time * 3.0;
    let n_sweep = 200;
    let mut best_travel_time: Option<f64> = None;
    let mut best_dep_vel = DVec2::ZERO;

    for i in 0..n_sweep {
        let frac = f64::from(i) / f64::from(n_sweep - 1);
        let travel_time = frac.mul_add(t_max - t_min, t_min);
        let t_arr = t_dep + travel_time;
        let target_pos = cache.body_position_at(to_idx, t_arr);
        let (_, target_vel) = cache.body_state_at(to_idx, t_arr);

        let Some((v_dep, v_arr)) = solve_lambert_fast(star_mass, from_pos, target_pos, travel_time)
        else {
            continue;
        };

        let dv_dep = (v_dep - from_vel).length();
        let dv_arr = (v_arr - target_vel).length();
        let total_dv = dv_dep + dv_arr;

        if total_dv <= max_dv {
            match best_travel_time {
                Some(prev) if travel_time >= prev => {}
                _ => {
                    best_travel_time = Some(travel_time);
                    best_dep_vel = v_dep;
                }
            }
            // Found the shortest — since we sweep from short to long, break
            break;
        }
    }

    let Some(travel_time) = best_travel_time else {
        return (vec![], 0.0);
    };

    // Propagate with N-body gravity via the cache (departure burn as impulse)
    let dv_vector = best_dep_vel - from_vel;
    let burn = (t_dep, dv_vector);
    let t_end = t_dep + travel_time;
    let (_, _, waypoints) =
        cache.propagate_with_burns(from_pos, from_vel, &[burn], t_dep, t_end, prop_dt);

    (waypoints, travel_time)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::orbit::AU;

    #[test]
    fn test_uniform_time_fractions() {
        assert_eq!(uniform_time_fractions(0), Vec::<f64>::new());
        assert_eq!(uniform_time_fractions(1), vec![0.0]);
        let tf3 = uniform_time_fractions(3);
        assert_eq!(tf3.len(), 3);
        assert!((tf3[0]).abs() < 1e-15);
        assert!((tf3[1] - 0.5).abs() < 1e-15);
        assert!((tf3[2] - 1.0).abs() < 1e-15);
    }

    #[test]
    fn test_position_at() {
        let traj = Trajectory::from_waypoints(
            vec![DVec2::new(0.0, 0.0), DVec2::new(1.0, 0.0), DVec2::new(2.0, 0.0)],
            1.0,
        );
        let mid = traj.position_at(0.5);
        assert!((mid.x - 1.0).abs() < 0.01);
        let start = traj.position_at(0.0);
        assert!(start.x.abs() < 0.01);
        let end = traj.position_at(1.0);
        assert!((end.x - 2.0).abs() < 0.01);
    }

    #[test]
    fn test_position_at_empty() {
        let traj = Trajectory::from_waypoints(vec![], 0.0);
        assert_eq!(traj.position_at(0.5), DVec2::ZERO);
    }

    #[test]
    fn test_position_at_single() {
        let traj = Trajectory::from_waypoints(vec![DVec2::new(5.0, 3.0)], 1.0);
        let pos = traj.position_at(0.5);
        assert_eq!(pos, DVec2::new(5.0, 3.0));
    }

    /// Helper: set up a Hohmann-like circular departure for simulation tests.
    fn hohmann_departure(r1: f64, r2: f64) -> (DVec2, DVec2) {
        let star_mass = 1.989e30;
        let pos = DVec2::new(r1, 0.0);
        let a_t = (r1 + r2) / 2.0;
        let speed = orbital_speed(star_mass, r1, a_t);
        let vel = DVec2::new(0.0, speed);
        (pos, vel)
    }

    #[test]
    fn test_simulate_count() {
        let (pos, vel) = hohmann_departure(AU, 2.0 * AU);
        let travel_time = 1e7;
        let waypoints = simulate_transfer(1.989e30, pos, vel, travel_time);
        assert_eq!(waypoints.len(), NUM_SAMPLES as usize + 1);
    }

    #[test]
    fn test_simulate_departure_at_r1() {
        let r1 = AU;
        let (pos, vel) = hohmann_departure(r1, 2.0 * AU);
        let waypoints = simulate_transfer(1.989e30, pos, vel, 1e7);
        assert!((waypoints[0].length() - r1).abs() / r1 < 0.01);
    }

    #[test]
    fn test_simulate_hohmann_outward_arrival() {
        let r1 = AU;
        let r2 = 2.0 * AU;
        let star_mass = 1.989e30;
        let a_t = (r1 + r2) / 2.0;
        let travel_time = PI * (a_t.powi(3) / (G * star_mass)).sqrt();
        let (pos, vel) = hohmann_departure(r1, r2);
        let waypoints = simulate_transfer(star_mass, pos, vel, travel_time);
        let last = waypoints.last().unwrap();
        assert!((last.length() - r2).abs() / r2 < 0.02);
    }

    #[test]
    fn test_simulate_hohmann_inward_arrival() {
        let r1 = 2.0 * AU;
        let r2 = AU;
        let star_mass = 1.989e30;
        let a_t = (r1 + r2) / 2.0;
        let travel_time = PI * (a_t.powi(3) / (G * star_mass)).sqrt();
        let pos = DVec2::new(r1, 0.0);
        let speed = orbital_speed(star_mass, r1, a_t);
        let vel = DVec2::new(0.0, speed);
        let waypoints = simulate_transfer(star_mass, pos, vel, travel_time);
        let last = waypoints.last().unwrap();
        assert!((last.length() - r2).abs() / r2 < 0.02);
    }

    #[test]
    fn test_simulate_stays_in_bounds_outward() {
        let r1 = AU;
        let r2 = 2.0 * AU;
        let star_mass = 1.989e30;
        let a_t = (r1 + r2) / 2.0;
        let travel_time = PI * (a_t.powi(3) / (G * star_mass)).sqrt();
        let (pos, vel) = hohmann_departure(r1, r2);
        let waypoints = simulate_transfer(star_mass, pos, vel, travel_time);
        for wp in &waypoints {
            let r = wp.length();
            assert!(r >= r1 * 0.98);
            assert!(r <= r2 * 1.02);
        }
    }

    #[test]
    fn test_simulate_sweeps_roughly_pi() {
        let r1 = AU;
        let r2 = 2.0 * AU;
        let star_mass = 1.989e30;
        let a_t = (r1 + r2) / 2.0;
        let travel_time = PI * (a_t.powi(3) / (G * star_mass)).sqrt();
        let (pos, vel) = hohmann_departure(r1, r2);
        let waypoints = simulate_transfer(star_mass, pos, vel, travel_time);
        let first = &waypoints[0];
        let last = waypoints.last().unwrap();
        let dep_angle = first.y.atan2(first.x);
        let arr_angle = last.y.atan2(last.x);
        let sweep = (arr_angle - dep_angle).rem_euclid(2.0 * PI);
        assert!((sweep - PI).abs() < 0.1);
    }

    #[test]
    fn test_simulate_circular_stays_constant() {
        let r = AU;
        let star_mass = 1.989e30;
        let pos = DVec2::new(r, 0.0);
        let speed = orbital_speed(star_mass, r, r);
        let vel = DVec2::new(0.0, speed);
        let period = 2.0 * PI * (r.powi(3) / (G * star_mass)).sqrt();
        let waypoints = simulate_transfer(star_mass, pos, vel, period);
        for wp in &waypoints {
            assert!((wp.length() - r).abs() / r < 0.01);
        }
    }

    #[test]
    fn test_prograde_from_velocity() {
        let pos = DVec2::new(AU, 0.0);
        let vel = DVec2::new(0.0, 30_000.0);
        let dir = prograde_direction(pos, vel);
        assert!((dir.y - 1.0).abs() < 0.01);
    }

    #[test]
    fn test_prograde_zero_velocity() {
        let pos = DVec2::new(AU, 0.0);
        let vel = DVec2::ZERO;
        let dir = prograde_direction(pos, vel);
        assert!((dir.y - 1.0).abs() < 0.01);
    }

    #[test]
    fn test_prograde_zero_position_and_velocity() {
        let dir = prograde_direction(DVec2::ZERO, DVec2::ZERO);
        assert!((dir.x - 1.0).abs() < 0.01);
    }

    #[test]
    fn test_lambert_solver_reaches_target() {
        let star_mass = 1.989e30;
        let from_pos = DVec2::new(AU, 0.0);
        let to_pos = DVec2::new(0.0, 1.5 * AU);
        let r1 = from_pos.length();
        let r2 = to_pos.length();
        let a_t = (r1 + r2) / 2.0;
        let travel_time = PI * (a_t.powi(3) / (G * star_mass)).sqrt() * 0.6;
        let orbital_vel = DVec2::new(0.0, orbital_speed(star_mass, r1, r1));
        let dep_vel = solve_lambert(star_mass, from_pos, to_pos, travel_time, orbital_vel);
        let endpoint = integrate_endpoint(star_mass, from_pos, dep_vel, travel_time);
        let error = endpoint.distance(to_pos) / AU;
        assert!(error < 0.01);
    }

    #[test]
    fn test_lambert_solver_inward() {
        let star_mass = 1.989e30;
        let from_pos = DVec2::new(0.0, 2.0 * AU);
        let to_pos = DVec2::new(-AU, 0.0);
        let r1 = from_pos.length();
        let r2 = to_pos.length();
        let a_t = (r1 + r2) / 2.0;
        let travel_time = PI * (a_t.powi(3) / (G * star_mass)).sqrt() * 0.8;
        let orbital_vel = DVec2::new(-orbital_speed(star_mass, r1, r1), 0.0);
        let dep_vel = solve_lambert(star_mass, from_pos, to_pos, travel_time, orbital_vel);
        let endpoint = integrate_endpoint(star_mass, from_pos, dep_vel, travel_time);
        let error = endpoint.distance(to_pos) / AU;
        assert!(error < 0.01);
    }

    #[test]
    fn test_integrate_endpoint_matches_simulate() {
        let star_mass = 1.989e30;
        let (pos, vel) = hohmann_departure(AU, 2.0 * AU);
        let time = 1e7;
        let endpoint = integrate_endpoint(star_mass, pos, vel, time);
        let waypoints = simulate_transfer(star_mass, pos, vel, time);
        let last = *waypoints.last().unwrap();
        assert!((endpoint - last).length() < 1.0);
    }

    #[test]
    fn test_newton_lambert_singular_jacobian() {
        let star_mass = 1.989e30;
        let from_pos = DVec2::new(AU, 0.0);
        let to_pos = DVec2::new(-AU, 0.0);
        let initial_vel = DVec2::new(1e-20, 1e-20);
        let result = newton_lambert(star_mass, from_pos, to_pos, 1e7, initial_vel);
        assert!(result.x.is_finite());
        assert!(result.y.is_finite());
    }

    #[test]
    fn test_integrate_velocity_circular() {
        let star_mass = 1.989e30;
        let r = AU;
        let pos = DVec2::new(r, 0.0);
        let speed = orbital_speed(star_mass, r, r);
        let vel = DVec2::new(0.0, speed);
        let period = 2.0 * PI * (r.powi(3) / (G * star_mass)).sqrt();
        let final_vel = integrate_velocity(star_mass, pos, vel, period);
        assert!((final_vel.length() - speed).abs() / speed < 0.01);
    }

    #[test]
    fn test_integrate_velocity_consistent_with_endpoint() {
        let star_mass = 1.989e30;
        let dep_pos = DVec2::new(AU, 0.0);
        let circ_speed = (G * star_mass / AU).sqrt();
        let dep_vel = DVec2::new(0.0, circ_speed * 1.1);
        let travel_time = 1e6;
        let endpoint = integrate_endpoint(star_mass, dep_pos, dep_vel, travel_time);
        let final_vel = integrate_velocity(star_mass, dep_pos, dep_vel, travel_time);
        assert!(endpoint.distance(dep_pos) > 1e8);
        assert!(final_vel.length() > 0.0);
        let speed_ratio = final_vel.length() / dep_vel.length();
        assert!(speed_ratio > 0.5 && speed_ratio < 2.0);
    }

    #[test]
    fn test_integrate_velocity_elliptical() {
        let star_mass = 1.989e30;
        let dep_pos = DVec2::new(AU * 0.8, 0.0);
        let circ_speed = (G * star_mass / (AU * 0.8)).sqrt();
        let dep_vel = DVec2::new(0.0, circ_speed * 1.3);
        let travel_time = 5e6;
        let final_vel = integrate_velocity(star_mass, dep_pos, dep_vel, travel_time);
        assert!(final_vel.length() > 0.0);
        assert!(!final_vel.x.is_nan());
        assert!(!final_vel.y.is_nan());
    }

    #[test]
    fn test_escape_delta_v_star_is_zero() {
        let system = SolarSystem::generate_simple();
        let dv = escape_delta_v(&system, 0);
        assert!(dv.abs() < f64::EPSILON);
    }

    #[test]
    fn test_escape_delta_v_planet_is_zero() {
        let system = SolarSystem::generate_simple();
        let dv = escape_delta_v(&system, 1);
        assert!(dv.abs() < f64::EPSILON);
    }

    #[test]
    fn test_star_orbiting_ancestor_for_planet() {
        let system = SolarSystem::generate_simple();
        let (idx, body) = star_orbiting_ancestor(&system, 1);
        assert_eq!(idx, 1);
        assert_eq!(body.name, "Alpha Station");
    }

    #[test]
    fn test_departure_velocity_at_nonzero_time() {
        let system = SolarSystem::generate_simple();
        let period = system.bodies[1].orbit.as_ref().unwrap().period;
        let vel_t0 = departure_velocity(&system, 1, 0.0);
        let vel_t_half = departure_velocity(&system, 1, period / 2.0);
        assert!(vel_t0.distance(vel_t_half) > 0.0);
        let speed_ratio = vel_t_half.length() / vel_t0.length();
        assert!(speed_ratio > 0.9 && speed_ratio < 1.1);
    }

    #[test]
    fn test_departure_velocity_perpendicular_to_position() {
        let system = SolarSystem::generate_simple();
        let pos = system.body_position(1, 0.0);
        let vel = departure_velocity(&system, 1, 0.0);
        let dot = pos.normalize().dot(vel.normalize());
        assert!(dot.abs() < 0.1);
    }

    #[test]
    fn test_prograde_direction_perpendicular() {
        let system = SolarSystem::generate_simple();
        let pos = system.body_position(1, 0.0);
        let vel = departure_velocity(&system, 1, 0.0);
        let prograde = prograde_direction(pos, vel);
        assert!((prograde.length() - 1.0).abs() < 1e-10);
        let dot = pos.normalize().dot(prograde);
        assert!(dot.abs() < 0.1);
    }

    #[test]
    fn test_position_at_endpoints() {
        let traj = Trajectory::from_waypoints(
            vec![DVec2::new(0.0, 0.0), DVec2::new(AU, 0.5 * AU), DVec2::new(2.0 * AU, 0.0)],
            1.0,
        );
        let start = traj.position_at(0.0);
        let end = traj.position_at(1.0);
        assert!(start.distance(DVec2::new(0.0, 0.0)) < 1.0);
        assert!(end.distance(DVec2::new(2.0 * AU, 0.0)) < 1.0);
    }

    #[test]
    fn test_position_at_midpoint() {
        let traj = Trajectory::from_waypoints(vec![DVec2::new(0.0, 0.0), DVec2::new(AU, 0.0)], 1.0);
        let mid = traj.position_at(0.5);
        assert!((mid.x - AU / 2.0).abs() < 1.0);
        assert!(mid.y.abs() < 1.0);
    }

    #[test]
    fn test_position_at_empty_waypoints() {
        let traj = Trajectory::from_waypoints(vec![], 0.0);
        let result = traj.position_at(0.5);
        assert!(result.x.abs() < f64::EPSILON);
        assert!(result.y.abs() < f64::EPSILON);
    }

    #[test]
    fn test_position_at_single_waypoint() {
        let traj = Trajectory::from_waypoints(vec![DVec2::new(AU, AU)], 1.0);
        let at_zero = traj.position_at(0.0);
        let at_half = traj.position_at(0.5);
        let at_one = traj.position_at(1.0);
        assert!((at_zero.x - AU).abs() < 1.0);
        assert!((at_half.x - AU).abs() < 1.0);
        assert!((at_one.x - AU).abs() < 1.0);
    }

    #[test]
    fn test_position_at_negative_fraction() {
        let traj = Trajectory::from_waypoints(vec![DVec2::new(0.0, 0.0), DVec2::new(AU, 0.0)], 1.0);
        let result = traj.position_at(-0.5);
        assert!(result.distance(DVec2::new(0.0, 0.0)) < 1.0);
    }

    #[test]
    fn test_position_at_fraction_above_one() {
        let traj = Trajectory::from_waypoints(vec![DVec2::new(0.0, 0.0), DVec2::new(AU, 0.0)], 1.0);
        let result = traj.position_at(1.5);
        assert!(result.distance(DVec2::new(AU, 0.0)) < 1.0);
    }

    #[test]
    fn test_stitch_time_fractions_correct() {
        // Leg 1: 3 waypoints over 100s (50s/wp)
        let leg1 = Trajectory::from_waypoints(
            vec![DVec2::new(0.0, 0.0), DVec2::new(1.0, 0.0), DVec2::new(2.0, 0.0)],
            100.0,
        );
        // Leg 2: 5 waypoints over 400s (100s/wp) — different density
        let leg2 = Trajectory::from_waypoints(
            vec![
                DVec2::new(2.0, 0.0),
                DVec2::new(3.0, 0.0),
                DVec2::new(4.0, 0.0),
                DVec2::new(5.0, 0.0),
                DVec2::new(6.0, 0.0),
            ],
            400.0,
        );
        let stitched = Trajectory::stitch(&leg1, &leg2);
        assert_eq!(stitched.waypoints.len(), 7); // 3 + 5 - 1
        assert!((stitched.travel_time - 500.0).abs() < 1e-10);

        // At fraction = 100/500 = 0.2 (end of leg 1), ship should be at waypoint 2 (x=2.0)
        let at_leg1_end = stitched.position_at(0.2);
        assert!((at_leg1_end.x - 2.0).abs() < 0.01);

        // At fraction 0.5 (halfway through total = 250s), ship should be in leg 2.
        // 250s = 100s leg1 + 150s into leg2. Leg 2 is 400s for 4 segments.
        // 150/400 = 0.375 of leg 2 → waypoint 2 + 0.375*4 = 2 + 1.5 → x = 3.5
        let at_half = stitched.position_at(0.5);
        assert!((at_half.x - 3.5).abs() < 0.01);

        // Without time fractions (old uniform), fraction 0.5 would give
        // waypoint 3.0 (x=4.0), which is wrong.
    }

    #[test]
    fn test_prograde_direction_zero_velocity() {
        let pos = DVec2::new(AU, 0.0);
        let vel = DVec2::new(0.0, 0.0);
        let dir = prograde_direction(pos, vel);
        assert!(dir.x.abs() < 0.01);
        assert!((dir.y - 1.0).abs() < 0.01);
    }

    #[test]
    fn test_prograde_direction_zero_position_and_velocity() {
        let pos = DVec2::new(0.0, 0.0);
        let vel = DVec2::new(0.0, 0.0);
        let dir = prograde_direction(pos, vel);
        assert!((dir.x - 1.0).abs() < f64::EPSILON);
        assert!(dir.y.abs() < f64::EPSILON);
    }

    #[test]
    fn test_escape_delta_v_for_star_body() {
        let system = SolarSystem::generate_simple();
        let dv = escape_delta_v(&system, 0);
        assert!(dv.abs() < f64::EPSILON);
    }

    #[test]
    fn test_trajectory_endpoint_matches_last() {
        let traj = Trajectory::from_waypoints(
            vec![DVec2::new(1.0, 2.0), DVec2::new(3.0, 4.0), DVec2::new(5.0, 6.0)],
            1.0,
        );
        assert_eq!(traj.endpoint(), DVec2::new(5.0, 6.0));
    }

    #[test]
    fn test_trajectory_endpoint_empty() {
        let traj = Trajectory::from_waypoints(vec![], 0.0);
        assert_eq!(traj.endpoint(), DVec2::ZERO);
    }

    #[test]
    fn test_trajectory_n_waypoints() {
        let traj = Trajectory::from_waypoints(
            vec![DVec2::new(1.0, 2.0), DVec2::new(3.0, 4.0), DVec2::new(5.0, 6.0)],
            1.0,
        );
        assert_eq!(traj.n_waypoints(), 3);
        let empty = Trajectory::from_waypoints(vec![], 0.0);
        assert_eq!(empty.n_waypoints(), 0);
    }

    #[test]
    fn test_verlet_energy_conservation_circular() {
        let star_mass = 1.989e30;
        let r = AU;
        let v = (G * star_mass / r).sqrt();
        let pos = DVec2::new(r, 0.0);
        let vel = DVec2::new(0.0, v);
        let period = 2.0 * std::f64::consts::PI * (r.powi(3) / (G * star_mass)).sqrt();
        let waypoints = simulate_transfer(star_mass, pos, vel, period);
        let e_start = v.powi(2) / 2.0 - G * star_mass / r;
        let final_pos = *waypoints.last().unwrap();
        let r_end = final_pos.length();
        let dt = period / f64::from(NUM_SAMPLES);
        let prev_pos = waypoints[waypoints.len() - 2];
        let v_end = (final_pos - prev_pos).length() / dt;
        let e_end = v_end.powi(2) / 2.0 - G * star_mass / r_end;
        let rel_drift = (e_end - e_start).abs() / e_start.abs();
        assert!(rel_drift < 0.01);
    }

    #[test]
    fn test_verlet_circular_returns_to_start() {
        let star_mass = 1.989e30;
        let r = AU;
        let v = (G * star_mass / r).sqrt();
        let pos = DVec2::new(r, 0.0);
        let vel = DVec2::new(0.0, v);
        let period = 2.0 * std::f64::consts::PI * (r.powi(3) / (G * star_mass)).sqrt();
        let waypoints = simulate_transfer(star_mass, pos, vel, period);
        let final_pos = *waypoints.last().unwrap();
        let drift = pos.distance(final_pos);
        assert!(drift / r < 0.01);
    }

    #[test]
    fn test_verlet_elliptical_energy_conservation() {
        let star_mass = 1.989e30;
        let r = AU;
        let v_circ = (G * star_mass / r).sqrt();
        let v = v_circ * 1.2;
        let pos = DVec2::new(r, 0.0);
        let vel = DVec2::new(0.0, v);
        let energy = v.powi(2) / 2.0 - G * star_mass / r;
        let a = -G * star_mass / (2.0 * energy);
        let period = 2.0 * std::f64::consts::PI * (a.powi(3) / (G * star_mass)).sqrt();
        let waypoints = simulate_transfer(star_mass, pos, vel, period);
        let mid_idx = NUM_SAMPLES as usize / 2;
        let mid = waypoints[mid_idx];
        let r_mid = mid.length();
        let dt = period / f64::from(NUM_SAMPLES);
        let v_mid = (waypoints[mid_idx + 1] - waypoints[mid_idx - 1]).length() / (2.0 * dt);
        let e_mid = v_mid.powi(2) / 2.0 - G * star_mass / r_mid;
        let rel_drift = (e_mid - energy).abs() / energy.abs();
        assert!(rel_drift < 0.02);
    }

    #[test]
    fn test_lambert_small_transfer_angle() {
        let star_mass = 1.989e30;
        let r = AU;
        let from_pos = DVec2::new(r, 0.0);
        let angle = 5.0_f64.to_radians();
        let to_pos = DVec2::new(r * angle.cos(), r * angle.sin());
        let a_transfer = r;
        let hohmann_time = std::f64::consts::PI * (a_transfer.powi(3) / (G * star_mass)).sqrt();
        let travel_time = hohmann_time * 0.1;
        let v_circ = (G * star_mass / r).sqrt();
        let orbital_vel = DVec2::new(0.0, v_circ);
        let dep_vel = solve_lambert(star_mass, from_pos, to_pos, travel_time, orbital_vel);
        let endpoint = integrate_endpoint(star_mass, from_pos, dep_vel, travel_time);
        let error = endpoint.distance(to_pos);
        assert!(error < r * 0.1);
    }

    #[test]
    fn test_lambert_nearly_opposite_positions() {
        let star_mass = 1.989e30;
        let r1 = AU;
        let r2 = 2.0 * AU;
        let from_pos = DVec2::new(r1, 0.0);
        let angle = 175.0_f64.to_radians();
        let to_pos = DVec2::new(r2 * angle.cos(), r2 * angle.sin());
        let a_transfer = (r1 + r2) / 2.0;
        let hohmann_time = std::f64::consts::PI * (a_transfer.powi(3) / (G * star_mass)).sqrt();
        let v_circ = (G * star_mass / r1).sqrt();
        let orbital_vel = DVec2::new(0.0, v_circ);
        let dep_vel = solve_lambert(star_mass, from_pos, to_pos, hohmann_time, orbital_vel);
        let endpoint = integrate_endpoint(star_mass, from_pos, dep_vel, hohmann_time);
        let error = endpoint.distance(to_pos);
        let tol = r2 * 0.1;
        assert!(error < tol);
    }

    #[test]
    fn test_burn_marker_clone_debug() {
        let marker = BurnMarker { position: DVec2::new(1.0, 2.0), dv_vector: DVec2::new(3.0, 4.0) };
        let cloned = marker.clone();
        assert_eq!(cloned.position, marker.position);
        let debug = format!("{marker:?}");
        assert!(debug.contains("BurnMarker"));
    }

    #[test]
    fn test_simulate_orrery_creates_trajectory() {
        let system = SolarSystem::generate_simple();
        let orrery = Orrery::new(&system, 0.0);
        let pos = DVec2::new(AU, 0.0);
        let vel = DVec2::new(0.0, 30_000.0);
        let traj = Trajectory::simulate_orrery(&orrery, pos, vel, 86_400.0, 100);
        assert!(traj.waypoints().len() > 1);
        assert!((traj.travel_time() - 86_400.0).abs() < 1.0);
    }

    #[test]
    fn test_departure_velocity_star_returns_zero() {
        let system = SolarSystem::generate_simple();
        let vel = departure_velocity(&system, 0, 0.0);
        assert!(vel.length() < 1.0);
    }

    #[test]
    fn test_correct_departure_singular_jacobian() {
        let system = SolarSystem::generate_simple();
        let orrery = Orrery::new(&system, 0.0);
        let pos = DVec2::new(AU, 0.0);
        let vel = DVec2::new(0.0, 30_000.0);
        // Very short travel time makes Jacobian singular (perturbation has no effect)
        let result = correct_departure_for_nbody(&orrery, pos, 2, vel, 0.001, 1);
        assert!(result.length().is_finite());
    }

    #[test]
    fn test_nbody_correction_newton_iterations() {
        // Use a velocity close to the Hohmann transfer but offset, so the
        // Newton iteration body executes (error > 1e6 but converging).
        let system = SolarSystem::generate_simple();
        let orrery = Orrery::new(&system, 0.0);
        let from_pos = orrery.body_position(1);
        let orbital_vel = departure_velocity(&system, 1, 0.0);
        // 20% too fast — close enough to converge, far enough to need correction
        let vel = orbital_vel * 1.2;
        let corrected = correct_departure_for_nbody(&orrery, from_pos, 2, vel, 5e6, NUM_SAMPLES);
        assert!(corrected.x.is_finite());
        assert!((corrected - vel).length() > 1.0);
    }

    #[test]
    fn test_lambert_uv_degenerate_inputs() {
        let mu = G * 1.989e30;
        // Zero position → None
        assert!(lambert_uv(mu, DVec2::ZERO, DVec2::new(AU, 0.0), 86400.0, true).is_none());
        // Negative dt → None
        assert!(lambert_uv(mu, DVec2::new(AU, 0.0), DVec2::new(0.0, AU), -1.0, true).is_none());
        // Anti-parallel positions (cos_dnu ≈ -1) → None
        let r = DVec2::new(AU, 0.0);
        assert!(lambert_uv(mu, r, -r, 86400.0 * 365.0, true).is_none());
    }

    #[test]
    fn test_escape_delta_v_moon() {
        let system = SolarSystem::generate_test_system();
        // Body 2 is a Moon orbiting Rocky (body 1) which orbits Star (body 0)
        let dv = escape_delta_v(&system, 2);
        assert!(dv > 0.0);
    }

    #[test]
    fn test_star_orbiting_ancestor_moon() {
        let system = SolarSystem::generate_test_system();
        // Body 2 (Moon) → parent is body 1 (Rocky) → parent is body 0 (Star)
        let (ancestor, _) = star_orbiting_ancestor(&system, 2);
        assert_eq!(ancestor, 1);
    }

    #[test]
    fn pareto_filter_removes_dominated() {
        let mk = |fuel: f64, travel: f64, wait: f64| TransferOption {
            label: String::new(),
            delta_v: 100.0,
            fuel_required: fuel,
            travel_time: travel,
            wait_time: wait,
            affordable: true,
            trajectory: Trajectory::from_waypoints(vec![DVec2::ZERO], 1.0),
            departure_vel: DVec2::ZERO,
            orbital_vel: DVec2::ZERO,
            arrival_pos: DVec2::ZERO,
            via_bodies: vec![],
            burns: vec![],
            fuel_per_burn: vec![],
            burn_fractions: vec![],
            correction_steps: vec![],
            finishing_waypoints: vec![],
            finishing_burn_frac: 1.0,
        };
        // opt1: cheap + slow, opt2: medium + fast, opt3: dominated by opt2
        let mut opts = vec![mk(50.0, 1000.0, 0.0), mk(80.0, 500.0, 0.0), mk(90.0, 600.0, 0.0)];
        pareto_filter(&mut opts);
        assert_eq!(opts.len(), 2);
        assert!(opts[0].fuel_required < opts[1].fuel_required);
        assert_eq!(opts[0].label, "Option 1");
        assert_eq!(opts[1].label, "Option 2");
    }

    #[test]
    fn test_compute_lambert_reference_returns_waypoints() {
        use crate::ephemeris::EphemerisCache;
        use crate::ship::Ship;

        let system = SolarSystem::generate_simple();
        let ship = Ship::new_starter();
        let max_dv = ship.max_delta_v();
        let t_dep = 0.0;
        let from_idx = 1;
        let to_idx = 2;

        // Need cache covering enough time for the transfer
        let t_horizon = 86_400.0 * 365.0 * 3.0;
        let cache = EphemerisCache::precompute(&system, 0.0, t_horizon, 3600.0);

        let from_pos = cache.body_position_at(from_idx, t_dep);
        let (_, from_vel) = cache.body_state_at(from_idx, t_dep);

        let (waypoints, travel_time) = compute_lambert_reference(
            system.star_mass,
            from_pos,
            from_vel,
            to_idx,
            t_dep,
            max_dv,
            &cache,
            3600.0,
        );

        assert!(!waypoints.is_empty(), "should find a Lambert reference trajectory");
        assert!(travel_time > 0.0);
        // Travel time should be reasonable (between 1 day and 3 years)
        assert!(travel_time > 86_400.0);
        assert!(travel_time < 86_400.0 * 365.0 * 3.0);
    }

    #[test]
    fn test_compute_lambert_reference_zero_dv_returns_empty() {
        use crate::ephemeris::EphemerisCache;

        let system = SolarSystem::generate_simple();
        let t_dep = 0.0;
        let to_idx = 2;

        let t_horizon = 86_400.0 * 365.0 * 3.0;
        let cache = EphemerisCache::precompute(&system, 0.0, t_horizon, 3600.0);

        let from_pos = cache.body_position_at(1, t_dep);
        let (_, from_vel) = cache.body_state_at(1, t_dep);

        let (waypoints, travel_time) = compute_lambert_reference(
            system.star_mass,
            from_pos,
            from_vel,
            to_idx,
            t_dep,
            0.0, // zero delta-v budget
            &cache,
            3600.0,
        );

        assert!(waypoints.is_empty());
        assert!((travel_time).abs() < f64::EPSILON);
    }
}
