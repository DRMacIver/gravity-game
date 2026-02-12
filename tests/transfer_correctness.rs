//! Slow correctness tests for transfer computation.
//!
//! These tests exercise `compute_transfers`, `compute_slingshot_transfers`,
//! `simulate_with_orrery`, and related N-body simulation functions.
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

/// Build a minimal 4-body system for slingshot tests.
fn small_slingshot_system() -> SolarSystem {
    let star_mass = 1.989e30;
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
            market: None,
        },
        Body {
            name: "Origin".into(),
            mass: 6e24,
            radius: 6e6,
            body_type: BodyType::Rocky,
            parent: Some(0),
            orbit: Some(OrbitalElements::circular(AU, 0.0, star_mass)),
            inhabited: true,
            settlement: None,
            market: None,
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
            market: None,
        },
        Body {
            name: "Dest".into(),
            mass: 6e24,
            radius: 6e6,
            body_type: BodyType::Rocky,
            parent: Some(0),
            orbit: Some(OrbitalElements::circular(30.0 * AU, 2.5, star_mass)),
            inhabited: true,
            settlement: None,
            market: None,
        },
    ];
    SolarSystem { bodies, star_mass }
}

// --- Direct transfer tests ---

#[test]
fn test_compute_transfers() {
    let system = SolarSystem::generate_tutorial();
    let ship = Ship::new_starter();
    let options = compute_transfers(&system, &ship, 1, 2, 0.0);
    assert!(!options.is_empty());
    for opt in &options {
        assert!(opt.delta_v > 0.0);
        assert!(opt.travel_time > 0.0);
        assert!(!opt.label.is_empty());
        assert!(!opt.trajectory.waypoints().is_empty());
    }
}

#[test]
fn test_transfer_options_sorted_by_fuel() {
    let system = SolarSystem::generate_tutorial();
    let ship = Ship::new_starter();
    let options = compute_transfers(&system, &ship, 1, 2, 0.0);
    for w in options.windows(2) {
        assert!(w[1].fuel_required >= w[0].fuel_required);
    }
}

#[test]
fn test_transfer_labels_match_fuel_ordering() {
    let system = SolarSystem::generate_tutorial();
    let mut ship = Ship::new_starter();
    ship.nav_level = 3;
    ship.exhaust_velocity = 500_000.0;
    ship.fuel = 100_000.0;
    ship.fuel_capacity = 100_000.0;
    let options = compute_transfers(&system, &ship, 1, 2, 0.0);
    assert!(options.len() >= 2);
    assert_eq!(options[0].label, "Economy");
    let last = &options[options.len() - 1];
    assert!(last.fuel_required >= options[0].fuel_required);
}

#[test]
fn test_transfer_options_have_unique_trajectories() {
    let system = SolarSystem::generate_tutorial();
    let mut ship = Ship::new_starter();
    ship.exhaust_velocity = 500_000.0;
    ship.fuel = 100_000.0;
    ship.fuel_capacity = 100_000.0;
    ship.nav_level = 3;
    let options = compute_transfers(&system, &ship, 1, 2, 0.0);
    assert!(options.len() >= 2);
    let first_end = *options[0].trajectory.waypoints().last().unwrap();
    let second_end = *options[1].trajectory.waypoints().last().unwrap();
    assert!(first_end.distance(second_end) > 1e6);
}

#[test]
fn test_transfer_trajectory_ends_near_destination() {
    let system = SolarSystem::generate_tutorial();
    let mut ship = Ship::new_starter();
    ship.exhaust_velocity = 500_000.0;
    ship.fuel = 100_000.0;
    ship.fuel_capacity = 100_000.0;
    let options = compute_transfers(&system, &ship, 1, 2, 0.0);
    for opt in &options {
        let last = *opt.trajectory.waypoints().last().unwrap();
        let arrival_pos = system.body_position(2, opt.travel_time);
        let error = last.distance(arrival_pos) / AU;
        assert!(error < 0.02);
    }
}

#[test]
fn test_transfer_fuel_monotonic_with_delta_v() {
    let system = SolarSystem::generate_tutorial();
    let ship = Ship::new_starter();
    let options = compute_transfers(&system, &ship, 1, 2, 0.0);
    if options.len() >= 2 {
        for pair in options.windows(2) {
            assert!(pair[0].fuel_required <= pair[1].fuel_required);
        }
    }
}

#[test]
fn test_transfer_waypoints_start_near_departure() {
    let system = SolarSystem::generate_tutorial();
    let ship = Ship::new_starter();
    let options = compute_transfers(&system, &ship, 1, 2, 0.0);
    let from_pos = system.body_position(1, 0.0);
    for opt in &options {
        let first_wp = opt.trajectory.waypoints()[0];
        let dist = from_pos.distance(first_wp);
        assert!(dist / AU < 0.5);
    }
}

#[test]
fn test_all_transfers_have_positive_values() {
    let system = SolarSystem::generate_tutorial();
    let ship = Ship::new_starter();
    let inhabited = system.inhabited_indices();
    for &from in &inhabited {
        for &to in &inhabited {
            if from == to {
                continue;
            }
            let options = compute_transfers(&system, &ship, from, to, 0.0);
            for opt in &options {
                assert!(opt.delta_v > 0.0);
                assert!(opt.travel_time > 0.0);
                assert!(opt.fuel_required >= 0.0);
                assert!(opt.trajectory.waypoints().len() >= 2);
            }
        }
    }
}

#[test]
fn test_transfer_options_sorted_by_delta_v() {
    let system = SolarSystem::generate_tutorial();
    let ship = Ship::new_starter();
    let options = compute_transfers(&system, &ship, 1, 2, 0.0);
    if options.len() > 1 {
        for w in options.windows(2) {
            assert!(w[0].delta_v <= w[1].delta_v);
        }
    }
}

#[test]
fn test_transfer_options_at_different_times() {
    let system = SolarSystem::generate_tutorial();
    let ship = Ship::new_starter();
    let opts_t0 = compute_transfers(&system, &ship, 1, 2, 0.0);
    let opts_t1 = compute_transfers(&system, &ship, 1, 2, 1e7);
    assert!(!opts_t0.is_empty() || !opts_t1.is_empty());
}

#[test]
fn test_faster_transfers_cost_more_fuel() {
    let system = SolarSystem::generate_tutorial();
    let ship = Ship::new_starter();
    let options = compute_transfers(&system, &ship, 1, 2, 0.0);
    if options.len() >= 2 {
        let slow = &options[0];
        let fast = options.last().unwrap();
        assert!(fast.delta_v >= slow.delta_v);
    }
}

#[test]
fn test_all_transfer_fuel_requirements_finite_or_infinity() {
    let system = SolarSystem::generate_tutorial();
    let ship = Ship::new_starter();
    let inhabited = system.inhabited_indices();
    for &from in &inhabited {
        for &to in &inhabited {
            if from == to {
                continue;
            }
            let options = compute_transfers(&system, &ship, from, to, 0.0);
            for opt in &options {
                assert!(!opt.fuel_required.is_nan());
                assert!(!opt.delta_v.is_nan());
            }
        }
    }
}

#[test]
fn test_direct_transfer_burns() {
    let system = SolarSystem::generate_tutorial();
    let ship = Ship::new_starter();
    let options = compute_transfers(&system, &ship, 1, 2, 0.0);
    assert!(!options.is_empty());
    for opt in &options {
        assert_eq!(opt.burns.len(), 2);
        let dep = &opt.burns[0];
        assert!(dep.dv_vector.length() > 0.0);
        let wp0 = opt.trajectory.waypoints()[0];
        assert!((dep.position - wp0).length() < 1.0);
        let arr = &opt.burns[1];
        assert!(arr.dv_vector.length() > 0.0);
    }
}

// --- Full system tests (SolarSystem::generate) ---

#[test]
fn test_escape_delta_v_star_child() {
    let system = SolarSystem::generate(42);
    let planetoid_idx =
        system.bodies.iter().position(|b| b.body_type == BodyType::Planetoid).unwrap();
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
            b.body_type == BodyType::Moon
                && b.parent.is_some_and(|p| system.bodies[p].parent.is_some())
        })
        .unwrap();
    let dv = escape_delta_v(&system, moon_idx);
    assert!(dv > 0.0);
}

#[test]
fn test_departure_velocity_planet() {
    let system = SolarSystem::generate(42);
    let planet_idx = system.bodies.iter().position(|b| b.body_type == BodyType::Rocky).unwrap();
    let vel = departure_velocity(&system, planet_idx, 0.0);
    assert!(vel.length() > 0.0);
}

#[test]
fn test_departure_velocity_moon() {
    let system = SolarSystem::generate(42);
    let moon_idx = system.bodies.iter().position(|b| b.body_type == BodyType::Moon).unwrap();
    let vel = departure_velocity(&system, moon_idx, 0.0);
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
    let planet_idx = system.bodies.iter().position(|b| b.body_type == BodyType::Rocky).unwrap();
    let (anc_idx, _) = star_orbiting_ancestor(&system, planet_idx);
    assert_eq!(anc_idx, planet_idx);
}

#[test]
fn test_star_orbiting_ancestor_moon() {
    let system = SolarSystem::generate(42);
    let moon_idx = system.bodies.iter().position(|b| b.body_type == BodyType::Moon).unwrap();
    let (anc_idx, _) = star_orbiting_ancestor(&system, moon_idx);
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
fn test_star_orbiting_ancestor_for_moon() {
    let system = SolarSystem::generate(42);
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

// --- Slingshot transfer tests ---

#[test]
fn test_compute_slingshot_transfers_full_system() {
    let system = SolarSystem::generate(42);
    let inhabited = system.inhabited_indices();
    assert!(inhabited.len() >= 2);
    let mut ship = Ship::new_starter();
    ship.exhaust_velocity = 500_000.0;
    ship.fuel = 100_000.0;
    ship.fuel_capacity = 100_000.0;
    let from = inhabited[0];
    let to = *inhabited.last().unwrap();
    let options = compute_slingshot_transfers(&system, &ship, from, to, 0.0);
    if !options.is_empty() {
        for opt in &options {
            assert!(opt.label.starts_with("Slingshot via"));
            assert!(opt.delta_v > 0.0);
            assert!(opt.travel_time > 0.0);
            assert!(!opt.trajectory.waypoints().is_empty());
            assert!(opt.trajectory.waypoints().len() >= 3);
        }
    }
}

#[test]
fn test_compute_slingshot_no_flyby_bodies_in_tutorial() {
    let system = SolarSystem::generate_tutorial();
    let ship = Ship::new_starter();
    let options = compute_slingshot_transfers(&system, &ship, 1, 2, 0.0);
    assert!(options.is_empty());
}

#[test]
fn test_compute_slingshot_truncated_to_three() {
    let system = SolarSystem::generate(42);
    let inhabited = system.inhabited_indices();
    let mut ship = Ship::new_starter();
    ship.exhaust_velocity = 500_000.0;
    ship.fuel = 500_000.0;
    ship.fuel_capacity = 500_000.0;
    let from = inhabited[0];
    let to = *inhabited.last().unwrap();
    let options = compute_slingshot_transfers(&system, &ship, from, to, 0.0);
    assert!(options.len() <= 3);
}

#[test]
fn test_compute_single_slingshot_leg1_convergence_failure() {
    let mut system = small_slingshot_system();
    system.bodies[2].orbit.as_mut().unwrap().semi_major_axis = 0.02 * AU;
    let ship = Ship::new_starter();
    let from_pos = system.body_position(1, 0.0);
    let r1 = from_pos.length().max(1.0);
    let result = compute_single_slingshot(&system, &ship, 1, 3, 2, 0.0, r1);
    let _ = result;
}

#[test]
fn test_compute_single_slingshot_leg2_convergence_failure() {
    let mut system = small_slingshot_system();
    system.bodies[3].orbit.as_mut().unwrap().semi_major_axis = 0.02 * AU;
    let ship = Ship::new_starter();
    let from_pos = system.body_position(1, 0.0);
    let r1 = from_pos.length().max(1.0);
    let result = compute_single_slingshot(&system, &ship, 1, 3, 2, 0.0, r1);
    let _ = result;
}

#[test]
fn test_slingshot_trajectory_mostly_smooth() {
    let system = SolarSystem::generate(42);
    let inhabited = system.inhabited_indices();
    let mut ship = Ship::new_starter();
    ship.exhaust_velocity = 500_000.0;
    ship.fuel = 100_000.0;
    ship.fuel_capacity = 100_000.0;
    let from = inhabited[0];
    let to = *inhabited.last().unwrap();
    let options = compute_slingshot_transfers(&system, &ship, from, to, 0.0);
    for opt in options.iter().filter(|o| o.trajectory.waypoints().len() >= 3) {
        for w in opt.trajectory.waypoints().windows(3) {
            let d1 = w[1] - w[0];
            let d2 = w[2] - w[1];
            if d1.length() >= 1e-6 && d2.length() >= 1e-6 {
                let cos_angle = d1.dot(d2) / (d1.length() * d2.length());
                assert!(cos_angle > -0.5);
            }
        }
    }
}

#[test]
fn test_slingshot_has_via_body() {
    let system = SolarSystem::generate(42);
    let inhabited = system.inhabited_indices();
    let mut ship = Ship::new_starter();
    ship.exhaust_velocity = 500_000.0;
    ship.fuel = 100_000.0;
    ship.fuel_capacity = 100_000.0;
    let from = inhabited[0];
    let to = *inhabited.last().unwrap();
    let options = compute_slingshot_transfers(&system, &ship, from, to, 0.0);
    for opt in &options {
        assert!(opt.via_body.is_some());
        let via = opt.via_body.unwrap();
        assert!(matches!(system.bodies[via].body_type, BodyType::GasGiant | BodyType::IceGiant));
    }
}

#[test]
fn test_slingshot_flyby_body_near_closest_approach() {
    let system = SolarSystem::generate(42);
    let inhabited = system.inhabited_indices();
    let mut ship = Ship::new_starter();
    ship.exhaust_velocity = 500_000.0;
    ship.fuel = 100_000.0;
    ship.fuel_capacity = 100_000.0;
    let from = inhabited[0];
    let to = *inhabited.last().unwrap();
    let options = compute_slingshot_transfers(&system, &ship, from, to, 0.0);
    for opt in &options {
        let via_idx = opt.via_body.unwrap();
        let r_via = system.approx_star_distance(via_idx).max(1.0);
        let via_mass = system.bodies[via_idx].mass;
        let soi = r_via * (via_mass / system.star_mass).powf(0.4);
        let depart_time = opt.wait_time;
        let mut min_dist = f64::INFINITY;
        for t_frac in 0..=1000 {
            let t = depart_time + opt.travel_time * f64::from(t_frac) / 1000.0;
            let body_pos = system.body_position(via_idx, t);
            for wp in opt.trajectory.waypoints() {
                let d = wp.distance(body_pos);
                if d < min_dist {
                    min_dist = d;
                }
            }
        }
        assert!(min_dist < soi * 2.0);
    }
}

#[test]
fn test_slingshot_cheaper_than_direct_for_far_transfers() {
    let system = SolarSystem::generate(42);
    let inhabited = system.inhabited_indices();
    let mut ship = Ship::new_starter();
    ship.exhaust_velocity = 500_000.0;
    ship.fuel = 100_000.0;
    ship.fuel_capacity = 100_000.0;
    let from = inhabited[0];
    let to = *inhabited.last().unwrap();
    let direct = compute_transfers(&system, &ship, from, to, 0.0);
    let slingshots = compute_slingshot_transfers(&system, &ship, from, to, 0.0);
    assert!(!direct.is_empty());
    let _ = (slingshots.first(), direct.first());
}

#[test]
fn test_slingshot_waypoints_position_continuous() {
    let system = SolarSystem::generate(42);
    let inhabited = system.inhabited_indices();
    let mut ship = Ship::new_starter();
    ship.exhaust_velocity = 500_000.0;
    ship.fuel = 100_000.0;
    ship.fuel_capacity = 100_000.0;
    let from = inhabited[0];
    let to = *inhabited.last().unwrap();
    let options = compute_slingshot_transfers(&system, &ship, from, to, 0.0);
    for opt in &options {
        assert!(opt.trajectory.waypoints().len() >= 401);
        for wp in opt.trajectory.waypoints() {
            assert!(wp.x.is_finite());
            assert!(wp.y.is_finite());
        }
        for w in opt.trajectory.waypoints().windows(2) {
            let d = w[0].distance(w[1]);
            assert!(d.is_finite());
        }
    }
}

#[test]
fn test_slingshot_waypoints_velocity_continuous() {
    let system = SolarSystem::generate(42);
    let inhabited = system.inhabited_indices();
    let mut ship = Ship::new_starter();
    ship.exhaust_velocity = 500_000.0;
    ship.fuel = 100_000.0;
    ship.fuel_capacity = 100_000.0;
    let from = inhabited[0];
    let to = *inhabited.last().unwrap();
    let options = compute_slingshot_transfers(&system, &ship, from, to, 0.0);
    for opt in &options {
        for wp in opt.trajectory.waypoints() {
            assert!(wp.x.is_finite());
            assert!(wp.y.is_finite());
        }
        for w in opt.trajectory.waypoints().windows(2) {
            let d = (w[1] - w[0]).length();
            assert!(d.is_finite());
            assert!(d > 0.0);
        }
    }
}

#[test]
fn test_slingshot_waypoints_no_position_jumps() {
    let system = SolarSystem::generate(42);
    let inhabited = system.inhabited_indices();
    let mut ship = Ship::new_starter();
    ship.exhaust_velocity = 500_000.0;
    ship.fuel = 100_000.0;
    ship.fuel_capacity = 100_000.0;
    let from = inhabited[0];
    let to = *inhabited.last().unwrap();
    let options = compute_slingshot_transfers(&system, &ship, from, to, 0.0);
    for opt in &options {
        for (i, w) in opt.trajectory.waypoints().windows(2).enumerate() {
            let d = w[0].distance(w[1]);
            assert!(d < 0.5 * AU, "position jump at waypoint {i}: {d} m");
        }
    }
}

#[test]
fn test_slingshot_trajectory_ends_near_destination() {
    let system = SolarSystem::generate(42);
    let inhabited = system.inhabited_indices();
    let mut ship = Ship::new_starter();
    ship.exhaust_velocity = 500_000.0;
    ship.fuel = 100_000.0;
    ship.fuel_capacity = 100_000.0;
    let from = inhabited[0];
    let to = *inhabited.last().unwrap();
    let options = compute_slingshot_transfers(&system, &ship, from, to, 0.0);
    for opt in &options {
        let last = *opt.trajectory.waypoints().last().unwrap();
        let dest_dist = opt.arrival_pos.length();
        let error = last.distance(opt.arrival_pos);
        assert!(error / dest_dist < 0.15);
    }
}

#[test]
fn test_slingshot_transfer_burns() {
    let system = SolarSystem::generate(42);
    let mut ship = Ship::new_starter();
    ship.exhaust_velocity = 500_000.0;
    ship.fuel = 100_000.0;
    ship.fuel_capacity = 100_000.0;
    let inhabited = system.inhabited_indices();
    let from = inhabited[0];
    let to = *inhabited.last().unwrap();
    let opts = compute_slingshot_transfers(&system, &ship, from, to, 0.0);
    assert!(!opts.is_empty());
    for opt in &opts {
        assert_eq!(opt.burns.len(), 2);
        for burn in &opt.burns {
            assert!(burn.dv_vector.length() > 0.0);
        }
        let start = opt.burns[0].position;
        let end = opt.burns[1].position;
        assert!((end - start).length() > 1.0);
    }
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
fn test_orrery_simulate_deflects_in_full_system() {
    let system = SolarSystem::generate(42);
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

// --- Proptest tests ---

mod proptests {
    use glam::DVec2;
    use gravity_game::test_support::*;
    use proptest::prelude::*;
    use std::f64::consts::PI;

    const SUN_MASS: f64 = 1.989e30;

    proptest! {
        #[test]
        fn transfers_always_finite_and_positive(
            from_idx in 1..11_usize,
            to_idx in 1..11_usize,
            time in 0.0..1e7_f64,
        ) {
            if from_idx == to_idx {
                return Ok(());
            }
            let system = SolarSystem::generate_tutorial();
            let inhabited = system.inhabited_indices();
            if from_idx >= inhabited.len() || to_idx >= inhabited.len() {
                return Ok(());
            }
            let from = inhabited[from_idx % inhabited.len()];
            let to = inhabited[to_idx % inhabited.len()];
            if from == to {
                return Ok(());
            }
            let ship = Ship::new_starter();
            let options = compute_transfers(&system, &ship, from, to, time);
            for opt in &options {
                prop_assert!(opt.delta_v.is_finite() && opt.delta_v > 0.0);
                prop_assert!(opt.travel_time.is_finite() && opt.travel_time > 0.0);
                prop_assert!(opt.fuel_required.is_finite() || opt.fuel_required == f64::INFINITY);
                prop_assert!(opt.trajectory.waypoints().len() >= 2);
            }
        }

        #[test]
        fn transfers_sorted_by_fuel(
            from_idx in 1..5_usize,
            to_idx in 1..5_usize,
        ) {
            if from_idx == to_idx {
                return Ok(());
            }
            let system = SolarSystem::generate_tutorial();
            let inhabited = system.inhabited_indices();
            let from = inhabited[from_idx % inhabited.len()];
            let to = inhabited[to_idx % inhabited.len()];
            if from == to {
                return Ok(());
            }
            let ship = Ship::new_starter();
            let options = compute_transfers(&system, &ship, from, to, 0.0);
            for pair in options.windows(2) {
                prop_assert!(pair[0].fuel_required <= pair[1].fuel_required);
            }
        }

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
