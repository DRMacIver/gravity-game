//! Debug the burn optimizer on the basic scenario.
//!
//! Runs the optimizer with verbose output to diagnose convergence issues.
//! Usage: `cargo run --release --bin debug_optimizer`

use gravity_game::test_support::{run_optimizer_debug, EphemerisCache, OptimizerConfig};

fn main() {
    let scenarios = gravity_game::test_support::scenarios();
    let basic = &scenarios[0];
    let game = (basic.build)();

    let from_idx = game.docked_at.unwrap_or(2);
    let to_idx = game
        .system
        .bodies
        .iter()
        .enumerate()
        .find(|&(i, b)| i != from_idx && b.inhabited)
        .map(|(i, _)| i)
        .expect("no destination body");

    println!(
        "From body {from_idx} ({}) to body {to_idx} ({})",
        game.system.bodies[from_idx].name, game.system.bodies[to_idx].name
    );

    let five_years = 5.0 * 365.25 * 86400.0;
    let cache = EphemerisCache::precompute(&game.system, game.time, game.time + five_years, 3600.0);

    let from_pos = cache.body_position_at(from_idx, game.time);
    let from_vel = cache.body_state_at(from_idx, game.time).1;

    // Reduced config for faster iteration (but enough rounds to converge)
    let config = OptimizerConfig {
        num_seeds: 2,
        gamma_lambda_rounds: 30,
        ..OptimizerConfig::default_config()
    };

    run_optimizer_debug(
        &cache,
        &game.system,
        &game.ship,
        from_pos,
        from_vel,
        to_idx,
        game.time,
        &config,
    );
}
