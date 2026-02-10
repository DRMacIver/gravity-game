# Scenario System

Removed in commit `41e080c`. Source: `git show 014b16b:src/scenario.rs`

## What It Did

Defined 100 hand-crafted scenarios organized into 8 difficulty tiers, each with
unique victory conditions, starting conditions, and briefing text. Included a
campaign progression system that tracked which scenarios were completed and
unlocked higher tiers.

## Key Types

### `SystemSize`
5 variants: `Tutorial`, `Small`, `Medium`, `Large`, `Huge` -- controlled
procedural world generation body count.

### `PlayTime`
4 variants: `Short` (5-15 min), `Medium` (15-45 min), `Long` (45-90 min),
`Epic` (90+ min).

### `VictoryCondition` (enum, 17 variants)
Composable win conditions:
- `EarnProfit(f64)`, `ReachCredits(f64)`, `CompleteTrades(u32)`
- `DeliverResource { resource, amount_kg }`, `CompleteMissions(u32)`
- `CompletePassengerMissions(u32)`, `VisitStations(u32)`, `VisitAllStations`
- `InstallModules(u32)`, `PurchaseUpgrade`, `BuyShip`
- `CompleteSmugglingRuns(u32)`, `CompleteDistressMissions(u32)`
- `HoldResource { amount_kg }`, `TimedDelivery { resource, amount_kg, days }`
- `SurviveToAge(f64)`
- `All(Vec<Self>)`, `Any(Vec<Self>)` -- composable combinators

### `StartingConditions`
Ship class, credits, upgrade levels, modules, fuel fraction, starting age,
preloaded cargo.

### `Scenario`
Per-scenario definition: id, title, briefing, victory condition, system size,
play time, starting conditions, tutorial flag, seed offset.

### `ScenarioProgress`
Tracks per-run progress: starting credits, trades/missions at start,
smuggle/distress/passenger completion counts.

### `CampaignState`
Tracked which scenarios were completed across sessions for tier unlocking.

### `SandboxConfig`
Configuration for custom sandbox games: system size, starting credits, tech state.

### Key Functions
- `get_scenarios() -> Vec<Scenario>` -- all 100 scenarios
- `check_victory(condition, game, progress) -> bool` -- recursive condition checker

## Integration Points

### `lib.rs`
- `AppScreen::ScenarioBrowser { campaign, scroll }` variant
- `step_app()` handled scenario selection and launching

### `game.rs`
- `Game::new_from_scenario(scenario, seed)` -- applied starting conditions
- `Game::new_sandbox(config)` -- sandbox game from config
- `scenario_progress: Option<ScenarioProgress>` field
- `scenario_won: bool` field
- `check_scenario_victory()` method

### `render.rs`
- `draw_scenario_browser()` -- tier-organized scrollable browser
- `ScenarioBrowserResult` enum for selection/back
- Scenario briefing modal (`Modal::ScenarioBriefing`)

### `save.rs`
- `scenario_progress` table: scenario_id, starting credits, completion counts
- Saved `scenario_won` flag

## Re-adding

1. Restore `src/scenario.rs` from `014b16b`
2. Add `mod scenario;` to `lib.rs`
3. Add `AppScreen::ScenarioBrowser` variant to `AppScreen`
4. Add `scenario_progress` and `scenario_won` fields to `Game`
5. Add `Game::new_from_scenario()` and `Game::new_sandbox()` constructors
6. Add `Modal::ScenarioBriefing` and `Modal::NewGameConfig` to Modal enum
7. Restore scenario browser rendering in `render.rs`
8. Add scenario_progress table to save schema
9. Re-export scenario types in `test_harness`
