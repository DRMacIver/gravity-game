#![allow(missing_docs)]

//! Headless AI playtest runner for gravity-game scenarios.
//!
//! Runs an AI agent through one or more scenarios and reports results.
//!
//! Usage:
//!   `playtest [IDS...]`
//!   `playtest --all`
//!   `playtest --tier N`

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();

    let scenario_ids = if args.is_empty() || args[0] == "--help" {
        eprintln!("Usage: playtest [IDS...] | --all | --tier N");
        eprintln!("  playtest 1 2 3     Run specific scenarios");
        eprintln!("  playtest --all     Run all 100 scenarios");
        eprintln!("  playtest --tier 1  Run a specific tier (1-8)");
        std::process::exit(i32::from(args.is_empty()));
    } else if args[0] == "--all" {
        (1..=100).collect::<Vec<u32>>()
    } else if args[0] == "--tier" {
        let tier: usize = args.get(1).and_then(|s| s.parse().ok()).unwrap_or_else(|| {
            eprintln!("Error: --tier requires a number 1-8");
            std::process::exit(1);
        });
        let tiers: [(u32, u32); 8] =
            [(1, 10), (11, 25), (26, 40), (41, 55), (56, 70), (71, 85), (86, 95), (96, 100)];
        if !(1..=8).contains(&tier) {
            eprintln!("Error: tier must be 1-8");
            std::process::exit(1);
        }
        let (start, end) = tiers[tier - 1];
        (start..=end).collect()
    } else {
        args.iter()
            .filter_map(|s| {
                s.parse::<u32>().ok().or_else(|| {
                    eprintln!("Warning: ignoring invalid scenario ID '{s}'");
                    None
                })
            })
            .collect()
    };

    let seed: u64 = std::env::var("PLAYTEST_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or(42);

    let verbose = std::env::var("PLAYTEST_VERBOSE").is_ok();

    eprintln!("Running {} scenario(s) with seed {seed}...", scenario_ids.len());
    eprintln!();

    let mut victories = 0;
    let mut failures = 0;

    for &id in &scenario_ids {
        let result = gravity_game::playtest::run_scenario(id, seed);

        let status = if result.victory { "PASS" } else { "FAIL" };
        let reason = format!("{:?}", result.end_reason);
        eprintln!(
            "[{status}] Scenario {id:>3}: trades={:<3} missions={:<3} visited={:<3} credits={:<10.0} time={:<12.0} ({reason})",
            result.trades,
            result.missions,
            result.stations_visited,
            result.final_credits,
            result.game_time,
        );

        if verbose && !result.log.is_empty() {
            for entry in &result.log {
                eprintln!("  | {entry}");
            }
            eprintln!();
        }

        if result.victory {
            victories += 1;
        } else {
            failures += 1;
        }
    }

    eprintln!();
    eprintln!("Results: {victories} passed, {failures} failed out of {} total", scenario_ids.len());

    if failures > 0 {
        std::process::exit(1);
    }
}
