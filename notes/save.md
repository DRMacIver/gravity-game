# Save/Load System (Removed)

## What It Was

`src/save.rs` (967 lines) implemented SQLite-based game persistence using `rusqlite`.

### Dependencies Removed
- `rusqlite = { version = "0.31", features = ["bundled"] }` — SQLite database
- `thiserror = "2"` — derive macro for error types

### Key Types
- `SaveError` — error enum (`Db`, `Corrupt`) with `thiserror` derive
- `SqlExt<T>` — extension trait to convert `rusqlite::Result` → `Result<T, SaveError>` (avoids uncovered implicit `From` branches in coverage)

### Database Schema (SQLite)
- `meta` — key/value pairs (version tracking)
- `saves` — single-row table with all core game state (seed, time, credits, camera, ship stats, transit state, rng snapshot)
- `cargo` — per-resource cargo amounts
- `market_supply` — per-body per-resource supply values
- `stats` — player statistics (bodies visited, trades, credits earned, fuel consumed, distance, play time)
- `player_age` — biological and chronological age tracking

### Public API
- `default_save_path() -> PathBuf` — returns `"gravity_save.db"` in current directory
- `save_exists(path: &Path) -> bool` — checks if save file exists
- `save_game(game: &mut Game, path: &Path) -> Result<(), SaveError>` — serializes full game state
- `load_game(path: &Path) -> Result<Game, SaveError>` — deserializes and reconstructs game

### Integration Points

**lib.rs** had:
- `mod save;` declaration
- `step_app()` took `save_path: &std::path::Path` parameter
- F5 and Ctrl+S triggered save during gameplay
- Escape while docked triggered save-and-menu
- `MenuChoice::Continue` loaded from save file
- `FrameResult::SaveAndMenu` saved before returning to menu
- `test_harness` re-exported `default_save_path`, `save_exists`, `save_game`

**render.rs** had:
- `MenuChoice::Continue` variant for load-from-save
- `FrameResult::SaveAndMenu` variant (renamed to `BackToMenu`)
- `draw_main_menu(has_save: bool, input)` — CONTINUE button enabled when save exists

**Cargo.toml** had both dependencies listed.

### How to Re-add

1. Add `rusqlite` and `thiserror` to `[dependencies]` in `Cargo.toml`
2. Restore `mod save;` in `lib.rs`
3. Add `save_path` parameter to `step_app()` and `run()`
4. Add `MenuChoice::Continue` to render.rs, restore `has_save` parameter to `draw_main_menu`
5. Rename `FrameResult::BackToMenu` back to `SaveAndMenu` (or keep `BackToMenu` and add save call before it)
6. Wire F5/Ctrl+S save shortcuts in `step_app()`
7. Re-export save functions in `test_harness`
8. Add `phase_save_load` back to screenshot_test.rs
9. Consider saving the full generated system state (bodies, markets) rather than just the seed, to support configurable generation
