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
