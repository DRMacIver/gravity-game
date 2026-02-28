use glam::DVec2;

use crate::hermite::HermiteSamples;
use crate::orbit::G;
use crate::orrery::{is_significant, Orrery, MIN_BODY_DISTANCE};
use crate::world::SolarSystem;

/// Pre-computed body positions as Hermite splines for smooth rendering.
///
/// Replaces the per-frame orrery stepping and separate orbit preview system.
/// Significant (N-body) body positions are stored as Hermite splines (C1-continuous,
/// O(1) lookup at any time). Passive bodies (moons) use analytical Keplerian
/// orbits relative to their parent's Hermite spline — no pre-computation needed.
///
/// The timeline auto-extends in 1-year chunks when gameplay approaches the
/// end of the pre-computed range.
pub struct WorldTimeline {
    /// Hermite splines for significant (N-body) bodies.
    massive: Vec<BodyTimeline>,
    /// Maps system body index -> (`is_massive`, `internal_index`).
    /// For passive bodies, `internal_index` is unused (position computed analytically).
    index_map: Vec<(bool, usize)>,
    /// Orrery at the end of the timeline (for extending).
    orrery: Orrery,
    /// Reference to system for passive body computation.
    system: SolarSystem,
    /// Start of pre-computed range.
    start_time: f64,
    /// End of pre-computed range.
    end_time: f64,
    /// Sampling interval (seconds).
    dt: f64,
    /// Cached GM values for massive bodies (for gravity computation).
    massive_mu: Vec<f64>,
}

/// Hermite spline for a single body.
struct BodyTimeline {
    /// System body index.
    system_idx: usize,
    /// Hermite interpolation samples.
    samples: HermiteSamples,
}

impl WorldTimeline {
    /// Pre-compute significant body positions from `start_time` for `horizon` seconds.
    ///
    /// Uses REBOUND N-body for significant bodies. Passive bodies (moons) use
    /// analytical Keplerian orbits relative to their parent's Hermite spline.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss, clippy::while_float)]
    pub fn new(system: &SolarSystem, start_time: f64, horizon: f64, dt: f64) -> Self {
        let end_time = start_time + horizon;
        let mut orrery = Orrery::new(system, start_time);
        let n_bodies = system.bodies.len();

        // Identify and initialize massive bodies
        let mut massive = Vec::new();
        let mut massive_mu = Vec::new();
        let mut index_map = vec![(false, 0_usize); n_bodies];

        for (i, body) in system.bodies.iter().enumerate() {
            if is_significant(body.body_type, body.parent) {
                let idx = massive.len();
                index_map[i] = (true, idx);
                massive_mu.push(G * body.mass);
                massive.push(BodyTimeline { system_idx: i, samples: HermiteSamples::new(vec![]) });
            }
        }

        // Collect massive body samples via REBOUND
        let n_steps = ((end_time - start_time) / dt).ceil() as usize + 1;
        let mut all_samples: Vec<Vec<(f64, DVec2, DVec2)>> =
            massive.iter().map(|_| Vec::with_capacity(n_steps)).collect();

        // Record initial state
        Self::record_massive(&orrery, &index_map, &massive, &mut all_samples);

        // Step and record
        let mut t = start_time;
        while t < dt.mul_add(-0.5, end_time) {
            let step = dt.min(end_time - t);
            orrery.step(step);
            t = orrery.time();
            Self::record_massive(&orrery, &index_map, &massive, &mut all_samples);
        }

        // Build Hermite splines for massive bodies
        for (i, body) in massive.iter_mut().enumerate() {
            body.samples = HermiteSamples::new(all_samples[i].clone());
        }

        Self {
            massive,
            index_map,
            orrery,
            system: system.clone(),
            start_time,
            end_time,
            dt,
            massive_mu,
        }
    }

    /// Record current positions/velocities of massive bodies from the orrery.
    fn record_massive(
        orrery: &Orrery,
        index_map: &[(bool, usize)],
        massive: &[BodyTimeline],
        all_samples: &mut [Vec<(f64, DVec2, DVec2)>],
    ) {
        let t = orrery.time();
        for (internal_idx, body) in massive.iter().enumerate() {
            let pos = orrery.body_position(body.system_idx);
            let vel = if body.system_idx == 0 {
                DVec2::ZERO
            } else {
                let (is_sig, reb_idx) = index_map[body.system_idx];
                if is_sig {
                    orrery.particle_velocity(reb_idx)
                } else {
                    unreachable!()
                }
            };
            all_samples[internal_idx].push((t, pos, vel));
        }
    }

    /// Gravitational acceleration from massive bodies at time `t`.
    fn gravity_from_massive(&self, pos: DVec2, t: f64) -> DVec2 {
        let mut accel = DVec2::ZERO;
        for (i, body) in self.massive.iter().enumerate() {
            let (body_pos, _) = body.samples.at(t);
            let diff = body_pos - pos;
            let dist = diff.length().max(MIN_BODY_DISTANCE);
            let dist_cubed = dist * dist * dist;
            accel += diff * (self.massive_mu[i] / dist_cubed);
        }
        accel
    }

    /// Position of any body at time `t`.
    pub fn body_position(&self, sys_idx: usize, t: f64) -> DVec2 {
        self.body_state(sys_idx, t).0
    }

    /// Velocity of any body at time `t`.
    pub fn body_velocity(&self, sys_idx: usize, t: f64) -> DVec2 {
        self.body_state(sys_idx, t).1
    }

    /// Position and velocity of any body at time `t`.
    ///
    /// Massive bodies: Hermite spline lookup (O(1)).
    /// Passive bodies: parent's Hermite position + analytical Keplerian orbit.
    fn body_state(&self, sys_idx: usize, t: f64) -> (DVec2, DVec2) {
        let (is_massive, internal) = self.index_map[sys_idx];
        if is_massive {
            self.massive[internal].samples.at(t)
        } else {
            let body = &self.system.bodies[sys_idx];
            let parent_idx = body.parent.unwrap_or(0);
            let (parent_pos, parent_vel) = self.body_state(parent_idx, t);
            body.orbit.as_ref().map_or((parent_pos, parent_vel), |orbit| {
                let rel_pos = orbit.position_at_time(t);
                let rel_vel = orbit.velocity_at_time(t, self.system.parent_mass(sys_idx));
                (parent_pos + rel_pos, parent_vel + rel_vel)
            })
        }
    }

    /// Gravitational acceleration at a position from all massive bodies.
    pub fn gravity_at(&self, pos: DVec2, t: f64) -> DVec2 {
        self.gravity_from_massive(pos, t)
    }

    /// Sample orbit points for rendering a body's orbit over one period.
    ///
    /// Uses `body_position()` for all points — N-body accurate for massive bodies,
    /// Keplerian relative to parent's N-body position for passive bodies.
    /// The buffer must be large enough to cover the requested time range
    /// (see `ensure_orbit_coverage_at()`).
    ///
    /// Returns `n_points + 1` positions spanning `[t_center, t_center + period]`.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    pub fn orbit_points(
        &self,
        sys_idx: usize,
        t_center: f64,
        period: f64,
        n_points: usize,
    ) -> Vec<DVec2> {
        if n_points == 0 || period <= 0.0 {
            return vec![];
        }
        if self.system.bodies[sys_idx].orbit.is_none() {
            return vec![];
        }

        let dt = period / n_points as f64;
        (0..=n_points)
            .map(|i| {
                let t = (i as f64).mul_add(dt, t_center);
                self.body_position(sys_idx, t)
            })
            .collect()
    }

    /// End of the pre-computed range.
    pub const fn end_time(&self) -> f64 {
        self.end_time
    }

    /// Start of the pre-computed range.
    pub const fn start_time(&self) -> f64 {
        self.start_time
    }

    /// Reference to the orrery at the end of the timeline.
    pub const fn orrery(&self) -> &Orrery {
        &self.orrery
    }

    /// Mutable reference to the internal orrery.
    pub fn orrery_mut(&mut self) -> &mut Orrery {
        &mut self.orrery
    }

    /// Build a fresh orrery at an arbitrary time within the timeline.
    pub fn orrery_at(&self, t: f64) -> Orrery {
        Orrery::new(&self.system, t)
    }

    /// Extend the timeline by `duration` seconds, using the default sampling interval.
    ///
    /// Steps the internal orrery forward and appends samples to massive body splines.
    /// Passive bodies don't need extension — they use analytical Keplerian orbits.
    pub fn extend(&mut self, duration: f64) {
        self.extend_with_dt(duration, self.dt);
    }

    /// Extend the timeline by `duration` seconds with a custom sampling interval.
    ///
    /// A coarser `step_dt` (e.g. daily) is useful for orbit rendering far into
    /// the future. Hermite cubic interpolation maintains smooth curves even with
    /// sparser samples.
    #[allow(clippy::while_float)]
    pub fn extend_with_dt(&mut self, duration: f64, step_dt: f64) {
        let new_end = self.end_time + duration;

        // Extend massive bodies
        let mut all_new: Vec<Vec<(f64, DVec2, DVec2)>> =
            self.massive.iter().map(|_| Vec::new()).collect();

        let mut t = self.end_time;
        while t < step_dt.mul_add(-0.5, new_end) {
            let step = step_dt.min(new_end - t);
            self.orrery.step(step);
            t = self.orrery.time();
            Self::record_massive(&self.orrery, &self.index_map, &self.massive, &mut all_new);
        }

        for (i, body) in self.massive.iter_mut().enumerate() {
            body.samples.append_samples(&all_new[i]);
        }

        self.end_time = new_end;
    }

    /// Ensure the buffer covers at least one full orbital period ahead of `game_time`.
    ///
    /// Uses coarse sampling (daily) for the extended portion, since orbit rendering
    /// only needs smooth curves, not fine-grained positions.
    pub fn ensure_orbit_coverage_at(&mut self, game_time: f64) {
        let needed_end = self.max_orbit_period().mul_add(1.05, game_time);
        if needed_end > self.end_time {
            let extension = needed_end - self.end_time;
            self.extend_with_dt(extension, 86_400.0);
        }
    }

    /// Longest orbital period of any body in the system.
    pub fn max_orbit_period(&self) -> f64 {
        self.system
            .bodies
            .iter()
            .filter_map(|b| b.orbit.as_ref())
            .map(|o| o.period)
            .fold(0.0_f64, f64::max)
    }

    /// Reference to the stored solar system.
    pub const fn system(&self) -> &SolarSystem {
        &self.system
    }

    /// Extract massive body spline data for sharing with worker threads.
    ///
    /// Returns `(system_index, GM, HermiteSamples)` for each massive body.
    /// Workers can build an `EphemerisCache::from_timeline_data()` from this,
    /// ensuring body positions are identical to the timeline's (no re-integration).
    pub fn massive_body_data(&self) -> Vec<(usize, f64, HermiteSamples)> {
        self.massive
            .iter()
            .enumerate()
            .map(|(i, bt)| (bt.system_idx, self.massive_mu[i], bt.samples.clone()))
            .collect()
    }
}

/// Pre-computed extension data that can be computed on a background thread
/// and then applied to the timeline on the main thread.
pub struct TimelineExtension {
    /// New samples for each massive body (indexed by internal massive index).
    new_samples: Vec<Vec<(f64, DVec2, DVec2)>>,
    /// The duration of the extension.
    duration: f64,
    /// The orrery state at the end of the extension.
    orrery: Orrery,
}

impl TimelineExtension {
    /// Compute a timeline extension on a background thread.
    ///
    /// Takes a clone of the orrery at the end of the current timeline and
    /// integrates forward by `duration` seconds with step size `dt`.
    #[allow(clippy::while_float)]
    pub fn compute(
        mut orrery: Orrery,
        index_map: &[(bool, usize)],
        n_massive: usize,
        end_time: f64,
        duration: f64,
        dt: f64,
        cancel: &crate::worker::CancelToken,
    ) -> Option<Self> {
        let new_end = end_time + duration;
        let mut all_new: Vec<Vec<(f64, DVec2, DVec2)>> =
            (0..n_massive).map(|_| Vec::new()).collect();

        // Build a temporary list of massive body system indices for recording
        let massive_indices: Vec<usize> = index_map
            .iter()
            .enumerate()
            .filter_map(|(sys_idx, &(is_massive, _))| is_massive.then_some(sys_idx))
            .collect();

        let mut t = end_time;
        while t < dt.mul_add(-0.5, new_end) {
            if cancel.is_cancelled() {
                return None;
            }
            let step = dt.min(new_end - t);
            orrery.step(step);
            t = orrery.time();

            // Record positions/velocities
            for (internal_idx, &sys_idx) in massive_indices.iter().enumerate() {
                let pos = orrery.body_position(sys_idx);
                let vel = if sys_idx == 0 {
                    DVec2::ZERO
                } else {
                    let (is_sig, reb_idx) = index_map[sys_idx];
                    if is_sig {
                        orrery.particle_velocity(reb_idx)
                    } else {
                        unreachable!()
                    }
                };
                all_new[internal_idx].push((t, pos, vel));
            }
        }

        Some(Self { new_samples: all_new, duration, orrery })
    }

    /// Merge new samples into massive body data tuples for building an
    /// `EphemerisCache` on a background thread.
    ///
    /// Each element of `data` is `(system_idx, mu, HermiteSamples)` in the
    /// same order as the timeline's internal massive body list.
    pub fn merge_into(self, data: &mut [(usize, f64, crate::hermite::HermiteSamples)]) {
        for (i, new_samples) in self.new_samples.into_iter().enumerate() {
            if i < data.len() && !new_samples.is_empty() {
                data[i].2.append_samples(&new_samples);
            }
        }
    }
}

impl WorldTimeline {
    /// Apply a pre-computed extension to the timeline.
    ///
    /// This is fast (just `Vec::extend`) and safe to call on the main thread.
    /// If the timeline has already been extended past the worker's starting
    /// point (e.g. by `ensure_orbit_coverage_at`), overlapping samples are
    /// filtered out so `append_samples` continuity is preserved.
    pub fn apply_extension(&mut self, ext: TimelineExtension) {
        for (i, body) in self.massive.iter_mut().enumerate() {
            let existing_end = body.samples.t_end();
            let filtered: Vec<_> =
                ext.new_samples[i].iter().copied().filter(|&(t, _, _)| t > existing_end).collect();
            if !filtered.is_empty() {
                body.samples.append_samples(&filtered);
            }
        }
        let new_end = self.end_time + ext.duration;
        if new_end > self.end_time {
            self.end_time = new_end;
        }
        self.orrery = ext.orrery;
    }

    /// Sampling interval (seconds).
    pub const fn dt(&self) -> f64 {
        self.dt
    }

    /// Clone of the index map for use in background extension computation.
    pub fn index_map(&self) -> Vec<(bool, usize)> {
        self.index_map.clone()
    }

    /// Number of massive bodies tracked by this timeline.
    pub fn n_massive(&self) -> usize {
        self.massive.len()
    }
}

impl std::fmt::Debug for WorldTimeline {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WorldTimeline")
            .field("start_time", &self.start_time)
            .field("end_time", &self.end_time)
            .field("dt", &self.dt)
            .field("massive", &self.massive.len())
            .finish_non_exhaustive()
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
    fn test_new_creates_splines() {
        let system = simple_system();
        let tl = WorldTimeline::new(&system, 0.0, 86_400.0 * 30.0, 3600.0);
        assert!(tl.end_time() > 0.0);
    }

    #[test]
    fn test_positions_at_t0_match_system() {
        let system = simple_system();
        let tl = WorldTimeline::new(&system, 0.0, 86_400.0 * 30.0, 3600.0);
        for i in 0..system.bodies.len() {
            let sys_pos = system.body_position(i, 0.0);
            let tl_pos = tl.body_position(i, 0.0);
            let dist = sys_pos.distance(tl_pos);
            assert!(dist < 1e6, "body {i}: sys={sys_pos:?}, tl={tl_pos:?}, d={dist}");
        }
    }

    #[test]
    fn test_positions_match_orrery() {
        let system = simple_system();
        let t_end = 86_400.0 * 30.0;
        let tl = WorldTimeline::new(&system, 0.0, t_end, 60.0);

        let mut orrery = Orrery::new(&system, 0.0);
        let dt = 3600.0;
        for _ in 0..100 {
            orrery.step(dt);
            let t = orrery.time();
            for i in 1..system.bodies.len() {
                let orr_pos = orrery.body_position(i);
                let tl_pos = tl.body_position(i, t);
                let r = orr_pos.length().max(1.0);
                let err = orr_pos.distance(tl_pos) / r;
                assert!(err < 0.001, "body {i} at t={t}: err={err}");
            }
        }
    }

    #[test]
    fn test_gravity_matches_orrery() {
        let system = simple_system();
        let tl = WorldTimeline::new(&system, 0.0, 86_400.0, 60.0);
        let orrery = Orrery::new(&system, 0.0);
        let test_pos = DVec2::new(AU, 0.0);

        let g_orrery = orrery.gravity_at(test_pos);
        let g_tl = tl.gravity_at(test_pos, 0.0);

        let err = (g_orrery - g_tl).length() / g_orrery.length().max(1e-20);
        assert!(err < 0.001, "gravity mismatch: err={err}");
    }

    #[test]
    fn test_orbit_points_count() {
        let system = simple_system();
        let tl = WorldTimeline::new(&system, 0.0, 86_400.0 * 365.0, 3600.0);
        let period = system.bodies[1].orbit.as_ref().unwrap().period;
        let points = tl.orbit_points(1, 0.0, period, 256);
        assert_eq!(points.len(), 257); // n_points + 1
    }

    #[test]
    fn test_orbit_points_empty() {
        let system = simple_system();
        let tl = WorldTimeline::new(&system, 0.0, 86_400.0 * 365.0, 3600.0);
        assert!(tl.orbit_points(1, 0.0, 0.0, 256).is_empty());
        assert!(tl.orbit_points(1, 0.0, 1000.0, 0).is_empty());
        // Star (body 0) has no orbit
        assert!(tl.orbit_points(0, 0.0, 1000.0, 256).is_empty());
    }

    #[test]
    fn test_orbit_points_with_coverage() {
        // After ensure_orbit_coverage_at, orbit_points covers a full period.
        let system = simple_system();
        let period = system.bodies[1].orbit.as_ref().unwrap().period;
        let mut tl = WorldTimeline::new(&system, 0.0, period * 0.25, 3600.0);
        tl.ensure_orbit_coverage_at(0.0);
        let points = tl.orbit_points(1, 0.0, period, 256);
        assert_eq!(points.len(), 257);
        // Points should trace a roughly circular orbit (all at similar distance)
        let r0 = points[0].length();
        for p in &points {
            let err = (p.length() - r0).abs() / r0;
            assert!(err < 0.1);
        }
    }

    #[test]
    fn test_ensure_orbit_coverage_extends_buffer() {
        let system = simple_system();
        let max_period = system
            .bodies
            .iter()
            .filter_map(|b| b.orbit.as_ref())
            .map(|o| o.period)
            .fold(0.0_f64, f64::max);
        let mut tl = WorldTimeline::new(&system, 0.0, 86_400.0, 3600.0);
        assert!(tl.end_time() < max_period);
        tl.ensure_orbit_coverage_at(0.0);
        assert!(tl.end_time() >= max_period);
    }

    #[test]
    fn test_ensure_orbit_coverage_at_future_time() {
        let system = simple_system();
        let max_period = system
            .bodies
            .iter()
            .filter_map(|b| b.orbit.as_ref())
            .map(|o| o.period)
            .fold(0.0_f64, f64::max);
        let mut tl = WorldTimeline::new(&system, 0.0, 86_400.0 * 365.0, 3600.0);
        tl.ensure_orbit_coverage_at(0.0);
        let old_end = tl.end_time();
        // Advance game time — need new orbit coverage ahead
        let future = max_period * 0.5;
        tl.ensure_orbit_coverage_at(future);
        assert!(tl.end_time() >= future + max_period);
        assert!(tl.end_time() > old_end);
    }

    #[test]
    fn test_max_orbit_period() {
        let system = simple_system();
        let tl = WorldTimeline::new(&system, 0.0, 86_400.0, 3600.0);
        let max_p = tl.max_orbit_period();
        assert!(max_p > 86_400.0); // at least 1 day
    }

    #[test]
    fn test_extend_increases_range() {
        let system = simple_system();
        let mut tl = WorldTimeline::new(&system, 0.0, 86_400.0 * 30.0, 3600.0);
        let old_end = tl.end_time();
        tl.extend(86_400.0 * 30.0);
        assert!(tl.end_time() > old_end);
    }

    #[test]
    fn test_extend_positions_continuous() {
        let system = simple_system();
        let horizon = 86_400.0 * 30.0;
        let mut tl = WorldTimeline::new(&system, 0.0, horizon, 3600.0);
        let pos_before = tl.body_position(1, horizon);
        tl.extend(86_400.0 * 30.0);
        let pos_after = tl.body_position(1, horizon);
        // Positions at the extension boundary should be very close
        let err = pos_before.distance(pos_after);
        assert!(err < 1e6, "discontinuity at extension: {err}");
    }

    #[test]
    fn test_orrery_at() {
        let system = simple_system();
        let tl = WorldTimeline::new(&system, 0.0, 86_400.0, 3600.0);
        let orrery = tl.orrery_at(0.0);
        assert!(orrery.time().abs() < 1.0);
    }

    #[test]
    fn test_debug_impl() {
        let system = simple_system();
        let tl = WorldTimeline::new(&system, 0.0, 86_400.0, 3600.0);
        let debug = format!("{tl:?}");
        assert!(debug.contains("WorldTimeline"));
    }

    #[test]
    fn test_star_at_origin() {
        let system = simple_system();
        let tl = WorldTimeline::new(&system, 0.0, 86_400.0, 3600.0);
        let pos = tl.body_position(0, 43_200.0);
        assert!(pos.length() < 1.0);
    }

    #[test]
    fn test_body_velocity_nonzero() {
        let system = simple_system();
        let tl = WorldTimeline::new(&system, 0.0, 86_400.0, 60.0);
        let vel = tl.body_velocity(1, 0.0);
        assert!(vel.length() > 1000.0);
    }

    #[test]
    fn test_start_time() {
        let system = simple_system();
        let tl = WorldTimeline::new(&system, 100.0, 86_400.0, 3600.0);
        assert!((tl.start_time() - 100.0).abs() < 1.0);
    }

    #[test]
    fn test_passive_body_uses_keplerian() {
        // Create a system that has passive bodies (moons)
        let system = SolarSystem::generate_test_system();
        // Find a passive body (moon)
        let passive_idx = system
            .bodies
            .iter()
            .position(|b| !is_significant(b.body_type, b.parent) && b.orbit.is_some());
        if let Some(idx) = passive_idx {
            let tl = WorldTimeline::new(&system, 0.0, 86_400.0, 3600.0);
            let pos = tl.body_position(idx, 0.0);
            assert!(pos.length() > 0.0);
        }
    }

    #[test]
    fn test_orrery_accessor() {
        let system = simple_system();
        let tl = WorldTimeline::new(&system, 0.0, 86_400.0, 3600.0);
        let orrery = tl.orrery();
        assert!(orrery.body_count() > 0);
    }

    #[test]
    fn test_orrery_mut_accessor() {
        let system = simple_system();
        let mut tl = WorldTimeline::new(&system, 0.0, 86_400.0, 3600.0);
        let orrery = tl.orrery_mut();
        orrery.step(60.0);
        assert!(orrery.time() > 0.0);
    }

    #[test]
    fn test_system_accessor() {
        let system = simple_system();
        let tl = WorldTimeline::new(&system, 0.0, 86_400.0, 3600.0);
        let sys = tl.system();
        assert_eq!(sys.bodies.len(), system.bodies.len());
    }

    #[test]
    fn test_massive_body_data_round_trip() {
        let system = simple_system();
        let tl = WorldTimeline::new(&system, 0.0, 86_400.0 * 30.0, 3600.0);
        let data = tl.massive_body_data();
        // Should have one entry per massive body
        assert_eq!(data.len(), tl.n_massive());
        // Verify spline data matches timeline queries at many sample times
        for &(sys_idx, _mu, ref samples) in &data {
            for step in 0..50 {
                let t = f64::from(step) * 3600.0;
                let (spline_pos, _) = samples.at(t);
                let tl_pos = tl.body_position(sys_idx, t);
                assert!(spline_pos.distance(tl_pos) < 1.0);
            }
        }
    }

    #[test]
    fn test_extend_with_dt_coarse() {
        let system = simple_system();
        let mut tl = WorldTimeline::new(&system, 0.0, 86_400.0 * 30.0, 3600.0);
        let old_end = tl.end_time();
        // Extend with daily sampling (coarser than initial hourly)
        tl.extend_with_dt(86_400.0 * 365.0, 86_400.0);
        assert!(tl.end_time() > 86_400.0_f64.mul_add(300.0, old_end));
        // Body positions in extended range should still be reasonable
        let t = 86_400.0_f64.mul_add(100.0, old_end);
        let pos = tl.body_position(1, t);
        let r = pos.length();
        assert!(r > 0.5 * AU);
        assert!(r < 5.0 * AU);
    }

    #[test]
    fn test_ensure_coverage_noop_when_sufficient() {
        let system = simple_system();
        let max_period = system
            .bodies
            .iter()
            .filter_map(|b| b.orbit.as_ref())
            .map(|o| o.period)
            .fold(0.0_f64, f64::max);
        // Create timeline longer than max period
        let mut tl = WorldTimeline::new(&system, 0.0, max_period * 2.0, 3600.0);
        let end_before = tl.end_time();
        tl.ensure_orbit_coverage_at(0.0);
        // Should not extend further — already sufficient
        assert!((tl.end_time() - end_before).abs() < 1.0);
    }

    #[test]
    fn test_dt_accessor() {
        let system = simple_system();
        let tl = WorldTimeline::new(&system, 0.0, 86_400.0, 3600.0);
        assert!((tl.dt() - 3600.0).abs() < 1.0);
    }

    #[test]
    fn test_index_map_and_n_massive() {
        let system = simple_system();
        let tl = WorldTimeline::new(&system, 0.0, 86_400.0, 3600.0);
        let map = tl.index_map();
        assert_eq!(map.len(), system.bodies.len());
        assert!(tl.n_massive() > 0);
    }

    #[test]
    fn test_timeline_extension_compute_and_apply() {
        let system = simple_system();
        let mut tl = WorldTimeline::new(&system, 0.0, 86_400.0 * 30.0, 3600.0);
        let old_end = tl.end_time();

        let cancel = crate::worker::CancelToken::new_for_test();
        let orrery = tl.orrery().clone();
        let index_map = tl.index_map();
        let n_massive = tl.n_massive();
        let ext = TimelineExtension::compute(
            orrery,
            &index_map,
            n_massive,
            old_end,
            86_400.0 * 30.0,
            3600.0,
            &cancel,
        );
        assert!(ext.is_some());
        tl.apply_extension(ext.unwrap());
        assert!(tl.end_time() > old_end);
        // Positions should be reasonable in the extended range
        let pos = tl.body_position(1, old_end + 86_400.0);
        assert!(pos.length() > 0.5 * AU);
    }

    #[test]
    fn test_timeline_extension_merge_into() {
        let system = simple_system();
        let tl = WorldTimeline::new(&system, 0.0, 86_400.0 * 30.0, 3600.0);
        let old_end = tl.end_time();

        let mut data = tl.massive_body_data();
        let old_t_end = data[0].2.t_end();

        let cancel = crate::worker::CancelToken::new_for_test();
        let ext = TimelineExtension::compute(
            tl.orrery().clone(),
            &tl.index_map(),
            tl.n_massive(),
            old_end,
            86_400.0 * 30.0,
            3600.0,
            &cancel,
        );
        assert!(ext.is_some());
        ext.unwrap().merge_into(&mut data);
        // Spline data should now cover the extended range
        assert!(data[0].2.t_end() > old_t_end);
    }

    #[test]
    fn test_timeline_extension_cancelled() {
        let system = simple_system();
        let tl = WorldTimeline::new(&system, 0.0, 86_400.0, 3600.0);

        let cancel = crate::worker::CancelToken::new_for_test();
        cancel.cancel();
        let ext = TimelineExtension::compute(
            tl.orrery().clone(),
            &tl.index_map(),
            tl.n_massive(),
            tl.end_time(),
            86_400.0 * 30.0,
            3600.0,
            &cancel,
        );
        assert!(ext.is_none());
    }
}
