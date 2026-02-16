//! Slow correctness tests for the route-finding module.
//!
//! These tests use `SolarSystem::generate_test_system()` which creates a
//! 7-body system with 4 inhabited bodies.

use gravity_game::test_support::*;

#[test]
#[ignore = ">1min route on test system — run with `just test-slow`"]
fn test_time_limit_bailout() {
    let system = SolarSystem::generate_test_system();
    let inhabited = system.inhabited_indices();
    let mut ship = Ship::new_starter();
    ship.fuel_capacity = 2000.0;
    ship.fuel = 0.0;
    ship.exhaust_velocity = 50_000.0;
    let far = inhabited.last().copied().unwrap_or(inhabited[0]);
    let config = RouteConfig {
        max_iterations: 100_000,
        time_samples: 2,
        max_neighbors: 5,
        ..RouteConfig::default()
    };
    let _ = find_route_with_config(
        &system,
        &ship,
        inhabited[0],
        far,
        0.0,
        RouteMetric::Fastest,
        &config,
    );
}
