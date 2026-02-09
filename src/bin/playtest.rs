#![allow(missing_docs)]

//! Headless AI playtest runner for gravity-game scenarios.
//!
//! Runs an AI agent through one or more scenarios and reports results.
//!
//! Usage:
//!   `playtest [IDS...]`
//!   `playtest --all`
//!   `playtest --tier N`

/// Tier boundaries: tier 1 → scenarios 1-10, tier 2 → 11-25, etc.
const TIERS: [(u32, u32); 8] =
    [(1, 10), (11, 25), (26, 40), (41, 55), (56, 70), (71, 85), (86, 95), (96, 100)];

fn parse_args(args: &[String]) -> Result<Vec<u32>, String> {
    if args.is_empty() || args[0] == "--help" {
        return Err("Usage: playtest [IDS...] | --all | --tier N\n  \
             playtest 1 2 3     Run specific scenarios\n  \
             playtest --all     Run all 100 scenarios\n  \
             playtest --tier 1  Run a specific tier (1-8)"
            .to_string());
    }
    if args[0] == "--all" {
        return Ok((1..=100).collect());
    }
    if args[0] == "--tier" {
        let tier: usize = args
            .get(1)
            .and_then(|s| s.parse().ok())
            .ok_or_else(|| "Error: --tier requires a number 1-8".to_string())?;
        if !(1..=8).contains(&tier) {
            return Err("Error: tier must be 1-8".to_string());
        }
        let (start, end) = TIERS[tier - 1];
        return Ok((start..=end).collect());
    }
    Ok(args
        .iter()
        .filter_map(|s| {
            s.parse::<u32>().ok().or_else(|| {
                eprintln!("Warning: ignoring invalid scenario ID '{s}'");
                None
            })
        })
        .collect())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();

    let scenario_ids = match parse_args(&args) {
        Ok(ids) => ids,
        Err(msg) => {
            eprintln!("{msg}");
            std::process::exit(i32::from(args.is_empty()));
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_all() {
        let args: Vec<String> = vec!["--all".to_string()];
        let ids = parse_args(&args).unwrap();
        assert_eq!(ids.len(), 100);
        assert_eq!(ids[0], 1);
        assert_eq!(ids[99], 100);
    }

    #[test]
    fn test_parse_tier_valid() {
        let args: Vec<String> = vec!["--tier".to_string(), "1".to_string()];
        let ids = parse_args(&args).unwrap();
        assert_eq!(ids, (1..=10).collect::<Vec<u32>>());
    }

    #[test]
    fn test_parse_tier_8() {
        let args: Vec<String> = vec!["--tier".to_string(), "8".to_string()];
        let ids = parse_args(&args).unwrap();
        assert_eq!(ids, (96..=100).collect::<Vec<u32>>());
    }

    #[test]
    fn test_parse_tier_invalid() {
        let args: Vec<String> = vec!["--tier".to_string(), "0".to_string()];
        assert!(parse_args(&args).is_err());
        let args: Vec<String> = vec!["--tier".to_string(), "9".to_string()];
        assert!(parse_args(&args).is_err());
    }

    #[test]
    fn test_parse_tier_missing() {
        let args: Vec<String> = vec!["--tier".to_string()];
        assert!(parse_args(&args).is_err());
    }

    #[test]
    fn test_parse_help() {
        let args: Vec<String> = vec!["--help".to_string()];
        assert!(parse_args(&args).is_err());
    }

    #[test]
    fn test_parse_empty() {
        let args: Vec<String> = vec![];
        assert!(parse_args(&args).is_err());
    }

    #[test]
    fn test_parse_specific_ids() {
        let args: Vec<String> = vec!["1".to_string(), "5".to_string(), "10".to_string()];
        let ids = parse_args(&args).unwrap();
        assert_eq!(ids, vec![1, 5, 10]);
    }
}
