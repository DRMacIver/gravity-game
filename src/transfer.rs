use std::f64::consts::PI;

use glam::DVec2;

use crate::orbit::{orbital_speed, G};
use crate::ship::{nav_options, Ship};
use crate::world::SolarSystem;

#[allow(missing_docs)]
#[derive(Clone, Debug)]
pub struct TransferOption {
    pub label: String,
    pub delta_v: f64,
    pub travel_time: f64,
    pub fuel_required: f64,
    pub affordable: bool,
    pub waypoints: Vec<DVec2>,
}

/// Compute transfer options between two bodies.
pub fn compute_transfers(
    system: &SolarSystem,
    ship: &Ship,
    from_idx: usize,
    to_idx: usize,
    current_time: f64,
) -> Vec<TransferOption> {
    let from_pos = system.body_position(from_idx, current_time);
    let to_pos = system.body_position(to_idx, current_time);

    let r1 = from_pos.length().max(1.0);
    let r2 = to_pos.length().max(1.0);

    // Use semi-major axes for the Hohmann estimate so it matches rendered orbits
    let a1 = system.approx_star_distance(from_idx).max(r1);
    let a2 = system.approx_star_distance(to_idx).max(r2);

    let a_transfer = (a1 + a2) / 2.0;
    let hohmann_time = PI * (a_transfer.powi(3) / (G * system.star_mass)).sqrt();

    // Hohmann delta-v (two impulses) using semi-major axes
    let v1 = orbital_speed(system.star_mass, r1, a1);
    let v_transfer_depart = orbital_speed(system.star_mass, r1, a_transfer);
    let dv1 = (v_transfer_depart - v1).abs();

    let v2 = orbital_speed(system.star_mass, r2, a2);
    let v_transfer_arrive = orbital_speed(system.star_mass, r2, a_transfer);
    let dv2 = (v2 - v_transfer_arrive).abs();

    // Add escape/capture delta-v for moons
    let escape_dv = escape_delta_v(system, from_idx);
    let capture_dv = escape_delta_v(system, to_idx);

    let base_dv = (dv1 + dv2 + escape_dv + capture_dv).max(100.0);

    let num_options = nav_options(ship.nav_level);

    let time_multipliers: &[f64] = &[1.5, 1.0, 0.6, 0.35, 0.2, 0.1, 0.05];
    let dv_multipliers: &[f64] = &[0.8, 1.0, 1.6, 2.8, 5.0, 10.0, 20.0];
    let labels: &[&str] =
        &["Slow Drift", "Economy", "Standard", "Express", "Fast", "Emergency", "Maximum Burn"];

    let offset = (7 - num_options.min(7)) / 2;

    // Compute the orbital velocity at departure for the prograde direction
    let orbital_vel = departure_velocity(system, from_idx, current_time);

    let prograde = prograde_direction(from_pos, orbital_vel);
    let orbital_speed_val = orbital_vel.length();

    (0..num_options.min(7))
        .map(|i| {
            let idx = offset + i;
            let travel_time = hohmann_time * time_multipliers[idx];
            let delta_v = base_dv * dv_multipliers[idx];
            let fuel_required = ship.fuel_for_delta_v(delta_v).unwrap_or(f64::INFINITY);
            let affordable = fuel_required.is_finite() && fuel_required <= ship.fuel;

            // Derive transfer semi-major axis from this option's travel time:
            // T = π √(a³/GM) → a = (T/π)^(2/3) × (GM)^(1/3)
            let t_ratio = travel_time / PI;
            let a_option = (t_ratio * t_ratio * G * system.star_mass).cbrt();
            // Departure speed from vis-viva for this transfer orbit
            let v_depart = orbital_speed(system.star_mass, r1, a_option);
            let departure_vel = orbital_vel + prograde * (v_depart - orbital_speed_val);
            let waypoints =
                simulate_transfer(system.star_mass, from_pos, departure_vel, travel_time);

            TransferOption {
                label: labels[idx].to_string(),
                delta_v,
                travel_time,
                fuel_required,
                affordable,
                waypoints,
            }
        })
        .collect()
}

/// Compute escape delta-v for a moon (to leave its parent's gravity well).
fn escape_delta_v(system: &SolarSystem, body_idx: usize) -> f64 {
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
fn departure_velocity(system: &SolarSystem, body_idx: usize, time: f64) -> DVec2 {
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
fn star_orbiting_ancestor(system: &SolarSystem, body_idx: usize) -> (usize, &crate::world::Body) {
    let body = &system.bodies[body_idx];
    match body.parent {
        Some(0) | None => (body_idx, body),
        Some(parent_idx) => star_orbiting_ancestor(system, parent_idx),
    }
}

/// Prograde direction (perpendicular to radial, counterclockwise).
/// Uses the velocity direction if available, otherwise derives from position.
fn prograde_direction(pos: DVec2, vel: DVec2) -> DVec2 {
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

/// Simulate a transfer trajectory under the star's gravity using Velocity Verlet.
///
/// Starts at `departure_pos` with `departure_vel` and integrates for
/// `travel_time` seconds, recording 61 waypoints.
fn simulate_transfer(
    star_mass: f64,
    departure_pos: DVec2,
    departure_vel: DVec2,
    travel_time: f64,
) -> Vec<DVec2> {
    let steps = 60;
    let dt = travel_time / f64::from(steps);
    let mut pos = departure_pos;
    let mut vel = departure_vel;
    let mut waypoints = Vec::with_capacity(steps as usize + 1);
    waypoints.push(pos);

    for _ in 0..steps {
        // Velocity Verlet integration
        let r_sq = pos.length_squared();
        let r_len = r_sq.sqrt();
        let accel = -pos * (G * star_mass / (r_len * r_sq));
        let half_vel = vel + accel * (dt * 0.5);
        pos += half_vel * dt;
        let r_sq_new = pos.length_squared();
        let r_len_new = r_sq_new.sqrt();
        let accel_new = -pos * (G * star_mass / (r_len_new * r_sq_new));
        vel = half_vel + accel_new * (dt * 0.5);
        waypoints.push(pos);
    }
    waypoints
}

/// Interpolate ship position along a transfer at a given fraction (0.0 to 1.0).
pub fn interpolate_position(waypoints: &[DVec2], fraction: f64) -> DVec2 {
    if waypoints.is_empty() {
        return DVec2::ZERO;
    }
    if waypoints.len() == 1 || fraction <= 0.0 {
        return waypoints[0];
    }
    if fraction >= 1.0 {
        return *waypoints.last().unwrap();
    }
    let t = fraction * (waypoints.len() - 1) as f64;
    let i = t as usize;
    let frac = t - i as f64;
    let a = waypoints[i];
    let b = waypoints[(i + 1).min(waypoints.len() - 1)];
    a + (b - a) * frac
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::orbit::AU;
    use crate::ship::Ship;

    #[test]
    fn test_compute_transfers() {
        let system = SolarSystem::generate(42);
        let ship = Ship::new_starter();
        let inhabited = system.inhabited_indices();
        assert!(inhabited.len() >= 2);
        let options = compute_transfers(&system, &ship, inhabited[0], inhabited[1], 0.0);
        assert!(!options.is_empty());
        for opt in &options {
            assert!(opt.delta_v > 0.0);
            assert!(opt.travel_time > 0.0);
            assert!(!opt.label.is_empty());
            assert!(!opt.waypoints.is_empty());
        }
    }

    #[test]
    fn test_transfer_options_ordered() {
        let system = SolarSystem::generate(42);
        let ship = Ship::new_starter();
        let inhabited = system.inhabited_indices();
        let options = compute_transfers(&system, &ship, inhabited[0], inhabited[1], 0.0);
        for w in options.windows(2) {
            assert!(w[1].delta_v >= w[0].delta_v);
        }
    }

    #[test]
    fn test_interpolate_position() {
        let waypoints = vec![DVec2::new(0.0, 0.0), DVec2::new(1.0, 0.0), DVec2::new(2.0, 0.0)];
        let mid = interpolate_position(&waypoints, 0.5);
        assert!((mid.x - 1.0).abs() < 0.01);

        let start = interpolate_position(&waypoints, 0.0);
        assert!(start.x.abs() < 0.01);

        let end = interpolate_position(&waypoints, 1.0);
        assert!((end.x - 2.0).abs() < 0.01);
    }

    #[test]
    fn test_interpolate_empty() {
        assert_eq!(interpolate_position(&[], 0.5), DVec2::ZERO);
    }

    #[test]
    fn test_interpolate_single() {
        let waypoints = vec![DVec2::new(5.0, 3.0)];
        let pos = interpolate_position(&waypoints, 0.5);
        assert_eq!(pos, DVec2::new(5.0, 3.0));
    }

    #[test]
    fn test_escape_delta_v_star_child() {
        let system = SolarSystem::generate(42);
        let planetoid_idx = system
            .bodies
            .iter()
            .position(|b| b.body_type == crate::world::BodyType::Planetoid)
            .unwrap();
        let dv = escape_delta_v(&system, planetoid_idx);
        assert!(dv.abs() < 1e-6);
    }

    #[test]
    fn test_escape_delta_v_moon() {
        let system = SolarSystem::generate(42);
        let moon_idx = system
            .bodies
            .iter()
            .position(|b| {
                b.body_type == crate::world::BodyType::Moon
                    && b.parent.is_some_and(|p| system.bodies[p].parent.is_some())
            })
            .unwrap();
        let dv = escape_delta_v(&system, moon_idx);
        assert!(dv > 0.0, "moon should have escape delta-v");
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
        assert_eq!(waypoints.len(), 61);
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
        // Verlet with 60 steps gives ~1% accuracy on Hohmann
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
            assert!(r >= r1 * 0.98, "waypoint at r={r} below r1={r1}");
            assert!(r <= r2 * 1.02, "waypoint at r={r} above r2={r2}");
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
    fn test_departure_velocity_planet() {
        let system = SolarSystem::generate(42);
        let planet_idx = system
            .bodies
            .iter()
            .position(|b| b.body_type == crate::world::BodyType::Rocky)
            .unwrap();
        let vel = departure_velocity(&system, planet_idx, 0.0);
        assert!(vel.length() > 0.0);
    }

    #[test]
    fn test_departure_velocity_moon() {
        let system = SolarSystem::generate(42);
        let moon_idx =
            system.bodies.iter().position(|b| b.body_type == crate::world::BodyType::Moon).unwrap();
        let vel = departure_velocity(&system, moon_idx, 0.0);
        // Moon velocity should come from its star-orbiting parent
        assert!(vel.length() > 0.0);
    }

    #[test]
    fn test_departure_velocity_star() {
        let system = SolarSystem::generate(42);
        let vel = departure_velocity(&system, 0, 0.0);
        assert!(vel.length() < 1e-6);
    }

    #[test]
    fn test_star_orbiting_ancestor_planet() {
        let system = SolarSystem::generate(42);
        let planet_idx = system
            .bodies
            .iter()
            .position(|b| b.body_type == crate::world::BodyType::Rocky)
            .unwrap();
        let (anc_idx, _) = star_orbiting_ancestor(&system, planet_idx);
        assert_eq!(anc_idx, planet_idx);
    }

    #[test]
    fn test_star_orbiting_ancestor_moon() {
        let system = SolarSystem::generate(42);
        let moon_idx =
            system.bodies.iter().position(|b| b.body_type == crate::world::BodyType::Moon).unwrap();
        let (anc_idx, _) = star_orbiting_ancestor(&system, moon_idx);
        // Ancestor should be the parent planet (orbits the star)
        let parent_idx = system.bodies[moon_idx].parent.unwrap();
        assert_eq!(anc_idx, parent_idx);
    }

    #[test]
    fn test_star_orbiting_ancestor_star() {
        let system = SolarSystem::generate(42);
        let (anc_idx, _) = star_orbiting_ancestor(&system, 0);
        assert_eq!(anc_idx, 0);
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
        // Should be perpendicular to radial (counterclockwise) = +Y
        assert!((dir.y - 1.0).abs() < 0.01);
    }

    #[test]
    fn test_prograde_zero_position_and_velocity() {
        let dir = prograde_direction(DVec2::ZERO, DVec2::ZERO);
        assert!((dir.x - 1.0).abs() < 0.01);
    }

    #[test]
    fn test_transfer_options_have_different_trajectories() {
        let system = SolarSystem::generate_tutorial();
        let mut ship = Ship::new_starter();
        ship.exhaust_velocity = 500_000.0;
        ship.fuel = 100_000.0;
        ship.fuel_capacity = 100_000.0;
        ship.nav_level = 3;
        let options = compute_transfers(&system, &ship, 1, 2, 0.0);
        assert!(options.len() >= 2);
        // Last waypoints should differ between slow and fast options
        let slow_end = options.first().unwrap().waypoints.last().unwrap();
        let fast_end = options.last().unwrap().waypoints.last().unwrap();
        let dist = slow_end.distance(*fast_end);
        assert!(dist > 1e6, "different options should produce different endpoints");
    }
}
