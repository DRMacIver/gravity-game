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
