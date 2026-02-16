# Scenario Design Skill

Design and iterate on optimized scenarios for the gravity-game space trading game.

**When to use this skill:** Any time you are adding, modifying, or tuning scenario constraints, objectives, or parameters in `scenario_data.rs`. This includes adding new constraints (e.g., sandwich/split conditions, distortion scoring), adjusting existing constraint formulations, writing or debugging geometric tests on trajectories, choosing initial parameters, and running the optimizer. If the task involves `scenario_data.rs`, `data/scenarios/*.json`, or the optimizer/inspector binaries, use this skill.

## Overview

Scenarios are hand-crafted solar systems with tunable parameters, optimized to create specific gameplay properties (e.g., "slingshot required", "route diversity"). Each scenario has:
- A **parameter set** (orbital radii, masses, anomalies, ship config)
- A **score function** (objective to maximize)
- **Constraints** (`g_i(x) >= 0` convention)
- A **system builder** (creates `SolarSystem` + `Ship` from params)

## Design Principles

1. **Clear learning goal**: Each scenario should teach or demonstrate one mechanic
2. **Achievable challenge**: The player should be able to succeed with the right approach
3. **Interesting choices**: Multiple routes should exist with meaningful trade-offs
4. **Physical plausibility**: Orbital mechanics must be realistic (no magic numbers)

## System Design

### Body placement
- **Orbital radii**: Use AU scale (0.5-30 AU). Spacing affects transfer costs.
- **Masses**: Stars ~2e30 kg, gas giants 1e26-2e28 kg, rocky ~6e24 kg
- **Mean anomalies**: Control initial phasing (0 to 2pi). Critical for transfer timing.
- **Eccentricity**: Low (<0.05) for stable scenarios, higher for challenge

### Ship config
- **fuel_fraction**: 0.3-0.95 — determines how much of tank is filled
- **engine_level**: 1-4 — affects exhaust velocity (higher = more efficient)
- **fuel_tank_level**: 1-4 — affects total fuel capacity

## Score Design

### Separating objectives from constraints
- **Objective**: The quantity to maximize (e.g., route time ratio, Pareto spread)
- **Constraints**: Hard requirements that must hold (affordable routes, physical stability)
- Use `ScoreResult { objective, constraints }` — never mix them into one number

### Scaling
- Normalize objective so random configs score ~0, good configs score >1
- Constraint values should be in meaningful units (kg of fuel margin, AU of spacing)

## Constraint Design

Common constraint patterns:
- **Affordability**: `ship_fuel - route_fuel >= 0`
- **Route existence**: fuel cost is finite (transfer physically exists)
- **Orbital spacing**: `r_{i+1} - r_i - min_gap >= 0`
- **Stability**: bodies remain bound over N orbits

## Iteration Workflow

1. **Define** scenario params, score, and constraints in `src/scenario_data.rs`
2. **Register** in `registered_scenarios()`, `optimize_scenario()`, `inspect_scenario()`
3. **Optimize**: `just optimize SCENARIO` (use `OPTIMIZE_MAX_ITERS=N` for quick tests)
4. **Inspect**: `just inspect SCENARIO` — check routes, constraints, score
5. **Adjust** score/constraints based on inspection results
6. **Repeat** until constraints are satisfied and gameplay is interesting

## Inspection Tools

### `just inspect SCENARIO`
Outputs JSON with:
- Body summaries (name, type, orbit radius, mass, inhabited)
- Route costs for all inhabited pairs (time, fuel, affordable)
- Constraint status (name, value, satisfied)
- Objective value and feasibility

### `just optimize SCENARIO`
Runs augmented-Lagrangian constrained optimizer:
- Splits budget across outer iterations (multiplier updates)
- Inner solver uses random search (perturbation + uniform random)
- Optional 1D sweep on a specified parameter after optimization
- Prints constraint status and writes optimized JSON to `data/scenarios/`

## Common Pitfalls

1. **Infinite fuel costs**: If bodies are too far apart or phasing is bad, Lambert solver may not find transfers. Add constraints requiring finite costs.
2. **Degenerate systems**: All bodies at similar radii make everything trivially easy. Ensure meaningful spread.
3. **Over-constrained**: Too many tight constraints leave no feasible region. Start with loose constraints and tighten.
4. **Wrong units**: `approx_star_distance()` returns METERS not AU. Divide by `AU` when comparing.
5. **Ephemeris horizon**: `quick_transfer_cost` needs cache covering the transfer time. Use `PlannerConfig::default()` horizon or longer.
6. **N-body cost**: Scoring with full `plan_route()` is slow. Use `quick_transfer_cost()` for fast analytical estimates during optimization.

## File Locations

- Parameters: `src/scenario_data.rs` (types, builders, scorers, constraints)
- Registry: `src/scenario_data.rs` (`registered_scenarios`, `optimize_scenario`, `inspect_scenario`)
- Playable scenarios: `src/scenario.rs` (builds `Game` from params)
- Data files: `data/scenarios/*.json`
- Optimizer binary: `src/bin/optimize_scenario.rs`
- Inspector binary: `src/bin/inspect_scenario.rs`
