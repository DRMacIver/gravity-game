//! Benchmark test for transfer computation performance.
#![allow(missing_docs)]

use gravity_game::test_support::*;
use std::time::Instant;

#[test]
fn bench_slingshot_select_destination() {
    let mut game = build_slingshot_scenario();
    assert_eq!(game.docked_at, Some(1));

    let start = Instant::now();
    game.select_destination(3);
    let elapsed = start.elapsed();

    eprintln!("select_destination took: {elapsed:?}");

    if let GameState::TransferSelect { ref options, .. } = game.state {
        eprintln!("Options: {}", options.len());
        for opt in options {
            eprintln!(
                "  {} - dv={:.0} fuel={:.0} time={:.0}d affordable={} via={:?}",
                opt.label,
                opt.delta_v,
                opt.fuel_required,
                opt.travel_time / 86400.0,
                opt.affordable,
                opt.via_bodies
            );
        }
    }
}

#[test]
fn bench_ephemeris_precompute() {
    let game = build_slingshot_scenario();
    let config = PlannerConfig::default().for_transfer(&game.system, 1, 3);
    let horizon = config.horizon;
    eprintln!("horizon: {:.1} years", horizon / (86_400.0 * 365.25));

    // Benchmark full vs gravity-only at actual horizon
    for dt in [3600.0, 43200.0] {
        let start = Instant::now();
        let _cache = EphemerisCache::precompute(&game.system, game.time, game.time + horizon, dt);
        let elapsed = start.elapsed();
        eprintln!("full      dt={dt:.0}s: {elapsed:?}");

        let start = Instant::now();
        let _cache = EphemerisCache::precompute_gravity_only(
            &game.system,
            game.time,
            game.time + horizon,
            dt,
        );
        let elapsed = start.elapsed();
        eprintln!("gravity   dt={dt:.0}s: {elapsed:?}");
    }
}

#[test]
fn bench_plan_route_only() {
    let game = build_slingshot_scenario();
    let horizon = 86_400.0 * 365.0 * 2.0;
    let dt = 43_200.0;

    let start = Instant::now();
    let cache = EphemerisCache::precompute(&game.system, game.time, game.time + horizon, dt);
    let cache_time = start.elapsed();
    eprintln!("cache: {cache_time:?}");

    let planner_config = PlannerConfig::default();
    let start = Instant::now();
    let options =
        planner_plan_route(&game.system, &game.ship, 1, 3, game.time, &cache, &planner_config);
    let plan_time = start.elapsed();
    eprintln!("plan_route: {plan_time:?}, options: {}", options.len());
}

#[test]
fn bench_find_route() {
    let game = build_slingshot_scenario();

    let start = Instant::now();
    let route = find_route(&game.system, &game.ship, 1, 3, game.time, RouteMetric::Fastest);
    let elapsed = start.elapsed();
    eprintln!("find_route: {elapsed:?}, found: {}", route.is_some());
}

#[test]
fn bench_find_route_with_cache() {
    let game = build_slingshot_scenario();
    let horizon = 86_400.0 * 365.0 * 2.0;

    let start = Instant::now();
    let cache = EphemerisCache::precompute(&game.system, game.time, game.time + horizon, 43_200.0);
    let cache_t = start.elapsed();
    eprintln!("cache (43200): {cache_t:?}");

    // Measure plan_route (coverage config) separately — this is the first thing find_route_with_cache does
    let planner_config = PlannerConfig::coverage();
    let start = Instant::now();
    let options =
        planner_plan_route(&game.system, &game.ship, 1, 3, game.time, &cache, &planner_config);
    let plan_t = start.elapsed();
    eprintln!("plan_route (coverage): {plan_t:?}, options: {}", options.len());

    let start = Instant::now();
    let route = find_route_with_cache(
        &game.system,
        &game.ship,
        1,
        3,
        game.time,
        RouteMetric::Fastest,
        &RouteConfig::default(),
        &cache,
    );
    let search_t = start.elapsed();
    eprintln!("find_route_with_cache: {search_t:?}, found: {}", route.is_some());
    eprintln!("total: {:?}", cache_t + search_t);
}

#[test]
fn bench_lambert_solver() {
    // Benchmark raw Lambert solver performance
    let system = build_slingshot_scenario().system;
    let from_pos = system.body_position(1, 0.0);
    let to_pos = system.body_position(3, 86_400.0 * 180.0);
    let orbital_vel = departure_velocity(&system, 1, 0.0);

    let start = Instant::now();
    for _ in 0..1000 {
        let _ = solve_lambert(system.star_mass, from_pos, to_pos, 86_400.0 * 180.0, orbital_vel);
    }
    let elapsed = start.elapsed();
    eprintln!(
        "1000 solve_lambert calls: {elapsed:?} ({:.1}us each)",
        elapsed.as_micros() as f64 / 1000.0
    );
}
