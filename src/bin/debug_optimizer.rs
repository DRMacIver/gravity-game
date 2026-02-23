//! Debug the burn optimizer on the basic scenario.
//!
//! Runs the optimizer with verbose output to diagnose convergence issues.
//! Usage: `cargo run --release --bin debug_optimizer`

use std::sync::mpsc;

use gravity_game::test_support::{run_optimizer, CancelToken, EphemerisCache, OptimizerConfig};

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

    let au = 1.496e11_f64;
    let ship = &game.ship;
    println!("=== OPTIMIZER DEBUG ===");
    println!(
        "Ship: dry_mass={:.0} fuel={:.0} Ve={:.0} m/s",
        ship.dry_mass, ship.fuel, ship.exhaust_velocity
    );
    println!(
        "max_dv={:.0} m/s  max_accel={:.4} m/s^2",
        ship.max_delta_v(),
        ship.max_acceleration()
    );
    println!(
        "from_pos=({:.6}, {:.6}) AU  from_vel=({:.1}, {:.1}) m/s",
        from_pos.x / au,
        from_pos.y / au,
        from_vel.x,
        from_vel.y
    );
    let target_pos = cache.body_position_at(to_idx, game.time);
    let target_vel = cache.body_state_at(to_idx, game.time).1;
    println!(
        "target_pos=({:.6}, {:.6}) AU  target_vel=({:.1}, {:.1}) m/s",
        target_pos.x / au,
        target_pos.y / au,
        target_vel.x,
        target_vel.y
    );
    println!("distance={:.6} AU", from_pos.distance(target_pos) / au);
    println!(
        "t_dep={:.0}  cache_t_end={:.0}  cache_span={:.1} days",
        game.time,
        cache.t_end(),
        (cache.t_end() - game.time) / 86400.0
    );
    println!(
        "config: max_burns={} num_seeds={} brent_iters={} bobyqa_evals={} rounds={}",
        config.max_burns,
        config.num_seeds,
        config.brent_max_iters,
        config.bobyqa_maxeval,
        config.gamma_lambda_rounds,
    );

    println!("\n--- HIERARCHICAL OPTIMIZER ---");
    let t0 = std::time::Instant::now();
    let cancel = CancelToken::new_for_test();
    let (sender, rx) = mpsc::channel();
    let (debug_tx, debug_rx) = mpsc::channel();
    run_optimizer(
        &cache,
        &game.system,
        ship,
        from_pos,
        from_vel,
        to_idx,
        game.time,
        &config,
        &cancel,
        &sender,
        &debug_tx,
    );
    println!("Optimizer took {:.1}s", t0.elapsed().as_secs_f64());

    // Drain results
    let mut solutions = vec![];
    while let Ok(sol) = rx.try_recv() {
        solutions.push(sol);
    }
    let mut debug_infos = vec![];
    while let Ok(info) = debug_rx.try_recv() {
        debug_infos.push(info);
    }

    println!("\nReceived {} solutions, {} debug updates", solutions.len(), debug_infos.len());
    for (i, info) in debug_infos.iter().enumerate() {
        println!(
            "  round {i}: lambda={:.3e}  gamma={:.2}  n_burns={}  closest_dist={:.0} m",
            info.lambda, info.gamma, info.n_burns, info.closest_dist
        );
    }
    for (i, sol) in solutions.iter().enumerate() {
        let n_wps = sol.main_waypoints.len() + sol.finishing.waypoints.len();
        println!(
            "  sol[{i}]: phase={:?} explore={}  fuel={:.1}  time={:.1}d  dv={:.1}  finish_dv={:.1}  wps={n_wps}",
            sol.phase,
            sol.is_exploration,
            sol.total_fuel,
            sol.travel_time / 86400.0,
            sol.burn_plan.total_dv(),
            sol.finishing.delta_v
        );
    }
    if solutions.is_empty() {
        println!("\n!!! NO SOLUTIONS PRODUCED !!!");
    }
}
