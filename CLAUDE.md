# gravity-game

A space navigation game with realistic orbital mechanics. Scenario-based: each game starts from a hand-crafted solar system with specific goals.

## Architecture

Rust library + feature-gated GUI binary. Game logic compiles and tests without the `gui` feature; rendering uses macroquad behind `#[cfg(feature = "gui")]`.

### Key Modules

| Module | Purpose |
|--------|---------|
| `orbit.rs` | Keplerian orbital mechanics (Kepler solver, vis-viva, positions) |
| `world.rs` | Solar system data structures and hand-crafted systems |
| `economy.rs` | Settlement types (10 variants) |
| `ship.rs` | Ship stats, Tsiolkovsky fuel equation, engine/tank levels |
| `transfer.rs` | Lambert solver, N-body trajectory simulation, waypoints |
| `planner.rs` | Unified transfer planner (grid search + Pareto + N-body) |
| `ephemeris.rs` | Precomputed REBOUND N-body positions as Hermite splines |
| `orrery.rs` | N-body integrator (REBOUND IAS15 for massive bodies) |
| `route.rs` | Multi-hop route finding between inhabited bodies |
| `game.rs` | Game state machine (Docked/TransferSelect/InTransit) |
| `render.rs` | macroquad wireframe rendering (gui feature only) |
| `scenario.rs` | Scenario definitions (currently: basic two-station) |
| `scenario_data.rs` | Scenario evaluation, optimizer framework |
| `timeline.rs` | Time-indexed body positions for rendering |
| `worker.rs` | Background thread management for async physics |
| `rng.rs` | Thin wrapper around `rand::SmallRng` |

### Key Design Decisions

- **Scenario-based**: No random world generation. Each scenario is a hand-crafted `SolarSystem` with specific pedagogical goals. `notes/scenarios.md` documents removed scenarios for future reference.
- **glam 0.27** for vector math (must match macroquad's internal glam version)
- **Private modules** (`mod` not `pub mod`) — only `VERSION` and `run()` are public
- **`#![allow(dead_code)]`** at crate level — items used in tests or only via gui feature
- **Feature-gated rendering** — `cargo llvm-cov --lib` tests logic without gui dependencies
- **REBOUND IAS15** — vendored N-body integrator in `vendor/rebound/` (GPL-3.0)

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

1. **UI in `render.rs`** — buttons, panels, or overlays so the player can interact with it
2. **Integration in `game.rs`** — wired into the game state machine so actions have effects
3. **Accessible from the scenario list** — reachable without hidden keypresses

Code that cannot be played is not relevant code. Do not mark features as complete until they are fully playable.

## Physics Simulation Invariant

**All ship motion must use real physics simulation.** The displayed trajectory must be computed by numerically integrating the equations of motion under actual gravitational forces. Specifically:

- **No analytical shortcuts for trajectories**: Every displayed waypoint must come from Velocity Verlet (or equivalent) integration under gravity. No pre-computed analytical curves (hyperbolic arcs, patched conics waypoints, etc.) for display.
- **N-body gravity for slingshots**: Slingshot trajectories must include the flyby body's gravity in the integration, not just the star. The flyby body's position must be time-correct at each integration step.
- **The flyby body must be near the trajectory**: At the point of closest approach, the flyby body must actually be at the position where the trajectory curves. If the body is on the other side of its orbit, the simulation is wrong.
- **Delta-v and fuel costs must reflect real physics**: Analytical formulas (patched conics, deflection angles) are fine as initial estimates during transfer planning/search, but the actual delta-v charged to the player should be derived from the simulated trajectory, not from separate approximations.
- **Trajectory encapsulation**: All waypoints live inside `Trajectory` (private fields). No code outside `transfer.rs` can create or modify waypoints. To change a trajectory, re-simulate from scratch.
- **Both slingshot legs must be n-body corrected**: If leg 2 uses `newton_lambert_nbody()`, leg 1 MUST also use it. Star-only Lambert velocities are initial guesses only — they must be corrected before simulation.
- **No position jumps**: Setting `waypoints[N] = some_position` is forbidden. Every waypoint must come from Verlet integration.
- **No mid-flight trajectory mutation**: `divert_transit` was removed because it modified waypoints directly. If re-implementing course changes, compute a fresh trajectory from current (pos, vel) state.
- **Arrival position assertion (1 km absolute)**: `game.rs` asserts on arrival that the trajectory endpoint is within **1 km** of the destination body. This is an absolute distance check, NOT proportional. The game panics if this check fails. There are redundant checks at launch time AND arrival time. **NEVER weaken, remove, or convert to a proportional check. NEVER increase the 1 km threshold. NEVER catch the panic. If the assertion fires, the trajectory code is broken — fix the trajectory, not the assertion.**

## Code Review Checklist

When reviewing transfer/trajectory code, specifically check for:

1. **Trajectory shortcuts**: Any waypoint generation that doesn't go through `Trajectory::simulate()` or `Trajectory::simulate_nbody()` is suspect. Analytical formulas must not generate display waypoints.
2. **Time-correct body positions**: Body positions used in n-body simulation must be computed at the correct time for each step, not fixed at a single time.
3. **Position continuity**: Multi-leg trajectories must have continuous position at junctions (leg 2 starts from leg 1's endpoint, not from a separately computed position). `Trajectory::stitch()` enforces this.
4. **Step size stability**: For n-body simulation near massive bodies, verify that `MIN_BODY_DISTANCE` and step count prevent numerical blowup.

## Fail-Fast Invariants

**Bugs should crash the game, and they should crash as close to the point of origin as possible.** Do not allow bad state to propagate silently — a trajectory that won't reach its destination should panic at planning time, not minutes later on arrival. Specifically:

- **Assert at the point of creation, not the point of use.** If a function produces a trajectory, it should validate that trajectory before returning it. Don't rely on downstream consumers to catch the problem.
- **Prefer panics over silent degradation.** A crash with a clear message is better than a player seeing broken behavior. Wrong results that look plausible are the worst kind of bug.
- **Validate physics outputs immediately.** After computing a trajectory, check that endpoints are near their targets. After computing delta-v, check that fuel requirements are finite. After propagation, check that positions are physical (not NaN, not at the origin, not wildly far from the system).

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

<!-- claude-reliability:binary-instructions managed section - DO NOT EDIT -->
## claude-reliability Binary

The `claude-reliability` binary for this project is located at:

    .claude-reliability/bin/claude-reliability

Always use this path when running commands. Do NOT use bare `claude-reliability`,
do NOT use paths containing `~/.claude-reliability/`, and do NOT use `$PLUGIN_ROOT_DIR`
or any other variable to construct the path.

Example usage:

    .claude-reliability/bin/claude-reliability work list
    .claude-reliability/bin/claude-reliability work next
    .claude-reliability/bin/claude-reliability work on <id>
    .claude-reliability/bin/claude-reliability work update <id> --status complete
<!-- end claude-reliability:binary-instructions -->
