//! Safe Rust wrapper around the REBOUND N-body library (C FFI).
//!
//! All unsafe code is contained in this module. The rest of the codebase
//! interacts with REBOUND exclusively through the safe [`RebSimulation`] API.

#![allow(unsafe_code)]

use glam::DVec2;

/// Opaque C type — we never inspect the struct layout directly.
/// All field access goes through C helper functions in `rebound_helpers.c`.
enum RebSimC {}

extern "C" {
    // ---- REBOUND core functions ----
    fn reb_simulation_create() -> *mut RebSimC;
    fn reb_simulation_free(r: *mut RebSimC);
    fn reb_simulation_copy(r: *mut RebSimC) -> *mut RebSimC;
    fn reb_simulation_integrate(r: *mut RebSimC, tmax: f64) -> i32;
    fn reb_simulation_energy(r: *mut RebSimC) -> f64;
    fn reb_simulation_move_to_hel(r: *mut RebSimC);
    fn reb_simulation_reset_integrator(r: *mut RebSimC);

    // ---- Helper accessors (rebound_helpers.c) ----
    fn reb_helper_get_t(r: *mut RebSimC) -> f64;
    fn reb_helper_set_t(r: *mut RebSimC, t: f64);
    fn reb_helper_get_N(r: *mut RebSimC) -> u32;
    fn reb_helper_set_G(r: *mut RebSimC, g: f64);
    fn reb_helper_set_dt(r: *mut RebSimC, dt: f64);
    fn reb_helper_set_exact_finish_time(r: *mut RebSimC, v: i32);
    fn reb_helper_set_integrator_ias15(r: *mut RebSimC);
    fn reb_helper_set_gravity_compensated(r: *mut RebSimC);
    fn reb_helper_set_N_active(r: *mut RebSimC, n: i32);
    fn reb_helper_add_particle(r: *mut RebSimC, m: f64, x: f64, y: f64, vx: f64, vy: f64);
    fn reb_helper_set_particle_pos_vel(r: *mut RebSimC, i: i32, x: f64, y: f64, vx: f64, vy: f64);
    fn reb_helper_particle_x(r: *mut RebSimC, i: i32) -> f64;
    fn reb_helper_particle_y(r: *mut RebSimC, i: i32) -> f64;
    fn reb_helper_particle_vx(r: *mut RebSimC, i: i32) -> f64;
    fn reb_helper_particle_vy(r: *mut RebSimC, i: i32) -> f64;
    fn reb_helper_particle_m(r: *mut RebSimC, i: i32) -> f64;
}

/// Safe RAII wrapper around a REBOUND N-body simulation.
///
/// Uses the IAS15 integrator (15th-order adaptive) with compensated-summation
/// gravity for machine-precision N-body integration.
pub struct RebSimulation {
    ptr: *mut RebSimC,
}

/// SAFETY: The simulation is a self-contained heap allocation with no
/// thread-local or shared mutable state. Moving it between threads is safe
/// as long as only one thread accesses it at a time (which Rust's ownership
/// model guarantees).
unsafe impl Send for RebSimulation {}

impl RebSimulation {
    /// Create a new simulation configured with IAS15 integrator and
    /// compensated-summation gravity.
    ///
    /// # Panics
    ///
    /// Panics if the underlying REBOUND C library returns a null pointer.
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        let ptr = unsafe { reb_simulation_create() };
        assert!(!ptr.is_null());
        unsafe {
            reb_helper_set_integrator_ias15(ptr);
            reb_helper_set_gravity_compensated(ptr);
            reb_helper_set_exact_finish_time(ptr, 1);
        }
        Self { ptr }
    }

    /// Set the gravitational constant G.
    pub fn set_g(&mut self, g: f64) {
        unsafe { reb_helper_set_G(self.ptr, g) }
    }

    /// Set the initial/suggested timestep.
    pub fn set_dt(&mut self, dt: f64) {
        unsafe { reb_helper_set_dt(self.ptr, dt) }
    }

    /// Current simulation time.
    pub fn time(&self) -> f64 {
        unsafe { reb_helper_get_t(self.ptr) }
    }

    /// Set the simulation time (for reuse / reset).
    pub fn set_time(&mut self, t: f64) {
        unsafe { reb_helper_set_t(self.ptr, t) }
    }

    /// Add a 2D particle (z = 0). Returns its index.
    pub fn add_particle(&mut self, m: f64, x: f64, y: f64, vx: f64, vy: f64) -> usize {
        let idx = self.particle_count();
        unsafe { reb_helper_add_particle(self.ptr, m, x, y, vx, vy) }
        idx
    }

    /// Integrate forward to absolute time `t_target`.
    pub fn integrate(&mut self, t_target: f64) {
        unsafe {
            reb_simulation_integrate(self.ptr, t_target);
        }
    }

    /// Number of particles in the simulation.
    pub fn particle_count(&self) -> usize {
        unsafe { reb_helper_get_N(self.ptr) as usize }
    }

    /// Position of particle `i` as a 2D vector.
    pub fn particle_position(&self, i: usize) -> DVec2 {
        let idx = i as i32;
        DVec2::new(unsafe { reb_helper_particle_x(self.ptr, idx) }, unsafe {
            reb_helper_particle_y(self.ptr, idx)
        })
    }

    /// Velocity of particle `i` as a 2D vector.
    pub fn particle_velocity(&self, i: usize) -> DVec2 {
        let idx = i as i32;
        DVec2::new(unsafe { reb_helper_particle_vx(self.ptr, idx) }, unsafe {
            reb_helper_particle_vy(self.ptr, idx)
        })
    }

    /// Mass of particle `i`.
    pub fn particle_mass(&self, i: usize) -> f64 {
        unsafe { reb_helper_particle_m(self.ptr, i as i32) }
    }

    /// Set position and velocity of particle `i`, clearing acceleration.
    pub fn set_particle_state(&mut self, i: usize, x: f64, y: f64, vx: f64, vy: f64) {
        unsafe { reb_helper_set_particle_pos_vel(self.ptr, i as i32, x, y, vx, vy) }
    }

    /// Reset time and integrator state. Used for sim reuse in Lambert solver.
    pub fn reset_time(&mut self, t: f64) {
        unsafe {
            reb_helper_set_t(self.ptr, t);
            reb_simulation_reset_integrator(self.ptr);
        }
    }

    /// Move to heliocentric frame (most massive body at origin).
    pub fn move_to_heliocentric(&mut self) {
        unsafe { reb_simulation_move_to_hel(self.ptr) }
    }

    /// Total energy (kinetic + potential). Useful for conservation tests.
    pub fn energy(&mut self) -> f64 {
        unsafe { reb_simulation_energy(self.ptr) }
    }

    /// Set the number of active (massive) particles. Particles with index
    /// >= `n` are treated as massless test particles.
    pub fn set_n_active(&mut self, n: i32) {
        unsafe { reb_helper_set_N_active(self.ptr, n) }
    }
}

impl Drop for RebSimulation {
    fn drop(&mut self) {
        unsafe { reb_simulation_free(self.ptr) }
    }
}

impl Clone for RebSimulation {
    fn clone(&self) -> Self {
        // reb_simulation_copy takes *mut but doesn't modify the source
        let ptr = unsafe { reb_simulation_copy(self.ptr) };
        assert!(!ptr.is_null());
        Self { ptr }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::orbit::{AU, G};
    use std::f64::consts::PI;

    #[test]
    fn test_create_and_drop() {
        let sim = RebSimulation::new();
        assert_eq!(sim.particle_count(), 0);
        assert!(sim.time().abs() < f64::EPSILON);
    }

    #[test]
    fn test_add_particle() {
        let mut sim = RebSimulation::new();
        sim.add_particle(1.989e30, 0.0, 0.0, 0.0, 0.0);
        assert_eq!(sim.particle_count(), 1);
        assert!((sim.particle_mass(0) - 1.989e30).abs() < 1.0);
    }

    #[test]
    fn test_set_g_and_integrate() {
        let mut sim = RebSimulation::new();
        sim.set_g(G);
        sim.set_dt(3600.0);

        let star_mass = 1.989e30;
        sim.add_particle(star_mass, 0.0, 0.0, 0.0, 0.0);
        let speed = (G * star_mass / AU).sqrt();
        sim.add_particle(0.0, AU, 0.0, 0.0, speed);
        sim.set_n_active(1);

        sim.integrate(86400.0);
        let pos = sim.particle_position(1);
        assert!(pos.length() > AU * 0.9);
        assert!(pos.length() < AU * 1.1);
    }

    #[test]
    fn test_circular_orbit_returns_to_start() {
        let mut sim = RebSimulation::new();
        sim.set_g(G);
        sim.set_dt(3600.0);

        let star_mass = 1.989e30;
        sim.add_particle(star_mass, 0.0, 0.0, 0.0, 0.0);
        let speed = (G * star_mass / AU).sqrt();
        sim.add_particle(0.0, AU, 0.0, 0.0, speed);
        sim.set_n_active(1);

        let period = 2.0 * PI * (AU.powi(3) / (G * star_mass)).sqrt();
        sim.integrate(period);
        sim.move_to_heliocentric();

        let pos = sim.particle_position(1);
        let drift = pos.distance(DVec2::new(AU, 0.0));
        assert!(drift / AU < 1e-6, "IAS15 circular orbit drift: {drift}");
    }

    #[test]
    fn test_energy_conservation() {
        let mut sim = RebSimulation::new();
        sim.set_g(G);
        sim.set_dt(3600.0);

        let star_mass = 1.989e30;
        sim.add_particle(star_mass, 0.0, 0.0, 0.0, 0.0);
        let speed = (G * star_mass / AU).sqrt() * 1.2;
        sim.add_particle(1e20, AU, 0.0, 0.0, speed);

        let e0 = sim.energy();
        let period = 2.0 * PI * (AU.powi(3) / (G * star_mass)).sqrt();
        sim.integrate(period * 10.0);
        let e1 = sim.energy();

        let drift = (e1 - e0).abs() / e0.abs();
        assert!(drift < 1e-10, "IAS15 energy drift: {drift}");
    }

    #[test]
    fn test_clone_independence() {
        let mut sim = RebSimulation::new();
        sim.set_g(G);
        sim.set_dt(3600.0);
        sim.add_particle(1.989e30, 0.0, 0.0, 0.0, 0.0);
        sim.add_particle(0.0, AU, 0.0, 0.0, 30_000.0);
        sim.set_n_active(1);

        let clone = sim.clone();
        sim.integrate(86400.0);

        assert!(clone.time().abs() < f64::EPSILON);
        assert!(sim.time() > 86000.0);
    }

    #[test]
    fn test_set_particle_state_and_reset() {
        let mut sim = RebSimulation::new();
        sim.set_g(G);
        sim.set_dt(3600.0);
        sim.add_particle(1.989e30, 0.0, 0.0, 0.0, 0.0);
        sim.add_particle(0.0, AU, 0.0, 0.0, 30_000.0);
        sim.set_n_active(1);

        sim.integrate(86400.0);
        let pos_after = sim.particle_position(1);
        assert!(pos_after.distance(DVec2::new(AU, 0.0)) > 1e8);

        sim.set_particle_state(1, AU, 0.0, 0.0, 30_000.0);
        sim.reset_time(0.0);
        sim.set_dt(3600.0);
        let pos_reset = sim.particle_position(1);
        assert!((pos_reset.x - AU).abs() < 1.0);
    }

    #[test]
    fn test_move_to_heliocentric() {
        let mut sim = RebSimulation::new();
        sim.set_g(G);
        sim.set_dt(3600.0);

        let star_mass = 1.989e30;
        let planet_mass = 1e27;
        sim.add_particle(star_mass, 0.0, 0.0, 0.0, 0.0);
        sim.add_particle(planet_mass, AU, 0.0, 0.0, 30_000.0);

        sim.integrate(86400.0);
        sim.move_to_heliocentric();
        let star_pos = sim.particle_position(0);
        assert!(star_pos.length() < 1.0, "star should be at origin after move_to_hel");
    }

    #[test]
    fn test_set_time() {
        let mut sim = RebSimulation::new();
        sim.set_time(1e7);
        assert!((sim.time() - 1e7).abs() < 1.0);
    }

    #[test]
    fn test_particle_velocity() {
        let mut sim = RebSimulation::new();
        sim.set_g(G);
        sim.set_dt(3600.0);
        sim.add_particle(1.989e30, 0.0, 0.0, 0.0, 0.0);
        sim.add_particle(0.0, AU, 0.0, 0.0, 30_000.0);
        sim.set_n_active(1);

        let vel = sim.particle_velocity(1);
        assert!((vel.y - 30_000.0).abs() < 1.0);
    }

    #[test]
    fn test_two_body_kepler() {
        let mut sim = RebSimulation::new();
        sim.set_g(G);
        sim.set_dt(3600.0);

        let star_mass = 1.989e30;
        sim.add_particle(star_mass, 0.0, 0.0, 0.0, 0.0);
        let r = AU;
        let speed = (G * star_mass / r).sqrt();
        sim.add_particle(0.0, r, 0.0, 0.0, speed);
        sim.set_n_active(1);

        let period = 2.0 * PI * (r.powi(3) / (G * star_mass)).sqrt();
        sim.integrate(period / 2.0);
        sim.move_to_heliocentric();

        let pos = sim.particle_position(1);
        // After half an orbit, should be at (-AU, 0) approximately
        assert!((pos.x + AU).abs() / AU < 1e-4, "half orbit x: {}", pos.x);
        assert!(pos.y.abs() / AU < 1e-4, "half orbit y: {}", pos.y);
    }
}
