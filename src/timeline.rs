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
    /// Uses `body_position()` within the pre-computed timeline range (N-body accurate
    /// for massive bodies, Keplerian for passive bodies). Beyond the buffer, massive
    /// bodies fall back to Keplerian orbit relative to their parent — this is a
    /// visual approximation only (not used for physics).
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
        let body = &self.system.bodies[sys_idx];
        let Some(orbit) = &body.orbit else { return vec![] };

        let dt = period / n_points as f64;
        (0..=n_points)
            .map(|i| {
                let t = (i as f64).mul_add(dt, t_center);
                if t <= self.end_time {
                    // Within buffer: use body_position() (N-body accurate)
                    self.body_position(sys_idx, t)
                } else {
                    // Beyond buffer: Keplerian position (visual approximation)
                    self.keplerian_position(sys_idx, orbit, t)
                }
            })
            .collect()
    }

    /// Keplerian position of a body at time `t` (for rendering beyond buffer).
    ///
    /// Recursively resolves parent chain using Keplerian orbits. Only used
    /// for orbit rendering when `t > end_time`.
    fn keplerian_position(
        &self,
        sys_idx: usize,
        orbit: &crate::orbit::OrbitalElements,
        t: f64,
    ) -> DVec2 {
        let body = &self.system.bodies[sys_idx];
        let parent_idx = body.parent.unwrap_or(0);
        let parent_pos = self.system.bodies[parent_idx].orbit.as_ref().map_or_else(
            || self.body_position(parent_idx, t),
            |parent_orbit| self.keplerian_position(parent_idx, parent_orbit, t),
        );
        parent_pos + orbit.position_at_time(t)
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

    /// Extend the timeline by `duration` seconds.
    ///
    /// Steps the internal orrery forward and appends samples to massive body splines.
    /// Passive bodies don't need extension — they use analytical Keplerian orbits.
    #[allow(clippy::while_float)]
    pub fn extend(&mut self, duration: f64) {
        let new_end = self.end_time + duration;
        let dt = self.dt;

        // Extend massive bodies
        let mut all_new: Vec<Vec<(f64, DVec2, DVec2)>> =
            self.massive.iter().map(|_| Vec::new()).collect();

        let mut t = self.end_time;
        while t < dt.mul_add(-0.5, new_end) {
            let step = dt.min(new_end - t);
            self.orrery.step(step);
            t = self.orrery.time();
            Self::record_massive(&self.orrery, &self.index_map, &self.massive, &mut all_new);
        }

        for (i, body) in self.massive.iter_mut().enumerate() {
            body.samples.append_samples(&all_new[i]);
        }

        self.end_time = new_end;
    }

    /// Reference to the stored solar system.
    pub const fn system(&self) -> &SolarSystem {
        &self.system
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

    fn tutorial_system() -> SolarSystem {
        SolarSystem::generate_tutorial()
    }

    #[test]
    fn test_new_creates_splines() {
        let system = tutorial_system();
        let tl = WorldTimeline::new(&system, 0.0, 86_400.0 * 30.0, 3600.0);
        assert!(tl.end_time() > 0.0);
    }

    #[test]
    fn test_positions_at_t0_match_system() {
        let system = tutorial_system();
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
        let system = tutorial_system();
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
        let system = tutorial_system();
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
        let system = tutorial_system();
        let tl = WorldTimeline::new(&system, 0.0, 86_400.0 * 365.0, 3600.0);
        let period = system.bodies[1].orbit.as_ref().unwrap().period;
        let points = tl.orbit_points(1, 0.0, period, 256);
        assert_eq!(points.len(), 257); // n_points + 1
    }

    #[test]
    fn test_orbit_points_empty() {
        let system = tutorial_system();
        let tl = WorldTimeline::new(&system, 0.0, 86_400.0 * 365.0, 3600.0);
        assert!(tl.orbit_points(1, 0.0, 0.0, 256).is_empty());
        assert!(tl.orbit_points(1, 0.0, 1000.0, 0).is_empty());
        // Star (body 0) has no orbit
        assert!(tl.orbit_points(0, 0.0, 1000.0, 256).is_empty());
    }

    #[test]
    fn test_orbit_points_full_even_beyond_buffer() {
        // Short timeline — period exceeds buffer, but orbit_points uses Keplerian
        // beyond the buffer for massive bodies, so full orbit is returned.
        let system = tutorial_system();
        let period = system.bodies[1].orbit.as_ref().unwrap().period;
        // Make timeline much shorter than the orbit period
        let short_horizon = period * 0.25;
        let tl = WorldTimeline::new(&system, 0.0, short_horizon, 3600.0);
        let points = tl.orbit_points(1, 0.0, period, 256);
        // Full orbit: 257 points (n_points + 1)
        assert_eq!(points.len(), 257);
    }

    #[test]
    fn test_orbit_points_beyond_end_time() {
        // When t_center is beyond the buffer, orbit still renders using
        // Keplerian fallback for massive bodies.
        let system = tutorial_system();
        let tl = WorldTimeline::new(&system, 0.0, 86_400.0, 3600.0);
        let points = tl.orbit_points(1, 86_400.0 + 1.0, 1000.0, 256);
        // Still returns full orbit (257 points) via Keplerian fallback
        assert_eq!(points.len(), 257);
    }

    #[test]
    fn test_orbit_points_moon_beyond_buffer() {
        use crate::orbit::OrbitalElements;
        use crate::world::{Body, BodyType};

        // System with star, planet, and moon — tests recursive keplerian_position
        let star_mass = 1.989e30;
        let planet_mass = 5.972e24;
        let system = SolarSystem {
            star_mass,
            bodies: vec![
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
                    orbit: Some(OrbitalElements::new(AU, 0.01, 0.0, 0.0, star_mass)),
                    inhabited: true,
                    settlement: Some(crate::economy::SettlementType::Colony),
                },
                Body {
                    name: "Moon".into(),
                    mass: 7e22,
                    radius: 1.7e6,
                    body_type: BodyType::Moon,
                    parent: Some(1),
                    orbit: Some(OrbitalElements::new(3.84e8, 0.05, 0.0, 0.0, planet_mass)),
                    inhabited: true,
                    settlement: Some(crate::economy::SettlementType::MiningOutpost),
                },
            ],
        };
        // Very short buffer — moon's orbit period exceeds it
        let moon_period = system.bodies[2].orbit.as_ref().unwrap().period;
        let tl = WorldTimeline::new(&system, 0.0, moon_period * 0.1, 60.0);
        // Query moon orbit beyond buffer — exercises keplerian_position recursion
        let points = tl.orbit_points(2, 0.0, moon_period, 64);
        assert_eq!(points.len(), 65);
        // All points should be near the planet's orbit (within planet SMA + moon SMA)
        let max_dist = AU + 3.84e8 + 1e9; // generous bound
        for p in &points {
            assert!(p.length() < max_dist);
        }
    }

    #[test]
    fn test_extend_increases_range() {
        let system = tutorial_system();
        let mut tl = WorldTimeline::new(&system, 0.0, 86_400.0 * 30.0, 3600.0);
        let old_end = tl.end_time();
        tl.extend(86_400.0 * 30.0);
        assert!(tl.end_time() > old_end);
    }

    #[test]
    fn test_extend_positions_continuous() {
        let system = tutorial_system();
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
        let system = tutorial_system();
        let tl = WorldTimeline::new(&system, 0.0, 86_400.0, 3600.0);
        let orrery = tl.orrery_at(0.0);
        assert!(orrery.time().abs() < 1.0);
    }

    #[test]
    fn test_debug_impl() {
        let system = tutorial_system();
        let tl = WorldTimeline::new(&system, 0.0, 86_400.0, 3600.0);
        let debug = format!("{tl:?}");
        assert!(debug.contains("WorldTimeline"));
    }

    #[test]
    fn test_star_at_origin() {
        let system = tutorial_system();
        let tl = WorldTimeline::new(&system, 0.0, 86_400.0, 3600.0);
        let pos = tl.body_position(0, 43_200.0);
        assert!(pos.length() < 1.0);
    }

    #[test]
    fn test_body_velocity_nonzero() {
        let system = tutorial_system();
        let tl = WorldTimeline::new(&system, 0.0, 86_400.0, 60.0);
        let vel = tl.body_velocity(1, 0.0);
        assert!(vel.length() > 1000.0);
    }

    #[test]
    fn test_start_time() {
        let system = tutorial_system();
        let tl = WorldTimeline::new(&system, 100.0, 86_400.0, 3600.0);
        assert!((tl.start_time() - 100.0).abs() < 1.0);
    }

    #[test]
    fn test_passive_body_uses_keplerian() {
        // Create a full system that has passive bodies (moons)
        let system = SolarSystem::generate_with_config(42, &crate::world::WorldConfig::default());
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
        let system = tutorial_system();
        let tl = WorldTimeline::new(&system, 0.0, 86_400.0, 3600.0);
        let orrery = tl.orrery();
        assert!(orrery.body_count() > 0);
    }

    #[test]
    fn test_orrery_mut_accessor() {
        let system = tutorial_system();
        let mut tl = WorldTimeline::new(&system, 0.0, 86_400.0, 3600.0);
        let orrery = tl.orrery_mut();
        orrery.step(60.0);
        assert!(orrery.time() > 0.0);
    }

    #[test]
    fn test_system_accessor() {
        let system = tutorial_system();
        let tl = WorldTimeline::new(&system, 0.0, 86_400.0, 3600.0);
        let sys = tl.system();
        assert_eq!(sys.bodies.len(), system.bodies.len());
    }
}
