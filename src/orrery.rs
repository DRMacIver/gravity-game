use glam::DVec2;

use crate::orbit::G;
use crate::world::{BodyType, SolarSystem};

/// Minimum distance from a body to clamp gravitational acceleration.
/// Must be large enough that `G * M_body / r_min^2 * dt` stays bounded for
/// coarse Verlet integration (200 steps over months-long transfers).
/// At 5e9 m from Jupiter: a ≈ 0.005 m/s², dv/step ≈ 750 m/s.
pub const MIN_BODY_DISTANCE: f64 = 5e9;

/// Internal representation of a body that is N-body integrated.
#[derive(Clone, Debug)]
struct SignificantBody {
    /// Index in the original `SolarSystem.bodies` array.
    system_idx: usize,
    mass: f64,
    position: DVec2,
    velocity: DVec2,
}

/// Internal representation of a body that follows Keplerian motion
/// relative to its parent.
#[derive(Clone, Debug)]
struct PassiveBody {
    /// Index in the original `SolarSystem.bodies` array.
    system_idx: usize,
    /// Index of the parent in the `significant` array, or `None` if
    /// the parent is itself passive (shouldn't happen with current rules).
    parent_significant_idx: Option<usize>,
    /// Keplerian elements for computing position relative to parent.
    elements: crate::orbit::OrbitalElements,
}

/// Gravitational body simulation.
///
/// Significant bodies (Star, `GasGiant`, `IceGiant`, Rocky planets orbiting star)
/// are N-body Velocity Verlet integrated. Passive bodies (Moon, Planetoid)
/// use Keplerian elements relative to their parent.
#[derive(Clone, Debug)]
pub struct Orrery {
    time: f64,
    significant: Vec<SignificantBody>,
    passive: Vec<PassiveBody>,
    /// Maps system body index → (`is_significant`, `internal_index`).
    index_map: Vec<(bool, usize)>,
}

/// Whether a body should be N-body integrated (significant) or follow
/// Keplerian motion relative to its parent (passive).
fn is_significant(body_type: BodyType, parent: Option<usize>) -> bool {
    match body_type {
        BodyType::Star | BodyType::GasGiant | BodyType::IceGiant => true,
        BodyType::Rocky => parent == Some(0),
        BodyType::Moon | BodyType::Planetoid => false,
    }
}

impl Orrery {
    /// Construct an orrery from a solar system snapshot at a given time.
    ///
    /// Significant bodies get their positions and velocities from
    /// Keplerian elements evaluated at `time`. Passive bodies store
    /// their elements for later evaluation.
    pub fn new(system: &SolarSystem, time: f64) -> Self {
        let n = system.bodies.len();
        let mut significant = Vec::new();
        let mut passive = Vec::new();
        let mut index_map = vec![(false, 0_usize); n];

        // First pass: classify and build significant bodies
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
                let idx = significant.len();
                index_map[i] = (true, idx);
                significant.push(SignificantBody {
                    system_idx: i,
                    mass: body.mass,
                    position: pos,
                    velocity: vel,
                });
            }
        }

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

        Self { time, significant, passive, index_map }
    }

    /// Advance all significant bodies by `dt` seconds using Velocity Verlet.
    /// The star (index 0 in significant) is kept fixed at the origin.
    #[allow(clippy::needless_range_loop)]
    pub fn step(&mut self, dt: f64) {
        let n = self.significant.len();

        // Compute accelerations at current positions
        let mut accels = vec![DVec2::ZERO; n];
        for i in 1..n {
            accels[i] = self.accel_on(i);
        }

        // Half-step velocities and full-step positions
        for i in 1..n {
            self.significant[i].velocity += accels[i] * (dt * 0.5);
            let vel = self.significant[i].velocity;
            self.significant[i].position += vel * dt;
        }

        // Compute accelerations at new positions
        let mut accels_new = vec![DVec2::ZERO; n];
        for i in 1..n {
            accels_new[i] = self.accel_on(i);
        }

        // Complete velocity step
        for i in 1..n {
            self.significant[i].velocity += accels_new[i] * (dt * 0.5);
        }

        self.time += dt;
    }

    /// Gravitational acceleration on significant body `i` from all other
    /// significant bodies.
    fn accel_on(&self, i: usize) -> DVec2 {
        let pos_i = self.significant[i].position;
        let mut accel = DVec2::ZERO;
        for (j, body) in self.significant.iter().enumerate() {
            if j == i {
                continue;
            }
            let diff = body.position - pos_i;
            let dist = diff.length().max(MIN_BODY_DISTANCE);
            let dist_cubed = dist * dist * dist;
            accel += diff * (G * body.mass / dist_cubed);
        }
        accel
    }

    /// Gravitational acceleration at an arbitrary position from all
    /// significant bodies.
    pub fn gravity_at(&self, pos: DVec2) -> DVec2 {
        let mut accel = DVec2::ZERO;
        for body in &self.significant {
            let diff = body.position - pos;
            let dist = diff.length().max(MIN_BODY_DISTANCE);
            let dist_cubed = dist * dist * dist;
            accel += diff * (G * body.mass / dist_cubed);
        }
        accel
    }

    /// Position of any body in the system.
    ///
    /// Significant bodies: directly from N-body state.
    /// Passive bodies: parent position + Keplerian offset at current time.
    pub fn body_position(&self, idx: usize) -> DVec2 {
        let (is_sig, internal) = self.index_map[idx];
        if is_sig {
            self.significant[internal].position
        } else {
            let passive = &self.passive[internal];
            let parent_pos = passive
                .parent_significant_idx
                .map_or(DVec2::ZERO, |pi| self.significant[pi].position);
            parent_pos + passive.elements.position_at_time(self.time)
        }
    }

    /// Current simulation time.
    pub const fn time(&self) -> f64 {
        self.time
    }

    /// Total number of bodies tracked (significant + passive).
    pub fn body_count(&self) -> usize {
        self.index_map.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::orbit::AU;
    use crate::world::SolarSystem;

    #[test]
    fn test_new_from_tutorial() {
        let system = SolarSystem::generate_tutorial();
        let orrery = Orrery::new(&system, 0.0);
        assert_eq!(orrery.body_count(), 4);
        assert!(orrery.time().abs() < f64::EPSILON);
    }

    #[test]
    fn test_new_from_full_system() {
        let system = SolarSystem::generate(42);
        let orrery = Orrery::new(&system, 0.0);
        assert_eq!(orrery.body_count(), system.bodies.len());
    }

    #[test]
    fn test_star_at_origin() {
        let system = SolarSystem::generate_tutorial();
        let orrery = Orrery::new(&system, 0.0);
        let pos = orrery.body_position(0);
        assert!(pos.length() < 1.0);
    }

    #[test]
    fn test_body_positions_match_keplerian_at_t0() {
        let system = SolarSystem::generate_tutorial();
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
        let system = SolarSystem::generate_tutorial();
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
        let system = SolarSystem::generate_tutorial();
        let mut orrery = Orrery::new(&system, 0.0);
        orrery.step(3600.0);
        assert!((orrery.time() - 3600.0).abs() < 1.0);
    }

    #[test]
    fn test_step_moves_bodies() {
        let system = SolarSystem::generate_tutorial();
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
        let system = SolarSystem::generate_tutorial();
        let mut orrery = Orrery::new(&system, 0.0);
        for _ in 0..100 {
            orrery.step(3600.0);
        }
        let star_pos = orrery.body_position(0);
        assert!(star_pos.length() < 1.0);
    }

    #[test]
    fn test_gravity_at_origin_points_nowhere() {
        let system = SolarSystem::generate_tutorial();
        let orrery = Orrery::new(&system, 0.0);
        // At the star's position, gravity from the star itself is clamped,
        // so we get a small value from the other bodies
        let g = orrery.gravity_at(DVec2::ZERO);
        assert!(g.length().is_finite());
    }

    #[test]
    fn test_gravity_at_far_point() {
        let system = SolarSystem::generate_tutorial();
        let orrery = Orrery::new(&system, 0.0);
        let far = DVec2::new(10.0 * AU, 0.0);
        let g = orrery.gravity_at(far);
        // Should point roughly toward the star (origin)
        assert!(g.x < 0.0);
        assert!(g.length() > 0.0);
    }

    #[test]
    fn test_energy_conservation_short_integration() {
        let system = SolarSystem::generate_tutorial();
        let mut orrery = Orrery::new(&system, 0.0);

        // Compute total energy of a single body (Alpha Station, idx 1)
        let compute_energy = |o: &Orrery| -> f64 {
            let sig = &o.significant[o.index_map[1].1];
            let ke = 0.5 * sig.velocity.length_squared();
            let mut pe = 0.0;
            for (j, body) in o.significant.iter().enumerate() {
                if j == o.index_map[1].1 {
                    continue;
                }
                let r = sig.position.distance(body.position).max(1.0);
                pe -= G * body.mass / r;
            }
            ke + pe
        };

        let e0 = compute_energy(&orrery);
        let dt = 3600.0;
        for _ in 0..1000 {
            orrery.step(dt);
        }
        let e1 = compute_energy(&orrery);
        let drift = (e1 - e0).abs() / e0.abs();
        assert!(drift < 0.01, "energy drift: {drift}");
    }

    #[test]
    fn test_nbody_positions_near_keplerian_after_short_time() {
        let system = SolarSystem::generate_tutorial();
        let mut orrery = Orrery::new(&system, 0.0);
        let dt = 3600.0;
        let steps = 1000; // ~41 days
        for _ in 0..steps {
            orrery.step(dt);
        }
        let t = f64::from(steps) * dt;

        // N-body positions should be close to Keplerian for a short period
        // (perturbations are small for planet-mass bodies around a star)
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
        let system = SolarSystem::generate_tutorial();
        let mut orrery = Orrery::new(&system, 0.0);
        let clone = orrery.clone();
        orrery.step(3600.0);
        // Clone should not have advanced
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
    fn test_full_system_significant_count() {
        let system = SolarSystem::generate(42);
        let orrery = Orrery::new(&system, 0.0);
        // Significant: star + gas giants + ice giants + rocky planets orbiting star
        let expected =
            system.bodies.iter().filter(|b| is_significant(b.body_type, b.parent)).count();
        assert_eq!(orrery.significant.len(), expected);
        assert!(expected < 15);
    }

    #[test]
    fn test_passive_body_follows_parent() {
        let system = SolarSystem::generate(42);
        let mut orrery = Orrery::new(&system, 0.0);

        // Find a moon
        let moon_idx = system.bodies.iter().position(|b| b.body_type == BodyType::Moon).unwrap();
        let parent_idx = system.bodies[moon_idx].parent.unwrap();

        let parent_pos_0 = orrery.body_position(parent_idx);
        let moon_pos_0 = orrery.body_position(moon_idx);
        let sep_0 = parent_pos_0.distance(moon_pos_0);

        // Step forward
        for _ in 0..100 {
            orrery.step(3600.0);
        }

        let parent_pos_1 = orrery.body_position(parent_idx);
        let moon_pos_1 = orrery.body_position(moon_idx);
        let sep_1 = parent_pos_1.distance(moon_pos_1);

        // Moon should still be near its parent (separation ~ SMA)
        let sma = system.bodies[moon_idx].orbit.as_ref().unwrap().semi_major_axis;
        assert!(sep_0 < sma * 2.0);
        assert!(sep_1 < sma * 2.0);
        // Parent should have moved
        assert!(parent_pos_0.distance(parent_pos_1) > 1e6);
    }

    #[test]
    fn test_gravity_at_is_finite() {
        let system = SolarSystem::generate(42);
        let orrery = Orrery::new(&system, 0.0);
        // Even very close to bodies, gravity should be finite due to MIN_BODY_DISTANCE
        for i in 0..system.bodies.len().min(20) {
            let pos = orrery.body_position(i);
            let g = orrery.gravity_at(pos);
            assert!(g.x.is_finite());
            assert!(g.y.is_finite());
        }
    }

    #[test]
    fn test_multiple_steps_vs_single_large_step() {
        let system = SolarSystem::generate_tutorial();
        let mut orrery_small = Orrery::new(&system, 0.0);
        let mut orrery_large = Orrery::new(&system, 0.0);

        // 100 steps of 360s vs 1 step of 36000s
        for _ in 0..100 {
            orrery_small.step(360.0);
        }
        orrery_large.step(36_000.0);

        // Small steps should be more accurate but both should be close
        // for short integration times
        let pos_small = orrery_small.body_position(1);
        let pos_large = orrery_large.body_position(1);
        assert!(pos_small.distance(pos_large) < AU * 0.01);
    }

    #[test]
    fn test_reconstruct_from_keplerian_resets_drift() {
        let system = SolarSystem::generate_tutorial();
        let mut orrery = Orrery::new(&system, 0.0);

        // Integrate forward
        for _ in 0..10_000 {
            orrery.step(3600.0);
        }
        let t = orrery.time();

        // Rebuild from Keplerian at the same time
        let fresh = Orrery::new(&system, t);

        // They should be close (within Keplerian vs N-body drift)
        for i in 1..system.bodies.len() {
            let old = orrery.body_position(i);
            let new = fresh.body_position(i);
            let r = old.length().max(1.0);
            let err = old.distance(new) / r;
            assert!(err < 0.1, "body {i} drift too large after reconstruction: {err}");
        }
    }
}
