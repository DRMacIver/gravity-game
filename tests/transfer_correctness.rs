//! Slow correctness tests for transfer helpers and N-body simulation.
//!
//! These tests exercise `simulate_with_orrery`, the Lambert solver,
//! and related N-body simulation functions.
//! They are too expensive for the coverage test suite.

use glam::DVec2;
use gravity_game::test_support::*;
use std::f64::consts::PI;

/// Helper: set up a Hohmann-like circular departure for simulation tests.
fn hohmann_departure(r1: f64, r2: f64) -> (DVec2, DVec2) {
    let star_mass = 1.989e30;
    let pos = DVec2::new(r1, 0.0);
    let a_t = (r1 + r2) / 2.0;
    let speed = orbital_speed(star_mass, r1, a_t);
    let vel = DVec2::new(0.0, speed);
    (pos, vel)
}

// --- Tests using generate_test_system (has all body types) ---

#[test]
fn test_escape_delta_v_star_child() {
    let system = SolarSystem::generate_test_system();
    let planetoid_idx =
        system.bodies.iter().position(|b| b.body_type == BodyType::Planetoid).unwrap();
    let dv = escape_delta_v(&system, planetoid_idx);
    assert!(dv.abs() < 1e-6);
}

#[test]
fn test_escape_delta_v_moon() {
    let system = SolarSystem::generate_test_system();
    let moon_idx = system
        .bodies
        .iter()
        .position(|b| {
            b.body_type == BodyType::Moon
                && b.parent.is_some_and(|p| system.bodies[p].parent.is_some())
        })
        .unwrap();
    let dv = escape_delta_v(&system, moon_idx);
    assert!(dv > 0.0);
}

#[test]
fn test_departure_velocity_planet() {
    let system = SolarSystem::generate_test_system();
    let planet_idx = system.bodies.iter().position(|b| b.body_type == BodyType::Rocky).unwrap();
    let vel = departure_velocity(&system, planet_idx, 0.0);
    assert!(vel.length() > 0.0);
}

#[test]
fn test_departure_velocity_moon() {
    let system = SolarSystem::generate_test_system();
    let moon_idx = system.bodies.iter().position(|b| b.body_type == BodyType::Moon).unwrap();
    let vel = departure_velocity(&system, moon_idx, 0.0);
    assert!(vel.length() > 0.0);
}

#[test]
fn test_departure_velocity_star() {
    let system = SolarSystem::generate_test_system();
    let vel = departure_velocity(&system, 0, 0.0);
    assert!(vel.length() < 1e-6);
}

#[test]
fn test_star_orbiting_ancestor_planet() {
    let system = SolarSystem::generate_test_system();
    let planet_idx = system.bodies.iter().position(|b| b.body_type == BodyType::Rocky).unwrap();
    let (anc_idx, _) = star_orbiting_ancestor(&system, planet_idx);
    assert_eq!(anc_idx, planet_idx);
}

#[test]
fn test_star_orbiting_ancestor_moon() {
    let system = SolarSystem::generate_test_system();
    let moon_idx = system.bodies.iter().position(|b| b.body_type == BodyType::Moon).unwrap();
    let (anc_idx, _) = star_orbiting_ancestor(&system, moon_idx);
    let parent_idx = system.bodies[moon_idx].parent.unwrap();
    assert_eq!(anc_idx, parent_idx);
}

#[test]
fn test_star_orbiting_ancestor_star() {
    let system = SolarSystem::generate_test_system();
    let (anc_idx, _) = star_orbiting_ancestor(&system, 0);
    assert_eq!(anc_idx, 0);
}

#[test]
fn test_star_orbiting_ancestor_for_moon() {
    let system = SolarSystem::generate_test_system();
    for (i, body) in system.bodies.iter().enumerate() {
        if body.body_type == BodyType::Moon {
            let (ancestor_idx, _ancestor_body) = star_orbiting_ancestor(&system, i);
            assert_ne!(ancestor_idx, 0);
            assert_eq!(system.bodies[ancestor_idx].parent, Some(0));
            break;
        }
    }
}

// --- Find min energy time ---

#[test]
fn test_find_min_energy_time() {
    let system = SolarSystem::generate_tutorial();
    let from_pos = system.body_position(1, 0.0);
    let r1 = from_pos.length();
    let r2 = system.approx_star_distance(2);
    let a_t = (r1 + r2) / 2.0;
    let hohmann_time = PI * (a_t.powi(3) / (G * system.star_mass)).sqrt();
    let orbital_vel = departure_velocity(&system, 1, 0.0);

    let (wait, best) = find_min_energy_time(&system, 1, 2, 0.0, system.star_mass, hohmann_time);
    assert!(wait >= 0.0);
    assert!(best > hohmann_time * 0.09);
    assert!(best < hohmann_time * 2.01);

    let depart_time = wait;
    let dep_pos = system.body_position(1, depart_time);
    let dep_orbital_vel = departure_velocity(&system, 1, depart_time);
    let opt_arrival = system.body_position(2, depart_time + best);
    let opt_vel = solve_lambert(system.star_mass, dep_pos, opt_arrival, best, dep_orbital_vel);
    let opt_dv = (opt_vel - dep_orbital_vel).length();

    let hoh_arrival = system.body_position(2, hohmann_time);
    let hoh_vel = solve_lambert(system.star_mass, from_pos, hoh_arrival, hohmann_time, orbital_vel);
    let hoh_dv = (hoh_vel - orbital_vel).length();
    assert!(opt_dv <= hoh_dv * 1.01);
}

#[test]
fn test_find_min_energy_time_returns_valid_result() {
    let system = SolarSystem::generate_tutorial();
    let star_mass = system.star_mass;
    let from_pos = system.body_position(1, 0.0);
    let r1 = from_pos.length();
    let r2 = system.approx_star_distance(2).max(1.0);
    let a_transfer = (r1 + r2) / 2.0;
    let hohmann_time = PI * (a_transfer.powi(3) / (G * star_mass)).sqrt();

    let (wait, travel) = find_min_energy_time(&system, 1, 2, 0.0, star_mass, hohmann_time);
    assert!(wait >= 0.0);
    assert!(travel > 0.0);
    assert!(travel.is_finite());
    assert!(wait.is_finite());
}

// --- N-body simulation tests ---

#[test]
fn test_orrery_simulate_near_star_only_for_tutorial() {
    let system = SolarSystem::generate_tutorial();
    let (pos, vel) = hohmann_departure(AU, 2.0 * AU);
    let travel_time = 1e7;

    let star_only = simulate_transfer(system.star_mass, pos, vel, travel_time);
    let orrery = Orrery::new(&system, 0.0);
    let (orrery_wps, _) = simulate_with_orrery(&orrery, pos, vel, travel_time, NUM_SAMPLES);

    assert_eq!(star_only.len(), orrery_wps.len());
    let end_star = *star_only.last().unwrap();
    let end_orrery = *orrery_wps.last().unwrap();
    assert!(end_star.distance(end_orrery) / AU < 0.05);
}

#[test]
fn test_orrery_simulate_deflects_with_gas_giant() {
    let system = SolarSystem::generate_test_system();
    let (pos, vel) = hohmann_departure(AU, 5.0 * AU);
    let r1 = AU;
    let r2 = 5.0 * AU;
    let a_t = (r1 + r2) / 2.0;
    let travel_time = PI * (a_t.powi(3) / (G * system.star_mass)).sqrt();

    let star_only = simulate_transfer(system.star_mass, pos, vel, travel_time);
    let orrery = Orrery::new(&system, 0.0);
    let (orrery_wps, _) = simulate_with_orrery(&orrery, pos, vel, travel_time, NUM_SAMPLES);

    let end_star = *star_only.last().unwrap();
    let end_orrery = *orrery_wps.last().unwrap();
    let deflection = end_star.distance(end_orrery);
    assert!(deflection > 1e6);
}

#[test]
fn test_orrery_simulate_returns_final_velocity() {
    let system = SolarSystem::generate_tutorial();
    let r = AU;
    let speed = orbital_speed(system.star_mass, r, r);
    let pos = DVec2::new(r, 0.0);
    let vel = DVec2::new(0.0, speed);
    let period = 2.0 * PI * (r.powi(3) / (G * system.star_mass)).sqrt();

    let orrery = Orrery::new(&system, 0.0);
    let (wps, final_vel) = simulate_with_orrery(&orrery, pos, vel, period, NUM_SAMPLES);

    assert_eq!(wps.len(), NUM_SAMPLES as usize + 1);
    assert!((final_vel.length() - speed).abs() / speed < 0.01);
}

#[test]
fn test_orrery_simulate_energy_conservation() {
    let system = SolarSystem::generate_tutorial();
    let r = AU;
    let speed = orbital_speed(system.star_mass, r, r);
    let pos = DVec2::new(r, 0.0);
    let vel = DVec2::new(0.0, speed);
    let period = 2.0 * PI * (r.powi(3) / (G * system.star_mass)).sqrt();

    let orrery = Orrery::new(&system, 0.0);
    let (wps, final_vel) = simulate_with_orrery(&orrery, pos, vel, period, NUM_SAMPLES);

    let e_start = speed.powi(2) / 2.0 - G * system.star_mass / r;
    let r_end = wps.last().unwrap().length();
    let e_end = final_vel.length_squared() / 2.0 - G * system.star_mass / r_end;
    let drift = (e_end - e_start).abs() / e_start.abs();
    assert!(drift < 0.01);
}

// --- Trajectory method tests ---

#[test]
fn test_trajectory_simulate_orrery() {
    let system = SolarSystem::generate_tutorial();
    let (pos, vel) = hohmann_departure(AU, 2.0 * AU);
    let orrery = Orrery::new(&system, 0.0);
    let traj = Trajectory::simulate_orrery(&orrery, pos, vel, 1e7, NUM_SAMPLES);

    assert_eq!(traj.waypoints().len(), NUM_SAMPLES as usize + 1);
    assert!((traj.travel_time() - 1e7).abs() < 1.0);
    assert!(traj.endpoint().length() > AU * 0.5);
}

#[test]
fn test_trajectory_simulate_and_accessors() {
    let system = SolarSystem::generate_tutorial();
    let orrery = Orrery::new(&system, 0.0);
    let (pos, vel) = hohmann_departure(AU, 2.0 * AU);
    let traj = Trajectory::simulate_orrery(&orrery, pos, vel, 1e7, NUM_SAMPLES);
    assert_eq!(traj.waypoints().len(), (NUM_SAMPLES + 1) as usize);
    assert!((traj.travel_time() - 1e7).abs() < 1.0);
    assert!(traj.endpoint().length() > AU * 0.5);
}

#[test]
fn test_trajectory_stitch_continuity() {
    let system = SolarSystem::generate_tutorial();
    let orrery = Orrery::new(&system, 0.0);
    let (pos, vel) = hohmann_departure(AU, 1.5 * AU);
    let traj1 = Trajectory::simulate_orrery(&orrery, pos, vel, 5e6, NUM_SAMPLES);
    let end1 = traj1.endpoint();
    let orrery2 = Orrery::new(&system, 5e6);
    let (_, vel2) = simulate_with_orrery(&orrery, pos, vel, 5e6, NUM_SAMPLES);
    let traj2 = Trajectory::simulate_orrery(&orrery2, end1, vel2, 5e6, NUM_SAMPLES);
    let stitched = Trajectory::stitch(&traj1, &traj2);
    let expected_len = (NUM_SAMPLES + 1 + NUM_SAMPLES) as usize;
    assert_eq!(stitched.waypoints().len(), expected_len);
    assert!((stitched.travel_time() - 1e7).abs() < 1.0);
}

#[test]
fn test_trajectory_position_at_bounds() {
    let system = SolarSystem::generate_tutorial();
    let orrery = Orrery::new(&system, 0.0);
    let (pos, vel) = hohmann_departure(AU, 2.0 * AU);
    let traj = Trajectory::simulate_orrery(&orrery, pos, vel, 1e7, NUM_SAMPLES);
    let start = traj.position_at(0.0);
    let end = traj.position_at(1.0);
    assert!(start.distance(pos) < 1.0);
    assert!(end.distance(traj.endpoint()) < 1.0);
}

// --- N-body correction tests ---

#[test]
fn test_nbody_correction_converges() {
    let system = SolarSystem::generate_tutorial();
    let orrery = Orrery::new(&system, 0.0);
    let from_pos = orrery.body_position(1);
    let vel = DVec2::new(0.0, 35_000.0);
    let corrected = correct_departure_for_nbody(&orrery, from_pos, 2, vel, 1e7, NUM_SAMPLES);
    assert!(corrected.x.is_finite());
    assert!(corrected.y.is_finite());
}

#[test]
fn test_nbody_correction_diverging_initial_guess() {
    let system = SolarSystem::generate_tutorial();
    let orrery = Orrery::new(&system, 0.0);
    let from_pos = orrery.body_position(1);
    let bad_vel = DVec2::new(-1e6, -1e6);
    let result = correct_departure_for_nbody(&orrery, from_pos, 2, bad_vel, 1e7, NUM_SAMPLES);
    assert!(result.x.is_finite());
}

#[test]
fn test_nbody_correction_singular_jacobian() {
    let system = SolarSystem::generate_tutorial();
    let orrery = Orrery::new(&system, 0.0);
    let from_pos = orrery.body_position(1);
    let vel = DVec2::new(1e-20, 1e-20);
    let result = correct_departure_for_nbody(&orrery, from_pos, 2, vel, 1.0, NUM_SAMPLES);
    assert!(result.x.is_finite());
}

#[test]
fn test_nbody_correction_iterates_newton_step() {
    // Use a velocity that's close enough to avoid divergence but far
    // enough from the target that Newton iterations are needed.
    let system = SolarSystem::generate_tutorial();
    let orrery = Orrery::new(&system, 0.0);
    let from_pos = orrery.body_position(1);
    // Departure velocity roughly in prograde direction but 20% too fast
    let orbital_vel = departure_velocity(&system, 1, 0.0);
    let dv_guess = orbital_vel * 1.2;
    let travel_time = 5e6; // ~58 days
    let corrected =
        correct_departure_for_nbody(&orrery, from_pos, 2, dv_guess, travel_time, NUM_SAMPLES);
    // Should have iterated and produced a different velocity
    assert!(corrected.x.is_finite());
    assert!(corrected.y.is_finite());
    assert!((corrected - dv_guess).length() > 1.0);
}

// --- Proptest tests ---

mod proptests {
    use glam::DVec2;
    use gravity_game::test_support::*;
    use proptest::prelude::*;
    use std::f64::consts::PI;

    const SUN_MASS: f64 = 1.989e30;

    proptest! {

        #[test]
        fn lambert_endpoint_near_target(
            r1_au in 0.5..3.0_f64,
            r2_au in 0.5..3.0_f64,
            angle_deg in 30.0..330.0_f64,
        ) {
            let r1 = r1_au * AU;
            let r2 = r2_au * AU;
            let from_pos = DVec2::new(r1, 0.0);
            let angle_rad = angle_deg.to_radians();
            let to_pos = DVec2::new(r2 * angle_rad.cos(), r2 * angle_rad.sin());
            let a_transfer = (r1 + r2) / 2.0;
            let hohmann_time = PI * (a_transfer.powi(3) / (G * SUN_MASS)).sqrt();
            let travel_time = hohmann_time * 0.8;
            let v_circ = (G * SUN_MASS / r1).sqrt();
            let orbital_vel = DVec2::new(0.0, v_circ);
            let dep_vel = solve_lambert(SUN_MASS, from_pos, to_pos, travel_time, orbital_vel);
            let endpoint = integrate_endpoint(SUN_MASS, from_pos, dep_vel, travel_time);
            let error = endpoint.distance(to_pos);
            let tol = (r1.max(r2)) * 0.1;
            prop_assert!(error < tol);
        }

        #[test]
        fn verlet_energy_conserved_circular(r_au in 0.3..5.0_f64) {
            let r = r_au * AU;
            let v = (G * SUN_MASS / r).sqrt();
            let pos = DVec2::new(r, 0.0);
            let vel = DVec2::new(0.0, v);
            let period = 2.0 * PI * (r.powi(3) / (G * SUN_MASS)).sqrt();
            let steps = 200;
            let dt = period / f64::from(steps);
            let initial_energy = v * v / 2.0 - G * SUN_MASS / r;
            let mut p = pos;
            let mut vv = vel;
            for _ in 0..steps {
                let r_sq = p.length_squared();
                let r_len = r_sq.sqrt();
                let accel = -p * (G * SUN_MASS / (r_len * r_sq));
                let half_v = vv + accel * (dt * 0.5);
                p += half_v * dt;
                let r_sq_new = p.length_squared();
                let r_len_new = r_sq_new.sqrt();
                let accel_new = -p * (G * SUN_MASS / (r_len_new * r_sq_new));
                vv = half_v + accel_new * (dt * 0.5);
            }
            let final_energy = vv.length_squared() / 2.0 - G * SUN_MASS / p.length();
            let drift = (final_energy - initial_energy).abs() / initial_energy.abs();
            prop_assert!(drift < 0.01);
        }

        #[test]
        fn position_at_bounded(fraction in 0.0..=1.0_f64) {
            let wps = vec![
                DVec2::new(0.0, 0.0),
                DVec2::new(AU, AU),
                DVec2::new(2.0 * AU, 0.0),
            ];
            let traj = Trajectory::from_waypoints(wps.clone(), 1.0);
            let result = traj.position_at(fraction);
            let x_min = wps.iter().map(|w| w.x).fold(f64::INFINITY, f64::min);
            let x_max = wps.iter().map(|w| w.x).fold(f64::NEG_INFINITY, f64::max);
            let y_min = wps.iter().map(|w| w.y).fold(f64::INFINITY, f64::min);
            let y_max = wps.iter().map(|w| w.y).fold(f64::NEG_INFINITY, f64::max);
            prop_assert!(result.x >= x_min - 1.0 && result.x <= x_max + 1.0);
            prop_assert!(result.y >= y_min - 1.0 && result.y <= y_max + 1.0);
        }
    }
}
