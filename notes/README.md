# Removed Features Documentation

Features removed in commit `41e080c` to simplify the codebase. The previous
commit `014b16b` contains the full code before stripping.

Use `git show 014b16b:src/<file>.rs` to view original source.

## Removed Modules

| File | Feature | Complexity |
|------|---------|------------|
| [tutorial.md](tutorial.md) | Guided tutorial with 18-step walkthrough | High |
| [scenario.md](scenario.md) | 100 scenarios with victory conditions and campaign progression | Very High |
| [anomaly.md](anomaly.md) | Discoverable space anomalies with radar-gated loot | Medium |
| [insurance.md](insurance.md) | Cargo and hull insurance policies | Low |
| [black_market.md](black_market.md) | Contraband trading with detection risk | Medium |
| [news.md](news.md) | Procedural news broadcasts with market effects | Medium |
| [faction.md](faction.md) | Four-faction reputation system with price modifiers | Medium |
| [contract.md](contract.md) | Station contract boards with hauling/express/bulk jobs | Medium |
| [crew.md](crew.md) | Hireable crew with role-based stat bonuses | Medium |
| [tech.md](tech.md) | 16-node tech tree gating upgrades, modules, and ship classes | High |
| [events.md](events.md) | Random events, missions, and transit encounters | High |
| [agent.md](agent.md) | AI trading agent for automated playtesting | High |

## Removed Binaries

| File | Purpose |
|------|---------|
| [playtest.md](playtest.md) | CLI runner for AI agent scenario testing |
| [verify.md](verify.md) | Screenshot verification binary for visual regression |

## Significant Simplifications

| File | Change |
|------|--------|
| [ship_simplification.md](ship_simplification.md) | Ship classes, modules, and multi-ship support removed |

## Restoring Features

Each document includes a "Re-adding" section describing the hooks needed.
The general pattern is:

1. Restore the module file from `014b16b`
2. Add `mod <name>;` to `lib.rs`
3. Add fields to `Game` struct in `game.rs`
4. Add save/load tables and logic in `save.rs`
5. Add UI panels and rendering in `render.rs`
6. Re-export types in `test_harness` if needed for screenshot tests
