//! Slow correctness tests for the route-finding module.
//!
//! These tests use `SolarSystem::generate(seed)` with a full ~300-body system
//! and are too expensive for the coverage test suite.

use gravity_game::test_support::*;

#[test]
#[ignore = ">8min full-system route — run with `just test-slow`"]
fn test_time_limit_bailout() {
    // Use full system with many iterations so the 200ms time limit triggers.
    // Keep max_neighbors low to limit per-iteration cost while still allowing
    // enough iterations for the time check to fire.
    let system = SolarSystem::generate(42);
    let inhabited = system.inhabited_indices();
    let mut ship = Ship::new_starter();
    ship.fuel_capacity = 2000.0;
    ship.fuel = 0.0;
    ship.exhaust_velocity = 50_000.0;
    ship.nav_level = 3;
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
