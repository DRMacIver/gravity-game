use glam::DVec2;

use crate::hermite::HermiteSamples;
use crate::orbit::G;
use crate::orrery::{is_significant, Orrery, MIN_BODY_DISTANCE};
use crate::ship::Ship;
use crate::world::SolarSystem;

/// Precomputed ephemeris cache for fast position/velocity lookup.
///
/// Massive bodies are integrated via REBOUND and stored as cubic Hermite
/// splines. Small bodies are integrated as test particles in the massive
/// body gravity field. The gravity function uses only ephemeris lookups,
/// making it a pure function of `(position, time)` with no simulation state.
#[derive(Clone, Debug)]
pub struct EphemerisCache {
    /// Hermite splines for each massive body, indexed by their position
    /// in the significant-body list (same order as REBOUND particles).
    massive: Vec<BodyEphemeris>,
    /// Hermite splines for each small (passive) body.
    small: Vec<BodyEphemeris>,
    /// Maps system body index -> `(is_massive, internal_index)`.
    index_map: Vec<(bool, usize)>,
    /// Start of the cached time range.
    t_start: f64,
    /// End of the cached time range.
    t_end: f64,
}

/// Ephemeris for a single body.
#[derive(Clone, Debug)]
struct BodyEphemeris {
    /// System body index.
    system_idx: usize,
    /// Gravitational parameter GM (only meaningful for massive bodies).
    mu: f64,
    /// Hermite interpolation samples.
    samples: HermiteSamples,
}

/// Interpolate a position along a polyline at fraction `frac` (0..1).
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
    *points.last().unwrap()
}

impl EphemerisCache {
    /// Build an ephemeris cache from pre-existing timeline spline data.
    ///
    /// Instead of running a fresh REBOUND integration, this constructor
    /// re-uses the Hermite splines already computed by `WorldTimeline`.
    /// Positions are identical by construction — same bytes, no re-integration.
    pub fn from_timeline_data(
        system: &SolarSystem,
        splines: Vec<(usize, f64, HermiteSamples)>,
    ) -> Self {
        let n_bodies = system.bodies.len();
        let mut index_map = vec![(false, 0_usize); n_bodies];
        let mut massive = Vec::with_capacity(splines.len());

        let (mut t_start, mut t_end) = (0.0, 0.0);

        for (sys_idx, mu, samples) in splines {
            let idx = massive.len();
            index_map[sys_idx] = (true, idx);
            if idx == 0 {
                t_start = samples.t_start();
                t_end = samples.t_end();
            } else {
                t_start = t_start.min(samples.t_start());
                t_end = t_end.max(samples.t_end());
            }
            massive.push(BodyEphemeris { system_idx: sys_idx, mu, samples });
        }

        Self { massive, small: Vec::new(), index_map, t_start, t_end }
    }

    /// Precompute ephemerides for all bodies in the system.
    ///
    /// 1. Massive bodies: REBOUND N-body integration at `dt` intervals.
    /// 2. Small bodies: Velocity Verlet as test particles in the massive
    ///    body gravity field.
    ///
    /// The `dt` parameter controls sampling density (60s recommended).
    pub fn precompute(system: &SolarSystem, t_start: f64, t_end: f64, dt: f64) -> Self {
        let mut cache = Self::precompute_massive(system, t_start, t_end, dt);
        cache.precompute_small_bodies(system, t_start, t_end, dt);
        cache
    }

    /// Precompute ephemerides for massive bodies only (no small body integration).
    ///
    /// Useful for the planner where `compute_gravity()` is the only ephemeris
    /// feature needed. Body positions for small bodies should use
    /// `SolarSystem::body_position()` instead of `body_position_at()`.
    pub fn precompute_gravity_only(
        system: &SolarSystem,
        t_start: f64,
        t_end: f64,
        dt: f64,
    ) -> Self {
        Self::precompute_massive(system, t_start, t_end, dt)
    }

    /// Phase 1: Integrate massive bodies via REBOUND and store as Hermite splines.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss, clippy::while_float)]
    fn precompute_massive(system: &SolarSystem, t_start: f64, t_end: f64, dt: f64) -> Self {
        let mut orrery = Orrery::new(system, t_start);
        let n_bodies = system.bodies.len();

        // Identify massive bodies
        let mut massive = Vec::new();
        let mut index_map = vec![(false, 0_usize); n_bodies];

        for (i, body) in system.bodies.iter().enumerate() {
            if is_significant(body.body_type, body.parent) {
                let idx = massive.len();
                index_map[i] = (true, idx);
                massive.push(BodyEphemeris {
                    system_idx: i,
                    mu: G * body.mass,
                    samples: HermiteSamples::new(vec![]),
                });
            }
        }

        // Collect samples via REBOUND integration
        let n_steps = ((t_end - t_start) / dt).ceil() as usize + 1;
        let mut all_samples: Vec<Vec<(f64, DVec2, DVec2)>> =
            massive.iter().map(|_| Vec::with_capacity(n_steps)).collect();

        // Record initial state
        Self::record_massive_state(&orrery, &index_map, &massive, &mut all_samples);

        // Step and record
        let mut t = t_start;
        while t < dt.mul_add(-0.5, t_end) {
            let step = dt.min(t_end - t);
            orrery.step(step);
            t = orrery.time();
            Self::record_massive_state(&orrery, &index_map, &massive, &mut all_samples);
        }

        // Build Hermite splines
        for (i, body) in massive.iter_mut().enumerate() {
            body.samples = HermiteSamples::new(all_samples[i].clone());
        }

        Self { massive, small: Vec::new(), index_map, t_start, t_end }
    }

    /// Record current positions and velocities of massive bodies from the orrery.
    fn record_massive_state(
        orrery: &Orrery,
        index_map: &[(bool, usize)],
        massive: &[BodyEphemeris],
        all_samples: &mut [Vec<(f64, DVec2, DVec2)>],
    ) {
        let t = orrery.time();
        for (internal_idx, body) in massive.iter().enumerate() {
            let pos = orrery.body_position(body.system_idx);
            // Estimate velocity via central difference from REBOUND sim
            // For the star, velocity is zero (heliocentric frame)
            let vel = if body.system_idx == 0 {
                DVec2::ZERO
            } else {
                // Use the orrery's REBOUND sim velocity
                Self::estimate_velocity(orrery, index_map, body.system_idx)
            };
            all_samples[internal_idx].push((t, pos, vel));
        }
    }

    /// Get velocity from the REBOUND simulation for a significant body.
    fn estimate_velocity(orrery: &Orrery, index_map: &[(bool, usize)], sys_idx: usize) -> DVec2 {
        let (is_sig, internal) = index_map[sys_idx];
        if is_sig {
            orrery.particle_velocity(internal)
        } else {
            DVec2::ZERO
        }
    }

    /// Phase 2: Integrate small (passive) bodies as test particles.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss, clippy::while_float)]
    fn precompute_small_bodies(&mut self, system: &SolarSystem, t_start: f64, t_end: f64, dt: f64) {
        for (i, body) in system.bodies.iter().enumerate() {
            if is_significant(body.body_type, body.parent) {
                continue;
            }
            let pos = system.body_position(i, t_start);
            let vel = body
                .orbit
                .as_ref()
                .map_or(DVec2::ZERO, |o| o.velocity_at_time(t_start, system.parent_mass(i)));

            // If the body orbits a planet (not the star), add parent position
            let parent_idx = body.parent.unwrap_or(0);
            let (parent_pos, parent_vel) = if parent_idx != 0 {
                let pp = self.body_state_at(parent_idx, t_start);
                (pp.0, pp.1)
            } else {
                (DVec2::ZERO, DVec2::ZERO)
            };

            let mut cur_pos = parent_pos + pos;
            let mut cur_vel = parent_vel + vel;

            let n_steps = ((t_end - t_start) / dt).ceil() as usize + 1;
            let mut samples = Vec::with_capacity(n_steps);
            samples.push((t_start, cur_pos, cur_vel));

            let mut t = t_start;
            while t < dt.mul_add(-0.5, t_end) {
                let step = dt.min(t_end - t);
                // Velocity Verlet under massive body gravity
                let accel = self.compute_gravity(cur_pos, t);
                let half_vel = cur_vel + accel * (step * 0.5);
                cur_pos += half_vel * step;
                t += step;
                let accel_new = self.compute_gravity(cur_pos, t);
                cur_vel = half_vel + accel_new * (step * 0.5);
                samples.push((t, cur_pos, cur_vel));
            }

            let internal_idx = self.small.len();
            self.index_map[i] = (false, internal_idx);
            self.small.push(BodyEphemeris {
                system_idx: i,
                mu: G * body.mass,
                samples: HermiteSamples::new(samples),
            });
        }
    }

    /// Compute gravitational acceleration at a position from all massive bodies.
    ///
    /// Uses ephemeris lookups (pure function of position and time).
    /// Same `MIN_BODY_DISTANCE` clamping as `Orrery::gravity_at()`.
    pub fn compute_gravity(&self, pos: DVec2, t: f64) -> DVec2 {
        let mut accel = DVec2::ZERO;
        for body in &self.massive {
            let (body_pos, _) = body.samples.at(t);
            let diff = body_pos - pos;
            let dist = diff.length().max(MIN_BODY_DISTANCE);
            let dist_cubed = dist * dist * dist;
            accel += diff * (body.mu / dist_cubed);
        }
        accel
    }

    /// Position and velocity of any body at time `t`.
    pub fn body_state_at(&self, sys_idx: usize, t: f64) -> (DVec2, DVec2) {
        let (is_massive, internal) = self.index_map[sys_idx];
        if is_massive {
            self.massive[internal].samples.at(t)
        } else {
            self.small[internal].samples.at(t)
        }
    }

    /// Position of any body at time `t`.
    pub fn body_position_at(&self, sys_idx: usize, t: f64) -> DVec2 {
        self.body_state_at(sys_idx, t).0
    }

    /// Number of massive (N-body integrated) bodies.
    pub fn massive_count(&self) -> usize {
        self.massive.len()
    }

    /// Number of small (test particle) bodies.
    pub fn small_count(&self) -> usize {
        self.small.len()
    }

    /// System body index and gravitational parameter for a massive body by internal index.
    pub fn massive_body_info(&self, internal_idx: usize) -> (usize, f64) {
        let body = &self.massive[internal_idx];
        (body.system_idx, body.mu)
    }

    /// Gravitational parameter of the star (first massive body), GM in m^3/s^2.
    pub fn star_gm(&self) -> f64 {
        self.massive[0].mu
    }

    /// Start of the cached time range.
    pub const fn t_start(&self) -> f64 {
        self.t_start
    }

    /// End of the cached time range.
    pub const fn t_end(&self) -> f64 {
        self.t_end
    }

    /// Forward-propagate a state with impulsive burns under ephemeris gravity.
    ///
    /// Uses split Velocity Verlet integration with ephemeris-cached gravity.
    /// Burns are applied as instantaneous velocity changes at their scheduled times.
    /// Returns `(final_position, final_velocity, waypoints)`.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss, clippy::while_float)]
    pub fn propagate_with_burns(
        &self,
        pos: DVec2,
        vel: DVec2,
        burns: &[(f64, DVec2)],
        t_start: f64,
        t_end: f64,
        base_dt: f64,
    ) -> (DVec2, DVec2, Vec<DVec2>) {
        let mut cur_pos = pos;
        let mut cur_vel = vel;
        let mut t = t_start;
        let mut burn_idx = 0;
        let n_steps = ((t_end - t_start) / base_dt).ceil() as usize;
        let mut waypoints = Vec::with_capacity(n_steps + 1);
        waypoints.push(cur_pos);
        let mut next_wp_time = t_start + base_dt;

        // Apply any burns scheduled at or before the start time
        while burn_idx < burns.len() && burns[burn_idx].0 <= t + 0.5 {
            cur_vel += burns[burn_idx].1;
            burn_idx += 1;
        }

        while t < t_end - 0.5 {
            // Compute gravity for both adaptive step sizing and Verlet
            let accel = self.compute_gravity(cur_pos, t);

            // Adaptive step: limit fractional velocity change per step so that
            // trajectories near massive bodies (where |a| is large) automatically
            // use small steps for accuracy. At 1 AU in a star-only field,
            // v~30km/s and a~6e-3 gives dt~50ks — base_dt always wins.
            let a_mag = accel.length();
            let v_mag = cur_vel.length().max(100.0);
            let dt_adaptive =
                if a_mag > 1e-20 { (0.01 * v_mag / a_mag).clamp(10.0, base_dt) } else { base_dt };
            // Align step to hit burn times and t_end exactly.
            // Waypoint recording is decoupled from step sizing so that
            // calling this function once with all burns produces the same
            // physics as calling it separately per coast segment.
            let dt_burn = if burn_idx < burns.len() {
                (burns[burn_idx].0 - t).max(0.0)
            } else {
                f64::INFINITY
            };
            let step = dt_adaptive.min(t_end - t).min(dt_burn).max(0.01);

            // Velocity Verlet (reuse accel from above for first half-step)
            let half_vel = cur_vel + accel * (step * 0.5);
            cur_pos += half_vel * step;
            t += step;
            let accel_new = self.compute_gravity(cur_pos, t);
            cur_vel = half_vel + accel_new * (step * 0.5);

            // Apply impulsive burns that are now at or before current time
            while burn_idx < burns.len() && burns[burn_idx].0 <= t + 0.5 {
                cur_vel += burns[burn_idx].1;
                burn_idx += 1;
            }

            // Record waypoints at base_dt intervals (decoupled from step sizing)
            while next_wp_time <= t + 0.5 {
                waypoints.push(cur_pos);
                next_wp_time += base_dt;
            }
        }

        // Apply any remaining burns that weren't reached by the integration
        // loop (e.g. burns scheduled at exactly t_end).
        while burn_idx < burns.len() {
            cur_vel += burns[burn_idx].1;
            burn_idx += 1;
        }

        (cur_pos, cur_vel, waypoints)
    }

    /// Forward-propagate with continuous pursuit thrust toward a target body.
    ///
    /// At each integration step, applies `thrust_accel` (m/s^2) toward the
    /// target body's current position. Uses Velocity Verlet with the thrust
    /// included in the acceleration (gravity + thrust) at both half-steps.
    /// Returns `(final_position, final_velocity, waypoints)`.
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::while_float,
        clippy::too_many_arguments
    )]
    pub fn propagate_with_pursuit(
        &self,
        pos: DVec2,
        vel: DVec2,
        target_idx: usize,
        t_start: f64,
        t_end: f64,
        thrust_accel: f64,
        base_dt: f64,
    ) -> (DVec2, DVec2, Vec<DVec2>) {
        let mut cur_pos = pos;
        let mut cur_vel = vel;
        let mut t = t_start;
        let n_steps = ((t_end - t_start) / base_dt).ceil() as usize;
        let mut waypoints = Vec::with_capacity(n_steps + 1);
        waypoints.push(cur_pos);
        let mut next_wp_time = t_start + base_dt;

        while t < t_end - 0.5 {
            // Gravity + pursuit thrust
            let gravity = self.compute_gravity(cur_pos, t);
            let target_pos = self.body_position_at(target_idx, t);
            let thrust_dir = (target_pos - cur_pos).normalize_or_zero();
            let accel = gravity + thrust_dir * thrust_accel;

            // Adaptive step sizing based on total acceleration
            let a_mag = accel.length();
            let r = cur_pos.length().max(1.0);
            let dt_adaptive =
                if a_mag > 0.0 { (0.01 * r / a_mag).sqrt().clamp(10.0, base_dt) } else { base_dt };
            let step = dt_adaptive.min(t_end - t).min(next_wp_time - t).max(1.0);

            // Velocity Verlet
            let half_vel = cur_vel + accel * (step * 0.5);
            cur_pos += half_vel * step;
            t += step;

            let gravity_new = self.compute_gravity(cur_pos, t);
            let target_pos_new = self.body_position_at(target_idx, t);
            let thrust_dir_new = (target_pos_new - cur_pos).normalize_or_zero();
            let accel_new = gravity_new + thrust_dir_new * thrust_accel;
            cur_vel = half_vel + accel_new * (step * 0.5);

            if t >= base_dt.mul_add(-0.01, next_wp_time) {
                waypoints.push(cur_pos);
                next_wp_time += base_dt;
            }
        }

        (cur_pos, cur_vel, waypoints)
    }

    /// Forward-propagate with continuous thrust along a polyline path.
    ///
    /// At each step, computes a target point from `path_points` based on
    /// the elapsed time fraction and thrusts toward it. Used for obstacle-
    /// avoidance finishing burns where the path routes around bodies.
    /// Returns `(final_position, final_velocity, waypoints)`.
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::while_float,
        clippy::too_many_arguments
    )]
    pub fn propagate_with_path_pursuit(
        &self,
        pos: DVec2,
        vel: DVec2,
        path_points: &[DVec2],
        t_start: f64,
        t_end: f64,
        thrust_accel: f64,
        base_dt: f64,
    ) -> (DVec2, DVec2, Vec<DVec2>) {
        let duration = t_end - t_start;
        let mut cur_pos = pos;
        let mut cur_vel = vel;
        let mut t = t_start;
        let n_steps = ((t_end - t_start) / base_dt).ceil() as usize;
        let mut waypoints = Vec::with_capacity(n_steps + 1);
        waypoints.push(cur_pos);
        let mut next_wp_time = t_start + base_dt;

        while t < t_end - 0.5 {
            let frac = ((t - t_start) / duration).clamp(0.0, 1.0);
            // Look ahead slightly on the path for smoother guidance
            let look_ahead = (frac + 0.05).min(1.0);
            let target_pos = point_along_path(path_points, look_ahead);

            let gravity = self.compute_gravity(cur_pos, t);
            let thrust_dir = (target_pos - cur_pos).normalize_or_zero();
            let accel = gravity + thrust_dir * thrust_accel;

            let a_mag = accel.length();
            let r = cur_pos.length().max(1.0);
            let dt_adaptive =
                if a_mag > 0.0 { (0.01 * r / a_mag).sqrt().clamp(10.0, base_dt) } else { base_dt };
            let step = dt_adaptive.min(t_end - t).min(next_wp_time - t).max(1.0);

            let half_vel = cur_vel + accel * (step * 0.5);
            cur_pos += half_vel * step;
            t += step;

            let frac_new = ((t - t_start) / duration).clamp(0.0, 1.0);
            let look_ahead_new = (frac_new + 0.05).min(1.0);
            let target_pos_new = point_along_path(path_points, look_ahead_new);

            let gravity_new = self.compute_gravity(cur_pos, t);
            let thrust_dir_new = (target_pos_new - cur_pos).normalize_or_zero();
            let accel_new = gravity_new + thrust_dir_new * thrust_accel;
            cur_vel = half_vel + accel_new * (step * 0.5);

            if t >= base_dt.mul_add(-0.01, next_wp_time) {
                waypoints.push(cur_pos);
                next_wp_time += base_dt;
            }
        }

        (cur_pos, cur_vel, waypoints)
    }

    /// Fast endpoint-only Velocity Verlet integration (no waypoint recording).
    ///
    /// Same physics as `propagate_with_burns` with no burns, but only returns
    /// the final `(position, velocity)`. Used by `correct_departure()` for
    /// Newton-Raphson shooting where only the miss vector matters.
    #[allow(clippy::while_float)]
    pub fn simulate_endpoint(
        &self,
        pos: DVec2,
        vel: DVec2,
        t_start: f64,
        t_end: f64,
        dt: f64,
    ) -> (DVec2, DVec2) {
        // Delegate to propagate_with_burns (no burns, discard waypoints).
        // This ensures the correction converges to the exact same endpoint
        // that the final trajectory propagation reaches.
        let (end_pos, end_vel, _) = self.propagate_with_burns(pos, vel, &[], t_start, t_end, dt);
        (end_pos, end_vel)
    }

    /// Correct a departure velocity for N-body perturbations via Newton-Raphson.
    ///
    /// Takes a star-only Lambert departure velocity and iteratively refines it
    /// so the ship arrives at the destination body under full N-body gravity.
    /// Mirrors `correct_departure_for_nbody()` in `transfer.rs` but operates
    /// on the `EphemerisCache` instead of a live `Orrery`.
    ///
    /// Returns `(corrected_velocity, intermediate_velocities)` where
    /// `intermediate_velocities` contains the velocity at each Newton-Raphson
    /// step (including the initial uncorrected value). This is used by the
    /// navcomputer to animate the convergence process.
    pub fn correct_departure(
        &self,
        from_pos: DVec2,
        to_idx: usize,
        initial_vel: DVec2,
        t_dep: f64,
        t_arr: f64,
        dt: f64,
    ) -> (DVec2, Vec<DVec2>) {
        let mut vel = initial_vel;
        let mut prev_error = f64::INFINITY;
        let mut steps = vec![initial_vel];

        for _ in 0..20 {
            let (ship_end, _) = self.simulate_endpoint(from_pos, vel, t_dep, t_arr, dt);
            let dest_pos = self.body_position_at(to_idx, t_arr);
            let error = ship_end - dest_pos;
            let err_len = error.length();

            if err_len < 1e6 || err_len > prev_error * 2.0 {
                break;
            }
            prev_error = err_len;

            // Numerical Jacobian (2 extra simulations per iteration).
            let h = vel.length() * 1e-7;
            let (end_x, _) =
                self.simulate_endpoint(from_pos, vel + DVec2::new(h, 0.0), t_dep, t_arr, dt);
            let (end_y, _) =
                self.simulate_endpoint(from_pos, vel + DVec2::new(0.0, h), t_dep, t_arr, dt);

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

            let dv_mag = dvx.hypot(dvy);
            let max_step = vel.length() * 0.5;
            let scale = if dv_mag > max_step { max_step / dv_mag } else { 1.0 };
            vel.x -= dvx * scale;
            vel.y -= dvy * scale;
            steps.push(vel);
        }
        (vel, steps)
    }

    /// Like `correct_departure` but includes fixed mid-course burns in each
    /// simulation. Designed for slingshot trajectories where the flyby
    /// body's gravitational lens creates caustics that defeat Newton-Raphson.
    ///
    /// Uses multi-level grid search: progressively finer grids centered on
    /// the best candidate. Robust against the nonlinear folding near flybys.
    ///
    /// Returns `(corrected_velocity, intermediate_velocities)`.
    #[allow(clippy::cast_precision_loss, clippy::too_many_arguments)]
    pub fn correct_departure_with_burns(
        &self,
        from_pos: DVec2,
        to_idx: usize,
        initial_vel: DVec2,
        burns: &[(f64, DVec2)],
        t_dep: f64,
        t_arr: f64,
        dt: f64,
        grid_levels: usize,
    ) -> (DVec2, Vec<DVec2>) {
        let dest_pos = self.body_position_at(to_idx, t_arr);
        let mut best_vel = initial_vel;
        let mut best_error = f64::INFINITY;

        if grid_levels > 0 {
            // Level 0: coarse grid ±20% of velocity magnitude.
            let coarse_n = if grid_levels >= 5 { 31_usize } else { 11 };
            let mut range = initial_vel.length() * 0.2;
            let mut center = initial_vel;
            for iy in 0..coarse_n {
                for ix in 0..coarse_n {
                    let dx = range * (2.0 * (ix as f64) / (coarse_n - 1) as f64 - 1.0);
                    let dy = range * (2.0 * (iy as f64) / (coarse_n - 1) as f64 - 1.0);
                    let test_vel = center + DVec2::new(dx, dy);
                    let (ship_end, _, _) =
                        self.propagate_with_burns(from_pos, test_vel, burns, t_dep, t_arr, dt);
                    let err = ship_end.distance(dest_pos);
                    if err < best_error {
                        best_error = err;
                        best_vel = test_vel;
                    }
                }
            }

            // Refinement levels with 11×11 grids.
            let n_fine = 11_usize;
            for _ in 1..grid_levels {
                range = range * 2.0 / (coarse_n - 1) as f64;
                center = best_vel;
                for iy in 0..n_fine {
                    for ix in 0..n_fine {
                        let dx = range * (2.0 * (ix as f64) / (n_fine - 1) as f64 - 1.0);
                        let dy = range * (2.0 * (iy as f64) / (n_fine - 1) as f64 - 1.0);
                        let test_vel = center + DVec2::new(dx, dy);
                        let (ship_end, _, _) =
                            self.propagate_with_burns(from_pos, test_vel, burns, t_dep, t_arr, dt);
                        let err = ship_end.distance(dest_pos);
                        if err < best_error {
                            best_error = err;
                            best_vel = test_vel;
                        }
                    }
                }
            }
        }

        // Newton-Raphson polish from the best candidate.
        let mut vel = best_vel;
        let mut prev_err = best_error;
        for _ in 0..20 {
            let (ship_end, _, _) =
                self.propagate_with_burns(from_pos, vel, burns, t_dep, t_arr, dt);
            let error = ship_end - dest_pos;
            let err_len = error.length();

            if err_len < best_error {
                best_error = err_len;
                best_vel = vel;
            }
            if err_len < 1e6 || err_len > prev_err * 2.0 {
                break;
            }
            prev_err = err_len;

            let h = vel.length() * 1e-4;
            let (end_x, _, _) = self.propagate_with_burns(
                from_pos,
                vel + DVec2::new(h, 0.0),
                burns,
                t_dep,
                t_arr,
                dt,
            );
            let (end_y, _, _) = self.propagate_with_burns(
                from_pos,
                vel + DVec2::new(0.0, h),
                burns,
                t_dep,
                t_arr,
                dt,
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
            let dv_mag = dvx.hypot(dvy);
            let max_step = vel.length() * 0.05;
            let scale = if dv_mag > max_step { max_step / dv_mag } else { 1.0 };
            vel.x -= dvx * scale;
            vel.y -= dvy * scale;
        }

        (best_vel, vec![initial_vel, best_vel])
    }

    /// Compute unpowered (zero-thrust) ship trajectory and store as Hermite spline.
    ///
    /// Returns a `HermiteSamples` for querying the ship's state at any
    /// future departure time.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss, clippy::while_float)]
    pub fn compute_unpowered_trajectory(
        &self,
        pos: DVec2,
        vel: DVec2,
        t_start: f64,
        t_end: f64,
        dt: f64,
    ) -> HermiteSamples {
        let mut cur_pos = pos;
        let mut cur_vel = vel;
        let mut t = t_start;
        let n_steps = ((t_end - t_start) / dt).ceil() as usize + 1;
        let mut samples = Vec::with_capacity(n_steps);
        samples.push((t, cur_pos, cur_vel));

        while t < dt.mul_add(-0.5, t_end) {
            let step = dt.min(t_end - t);
            let accel = self.compute_gravity(cur_pos, t);
            let half_vel = cur_vel + accel * (step * 0.5);
            cur_pos += half_vel * step;
            t += step;
            let accel_new = self.compute_gravity(cur_pos, t);
            cur_vel = half_vel + accel_new * (step * 0.5);
            samples.push((t, cur_pos, cur_vel));
        }

        HermiteSamples::new(samples)
    }

    /// Identify massive bodies that are plausible flyby candidates.
    ///
    /// A body is a candidate if the minimum distance between the ship's
    /// unpowered trajectory and the body's trajectory is less than a generous
    /// threshold based on the ship's maximum delta-v capability.
    pub fn identify_flyby_candidates(
        &self,
        ship_trajectory: &HermiteSamples,
        ship: &Ship,
        system: &SolarSystem,
        t_start: f64,
        t_end: f64,
    ) -> Vec<usize> {
        let max_dv = ship.exhaust_velocity * ((ship.dry_mass + ship.fuel) / ship.dry_mass).ln();
        let horizon = t_end - t_start;
        let max_reach = max_dv * horizon;

        let n_check = 100;
        let check_dt = (t_end - t_start) / f64::from(n_check);

        let mut candidates = Vec::new();
        for body in &self.massive {
            // Skip star (index 0) — not a flyby target
            if body.system_idx == 0 {
                continue;
            }
            // Only gas giants and ice giants
            let bt = system.bodies[body.system_idx].body_type;
            if !matches!(bt, crate::world::BodyType::GasGiant | crate::world::BodyType::IceGiant) {
                continue;
            }

            let mut min_dist = f64::INFINITY;
            for i in 0..=n_check {
                let t = f64::from(i).mul_add(check_dt, t_start);
                let (ship_pos, _) = ship_trajectory.at(t);
                let (body_pos, _) = body.samples.at(t);
                let d = ship_pos.distance(body_pos);
                if d < min_dist {
                    min_dist = d;
                }
            }

            if min_dist < max_reach {
                candidates.push(body.system_idx);
            }
        }

        candidates
    }

    /// Propagate a Lambert transfer under ephemeris gravity with ZEM
    /// (Zero-Effort Miss) mid-course corrections.
    ///
    /// Uses Velocity Verlet integration with periodic guidance corrections
    /// that nudge the trajectory toward the target. This produces a
    /// physically simulated trajectory that accounts for N-body perturbations
    /// without requiring a full shooting-method solver.
    #[allow(
        clippy::too_many_lines,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::while_float
    )]
    pub fn zem_correct(
        &self,
        from_idx: usize,
        to_idx: usize,
        point: &crate::planner_types::PorkChopPoint,
        dt_prop: f64,
        dt_guidance: f64,
    ) -> crate::planner_types::ZemResult {
        use crate::planner_types::ZemResult;

        let t_dep = point.t_dep;
        let t_arr = point.t_arr;
        let travel_time = t_arr - t_dep;

        // Departure state: body position + Lambert velocity
        let departure_burn = point.v_lambert_dep - point.ship_vel;
        let mut pos = self.body_position_at(from_idx, t_dep);
        let mut vel = point.v_lambert_dep;

        // Propagation state
        let n_steps = (travel_time / dt_prop).ceil() as usize;
        let wp_interval = dt_prop;
        let mut waypoints = Vec::with_capacity(n_steps + 1);
        waypoints.push(pos);

        let mut correction_burns: Vec<(f64, DVec2)> = Vec::new();
        let mut total_correction_dv = 0.0_f64;
        let mut t = t_dep;
        let mut next_wp_time = t_dep + wp_interval;
        let mut next_guidance_time = t_dep + dt_guidance;

        while t < dt_prop.mul_add(-0.01, t_arr) {
            let step = dt_prop.min(t_arr - t).max(1.0);

            // ZEM correction at guidance intervals
            if t >= dt_guidance.mul_add(-0.01, next_guidance_time) {
                let t_remaining = t_arr - t;
                if t_remaining > dt_guidance * 0.5 {
                    let (target_pos, target_vel) = self.body_state_at(to_idx, t_arr);
                    let accel = self.compute_gravity(pos, t);

                    // Coast prediction (second-order)
                    let coast_pos =
                        pos + vel * t_remaining + accel * (0.5 * t_remaining * t_remaining);
                    let coast_vel = vel + accel * t_remaining;

                    // Miss vector
                    let miss_pos = target_pos - coast_pos;
                    let miss_vel = target_vel - coast_vel;

                    // ZEM correction: dv = (6*miss_pos/T² + 2*miss_vel/T) * dt_guidance
                    let t_sq = t_remaining * t_remaining;
                    let dv =
                        (miss_pos * (6.0 / t_sq) + miss_vel * (2.0 / t_remaining)) * dt_guidance;

                    let dv_mag = dv.length();
                    if dv_mag > 0.001 {
                        // Cap at 100 m/s per correction
                        let capped = if dv_mag > 100.0 { dv * (100.0 / dv_mag) } else { dv };
                        vel += capped;
                        total_correction_dv += capped.length();
                        correction_burns.push((t, capped));
                    }
                }
                next_guidance_time += dt_guidance;
            }

            // Velocity Verlet integration
            let accel = self.compute_gravity(pos, t);
            let half_vel = vel + accel * (step * 0.5);
            pos += half_vel * step;
            t += step;
            let accel_new = self.compute_gravity(pos, t);
            vel = half_vel + accel_new * (step * 0.5);

            // Record waypoints
            if t >= wp_interval.mul_add(-0.01, next_wp_time) {
                waypoints.push(pos);
                next_wp_time += wp_interval;
            }
        }

        // Ensure final position is recorded
        if waypoints.last().map_or(true, |&last| last.distance(pos) > 1.0) {
            waypoints.push(pos);
        }

        // Arrival delta-v
        let (_, target_vel_final) = self.body_state_at(to_idx, t_arr);
        let arrival_dv = (vel - target_vel_final).length();
        let total_dv = departure_burn.length() + total_correction_dv + arrival_dv;

        ZemResult {
            waypoints,
            departure_burn,
            total_dv,
            arrival_pos: pos,
            correction_burns,
            arrival_dv,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::orbit::AU;

    fn simple_system() -> SolarSystem {
        SolarSystem::generate_simple()
    }

    #[test]
    fn test_point_along_path_fewer_than_two_points() {
        assert_eq!(point_along_path(&[], 0.5), DVec2::ZERO);
        let single = [DVec2::new(3.0, 4.0)];
        assert_eq!(point_along_path(&single, 0.5), DVec2::new(3.0, 4.0));
    }

    #[test]
    fn test_point_along_path_zero_length() {
        let pts = [DVec2::new(1.0, 2.0), DVec2::new(1.0, 2.0)];
        assert_eq!(point_along_path(&pts, 0.5), DVec2::new(1.0, 2.0));
    }

    #[test]
    fn test_point_along_path_accumulated_fallback() {
        // Exactly 1e-10 segment length passes the total_len check but fails
        // the per-segment seg_len > 1e-10 guard, causing the loop to fall
        // through to the last-point fallback.
        let pts = [DVec2::new(0.0, 0.0), DVec2::new(1e-10, 0.0)];
        let result = point_along_path(&pts, 0.5);
        assert_eq!(result, *pts.last().unwrap());
    }

    #[test]
    fn test_precompute_massive_creates_splines() {
        let system = simple_system();
        let cache = EphemerisCache::precompute_massive(&system, 0.0, 86_400.0, 60.0);
        assert!(cache.massive_count() > 0);
        // Tutorial has 4 bodies, all are significant (Rocky orbiting star)
        assert_eq!(cache.massive_count(), 4);
    }

    #[test]
    fn test_positions_at_t0_match_system() {
        let system = simple_system();
        let cache = EphemerisCache::precompute(&system, 0.0, 86_400.0, 60.0);
        for i in 0..system.bodies.len() {
            let sys_pos = system.body_position(i, 0.0);
            let eph_pos = cache.body_position_at(i, 0.0);
            let dist = sys_pos.distance(eph_pos);
            assert!(dist < 1e6, "body {i}: sys={sys_pos:?}, eph={eph_pos:?}, d={dist}");
        }
    }

    #[test]
    fn test_massive_positions_match_orrery() {
        let system = simple_system();
        let t_end = 86_400.0 * 30.0; // 30 days
        let cache = EphemerisCache::precompute_massive(&system, 0.0, t_end, 60.0);

        // Compare ephemeris positions against a freshly stepped orrery
        let mut orrery = Orrery::new(&system, 0.0);
        let dt = 3600.0;
        let mut t = 0.0;
        for _ in 0..100 {
            orrery.step(dt);
            t += dt;
            for body in &cache.massive {
                if body.system_idx == 0 {
                    continue; // star at origin
                }
                let orrery_pos = orrery.body_position(body.system_idx);
                let eph_pos = cache.body_position_at(body.system_idx, t);
                let r = orrery_pos.length().max(1.0);
                let err = orrery_pos.distance(eph_pos) / r;
                assert!(
                    err < 0.001,
                    "body {} at t={}: orrery={:?}, eph={:?}, err={}",
                    body.system_idx,
                    t,
                    orrery_pos,
                    eph_pos,
                    err
                );
            }
        }
    }

    #[test]
    fn test_star_at_origin_throughout() {
        let system = simple_system();
        let cache = EphemerisCache::precompute(&system, 0.0, 86_400.0, 60.0);
        let (pos, _) = cache.body_state_at(0, 43_200.0);
        assert!(pos.length() < 1.0);
    }

    #[test]
    fn test_gravity_matches_orrery() {
        let system = simple_system();
        let cache = EphemerisCache::precompute(&system, 0.0, 86_400.0, 60.0);
        let orrery = Orrery::new(&system, 0.0);
        let test_pos = DVec2::new(AU, 0.0);

        let g_orrery = orrery.gravity_at(test_pos);
        let g_eph = cache.compute_gravity(test_pos, 0.0);

        let err = (g_orrery - g_eph).length() / g_orrery.length().max(1e-20);
        assert!(err < 0.001, "gravity mismatch: orrery={g_orrery:?}, eph={g_eph:?}, err={err}");
    }

    #[test]
    fn test_gravity_finite_everywhere() {
        let system = simple_system();
        let cache = EphemerisCache::precompute(&system, 0.0, 86_400.0, 60.0);
        let g = cache.compute_gravity(DVec2::ZERO, 0.0);
        assert!(g.length().is_finite());
    }

    #[test]
    fn test_propagate_circular_orbit() {
        let system = simple_system();
        let t_end = 86_400.0 * 365.0; // 1 year
        let cache = EphemerisCache::precompute(&system, 0.0, t_end, 3600.0);

        let r = AU;
        let v = (G * system.star_mass / r).sqrt();
        let pos = DVec2::new(r, 0.0);
        let vel = DVec2::new(0.0, v);

        let period = 2.0 * std::f64::consts::PI * (r.powi(3) / (G * system.star_mass)).sqrt();
        let dt = period / 200.0;
        let (final_pos, _, _) = cache.propagate_with_burns(pos, vel, &[], 0.0, period, dt);

        let drift = pos.distance(final_pos) / r;
        assert!(drift < 0.05, "circular orbit drift: {drift}");
    }

    #[test]
    fn test_propagate_with_burn() {
        let system = simple_system();
        let t_end = 86_400.0;
        let cache = EphemerisCache::precompute(&system, 0.0, t_end, 60.0);

        let pos = DVec2::new(AU, 0.0);
        let vel = DVec2::new(0.0, 30_000.0);
        let burn = (0.0, DVec2::new(0.0, 1000.0));

        let (pos_burn, _, wps_burn) =
            cache.propagate_with_burns(pos, vel, &[burn], 0.0, t_end, 60.0);
        let (pos_no_burn, _, _) = cache.propagate_with_burns(pos, vel, &[], 0.0, t_end, 60.0);

        // Burn should cause divergence
        assert!(pos_burn.distance(pos_no_burn) > 1e6);
        assert!(wps_burn.len() > 10);
    }

    #[test]
    fn test_simulate_endpoint_matches_propagate() {
        let system = simple_system();
        let t_end = 86_400.0 * 30.0;
        let cache = EphemerisCache::precompute(&system, 0.0, t_end, 600.0);

        let pos = DVec2::new(AU, 0.0);
        let vel = DVec2::new(0.0, 32_000.0);
        let dt = 600.0;

        let (prop_end, prop_vel, _) = cache.propagate_with_burns(pos, vel, &[], 0.0, t_end, dt);
        let (sim_end, sim_vel) = cache.simulate_endpoint(pos, vel, 0.0, t_end, dt);

        // Positions and velocities should agree within numerical tolerance
        assert!(prop_end.distance(sim_end) < 1.0);
        assert!(prop_vel.distance(sim_vel) < 1e-6);
    }

    #[test]
    fn test_correct_departure_reduces_miss() {
        use crate::transfer::solve_lambert_fast;

        let system = system_with_small_body_and_giant();
        let from_idx = 1; // Rocky planet at 1 AU
        let to_idx = 3; // Gas giant at 5 AU
        let t_dep = 86_400.0 * 60.0;
        let travel_time = 86_400.0 * 300.0;
        let t_arr = t_dep + travel_time;
        let dt = 86_400.0;

        let cache = EphemerisCache::precompute_gravity_only(&system, 0.0, t_arr + 86_400.0, 3600.0);

        let from_pos = cache.body_position_at(from_idx, t_dep);
        let to_pos = cache.body_position_at(to_idx, t_arr);

        let (v_lambert, _) = solve_lambert_fast(system.star_mass, from_pos, to_pos, travel_time)
            .expect("Lambert must converge for this geometry");

        // Uncorrected: propagate Lambert velocity under N-body gravity
        let (uncorrected_end, _) = cache.simulate_endpoint(from_pos, v_lambert, t_dep, t_arr, dt);
        let dest_pos = cache.body_position_at(to_idx, t_arr);
        let uncorrected_miss = uncorrected_end.distance(dest_pos);

        // Corrected: use Newton-Raphson shooting
        let (corrected_vel, steps) =
            cache.correct_departure(from_pos, to_idx, v_lambert, t_dep, t_arr, dt);
        let (corrected_end, _) = cache.simulate_endpoint(from_pos, corrected_vel, t_dep, t_arr, dt);
        let corrected_miss = corrected_end.distance(dest_pos);

        // Corrected miss should be strictly less than uncorrected
        assert!(corrected_miss < uncorrected_miss);
        // Should have recorded at least the initial velocity
        assert!(!steps.is_empty());
    }

    #[test]
    fn test_correct_departure_identity_without_perturbation() {
        // In a simple system with weak perturbations, correction should barely change velocity
        use crate::transfer::solve_lambert_fast;

        let system = simple_system();
        let from_idx = 1;
        let to_idx = 2;
        let t_dep = 86_400.0 * 30.0;
        let travel_time = 86_400.0 * 180.0;
        let t_arr = t_dep + travel_time;
        let dt = 86_400.0;

        let cache = EphemerisCache::precompute_gravity_only(&system, 0.0, t_arr + 86_400.0, 3600.0);

        let from_pos = cache.body_position_at(from_idx, t_dep);
        let to_pos = cache.body_position_at(to_idx, t_arr);

        let (v_lambert, _) = solve_lambert_fast(system.star_mass, from_pos, to_pos, travel_time)
            .expect("Lambert must converge for this geometry");

        let (corrected, _) = cache.correct_departure(from_pos, to_idx, v_lambert, t_dep, t_arr, dt);
        // In a system with tiny planets, correction should be small
        let delta = (corrected - v_lambert).length();
        assert!(delta < v_lambert.length() * 0.1);
    }

    #[test]
    fn test_correct_departure_degenerate_jacobian() {
        // When the velocity is near-zero, the Jacobian perturbation h is tiny,
        // producing a near-singular matrix. correct_departure should bail out
        // gracefully via the det < 1e-30 check.
        let system = simple_system();
        let t_end = 86_400.0 * 30.0;
        let cache = EphemerisCache::precompute_gravity_only(&system, 0.0, t_end, 3600.0);

        let pos = DVec2::new(AU, 0.0);
        // Near-zero velocity: h = vel.length() * 1e-7 ≈ 1e-13 → degenerate Jacobian
        let tiny_vel = DVec2::new(1e-6, 1e-6);
        let (result, _) = cache.correct_departure(pos, 1, tiny_vel, 0.0, t_end, 3600.0);
        // Should return finite velocity (not NaN/inf) even with degenerate Jacobian
        assert!(result.x.is_finite());
        assert!(result.y.is_finite());
    }

    #[test]
    fn test_unpowered_trajectory() {
        let system = simple_system();
        let t_end = 86_400.0 * 30.0;
        let cache = EphemerisCache::precompute(&system, 0.0, t_end, 600.0);

        let r = AU;
        let v = (G * system.star_mass / r).sqrt();
        let pos = DVec2::new(r, 0.0);
        let vel = DVec2::new(0.0, v);

        let traj = cache.compute_unpowered_trajectory(pos, vel, 0.0, t_end, 60.0);

        // Ship on circular orbit should stay at ~constant radius
        let (mid_pos, _) = traj.at(t_end / 2.0);
        let r_mid = mid_pos.length();
        assert!((r_mid - r).abs() / r < 0.05);
    }

    #[test]
    fn test_flyby_candidates_simple_no_giants() {
        let system = simple_system();
        let t_end = 86_400.0 * 365.0;
        let cache = EphemerisCache::precompute(&system, 0.0, t_end, 3600.0);
        let ship = Ship::new_starter();

        let r = AU;
        let v = (G * system.star_mass / r).sqrt();
        let traj = cache.compute_unpowered_trajectory(
            DVec2::new(r, 0.0),
            DVec2::new(0.0, v),
            0.0,
            t_end,
            3600.0,
        );

        // Tutorial system has no gas/ice giants
        let candidates = cache.identify_flyby_candidates(&traj, &ship, &system, 0.0, t_end);
        assert!(candidates.is_empty());
    }

    #[test]
    fn test_cache_time_range() {
        let system = simple_system();
        let cache = EphemerisCache::precompute(&system, 100.0, 5000.0, 60.0);
        assert!((cache.t_start() - 100.0).abs() < 1.0);
        assert!((cache.t_end() - 5000.0).abs() < 60.0);
    }

    #[test]
    fn test_small_body_count_simple() {
        let system = simple_system();
        let cache = EphemerisCache::precompute(&system, 0.0, 86_400.0, 60.0);
        // Tutorial system: all 4 bodies are significant (star + 3 rocky planets)
        assert_eq!(cache.small_count(), 0);
        assert_eq!(cache.massive_count(), 4);
    }

    #[test]
    fn test_propagate_matches_orrery_simulation() {
        let system = simple_system();
        let t_end = 86_400.0 * 10.0; // 10 days
        let cache = EphemerisCache::precompute(&system, 0.0, t_end, 60.0);

        let pos = DVec2::new(AU, 0.0);
        let vel = DVec2::new(0.0, 32_000.0);

        // Propagate with ephemeris
        let dt = 600.0;
        let (eph_end, _, _) = cache.propagate_with_burns(pos, vel, &[], 0.0, t_end, dt);

        // Propagate with orrery (ground truth)
        let orrery = Orrery::new(&system, 0.0);
        let (orrery_wps, _) =
            crate::transfer::simulate_with_orrery(&orrery, pos, vel, t_end, (t_end / dt) as i32);
        let orrery_end = *orrery_wps.last().unwrap();

        let err = eph_end.distance(orrery_end) / orrery_end.length().max(1.0);
        assert!(err < 0.01, "propagate vs orrery: eph={eph_end:?}, orr={orrery_end:?}, err={err}");
    }

    // --- Helper: system with small bodies and a gas giant ---

    /// Create a minimal system with:
    /// - Star (body 0, significant)
    /// - Rocky planet at 1 AU (body 1, significant — Rocky + parent=Star)
    /// - Moon orbiting the planet (body 2, NOT significant — Moon + parent=planet)
    /// - Gas giant at 5 AU (body 3, significant — `GasGiant`)
    /// - Planetoid at 2 AU (body 4, NOT significant — `Planetoid` + parent=Star)
    fn system_with_small_body_and_giant() -> SolarSystem {
        use crate::orbit::OrbitalElements;
        use crate::world::{Body, BodyType};

        let star_mass = 1.989e30;
        let planet_mass = 6e24;
        let bodies = vec![
            Body {
                name: "Star".into(),
                mass: star_mass,
                radius: 7e8,
                body_type: BodyType::Star,
                parent: None,
                orbit: None,
                inhabited: false,
                settlement: None,
            },
            Body {
                name: "Planet".into(),
                mass: planet_mass,
                radius: 6e6,
                body_type: BodyType::Rocky,
                parent: Some(0),
                orbit: Some(OrbitalElements::circular(AU, 0.0, star_mass)),
                inhabited: true,
                settlement: None,
            },
            Body {
                name: "Moon".into(),
                mass: 7.3e22,
                radius: 1.7e6,
                body_type: BodyType::Moon,
                parent: Some(1),
                orbit: Some(OrbitalElements::circular(3.8e8, 0.0, planet_mass)),
                inhabited: false,
                settlement: None,
            },
            Body {
                name: "Giant".into(),
                mass: 1.898e27,
                radius: 7e7,
                body_type: BodyType::GasGiant,
                parent: Some(0),
                orbit: Some(OrbitalElements::circular(5.0 * AU, 1.0, star_mass)),
                inhabited: false,
                settlement: None,
            },
            Body {
                name: "Asteroid".into(),
                mass: 1e15,
                radius: 500.0,
                body_type: BodyType::Planetoid,
                parent: Some(0),
                orbit: Some(OrbitalElements::circular(2.0 * AU, 0.5, star_mass)),
                inhabited: false,
                settlement: None,
            },
        ];
        SolarSystem { bodies, star_mass }
    }

    #[test]
    fn test_precompute_small_bodies() {
        let system = system_with_small_body_and_giant();
        let t_end = 86_400.0 * 30.0; // 30 days
        let cache = EphemerisCache::precompute(&system, 0.0, t_end, 600.0);

        // Star, Planet, and Giant are significant (3 massive bodies)
        assert_eq!(cache.massive_count(), 3);
        // Moon and Asteroid are small bodies
        assert_eq!(cache.small_count(), 2);
    }

    #[test]
    fn test_small_body_state_at() {
        let system = system_with_small_body_and_giant();
        let t_end = 86_400.0 * 30.0;
        let cache = EphemerisCache::precompute(&system, 0.0, t_end, 600.0);

        // Query the moon's state (body index 2) — exercises the small-body branch
        let (pos, vel) = cache.body_state_at(2, 0.0);
        // Moon position should be finite and nonzero (heliocentric coords)
        assert!(pos.length().is_finite());
        assert!(pos.length() > 0.0);
        assert!(vel.length().is_finite());

        // Query at a later time — state should also be valid
        let (pos_mid, vel_mid) = cache.body_state_at(2, t_end / 2.0);
        assert!(pos_mid.length().is_finite());
        assert!(vel_mid.length().is_finite());
    }

    #[test]
    fn test_estimate_velocity_non_significant() {
        let system = system_with_small_body_and_giant();
        let orrery = Orrery::new(&system, 0.0);

        // Build index_map manually matching precompute_massive logic
        let mut index_map = vec![(false, 0_usize); system.bodies.len()];
        let mut sig_count = 0;
        for (i, body) in system.bodies.iter().enumerate() {
            if is_significant(body.body_type, body.parent) {
                index_map[i] = (true, sig_count);
                sig_count += 1;
            }
        }
        // Body 2 (Moon) is not significant — its index_map entry is (false, 0)
        let vel = EphemerisCache::estimate_velocity(&orrery, &index_map, 2);
        assert_eq!(vel, DVec2::ZERO);
    }

    #[test]
    fn test_flyby_candidates_with_giant() {
        let system = system_with_small_body_and_giant();
        let t_end = 86_400.0 * 365.0 * 2.0; // 2 years
        let cache = EphemerisCache::precompute(&system, 0.0, t_end, 3600.0);

        // Ship with very high delta-v so max_reach is large
        let mut ship = Ship::new_starter();
        ship.exhaust_velocity = 500_000.0;
        ship.fuel = 100_000.0;

        // Start ship near planet at 1 AU, heading outward
        let r = AU;
        let v = (G * system.star_mass / r).sqrt();
        let traj = cache.compute_unpowered_trajectory(
            DVec2::new(r, 0.0),
            DVec2::new(0.0, v),
            0.0,
            t_end,
            3600.0,
        );

        let candidates = cache.identify_flyby_candidates(&traj, &ship, &system, 0.0, t_end);
        // With a generous delta-v budget and a gas giant in the system,
        // the giant should be identified as a flyby candidate
        assert!(candidates.contains(&3));
    }

    #[test]
    fn test_flyby_candidates_giant_too_far() {
        let system = system_with_small_body_and_giant();
        let t_end = 86_400.0; // Only 1 day — very short horizon
        let cache = EphemerisCache::precompute(&system, 0.0, t_end, 60.0);

        // Ship with very low delta-v
        let mut ship = Ship::new_starter();
        ship.exhaust_velocity = 1000.0;
        ship.fuel = 1.0;

        let traj = cache.compute_unpowered_trajectory(
            DVec2::new(AU, 0.0),
            DVec2::new(0.0, 30_000.0),
            0.0,
            t_end,
            60.0,
        );

        // With tiny delta-v and short time, max_reach is tiny — giant not a candidate
        let candidates = cache.identify_flyby_candidates(&traj, &ship, &system, 0.0, t_end);
        assert!(candidates.is_empty());
    }

    #[test]
    fn test_from_timeline_data_positions_match() {
        use crate::timeline::WorldTimeline;

        let system = simple_system();
        let tl = WorldTimeline::new(&system, 0.0, 86_400.0 * 30.0, 3600.0);
        let data = tl.massive_body_data();
        let cache = EphemerisCache::from_timeline_data(&system, data);

        // Positions from cache must match timeline at many times
        for step in 0..100 {
            let t = f64::from(step) * 3600.0;
            for i in 0..system.bodies.len() {
                if is_significant(system.bodies[i].body_type, system.bodies[i].parent) {
                    let tl_pos = tl.body_position(i, t);
                    let cache_pos = cache.body_position_at(i, t);
                    assert!(tl_pos.distance(cache_pos) < 1.0);
                }
            }
        }
    }

    #[test]
    fn test_from_timeline_data_gravity_matches() {
        use crate::timeline::WorldTimeline;

        let system = simple_system();
        let tl = WorldTimeline::new(&system, 0.0, 86_400.0 * 30.0, 3600.0);
        let data = tl.massive_body_data();
        let cache = EphemerisCache::from_timeline_data(&system, data);

        let test_pos = DVec2::new(AU, 0.0);
        let g_tl = tl.gravity_at(test_pos, 0.0);
        let g_cache = cache.compute_gravity(test_pos, 0.0);

        let err = (g_tl - g_cache).length() / g_tl.length().max(1e-20);
        assert!(err < 1e-10);
    }

    #[test]
    fn test_from_timeline_data_time_range() {
        use crate::timeline::WorldTimeline;

        let system = simple_system();
        let horizon = 86_400.0 * 30.0;
        let tl = WorldTimeline::new(&system, 0.0, horizon, 3600.0);
        let data = tl.massive_body_data();
        let cache = EphemerisCache::from_timeline_data(&system, data);

        assert!(cache.t_start().abs() < 1.0);
        assert!((cache.t_end() - horizon).abs() < 3600.0);
        assert_eq!(cache.massive_count(), tl.n_massive());
        assert_eq!(cache.small_count(), 0);
    }

    #[test]
    fn test_from_timeline_data_mixed_spacing_resampled() {
        use crate::timeline::WorldTimeline;

        let system = simple_system();
        // Create a timeline with 3600s dt, then extend with 86400s to get mixed spacing
        let mut tl = WorldTimeline::new(&system, 0.0, 86_400.0 * 30.0, 3600.0);
        tl.ensure_orbit_coverage_at(0.0); // extends with 86400s dt → mixed spacing

        let data = tl.massive_body_data();
        let cache = EphemerisCache::from_timeline_data(&system, data);

        // Positions should still match the timeline accurately
        for step in (0..200).step_by(10) {
            let t = f64::from(step) * 3600.0;
            for i in 0..system.bodies.len() {
                if is_significant(system.bodies[i].body_type, system.bodies[i].parent) {
                    let tl_pos = tl.body_position(i, t);
                    let cache_pos = cache.body_position_at(i, t);
                    let r = tl_pos.length().max(1.0);
                    let err = tl_pos.distance(cache_pos) / r;
                    assert!(err < 0.001);
                }
            }
        }
    }

    #[test]
    fn test_zem_correct_basic() {
        use crate::planner_types::PorkChopPoint;
        use crate::transfer::{departure_velocity, solve_lambert_fast};

        let system = simple_system();
        let from_idx = 1;
        let to_idx = 2;

        // Set up a realistic transfer
        let t_dep = 86_400.0 * 30.0; // depart after 30 days
        let travel_time = 86_400.0 * 180.0; // 180 day transfer
        let t_arr = t_dep + travel_time;

        let cache = EphemerisCache::precompute_gravity_only(&system, 0.0, t_arr + 86_400.0, 3600.0);

        let from_pos = cache.body_position_at(from_idx, t_dep);
        let to_pos = cache.body_position_at(to_idx, t_arr);
        let ship_vel = departure_velocity(&system, from_idx, t_dep);

        let (v_dep, v_arr) = solve_lambert_fast(system.star_mass, from_pos, to_pos, travel_time)
            .expect("test geometry must converge");

        let target_vel = departure_velocity(&system, to_idx, t_arr);
        let dv_dep = (v_dep - ship_vel).length();
        let dv_arr = (v_arr - target_vel).length();

        let point = PorkChopPoint {
            t_dep,
            t_arr,
            dv_departure: dv_dep,
            dv_arrival: dv_arr,
            dv_total: dv_dep + dv_arr,
            fuel_required: 100.0,
            v_lambert_dep: v_dep,
            ship_vel,
            target_pos: to_pos,
            target_vel,
        };

        let result = cache.zem_correct(from_idx, to_idx, &point, 600.0, 3600.0);

        // Should produce waypoints
        assert!(result.waypoints.len() > 10);
        // Total dv should be finite and positive
        assert!(result.total_dv > 0.0);
        assert!(result.total_dv.is_finite());
        // Departure burn should match Lambert - ship vel
        assert!((result.departure_burn - (v_dep - ship_vel)).length() < 1.0);
        // Arrival position should be near the target
        let miss = result.arrival_pos.distance(to_pos);
        let r = to_pos.length().max(1.0);
        // ZEM corrections should bring us reasonably close (within 50% of orbital radius)
        // Larger tolerance because the simple system bodies are close together
        // and the Lambert solver + ZEM correction is an approximate method
        assert!(miss / r < 0.5, "miss ratio: {}", miss / r);
    }

    #[test]
    fn test_zem_correct_short_travel_records_final_waypoint() {
        use crate::planner_types::PorkChopPoint;
        use crate::transfer::departure_velocity;

        let system = simple_system();
        let from_idx = 1;
        let to_idx = 2;
        let t_dep = 86_400.0 * 30.0;
        // Travel time shorter than dt_prop so the final waypoint push triggers
        let travel_time = 500.0;
        let t_arr = t_dep + travel_time;

        let cache = EphemerisCache::precompute_gravity_only(&system, 0.0, t_arr + 86_400.0, 3600.0);
        let ship_vel = departure_velocity(&system, from_idx, t_dep);
        let to_pos = cache.body_position_at(to_idx, t_arr);
        let target_vel = departure_velocity(&system, to_idx, t_arr);

        let point = PorkChopPoint {
            t_dep,
            t_arr,
            dv_departure: 1000.0,
            dv_arrival: 1000.0,
            dv_total: 2000.0,
            fuel_required: 100.0,
            v_lambert_dep: ship_vel + DVec2::new(1000.0, 500.0),
            ship_vel,
            target_pos: to_pos,
            target_vel,
        };

        let result = cache.zem_correct(from_idx, to_idx, &point, 600.0, 3600.0);
        // Initial waypoint + final push = at least 2
        assert!(result.waypoints.len() >= 2);
        assert!(result.total_dv > 0.0);
    }

    mod proptests {
        use super::*;
        use proptest::prelude::*;

        proptest! {
            #[test]
            fn cache_from_timeline_matches_positions(t_frac in 0.01..0.99f64) {
                use crate::timeline::WorldTimeline;

                let system = simple_system();
                let horizon = 86_400.0 * 30.0;
                let tl = WorldTimeline::new(&system, 0.0, horizon, 3600.0);
                let data = tl.massive_body_data();
                let cache = EphemerisCache::from_timeline_data(&system, data);

                let t = t_frac * horizon;
                for i in 0..system.bodies.len() {
                    if is_significant(system.bodies[i].body_type, system.bodies[i].parent) {
                        let tl_pos = tl.body_position(i, t);
                        let cache_pos = cache.body_position_at(i, t);
                        prop_assert!(tl_pos.distance(cache_pos) < 1.0,
                            "body {i} at t={t}: tl={tl_pos:?} cache={cache_pos:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn test_correct_departure_with_burns_grid_search() {
        use crate::transfer::solve_lambert_fast;

        let system = system_with_small_body_and_giant();
        let from_idx = 1;
        let to_idx = 3;
        let t_dep = 86_400.0 * 60.0;
        let travel = 86_400.0 * 300.0;
        let t_arr = t_dep + travel;
        let dt = 86_400.0;

        let cache = EphemerisCache::precompute_gravity_only(&system, 0.0, t_arr + 86_400.0, 3600.0);
        let from_pos = cache.body_position_at(from_idx, t_dep);
        let to_pos = cache.body_position_at(to_idx, t_arr);

        let (v_lambert, _) = solve_lambert_fast(system.star_mass, from_pos, to_pos, travel)
            .expect("Lambert must converge");

        // Use 1 grid level (11×11 coarse only) so NR polish can improve
        let (corrected, intermediates) = cache.correct_departure_with_burns(
            from_pos,
            to_idx,
            v_lambert,
            &[],
            t_dep,
            t_arr,
            dt,
            1,
        );

        assert!(corrected.x.is_finite());
        assert!(corrected.y.is_finite());
        assert!(!intermediates.is_empty());

        let (end_pos, _) = cache.simulate_endpoint(from_pos, corrected, t_dep, t_arr, dt);
        let dest_pos = cache.body_position_at(to_idx, t_arr);
        let miss_ratio = end_pos.distance(dest_pos) / dest_pos.length().max(1.0);
        assert!(miss_ratio < 0.5);
    }

    #[test]
    fn test_correct_departure_with_burns_degenerate() {
        // Near-zero travel time → all endpoints equal regardless of velocity
        // → Jacobian is zero → det < 1e-30 → NR bails out gracefully.
        let system = simple_system();
        let t_end = 86_400.0 * 30.0;
        let cache = EphemerisCache::precompute_gravity_only(&system, 0.0, t_end, 3600.0);

        let pos = DVec2::new(AU, 0.0);
        let vel = DVec2::new(0.0, 30_000.0);
        // Travel time of 0.1 seconds → loop condition (t < t_end - 0.5) is
        // immediately false → zero propagation steps → degenerate Jacobian.
        let (result, _) = cache.correct_departure_with_burns(pos, 1, vel, &[], 0.0, 0.1, 3600.0, 1);

        assert!(result.x.is_finite());
        assert!(result.y.is_finite());
    }

    #[test]
    fn propagate_with_pursuit_produces_waypoints() {
        let system = SolarSystem::generate_simple();
        let cache = EphemerisCache::precompute(&system, 0.0, 365.25 * 86400.0, 3600.0);
        let target_idx = 2;
        let (target_pos, target_vel) = cache.body_state_at(target_idx, 0.0);
        let pos = target_pos + DVec2::new(1e9, 0.0);
        let vel = target_vel;
        let accel = 19.62;
        let t_end = 86400.0;
        let (end_pos, end_vel, waypoints) =
            cache.propagate_with_pursuit(pos, vel, target_idx, 0.0, t_end, accel, 600.0);
        assert!(waypoints.len() > 1);
        assert!(end_pos.x.is_finite());
        assert!(end_vel.x.is_finite());
        // Should move closer to target over time
        let final_dist = (end_pos - cache.body_position_at(target_idx, t_end)).length();
        let initial_dist = (pos - target_pos).length();
        assert!(final_dist < initial_dist);
    }

    #[test]
    fn test_propagate_with_burns_remaining_at_end() {
        // A burn scheduled just past t_end (beyond the 0.5s burn-check window)
        // isn't applied by the integration loop.  The "remaining burns" fallback
        // at the end of propagate_with_burns should catch it.
        let system = SolarSystem::generate_simple();
        let cache = EphemerisCache::precompute(&system, 0.0, 2.0 * 365.25 * 86400.0, 86400.0);
        let pos = DVec2::new(AU, 0.0);
        let vel = DVec2::new(0.0, 29_000.0);
        let t_end = 86400.0;
        let base_dt = 600.0;

        // Burn 1 second past t_end — just outside the loop's burn-check window
        let burns = vec![(t_end + 1.0, DVec2::new(100.0, 0.0))];
        let (_, end_vel, _) = cache.propagate_with_burns(pos, vel, &burns, 0.0, t_end, base_dt);

        // Same propagation without the burn
        let no_burns: Vec<(f64, DVec2)> = vec![];
        let (_, end_vel_no, _) =
            cache.propagate_with_burns(pos, vel, &no_burns, 0.0, t_end, base_dt);

        // The burn should have been applied by the remaining-burns fallback
        let diff = (end_vel - end_vel_no).length();
        assert!(diff > 90.0, "remaining burn not applied: diff={diff}");
    }
}
