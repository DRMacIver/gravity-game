# gravity-game

A space trading game with realistic orbital mechanics, set in a procedurally generated solar system.

## Architecture

Rust library + feature-gated GUI binary. Game logic compiles and tests without the `gui` feature; rendering uses macroquad behind `#[cfg(feature = "gui")]`.

### Key Modules

| Module | Purpose |
|--------|---------|
| `orbit.rs` | Keplerian orbital mechanics (Kepler solver, vis-viva, positions) |
| `world.rs` | Procedural solar system generation (~300 bodies, ~200 inhabited) |
| `economy.rs` | Resources (14 types), settlement types (10), market generation |
| `ship.rs` | Ship stats, Tsiolkovsky fuel equation, upgrades (4 types) |
| `transfer.rs` | Hohmann-like transfer planning, waypoints, interpolation |
| `events.rs` | Random events (passengers, deliveries, broadcasts, rare finds) |
| `game.rs` | Game state machine (Docked/TransferSelect/InTransit), actions |
| `render.rs` | macroquad wireframe rendering (gui feature only) |
| `rng.rs` | Thin wrapper around `rand::SmallRng` for deterministic generation |

### Key Design Decisions

- **glam 0.27** for vector math (must match macroquad's internal glam version)
- **Private modules** (`mod` not `pub mod`) — only `VERSION` and `run()` are public
- **`#![allow(dead_code)]`** at crate level — items used in tests or only via gui feature
- **Feature-gated rendering** — `cargo llvm-cov --lib` tests logic without gui dependencies

## Development Commands

```bash
just check           # Run all quality gates (lint + format + coverage)
just test            # Run tests only
just lint            # Run clippy with all features
just format          # Format code
just run             # Run the game (requires gui feature)
```

## Feature Completeness

**A feature is NOT done until it is playable in the game.** Backend logic alone is worthless — every feature MUST include:

1. **UI in `render.rs`** — buttons, panels, modals, or overlays so the player can interact with it
2. **Integration in `game.rs`** — wired into the game state machine so actions have effects
3. **Accessible from menus** — reachable from the main menu or in-game panels without hidden keypresses
4. **Save/load support in `save.rs`** — if the feature has persistent state

Code that cannot be played is not relevant code. Do not mark features as complete until they are fully playable.

## Quality Standards

- All code must have tests
- **Warnings are errors**: clippy pedantic + nursery enabled
- 100% line coverage (checked by `scripts/check-coverage.py`)
- Binary wrapper must be < 50 lines
- Allowed clippy suppressions are documented in `Cargo.toml`

## Landing Work (Session Completion)

When ending a work session, complete ALL steps below. Work is NOT complete until pushed.

1. **Run quality gates** (if code changed) - `just check`
2. **Push to remote**:
   ```bash
   git pull --rebase
   git push
   git status  # MUST show "up to date with origin"
   ```
3. **Verify** - All changes committed AND pushed
