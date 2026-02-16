# Removed Scenarios

Documentation of scenarios removed during the minimalist core pare-down.

---

## oberth_effect

**Name**: Oberth Effect
**Description**: A massive gas giant provides a deep gravity well. Direct transfer to the outer system is too expensive, but a powered flyby with an Oberth burn at periapsis makes it affordable.

**System layout** (4 bodies):
- Body 0: "Sol" — Star, mass=1.989e30
- Body 1: "Haven" — Rocky, inhabited (Colony), orbit=home_r AU
- Body 2: "Titan" — GasGiant, mass=giant_mass_mult × Jupiter, orbit=giant_r AU
- Body 3: "Far Reach" — Rocky, inhabited (TechHub), orbit=dest_r AU (10-20 AU)

**Parameters** (7 floats): `dest_r`, `dest_a`, `home_r`, `giant_r`, `giant_a`, `giant_mass_mult`, `start_time`

**Optimized values** (`data/scenarios/oberth_effect.json`):
```json
{
  "dest_r": 19.95,
  "dest_a": 0.70,
  "home_r": 1.07,
  "giant_r": 5.18,
  "giant_a": 4.85,
  "giant_mass_mult": 2.70,
  "start_time": 594180164.68
}
```

**Objective**: Maximize fuel savings `(direct_fuel - sol_sling_fuel) / ship_fuel`

**Constraints** (4):
1. `oberth_affordable`: any slingshot route is affordable
2. `direct_unaffordable`: direct transfer costs more than ship fuel (10% margin)
3. `short_wait`: first leg departure within 1 day
4. `via_sol`: cheapest Sol-passing route is affordable (10% margin)

**Route**: Haven → Titan (gravity assist) → Sol (Oberth burn at perihelion) → Far Reach

**Key design**: Extended planner horizon (3× Hohmann time, uncapped) needed because far-out destinations (40 AU) have Hohmann times ≈ 48 years. Large flyby sample counts (5000 single, 2000 double) for robust discovery. `start_time` parameter shifts all body anomalies to find favorable alignment.

---

## triple_giants

**Name**: Triple Giants
**Description**: Three massive gas giants perturb the orbits of three inhabited planets. Gravitational chaos creates varied transfer windows — timing matters.

**System layout** (7 bodies):
- Body 0: "Sol" — Star, mass=1.989e30
- Bodies 1-3: 3 gas giants (GasGiant), mass=g_m × Jupiter, orbits=g_r AU
- Bodies 4-6: 3 inhabited rocky planets (Colony, TechHub, MiningOutpost), orbits=p_r AU

**Parameters** (15 floats): `g1_r`, `g2_r`, `g3_r`, `g1_a`, `g2_a`, `g3_a`, `g1_m`, `g2_m`, `g3_m`, `p1_r`, `p2_r`, `p3_r`, `p1_a`, `p2_a`, `p3_a`

**Constraints** (10): affordability for all 6 directed pairs of inhabited bodies, plus 4 short-wait constraints.

**Key design**: Uses a generic `binary_to_json` serialization for the 15-parameter vector with hardcoded key names.

---

## jovian_moons

**Name**: Jovian Moons
**Description**: Two gas giants dominate this system. Inhabited planets orbit nearby.

**System layout** (6 bodies):
- Body 0: "Sol" — Star, mass=1.989e30
- Body 1: "Titan Prime" — GasGiant, mass=g1_m × Jupiter, orbit=g1_r AU
- Body 2: "Colossus" — GasGiant, mass=g2_m × Jupiter, orbit=g2_r AU
- Body 3: "Haven" — Rocky, inhabited (Colony), orbit=p1_r AU
- Body 4: "Refuge" — Rocky, inhabited (TechHub), orbit=p2_r AU

**Parameters** (10 floats): `g1_r`, `g2_r`, `g1_a`, `g2_a`, `g1_m`, `g2_m`, `p1_r`, `p2_r`, `p1_a`, `p2_a`

**Constraints** (4): affordability for all directed pairs + short-wait constraints

---

## grand_tour

**Name**: Grand Tour
**Description**: 9-planet system, visit all planets in optimal order.

**System layout** (10 bodies):
- Body 0: "Sol" — Star, mass=1.989e30
- Bodies 1-9: 9 inhabited rocky planets (Colony, MiningOutpost, ResearchStation, TechHub, cycling), orbits=r_0..r_8 AU

**Parameters** (18 floats): `r_0`..`r_8` (orbital radii in AU), `a_0`..`a_8` (mean anomalies in radians)

**Constraints** (17): 8 spacing (consecutive radii differ by >= 0.5 AU), 8 affordability (each good-route hop affordable), 1 short_wait (first leg departs within 1 day)

**Key design**: Many planets create routing challenge. Zigzag "good" route (1->3->5->7->9->8->6->4->2) vs sequential "bad" route (1->2->...->9). Objective maximizes bad_route_time / good_route_time.

---

## slingshot

**Name**: Slingshot Demo
**Description**: 3-planet system with gas giant flyby, direct transfer requires too much fuel.

**System layout** (4 bodies):
- Body 0: "Sol" — Star, mass=1.989e30
- Body 1: "Kepler Station" — Rocky, inhabited (Colony), orbit=1.0 AU
- Body 2: "Jove" — GasGiant, mass=jove_mass_mult × Jupiter, orbit=jove_dist_au AU
- Body 3: "Frontier Post" — Rocky, inhabited (TechHub), orbit=frontier_dist_au AU

**Parameters** (5 floats): `jove_dist_au`, `frontier_dist_au`, `jove_anomaly`, `frontier_anomaly`, `jove_mass_mult`

**Optimized values** (`data/scenarios/slingshot.json`):
```json
{
  "jove_dist_au": 5.000000,
  "frontier_dist_au": 12.802294,
  "jove_anomaly": 1.745715,
  "frontier_anomaly": 4.255159,
  "jove_mass_mult": 9.172796
}
```

**Objective**: Maximize margin gap `(direct_fuel - ship_fuel)/ship_fuel + (ship_fuel - sling_fuel)/ship_fuel`

**Constraints** (3):
1. `sling_affordable`: slingshot transfer fuel <= 90% of ship fuel
2. `direct_unaffordable`: direct transfer fuel >= 110% of ship fuel
3. `short_wait`: first leg departure within 1 day

**Route**: Kepler Station → Jove (gravity assist) → Frontier Post

**Key design**: Ship config is engine_level=2, fuel_tank_level=1, fuel_fraction=1.0. Scenario parameters come from constrained optimizer (augmented Lagrangian). The gas giant provides a gravity assist that makes the outer transfer affordable when direct transfer is not.

---

## Removed Route Planning Code

During the scenario pare-down, the following route planning code was also removed because no current scenario exercises it:

### Single-flyby Phase 5 N-body propagation (planner.rs)
- **What**: ~100-line code path for single-flyby (one gas giant) gravity assist trajectory propagation in Phase 5.
- **Why removed**: The basic scenario has no gas giants, so no single-flyby routes are generated. The code was unreachable.
- **What it did**: Propagated a two-leg trajectory (departure→flyby→destination) under N-body gravity with mid-course Lambert corrections on leg 2.
- **Restore when**: Adding a scenario with a single gas giant (the original slingshot scenario used this).

### Star-flyby fuel computation (planner.rs)
- **What**: ~10-line branch using Phase 4 analytical fuel for star-flyby (Oberth) routes, skipping the endpoint accuracy check.
- **Why removed**: Oberth scenario removed; no route has a star as a flyby body in production.
- **What it did**: Used `route.fuel_consumed` (from Phase 4 Oberth calculation) instead of N-body delta-v for star-flyby routes, because MIN_BODY_DISTANCE prevents accurate simulation near the star.
- **Restore when**: Adding Oberth/star-flyby scenarios back.

### `star_oberth_dv()` function (planner.rs, removed in earlier commit)
- **What**: ~40-line function computing analytical delta-v for a powered perihelion flyby of the star.
- **Why removed**: Only used by Oberth scenario; no tests exercised it after scenario removal.
- **What it did**: Computed hyperbolic excess velocity, perihelion velocity (vis-viva), and the prograde burn delta-v at perihelion for an Oberth maneuver.

---

## What Was Kept

### basic scenario
**Name**: Basic Transfer
**Description**: Minimal scenario — one star, two stations in circular orbits. Player must plan a Hohmann-like direct transfer.

**System layout** (3 bodies):
- Body 0: "Sol" — Star, mass=1.989e30
- Body 1: "Inner Station" — Rocky, mass=1.0 (negligible), orbit=inner_r AU, inhabited (Colony)
- Body 2: "Outer Station" — Rocky, mass=1.0 (negligible), orbit=outer_r AU, inhabited (TechHub)

**Parameters** (4 floats): `inner_r`, `outer_r`, `inner_a`, `outer_a`

**Objective**: Maximize average orbital separation over 1 year.

**Constraints**: Transfer inner→outer affordable at t=0.

### Generic optimizer framework (scenario_data.rs)
Kept for future scenarios: `ScoreResult`, `ConstrainedProblem`, `ConstrainedConfig`, `constrained_optimize*`, `random_search`, `sweep_parameter`, `augmented_objective`, `BodySummary`, `HopCost`, `ConstraintStatus`, `ScenarioReport`.

### Other removed code
- **Random world generation** (`SolarSystem::generate()`, name generators, `WorldConfig`): Replaced by scenario-based and hand-crafted test systems (`generate_tutorial()`, `generate_test_system()`).
- **Main menu + new game config screen**: Replaced by scenario list as the app entry point.
- **PlayerAge, GameStats**: Tracking/stats removed for simplicity.
- **Modals** (ship info, stats): Removed from UI.
- **`gradient_ascent()` optimizer**: Dead code, only `random_search` + constrained optimizer remain.
