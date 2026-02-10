# AI Trading Agent

Removed in commit `41e080c`. Source: `git show 014b16b:src/agent.rs`

## What It Did

An AI-driven trading agent that could play through scenarios autonomously.
Used for automated playtesting to verify that scenarios were winnable and
game balance was reasonable. The agent made decisions about trading, missions,
upgrades, and navigation using heuristic-based logic.

## Key Types

### `PlaytestResult`
Output of a scenario run:
- `scenario_id`, `victory`, `game_time`, `steps`
- `trades`, `missions`, `stations_visited`
- `final_credits`, `credits_earned`, `upgrades`
- `end_reason: EndReason`
- `log: Vec<String>` -- decision trace (capped at 200 entries)

### `EndReason` (4 variants)
- `Victory` -- scenario condition met
- `Timeout` -- exceeded MAX_STEPS (200,000)
- `PlayerDied` -- old age
- `Stuck` -- no progress for 50k steps

## Agent Architecture

The agent operated in a step loop calling `game.update(0.1)` per tick:

### Docked Logic (`act_docked`)
1. Sell all profitable cargo at current station
2. Refuel if below 50%
3. Accept up to 3 missions (ranked by `event_value()`)
4. Consider upgrades (buy if credits >= 2x cost)
5. Find best destination and buy cargo for it

### Destination Selection (`find_best_destination`)
Priority order:
1. Active mission destinations (if reachable)
2. Most profitable trade route (margin * cargo capacity)
3. Unvisited stations (exploration)
4. Any reachable station (fallback)

### Transfer Selection (`act_transfer_select`)
Picked the cheapest affordable option from available transfers.

### Key Functions
- `run_scenario(scenario_id, seed) -> PlaytestResult` -- public API
- `run_scenario_with_limit(id, seed, max_steps)` -- testable variant
- `sell_profitable_cargo()`, `accept_missions()`, `try_upgrade()`
- `find_best_destination()`, `find_best_trade()`, `buy_best_cargo()`
- `nearest_stations()` -- sorted by approximate distance
- `has_fast_transfer()` -- checks affordable within time limit
- `event_value(EventType) -> f64` -- mission value heuristic
- `update_stuck_counter()` -- progress detection

Constants: `MAX_STEPS=200_000`, `DT=0.1`, `MAX_CANDIDATES=8`,
`MAX_TRIP_SECONDS=5_000_000`.

## Integration Points

### `lib.rs`
- `pub mod playtest` exposed `run_scenario`, `EndReason`, `PlaytestResult`
- Used by `bin/playtest.rs` binary

### Dependencies
- Required scenario system for `Game::new_from_scenario()`
- Required events system for mission management
- Required transfer system for route planning
- Required ship upgrades

### No `render.rs` or `save.rs` integration
The agent was headless -- no UI, no persistence.

## Re-adding

1. Restore `src/agent.rs` from `014b16b`
2. Add `mod agent;` to `lib.rs`
3. Add `pub mod playtest` re-export block to `lib.rs`
4. Requires scenario system, events system, and full ship system
5. Restore `bin/playtest.rs` for CLI access
