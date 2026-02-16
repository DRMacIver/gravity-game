# Tutorial System

Removed in commit `41e080c`. Source: `git show 014b16b:src/tutorial.rs`

## What It Did

A guided, 18-step interactive tutorial that taught new players the core game loop:
buying resources, navigating the map, planning transfers, selling for profit,
accepting missions, refueling, and upgrading the ship. It began with a 4-page
intro sequence explaining controls and panels before transitioning to guided play.

## Key Types

### `TutorialPhase`
- `Intro(u8)` -- displaying intro page 0-3
- `Playing` -- in guided gameplay

### `TutorialStep` (18 variants)
Linear progression: `Welcome` -> `ViewMarket` -> `BuyGoods` -> `MapNavigation` ->
`SelectDestination` -> `LaunchTransfer` -> `InTransit` -> `SellGoods` ->
`CheckEvents` -> `AcceptMission` -> `Refuel` -> `ViewUpgrades` -> `UseSuggestions` ->
`CompleteMission` -> `BuyEngineUpgrade` -> `ReachOuterSystem` -> `Explore` -> `Complete`

### `TutorialState`
Main state struct with fields:
- `step: TutorialStep` -- current step
- `step_timer: f64` -- time in current step
- `initial_camera: DVec2` -- starting camera position (for detecting pan)
- `phase: TutorialPhase` -- intro vs playing
- `esc_timer: f64` -- double-press escape tracking
- `step_credits: f64` -- credits snapshot for detecting sells

### Key Functions
- `check_advance(&self, game: &Game) -> bool` -- condition checker per step
- `advance_with_credits(&mut self, credits: f64)` -- step forward, snapshot credits
- `instruction_text() -> &str` -- per-step instruction overlay
- `hint_text() -> Option<&str>` -- optional hint per step
- `handle_escape(esc_pressed, dt) -> bool` -- double-press to exit
- `intro_page_text(page: u8) -> &str` -- 4 intro page texts

## Integration Points

### `lib.rs`
- `AppScreen::Tutorial(Game, TutorialState)` variant
- `step_app()` matched on `AppScreen::Tutorial`, called `run_tutorial_frame()`
- Main menu had `MenuChoice::Tutorial` option

### `game.rs`
- `Game::new_simple()` created a small test solar system (renamed from `new_tutorial()`)
- `is_tutorial: bool` field removed (was unused for behavior)
- `generate_tutorial_events()` called instead of `generate_events()` when tutorial

### `render.rs`
- `run_tutorial_frame()` -- public function rendering tutorial overlay + game
- Drew instruction bar, step counter (e.g. "Step 3/18"), hint text
- Intro pages rendered as full-screen text overlays

### `save.rs`
- Tutorial state was not persisted (tutorial restarted fresh each time)

## Re-adding

1. Restore `src/tutorial.rs` from `014b16b`
2. Add `mod tutorial;` to `lib.rs`
3. Add `AppScreen::Tutorial(Game, TutorialState)` variant back
4. Add `MenuChoice::Tutorial` to main menu rendering
5. Add `run_tutorial_frame()` back to `render.rs`
6. Wire `step_app()` to handle the Tutorial screen variant
7. Restore `Game::new_simple()` constructor if removed (was `new_tutorial()`)
8. Re-export `TutorialPhase`, `TutorialState`, `TutorialStep` in `test_harness`
