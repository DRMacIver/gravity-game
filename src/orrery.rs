use glam::DVec2;

use crate::orbit::G;
use crate::rebound_ffi::RebSimulation;
use crate::world::{BodyType, SolarSystem};

/// Minimum distance from a body to clamp gravitational acceleration.
/// Used in `gravity_at()` for the ship (which is not a REBOUND particle).
pub const MIN_BODY_DISTANCE: f64 = 5e9;

/// Internal representation of a body that follows Keplerian motion
/// relative to its parent.
#[derive(Clone, Debug)]
struct PassiveBody {
    /// Index in the original `SolarSystem.bodies` array.
    system_idx: usize,
    /// Index of the parent in the REBOUND particle array, or `None` if
    /// the parent is itself passive (shouldn't happen with current rules).
    parent_significant_idx: Option<usize>,
    /// Keplerian elements for computing position relative to parent.
    elements: crate::orbit::OrbitalElements,
}

/// Gravitational body simulation backed by REBOUND's IAS15 integrator.
///
/// Significant bodies (Star, `GasGiant`, `IceGiant`, Rocky planets orbiting star)
/// are N-body integrated via REBOUND IAS15 (15th-order adaptive, machine-precision).
/// Passive bodies (Moon, Planetoid) use Keplerian elements relative to their parent.
pub struct Orrery {
    sim: RebSimulation,
    passive: Vec<PassiveBody>,
    /// Maps system body index -> (`is_significant`, `internal_index`).
    index_map: Vec<(bool, usize)>,
}

/// Whether a body should be N-body integrated (significant) or follow
/// Keplerian motion relative to its parent (passive).
pub fn is_significant(body_type: BodyType, parent: Option<usize>) -> bool {
    match body_type {
        BodyType::Star | BodyType::GasGiant | BodyType::IceGiant => true,
        BodyType::Rocky => parent == Some(0),
        BodyType::Moon | BodyType::Planetoid => false,
    }
}

impl Orrery {
    /// Construct an orrery from a solar system snapshot at a given time.
    ///
    /// Significant bodies are added to a REBOUND simulation with positions
    /// and velocities from Keplerian elements at `time`. Passive bodies
    /// store their elements for later evaluation.
    pub fn new(system: &SolarSystem, time: f64) -> Self {
        let n = system.bodies.len();
        let mut sim = RebSimulation::new();
        sim.set_g(G);
        sim.set_dt(3600.0);

        let mut passive = Vec::new();
        let mut index_map = vec![(false, 0_usize); n];

        // First pass: add significant bodies as REBOUND particles
        let mut sig_count = 0;
        for (i, body) in system.bodies.iter().enumerate() {
            if is_significant(body.body_type, body.parent) {
                let pos = system.body_position(i, time);
                let vel = if body.body_type == BodyType::Star {
                    DVec2::ZERO
                } else {
                    body.orbit
                        .as_ref()
                        .map_or(DVec2::ZERO, |o| o.velocity_at_time(time, system.star_mass))
                };
                index_map[i] = (true, sig_count);
                sim.add_particle(body.mass, pos.x, pos.y, vel.x, vel.y);
                sig_count += 1;
            }
        }

        // Set the simulation time to match the system snapshot
        sim.set_time(time);

        // Center on the star (most massive body)
        sim.move_to_heliocentric();

        // Second pass: passive bodies
        for (i, body) in system.bodies.iter().enumerate() {
            if !is_significant(body.body_type, body.parent) {
                let parent_idx = body.parent.unwrap_or(0);
                let parent_sig =
                    if index_map[parent_idx].0 { Some(index_map[parent_idx].1) } else { None };
                let elements = body
                    .orbit
                    .clone()
                    .unwrap_or_else(|| unreachable!("passive body without orbit"));
                let idx = passive.len();
                index_map[i] = (false, idx);
                passive.push(PassiveBody {
                    system_idx: i,
                    parent_significant_idx: parent_sig,
                    elements,
                });
            }
        }

        Self { sim, passive, index_map }
    }

    /// Advance all bodies by `dt` seconds.
    ///
    /// REBOUND's IAS15 integrator adaptively chooses internal step sizes
    /// for machine-precision accuracy. After integration, the simulation
    /// is recentered on the star (heliocentric frame).
    pub fn step(&mut self, dt: f64) {
        let t_target = self.sim.time() + dt;
        self.sim.integrate(t_target);
        self.sim.move_to_heliocentric();
    }

    /// Gravitational potential at an arbitrary position from all
    /// significant bodies. Returns `Phi` = sum(-G * `m_i` / |pos - `r_i`|).
    pub fn potential_at(&self, pos: DVec2) -> f64 {
        let mut phi = 0.0;
        let n = self.sim.particle_count();
        for i in 0..n {
            let body_pos = self.sim.particle_position(i);
            let body_mass = self.sim.particle_mass(i);
            let dist = (body_pos - pos).length().max(MIN_BODY_DISTANCE);
            phi -= G * body_mass / dist;
        }
        phi
    }

    /// Gravitational acceleration at an arbitrary position from all
    /// significant bodies. Used for the ship (which is not in the
    /// REBOUND simulation).
    pub fn gravity_at(&self, pos: DVec2) -> DVec2 {
        let mut accel = DVec2::ZERO;
        let n = self.sim.particle_count();
        for i in 0..n {
            let body_pos = self.sim.particle_position(i);
            let body_mass = self.sim.particle_mass(i);
            let diff = body_pos - pos;
            let dist = diff.length().max(MIN_BODY_DISTANCE);
            let dist_cubed = dist * dist * dist;
            accel += diff * (G * body_mass / dist_cubed);
        }
        accel
    }

    /// Position of any body in the system.
    ///
    /// Significant bodies: directly from REBOUND particle state.
    /// Passive bodies: parent position + Keplerian offset at current time.
    pub fn body_position(&self, idx: usize) -> DVec2 {
        let (is_sig, internal) = self.index_map[idx];
        if is_sig {
            self.sim.particle_position(internal)
        } else {
            let passive = &self.passive[internal];
            let parent_pos = passive
                .parent_significant_idx
                .map_or(DVec2::ZERO, |pi| self.sim.particle_position(pi));
            parent_pos + passive.elements.position_at_time(self.time())
        }
    }

    /// Velocity of a significant (REBOUND-integrated) body by its particle index.
    pub fn particle_velocity(&self, particle_idx: usize) -> DVec2 {
        self.sim.particle_velocity(particle_idx)
    }

    /// Current simulation time.
    pub fn time(&self) -> f64 {
        self.sim.time()
    }

    /// Total number of bodies tracked (significant + passive).
    pub fn body_count(&self) -> usize {
        self.index_map.len()
    }

    /// Number of significant bodies (REBOUND particles).
    pub fn significant_count(&self) -> usize {
        self.sim.particle_count()
    }

    /// Clone the REBOUND simulation and add a massless test particle.
    /// Returns the clone and the particle index.
    pub fn sim_with_test_particle(&self, pos: DVec2, vel: DVec2) -> (RebSimulation, usize) {
        let mut sim = self.sim.clone();
        let n_active = sim.particle_count() as i32;
        let idx = sim.add_particle(0.0, pos.x, pos.y, vel.x, vel.y);
        sim.set_n_active(n_active);
        (sim, idx)
    }

    /// Propagate a ship as a REBOUND test particle with impulsive burns.
    ///
    /// Clones the orrery's REBOUND sim, adds a massless test particle, and
    /// integrates alongside the massive bodies using IAS15. Burns are applied
    /// as instantaneous velocity changes at their scheduled times, with the
    /// integrator reset after each discontinuity.
    ///
    /// Returns `(final_position, final_velocity, waypoints)`.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss, clippy::while_float)]
    pub fn propagate_ship(
        &self,
        pos: DVec2,
        vel: DVec2,
        burns: &[(f64, DVec2)],
        t_end: f64,
        n_samples: i32,
    ) -> (DVec2, DVec2, Vec<DVec2>) {
        let (mut sim, tp_idx) = self.sim_with_test_particle(pos, vel);
        let t_start = sim.time();
        let total_time = t_end - t_start;
        let sample_dt = total_time / f64::from(n_samples.max(1));

        let mut waypoints = Vec::with_capacity(n_samples as usize + 1);
        waypoints.push(pos);

        let mut burn_idx = 0;
        let mut next_wp_time = t_start + sample_dt;

        let mut t = t_start;
        while t < t_end - 0.5 {
            // Check for burns before next waypoint
            if burn_idx < burns.len() && burns[burn_idx].0 <= next_wp_time {
                let burn_time = burns[burn_idx].0;
                if burn_time > t + 0.5 {
                    sim.integrate(burn_time);
                    sim.move_to_heliocentric();
                    t = burn_time;
                }
                // Apply impulsive burn
                let cur_pos = sim.particle_position(tp_idx);
                let cur_vel = sim.particle_velocity(tp_idx);
                let new_vel = cur_vel + burns[burn_idx].1;
                sim.set_particle_state(tp_idx, cur_pos.x, cur_pos.y, new_vel.x, new_vel.y);
                sim.reset_time(t);
                burn_idx += 1;
                continue;
            }

            // Integrate to next waypoint time or t_end
            let target = next_wp_time.min(t_end);
            sim.integrate(target);
            sim.move_to_heliocentric();
            t = target;

            if t >= next_wp_time - 0.5 {
                waypoints.push(sim.particle_position(tp_idx));
                next_wp_time += sample_dt;
            }
        }

        let final_pos = sim.particle_position(tp_idx);
        let final_vel = sim.particle_velocity(tp_idx);
        (final_pos, final_vel, waypoints)
    }
}

impl Clone for Orrery {
    fn clone(&self) -> Self {
        Self {
            sim: self.sim.clone(),
            passive: self.passive.clone(),
            index_map: self.index_map.clone(),
        }
    }
}

impl std::fmt::Debug for Orrery {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Orrery")
            .field("time", &self.time())
            .field("significant", &self.sim.particle_count())
            .field("passive", &self.passive.len())
            .field("index_map_len", &self.index_map.len())
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::orbit::AU;
    use crate::world::SolarSystem;

    #[test]
    fn test_new_from_simple() {
        let system = SolarSystem::generate_simple();
        let orrery = Orrery::new(&system, 0.0);
        assert_eq!(orrery.body_count(), 4);
        assert!(orrery.time().abs() < f64::EPSILON);
    }

    #[test]
    fn test_star_at_origin() {
        let system = SolarSystem::generate_simple();
        let orrery = Orrery::new(&system, 0.0);
        let pos = orrery.body_position(0);
        assert!(pos.length() < 1.0);
    }

    #[test]
    fn test_body_positions_match_keplerian_at_t0() {
        let system = SolarSystem::generate_simple();
        let orrery = Orrery::new(&system, 0.0);
        for i in 0..system.bodies.len() {
            let kep_pos = system.body_position(i, 0.0);
            let orr_pos = orrery.body_position(i);
            let dist = kep_pos.distance(orr_pos);
            assert!(dist < 1e6, "body {i} mismatch: kep={kep_pos:?}, orr={orr_pos:?}, dist={dist}");
        }
    }

    #[test]
    fn test_body_positions_match_keplerian_at_nonzero_time() {
        let system = SolarSystem::generate_simple();
        let t = 1e7;
        let orrery = Orrery::new(&system, t);
        for i in 0..system.bodies.len() {
            let kep_pos = system.body_position(i, t);
            let orr_pos = orrery.body_position(i);
            let dist = kep_pos.distance(orr_pos);
            assert!(dist < 1e6, "body {i} at t={t}: kep={kep_pos:?}, orr={orr_pos:?}, dist={dist}");
        }
    }

    #[test]
    fn test_step_advances_time() {
        let system = SolarSystem::generate_simple();
        let mut orrery = Orrery::new(&system, 0.0);
        orrery.step(3600.0);
        assert!((orrery.time() - 3600.0).abs() < 1.0);
    }

    #[test]
    fn test_step_moves_bodies() {
        let system = SolarSystem::generate_simple();
        let mut orrery = Orrery::new(&system, 0.0);
        let pos_before = orrery.body_position(1);
        for _ in 0..100 {
            orrery.step(3600.0);
        }
        let pos_after = orrery.body_position(1);
        assert!(pos_before.distance(pos_after) > 1e8);
    }

    #[test]
    fn test_star_stays_fixed() {
        let system = SolarSystem::generate_simple();
        let mut orrery = Orrery::new(&system, 0.0);
        for _ in 0..100 {
            orrery.step(3600.0);
        }
        let star_pos = orrery.body_position(0);
        assert!(star_pos.length() < 1.0);
    }

    #[test]
    fn test_gravity_at_origin_points_nowhere() {
        let system = SolarSystem::generate_simple();
        let orrery = Orrery::new(&system, 0.0);
        let g = orrery.gravity_at(DVec2::ZERO);
        assert!(g.length().is_finite());
    }

    #[test]
    fn test_gravity_at_far_point() {
        let system = SolarSystem::generate_simple();
        let orrery = Orrery::new(&system, 0.0);
        let far = DVec2::new(10.0 * AU, 0.0);
        let g = orrery.gravity_at(far);
        assert!(g.x < 0.0);
        assert!(g.length() > 0.0);
    }

    #[test]
    fn test_energy_conservation_short_integration() {
        let system = SolarSystem::generate_simple();
        let mut orrery = Orrery::new(&system, 0.0);

        let e0 = orrery.sim.energy();
        let dt = 3600.0;
        for _ in 0..1000 {
            orrery.step(dt);
        }
        let e1 = orrery.sim.energy();
        let drift = (e1 - e0).abs() / e0.abs();
        // IAS15 conserves energy well; small drift from heliocentric recentering
        assert!(drift < 1e-4, "energy drift: {drift}");
    }

    #[test]
    fn test_nbody_positions_near_keplerian_after_short_time() {
        let system = SolarSystem::generate_simple();
        let mut orrery = Orrery::new(&system, 0.0);
        let dt = 3600.0;
        let steps = 1000; // ~41 days
        for _ in 0..steps {
            orrery.step(dt);
        }
        let t = f64::from(steps) * dt;

        for i in 1..system.bodies.len() {
            let kep = system.body_position(i, t);
            let nbody = orrery.body_position(i);
            let r = kep.length().max(1.0);
            let err = kep.distance(nbody) / r;
            assert!(err < 0.05, "body {i} diverged: kep={kep:?}, nbody={nbody:?}, err={err}");
        }
    }

    #[test]
    fn test_clone_independence() {
        let system = SolarSystem::generate_simple();
        let mut orrery = Orrery::new(&system, 0.0);
        let clone = orrery.clone();
        orrery.step(3600.0);
        assert!(clone.time().abs() < 1.0);
        assert!((orrery.time() - 3600.0).abs() < 1.0);
    }

    #[test]
    fn test_is_significant_classification() {
        assert!(is_significant(BodyType::Star, None));
        assert!(is_significant(BodyType::GasGiant, Some(0)));
        assert!(is_significant(BodyType::IceGiant, Some(0)));
        assert!(is_significant(BodyType::Rocky, Some(0)));
        assert!(!is_significant(BodyType::Rocky, Some(5)));
        assert!(!is_significant(BodyType::Moon, Some(5)));
        assert!(!is_significant(BodyType::Planetoid, Some(0)));
    }

    #[test]
    fn test_multiple_steps_vs_single_large_step() {
        let system = SolarSystem::generate_simple();
        let mut orrery_small = Orrery::new(&system, 0.0);
        let mut orrery_large = Orrery::new(&system, 0.0);

        for _ in 0..100 {
            orrery_small.step(360.0);
        }
        orrery_large.step(36_000.0);

        // IAS15 adaptive stepping means both should give nearly identical results
        let pos_small = orrery_small.body_position(1);
        let pos_large = orrery_large.body_position(1);
        assert!(pos_small.distance(pos_large) < AU * 0.001);
    }

    #[test]
    fn test_reconstruct_from_keplerian_resets_drift() {
        let system = SolarSystem::generate_simple();
        let mut orrery = Orrery::new(&system, 0.0);

        for _ in 0..10_000 {
            orrery.step(3600.0);
        }
        let t = orrery.time();

        let fresh = Orrery::new(&system, t);

        for i in 1..system.bodies.len() {
            let old = orrery.body_position(i);
            let new = fresh.body_position(i);
            let r = old.length().max(1.0);
            let err = old.distance(new) / r;
            assert!(err < 0.1, "body {i} drift too large after reconstruction: {err}");
        }
    }

    #[test]
    fn test_sim_with_test_particle() {
        let system = SolarSystem::generate_simple();
        let orrery = Orrery::new(&system, 0.0);
        let pos = DVec2::new(AU, 0.0);
        let vel = DVec2::new(0.0, 30_000.0);
        let (sim, idx) = orrery.sim_with_test_particle(pos, vel);
        assert_eq!(idx, orrery.significant_count());
        assert_eq!(sim.particle_count(), orrery.significant_count() + 1);
    }

    #[test]
    fn test_potential_decreases_closer_to_star() {
        let system = SolarSystem::generate_simple();
        let orrery = Orrery::new(&system, 0.0);
        let far = orrery.potential_at(DVec2::new(5.0 * AU, 0.0));
        let near = orrery.potential_at(DVec2::new(1.0 * AU, 0.0));
        // Potential is negative; closer → more negative (deeper well)
        assert!(near < far);
    }

    #[test]
    fn test_potential_clamped_at_origin() {
        let system = SolarSystem::generate_simple();
        let orrery = Orrery::new(&system, 0.0);
        let phi = orrery.potential_at(DVec2::ZERO);
        assert!(phi.is_finite());
        assert!(phi < 0.0);
    }

    #[test]
    fn test_potential_symmetry() {
        let system = SolarSystem::generate_simple();
        let orrery = Orrery::new(&system, 0.0);
        let left = orrery.potential_at(DVec2::new(-3.0 * AU, 0.0));
        let right = orrery.potential_at(DVec2::new(3.0 * AU, 0.0));
        // Not exactly equal because planets break symmetry, but
        // dominated by central star so should be within ~10%
        let avg = (left.abs() + right.abs()) / 2.0;
        assert!((left - right).abs() / avg < 0.2);
    }

    #[test]
    fn test_potential_negative_everywhere() {
        let system = SolarSystem::generate_simple();
        let orrery = Orrery::new(&system, 0.0);
        for x in &[-2.0, 0.0, 2.0] {
            for y in &[-2.0, 0.0, 2.0] {
                let phi = orrery.potential_at(DVec2::new(x * AU, y * AU));
                assert!(phi < 0.0);
            }
        }
    }

    #[test]
    fn test_debug_impl() {
        let system = SolarSystem::generate_simple();
        let orrery = Orrery::new(&system, 0.0);
        let debug = format!("{orrery:?}");
        assert!(debug.contains("Orrery"));
    }

    #[test]
    fn test_passive_body_position() {
        let system = SolarSystem::generate_test_system();
        let passive_idx = system
            .bodies
            .iter()
            .position(|b| !is_significant(b.body_type, b.parent) && b.orbit.is_some());
        if let Some(idx) = passive_idx {
            let orrery = Orrery::new(&system, 0.0);
            let pos = orrery.body_position(idx);
            assert!(pos.length() > 0.0);
            // Should be near the Keplerian position
            let kep_pos = system.body_position(idx, 0.0);
            assert!(pos.distance(kep_pos) < AU * 0.01);
        }
    }

    #[test]
    fn test_propagate_ship_no_burns() {
        let system = SolarSystem::generate_simple();
        let orrery = Orrery::new(&system, 0.0);
        let pos = DVec2::new(AU, 0.0);
        let vel = DVec2::new(0.0, 30_000.0);
        let t_end = 86_400.0 * 10.0;
        let n = 100;
        let (final_pos, final_vel, waypoints) = orrery.propagate_ship(pos, vel, &[], t_end, n);
        assert!(waypoints.len() > 10);
        assert!(final_pos.length() > 0.0);
        assert!(final_vel.length() > 0.0);

        // Compare with simulate_with_orrery (ground truth)
        let (orrery_wps, _) = crate::transfer::simulate_with_orrery(&orrery, pos, vel, t_end, n);
        let orrery_end = *orrery_wps.last().unwrap();
        let err = final_pos.distance(orrery_end) / orrery_end.length().max(1.0);
        assert!(err < 0.01, "propagate_ship vs orrery: err={err}");
    }

    #[test]
    fn test_propagate_ship_with_burn() {
        let system = SolarSystem::generate_simple();
        let orrery = Orrery::new(&system, 0.0);
        let pos = DVec2::new(AU, 0.0);
        let vel = DVec2::new(0.0, 30_000.0);
        let t_end = 86_400.0 * 10.0;

        // Propagate without burn
        let (no_burn_end, _, _) = orrery.propagate_ship(pos, vel, &[], t_end, 100);

        // Propagate with a burn at t=0
        let burn = (0.0, DVec2::new(0.0, 1000.0));
        let (burn_end, _, wps) = orrery.propagate_ship(pos, vel, &[burn], t_end, 100);

        // Burn should cause divergence
        assert!(burn_end.distance(no_burn_end) > 1e6);
        assert!(wps.len() > 10);
    }

    #[test]
    fn test_propagate_ship_mid_trajectory_burn() {
        let system = SolarSystem::generate_simple();
        let orrery = Orrery::new(&system, 0.0);
        let pos = DVec2::new(AU, 0.0);
        let vel = DVec2::new(0.0, 30_000.0);
        let t_end = 86_400.0 * 10.0;

        // Burn at midpoint (exercises the burn_time > t + 0.5 branch)
        let burn_time = t_end / 2.0;
        let burn = (burn_time, DVec2::new(0.0, 1000.0));

        let (final_pos, _, wps) = orrery.propagate_ship(pos, vel, &[burn], t_end, 100);
        assert!(wps.len() > 10);
        assert!(final_pos.length() > 0.0);

        // Should differ from no-burn trajectory
        let (no_burn_end, _, _) = orrery.propagate_ship(pos, vel, &[], t_end, 100);
        assert!(final_pos.distance(no_burn_end) > 1e5);
    }

    #[test]
    fn test_propagate_ship_circular_orbit_stability() {
        let system = SolarSystem::generate_simple();
        let orrery = Orrery::new(&system, 0.0);
        let r = AU;
        let v = (G * system.star_mass / r).sqrt();
        let pos = DVec2::new(r, 0.0);
        let vel = DVec2::new(0.0, v);
        let period = 2.0 * std::f64::consts::PI * (r.powi(3) / (G * system.star_mass)).sqrt();

        let (final_pos, _, _) = orrery.propagate_ship(pos, vel, &[], period, 200);
        let drift = pos.distance(final_pos) / r;
        assert!(drift < 0.05, "circular orbit drift: {drift}");
    }

    mod proptests {
        use super::*;
        use proptest::prelude::*;

        proptest! {
            #[test]
            fn orrery_clone_produces_identical_positions(steps in 10..200u32) {
                let system = SolarSystem::generate_simple();
                let mut orrery = Orrery::new(&system, 0.0);
                let mut clone = orrery.clone();
                let dt = 3600.0;
                for _ in 0..steps {
                    orrery.step(dt);
                    clone.step(dt);
                }
                for i in 0..system.bodies.len() {
                    let a = orrery.body_position(i);
                    let b = clone.body_position(i);
                    prop_assert!(a.distance(b) < 1.0,
                        "body {i} diverged after {steps} steps: {a:?} vs {b:?}");
                }
            }
        }
    }
}
