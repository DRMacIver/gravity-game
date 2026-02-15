//! Slow correctness tests for scenario gameplay.
//!
//! These tests exercise the planner-based transfer pipeline
//! and are too expensive for the coverage test suite.

use gravity_game::scenario_data::load_slingshot_params;
use gravity_game::test_support::*;

/// Helper: compute transfer options via the planner for the slingshot scenario.
fn plan_slingshot_transfers(game: &Game) -> Vec<TransferOption> {
    let config = PlannerConfig::default().for_transfer(&game.system, 1, 3);
    let cache = EphemerisCache::precompute(
        &game.system,
        game.time,
        game.time + config.horizon,
        config.ephemeris_dt,
    );
    planner_plan_route(&game.system, &game.ship, 1, 3, game.time, &cache, &config)
}

#[test]
fn test_slingshot_scenario_geometry() {
    let params = load_slingshot_params();
    let game = build_slingshot_scenario();
    assert_eq!(game.system.bodies.len(), 4);
    assert_eq!(game.system.bodies[0].body_type, BodyType::Star);
    assert_eq!(game.system.bodies[1].body_type, BodyType::Rocky);
    assert_eq!(game.system.bodies[2].body_type, BodyType::GasGiant);
    assert_eq!(game.system.bodies[3].body_type, BodyType::Rocky);
    assert!(game.system.bodies[1].inhabited);
    assert!(!game.system.bodies[2].inhabited);
    assert!(game.system.bodies[3].inhabited);
    let r1 = game.system.approx_star_distance(1) / AU;
    let r2 = game.system.approx_star_distance(2) / AU;
    let r3 = game.system.approx_star_distance(3) / AU;
    assert!((r1 - 1.0).abs() < 0.1);
    assert!((r2 - params.jove_dist_au).abs() < 0.5);
    assert!((r3 - params.frontier_dist_au).abs() < 1.0);
}

#[test]
fn test_slingshot_scenario_has_slingshot_option() {
    let game = build_slingshot_scenario();
    assert_eq!(game.system.bodies[2].body_type, BodyType::GasGiant);
    assert!(game.system.bodies[2].orbit.is_some());
    let options = plan_slingshot_transfers(&game);
    let slingshot = options.iter().find(|o| !o.via_bodies.is_empty()).expect("no slingshot option");
    assert!(slingshot.label.contains("Jove"));
}

#[test]
fn test_slingshot_scenario_has_direct_option() {
    let game = build_slingshot_scenario();
    let options = plan_slingshot_transfers(&game);
    assert!(options.iter().any(|o| o.via_bodies.is_empty()));
}

#[test]
fn test_slingshot_scenario_select_destination_includes_slingshots() {
    let mut game = build_slingshot_scenario();
    assert_eq!(game.docked_at, Some(1));
    assert!(matches!(game.state, GameState::Docked));

    game.select_destination(3);

    if let GameState::TransferSelect { options, .. } = &game.state {
        let has_slingshot = options.iter().any(|o| o.label.contains("Jove"));
        assert!(has_slingshot);
        let slingshot = options.iter().find(|o| o.label.contains("Jove")).unwrap();
        assert_eq!(slingshot.via_bodies, vec![2]);

        let jove_rank = options.iter().position(|o| o.label.contains("Jove")).unwrap();
        assert_eq!(jove_rank, 0);

        let r_via = game.system.approx_star_distance(2).max(1.0);
        let jove_mass = game.system.bodies[2].mass;
        let soi = r_via * (jove_mass / game.system.star_mass).powf(0.4);
        let depart_time = slingshot.wait_time;
        let travel_time = slingshot.travel_time;
        let mut min_dist = f64::INFINITY;
        let mut check_orrery = Orrery::new(&game.system, depart_time);
        let n_samples = 1000;
        let dt = travel_time / f64::from(n_samples);
        let wps = slingshot.trajectory.waypoints();
        for _ in 0..=n_samples {
            let jove_pos = check_orrery.body_position(2);
            for wp in wps {
                let d = wp.distance(jove_pos);
                if d < min_dist {
                    min_dist = d;
                }
            }
            check_orrery.step(dt);
        }
        assert!(min_dist < soi * 2.0);
    } else {
        unreachable!()
    }
}

#[test]
fn test_slingshot_is_cheapest() {
    let game = build_slingshot_scenario();
    let options = plan_slingshot_transfers(&game);
    let cheapest_direct = options.iter().find(|o| o.via_bodies.is_empty()).unwrap();
    assert!(!cheapest_direct.affordable);
    let cheapest_slingshot = options.iter().find(|o| !o.via_bodies.is_empty()).unwrap();
    assert!(cheapest_slingshot.affordable);
    assert!(cheapest_slingshot.fuel_required < game.ship.fuel);
}

#[test]
fn test_slingshot_scenario_full_playthrough() {
    let mut game = build_slingshot_scenario();
    assert_eq!(game.docked_at, Some(1));

    let options = plan_slingshot_transfers(&game);
    for opt in &options {
        eprintln!(
            "  option: label={}, dv={:.0}, fuel={:.0}, affordable={}, via={:?}",
            opt.label, opt.delta_v, opt.fuel_required, opt.affordable, opt.via_bodies
        );
    }
    eprintln!("  ship fuel: {:.0}, fuel_capacity: {:.0}", game.ship.fuel, game.ship.fuel_capacity);
    let cheapest_direct = options.iter().find(|o| o.via_bodies.is_empty()).unwrap();
    assert!(!cheapest_direct.affordable);
    let cheapest_slingshot = options.iter().find(|o| !o.via_bodies.is_empty()).unwrap();
    assert!(cheapest_slingshot.affordable);

    game.select_destination(3);

    let sling_idx = if let GameState::TransferSelect { ref options, .. } = game.state {
        let idx = options.iter().position(|o| o.label.contains("Jove")).unwrap();
        assert!(options[idx].affordable);
        idx
    } else {
        unreachable!()
    };
    if let GameState::TransferSelect { ref mut selected, .. } = game.state {
        *selected = sling_idx;
    }

    let (trajectory_endpoint, travel_time) =
        if let GameState::TransferSelect { ref options, .. } = game.state {
            let opt = &options[sling_idx];
            (opt.trajectory.endpoint(), opt.travel_time)
        } else {
            unreachable!()
        };

    game.launch_transfer();
    assert!(matches!(game.state, GameState::InTransit { .. }));

    game.time_warp = travel_time;
    game.update(1.001);

    let timeline_body_pos = game.timeline.body_position(3, game.time);
    let body_r = timeline_body_pos.length().max(1.0);

    let timeline_error = trajectory_endpoint.distance(timeline_body_pos) / body_r;
    assert!(
        timeline_error < 0.15,
        "trajectory endpoint is {:.1}% of orbital radius from timeline body position",
        timeline_error * 100.0
    );

    assert!(matches!(game.state, GameState::Docked));
    assert_eq!(game.docked_at, Some(3));
}
