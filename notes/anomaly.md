# Anomaly System

Removed in commit `41e080c`. Source: `git show 014b16b:src/anomaly.rs`

## What It Did

Space anomalies that could be discovered near celestial bodies using the ship's
radar module. Different anomaly types required different radar levels to detect.
Exploring an anomaly yielded resource and credit rewards. Added an exploration
mechanic beyond pure trading.

## Key Types

### `AnomalyType` (5 variants)
- `DerelictShip` -- salvageable cargo (radar L1)
- `AsteroidCave` -- minable resources (radar L1)
- `SignalSource` -- data yields (radar L2)
- `TechCache` -- rare components (radar L3)
- `GravityWell` -- research data (radar L3)

Each had `name()`, `description()`, and `min_radar_level()` methods.

### `Anomaly`
Instance at a specific body: `anomaly_type`, `body_idx`, `explored: bool`.

### `AnomalyReward`
Generated loot: `resource: Resource`, `amount_kg: f64`, `credits: f64`.
Rewards scaled by anomaly type. `AnomalyReward::generate()` used RNG ranges.

### `AnomalyTracker`
Per-game state:
- `anomalies: Vec<Anomaly>` -- discovered anomalies
- `total_explored: u32` -- lifetime stat

Key methods:
- `try_discover(body_idx, radar_level, rng) -> bool` -- chance-based discovery
  (15%/25%/35% for L1/L2/L3), no duplicates per body
- `explore(idx, rng) -> Option<AnomalyReward>` -- claim reward, mark explored
- `unexplored_count()` -- count of undiscovered anomalies

## Integration Points

### `game.rs`
- `anomalies: AnomalyTracker` field on `Game`
- Discovery triggered on docking (if ship had radar module)
- Exploration triggered via UI action

### `render.rs`
- Anomaly list panel when docked (showed discovered, unexplored anomalies)
- "Explore" button per anomaly
- Reward notification on exploration

### `save.rs`
- `anomalies` table: anomaly_type, body_idx, explored
- `anomaly_meta` table: total_explored counter

## Re-adding

1. Restore `src/anomaly.rs` from `014b16b`
2. Add `mod anomaly;` to `lib.rs`
3. Add `anomalies: AnomalyTracker` field to `Game`
4. Initialize tracker in `Game::new()`, call `try_discover()` on dock
5. Add anomaly panel to `render.rs` with explore buttons
6. Add anomaly/anomaly_meta tables to save schema
7. Requires the radar module from ship.rs (see ship_simplification.md)
