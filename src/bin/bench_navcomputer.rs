//! Benchmark the navcomputer pipeline for all three scenarios.
//!
//! Measures time-to-first-solution, frontier population rate, and total time.
//! Usage: `cargo run --release --bin bench_navcomputer`

use std::sync::mpsc;
use std::time::Instant;

use gravity_game::test_support::{
    run_optimizer, scenarios, CancelToken, EphemerisCache, OptimizerConfig, OptimizerSolution,
    TimelineExtension,
};

/// Benchmark results for a single scenario.
struct BenchResult {
    scenario_name: String,
    cache_build_ms: f64,
    first_explore_ms: Option<f64>,
    first_frontier_ms: Option<f64>,
    total_ms: f64,
    n_exploration: usize,
    n_frontier: usize,
    frontier_fuel_range: Option<(f64, f64)>,
    frontier_time_range: Option<(f64, f64)>,
    /// Time (ms) at which we have N frontier solutions
    frontier_milestones: Vec<(usize, f64)>,
}

fn run_benchmark(scenario_idx: usize) -> BenchResult {
    let scenarios = scenarios();
    let scenario = &scenarios[scenario_idx];
    let game = (scenario.build)();

    let from_idx = game.docked_at.unwrap_or(1);
    let to_idx = game
        .system
        .bodies
        .iter()
        .enumerate()
        .find(|&(i, b)| i != from_idx && b.inhabited)
        .map(|(i, _)| i)
        .expect("no destination body");

    let scenario_name = format!(
        "{}: {} -> {}",
        scenario.name, game.system.bodies[from_idx].name, game.system.bodies[to_idx].name
    );

    // Phase 1: Build ephemeris cache (simulates what select_destination does)
    let t_total = Instant::now();
    let t_cache = Instant::now();

    // Replicate the real pipeline: get massive data, extend if needed, build cache
    let planner_config = gravity_game::test_support::PlannerConfig::default()
        .for_transfer(&game.system, from_idx, to_idx);
    let needed_end = game.time + planner_config.horizon;
    let timeline_end = game.timeline.end_time();
    let extension_needed = (needed_end - timeline_end).max(0.0);

    let mut massive_data = game.timeline.massive_body_data();
    if extension_needed > 0.0 {
        let cancel = CancelToken::new_for_test();
        let orrery = game.timeline.orrery().clone();
        let index_map = game.timeline.index_map();
        let n_massive = game.timeline.n_massive();
        if let Some(ext) = TimelineExtension::compute(
            orrery,
            &index_map,
            n_massive,
            timeline_end,
            extension_needed,
            3600.0,
            &cancel,
        ) {
            ext.merge_into(&mut massive_data);
        }
    }
    let cache = EphemerisCache::from_timeline_data(&game.system, massive_data);
    let cache_build_ms = t_cache.elapsed().as_secs_f64() * 1000.0;

    let from_pos = cache.body_position_at(from_idx, game.time);
    let from_vel = cache.body_state_at(from_idx, game.time).1;

    // Phase 2: Run optimizer
    let config = OptimizerConfig::default_config();
    let cancel = CancelToken::new_for_test();
    let (sender, rx) = mpsc::channel();
    let (debug_tx, _debug_rx) = mpsc::channel();

    let system = game.system.clone();
    let ship = game.ship.clone();
    let time = game.time;

    let handle = std::thread::spawn(move || {
        run_optimizer(
            &cache, &system, &ship, from_pos, from_vel, to_idx, time, &config, &cancel, &sender,
            &debug_tx,
        );
    });

    // Collect solutions with timestamps
    let mut frontier_solutions: Vec<(f64, OptimizerSolution)> = vec![];
    let mut first_explore_ms = None;
    let mut first_frontier_ms = None;
    let mut n_exploration = 0_usize;
    let mut frontier_milestones = vec![];
    let milestone_targets = [1, 3, 5, 10, 20, 50];
    let mut next_milestone = 0;

    loop {
        match rx.recv_timeout(std::time::Duration::from_millis(5)) {
            Ok(sol) => {
                let elapsed_ms = t_total.elapsed().as_secs_f64() * 1000.0;
                if sol.is_exploration {
                    n_exploration += 1;
                    if first_explore_ms.is_none() {
                        first_explore_ms = Some(elapsed_ms);
                    }
                } else {
                    if first_frontier_ms.is_none() {
                        first_frontier_ms = Some(elapsed_ms);
                    }
                    frontier_solutions.push((elapsed_ms, sol));

                    // Check milestones
                    while next_milestone < milestone_targets.len()
                        && frontier_solutions.len() >= milestone_targets[next_milestone]
                    {
                        frontier_milestones
                            .push((milestone_targets[next_milestone], elapsed_ms));
                        next_milestone += 1;
                    }
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if handle.is_finished() {
                    while let Ok(sol) = rx.try_recv() {
                        let elapsed_ms = t_total.elapsed().as_secs_f64() * 1000.0;
                        if sol.is_exploration {
                            n_exploration += 1;
                        } else {
                            frontier_solutions.push((elapsed_ms, sol));
                        }
                    }
                    break;
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    handle.join().unwrap();
    let total_ms = t_total.elapsed().as_secs_f64() * 1000.0;

    let frontier_fuel_range = if frontier_solutions.is_empty() {
        None
    } else {
        let min = frontier_solutions
            .iter()
            .map(|(_, s)| s.total_fuel)
            .fold(f64::INFINITY, f64::min);
        let max = frontier_solutions
            .iter()
            .map(|(_, s)| s.total_fuel)
            .fold(f64::NEG_INFINITY, f64::max);
        Some((min, max))
    };

    let frontier_time_range = if frontier_solutions.is_empty() {
        None
    } else {
        let min = frontier_solutions
            .iter()
            .map(|(_, s)| s.travel_time)
            .fold(f64::INFINITY, f64::min);
        let max = frontier_solutions
            .iter()
            .map(|(_, s)| s.travel_time)
            .fold(f64::NEG_INFINITY, f64::max);
        Some((min, max))
    };

    BenchResult {
        scenario_name,
        cache_build_ms,
        first_explore_ms,
        first_frontier_ms,
        total_ms,
        n_exploration,
        n_frontier: frontier_solutions.len(),
        frontier_fuel_range,
        frontier_time_range,
        frontier_milestones,
    }
}

fn main() {
    println!("=== NAVCOMPUTER PIPELINE BENCHMARK ===\n");

    let scenario_count = scenarios().len();
    for i in 0..scenario_count {
        let result = run_benchmark(i);
        println!("--- {} ---", result.scenario_name);
        println!("  Cache build:     {:>8.0} ms", result.cache_build_ms);
        println!(
            "  First explore:   {:>8} ms",
            result
                .first_explore_ms
                .map_or("N/A".to_string(), |t| format!("{t:.0}"))
        );
        println!(
            "  First frontier:  {:>8} ms",
            result
                .first_frontier_ms
                .map_or("N/A".to_string(), |t| format!("{t:.0}"))
        );
        println!("  Total time:      {:>8.0} ms", result.total_ms);
        println!(
            "  Solutions:       {} frontier, {} exploration",
            result.n_frontier, result.n_exploration
        );
        if let Some((min, max)) = result.frontier_fuel_range {
            println!("  Fuel range:      {min:.1} - {max:.1} kg");
        }
        if let Some((min, max)) = result.frontier_time_range {
            println!(
                "  Time range:      {:.1} - {:.1} days",
                min / 86400.0,
                max / 86400.0
            );
        }
        for (n, ms) in &result.frontier_milestones {
            println!("  {n:>3} solutions at: {:>8.0} ms", ms);
        }
        println!();
    }

    // Summary
    println!("=== SUMMARY ===");
    let all_pass = true; // Will check below
    for i in 0..scenario_count {
        let result = run_benchmark(i);
        let pass = result.total_ms < 30_000.0 && result.n_frontier >= 5;
        let status = if pass { "PASS" } else { "FAIL" };
        println!(
            "  [{status}] {}: {:.1}s, {} frontier pts, first at {:.1}s",
            result.scenario_name,
            result.total_ms / 1000.0,
            result.n_frontier,
            result.first_frontier_ms.unwrap_or(0.0) / 1000.0,
        );
        if !pass {
            // Don't shadow all_pass as a let binding; we just print
            let _ = all_pass;
        }
    }
}
