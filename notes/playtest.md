# Playtest Binary

Removed in commit `41e080c`. Source: `git show 014b16b:src/bin/playtest.rs`

## What It Did

A headless CLI binary that ran the AI trading agent through one or more
scenarios. Used for automated game balance testing and CI verification that
scenarios were completable.

## Usage

```
playtest [IDS...]        Run specific scenarios
playtest --all           Run all 100 scenarios
playtest --tier N        Run a specific tier (1-8)
```

Environment variables:
- `PLAYTEST_SEED` -- RNG seed (default: 42)
- `PLAYTEST_VERBOSE` -- show agent decision log

## Tier Structure

8 tiers mapping to scenario ID ranges:
1. 1-10, 2. 11-25, 3. 26-40, 4. 41-55,
5. 56-70, 6. 71-85, 7. 86-95, 8. 96-100

## Output Format

```
[PASS] Scenario   1: trades=5   missions=2   visited=3   credits=15000     time=500000      (Victory)
[FAIL] Scenario  50: trades=12  missions=0   visited=8   credits=45000     time=20000000    (Timeout)

Results: 85 passed, 15 failed out of 100 total
```

Exit code: 0 if all pass, 1 if any fail.

## Key Functions

- `parse_args(args) -> Result<Vec<u32>, String>` -- CLI argument parsing
- `main()` -- iterates scenarios, prints results

## Dependencies

- `gravity_game::playtest::run_scenario()` from agent module
- Scenario system for tier definitions

## Re-adding

1. Restore `src/bin/playtest.rs` from `014b16b`
2. Add `[[bin]]` entry to `Cargo.toml` for `playtest`
3. Requires agent module and scenario module
4. Used in coverage pipeline: `cargo llvm-cov run --bin playtest --no-report`
