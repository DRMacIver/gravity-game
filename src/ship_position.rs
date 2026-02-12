use glam::DVec2;

use crate::orrery::Orrery;

/// Ship physics state: position and velocity under gravitational forces.
///
/// # PHYSICS INVARIANT
///
/// The ship's position and velocity are PRIVATE. They may ONLY change
/// via `step()`, which integrates under real gravitational forces from
/// the REBOUND-backed Orrery. It is absolutely forbidden to set the
/// ship's position by any other means — no teleportation, no
/// analytical formula, no "close enough" shortcut. If the ship needs
/// to be somewhere, it must be simulated there under real physics.
///
/// The same invariant applies to trajectory preview waypoints: every
/// point the player sees comes from [`simulate_with_orrery`] in
/// `transfer.rs`, which uses identical Verlet + Orrery physics.
#[derive(Clone, Debug)]
pub struct ShipPosition {
    position: DVec2,
    velocity: DVec2,
}

impl ShipPosition {
    /// Create a new ship at the given position and velocity.
    pub const fn new(position: DVec2, velocity: DVec2) -> Self {
        Self { position, velocity }
    }

    /// Current position.
    pub const fn position(&self) -> DVec2 {
        self.position
    }

    /// Current velocity.
    pub const fn velocity(&self) -> DVec2 {
        self.velocity
    }

    /// Advance one split Velocity Verlet step under orrery gravity plus thrust.
    ///
    /// The orrery is advanced by `dt` between the two gravity evaluations,
    /// matching the formulation used in trajectory preview simulation.
    /// This ensures that the live ship physics and pre-computed trajectories
    /// use identical integration.
    ///
    /// # Panics
    ///
    /// Panics if `thrust` contains NaN or infinite values.
    pub fn step(&mut self, orrery: &mut Orrery, thrust: DVec2, dt: f64) {
        assert!(thrust.x.is_finite() && thrust.y.is_finite());

        let accel = orrery.gravity_at(self.position) + thrust;
        self.velocity += accel * (dt * 0.5);
        self.position += self.velocity * dt;
        orrery.step(dt);
        let accel_new = orrery.gravity_at(self.position) + thrust;
        self.velocity += accel_new * (dt * 0.5);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::orbit::AU;
    use crate::world::SolarSystem;

    fn tutorial_orrery() -> Orrery {
        let system = SolarSystem::generate_tutorial();
        Orrery::new(&system, 0.0)
    }

    #[test]
    fn test_new_and_accessors() {
        let pos = DVec2::new(AU, 0.0);
        let vel = DVec2::new(0.0, 30_000.0);
        let sp = ShipPosition::new(pos, vel);
        assert!((sp.position() - pos).length() < 1.0);
        assert!((sp.velocity() - vel).length() < 1.0);
    }

    #[test]
    fn test_step_moves_ship() {
        let mut orrery = tutorial_orrery();
        let pos = DVec2::new(AU, 0.0);
        let vel = DVec2::new(0.0, 30_000.0);
        let mut sp = ShipPosition::new(pos, vel);
        sp.step(&mut orrery, DVec2::ZERO, 3600.0);
        assert!(sp.position().distance(pos) > 1e5);
    }

    #[test]
    fn test_step_with_thrust() {
        let mut orrery_a = tutorial_orrery();
        let mut orrery_b = tutorial_orrery();
        let pos = DVec2::new(AU, 0.0);
        let vel = DVec2::new(0.0, 30_000.0);
        let mut sp_no_thrust = ShipPosition::new(pos, vel);
        let mut sp_thrust = ShipPosition::new(pos, vel);

        let thrust = DVec2::new(0.0, 1.0); // 1 m/s² thrust
        for _ in 0..100 {
            sp_no_thrust.step(&mut orrery_a, DVec2::ZERO, 3600.0);
            sp_thrust.step(&mut orrery_b, thrust, 3600.0);
        }
        // Thrust should cause divergence
        assert!(sp_no_thrust.position().distance(sp_thrust.position()) > 1e6);
    }

    #[test]
    #[should_panic(expected = "assertion failed")]
    fn test_step_nan_thrust_panics() {
        let mut orrery = tutorial_orrery();
        let mut sp = ShipPosition::new(DVec2::new(AU, 0.0), DVec2::ZERO);
        sp.step(&mut orrery, DVec2::new(f64::NAN, 0.0), 3600.0);
    }

    #[test]
    #[should_panic(expected = "assertion failed")]
    fn test_step_infinite_thrust_panics() {
        let mut orrery = tutorial_orrery();
        let mut sp = ShipPosition::new(DVec2::new(AU, 0.0), DVec2::ZERO);
        sp.step(&mut orrery, DVec2::new(f64::INFINITY, 0.0), 3600.0);
    }

    #[test]
    fn test_zero_thrust_coasting() {
        let mut orrery = tutorial_orrery();
        let pos = DVec2::new(AU, 0.0);
        let speed = (crate::orbit::G * 1.989e30 / AU).sqrt();
        let vel = DVec2::new(0.0, speed);
        let mut sp = ShipPosition::new(pos, vel);

        // Coast for one "orbit" — ship should stay at roughly AU distance
        let period =
            2.0 * std::f64::consts::PI * (AU.powi(3) / (crate::orbit::G * 1.989e30)).sqrt();
        let dt = 3600.0;
        let steps = (period / dt) as usize;
        for _ in 0..steps {
            sp.step(&mut orrery, DVec2::ZERO, dt);
        }
        let r = sp.position().length();
        assert!((r - AU).abs() / AU < 0.05);
    }

    #[test]
    fn test_clone_independence() {
        let mut orrery = tutorial_orrery();
        let pos = DVec2::new(AU, 0.0);
        let vel = DVec2::new(0.0, 30_000.0);
        let mut sp = ShipPosition::new(pos, vel);
        let clone = sp.clone();
        sp.step(&mut orrery, DVec2::ZERO, 3600.0);
        // Clone should not have moved
        assert!((clone.position() - pos).length() < 1.0);
    }

    #[test]
    fn test_energy_conservation_coasting() {
        let system = SolarSystem::generate_tutorial();
        let mut orrery = Orrery::new(&system, 0.0);
        let pos = DVec2::new(AU, 0.0);
        let speed = (crate::orbit::G * system.star_mass / AU).sqrt() * 1.1;
        let vel = DVec2::new(0.0, speed);
        let mut sp = ShipPosition::new(pos, vel);

        let energy = |p: DVec2, v: DVec2| -> f64 {
            let ke = 0.5 * v.length_squared();
            let r = p.length().max(1.0);
            let pe = -crate::orbit::G * system.star_mass / r;
            ke + pe
        };

        let e0 = energy(sp.position(), sp.velocity());
        let dt = 3600.0;
        for _ in 0..500 {
            sp.step(&mut orrery, DVec2::ZERO, dt);
        }
        let e1 = energy(sp.position(), sp.velocity());
        let drift = (e1 - e0).abs() / e0.abs();
        assert!(drift < 0.01, "energy drift: {drift}");
    }
}
