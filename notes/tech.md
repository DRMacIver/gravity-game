# Tech Tree System

Removed in commit `41e080c`. Source: `git show 014b16b:src/tech.rs`

## What It Did

A 16-node technology tree that gated access to ship upgrades, ship modules,
and ship classes. Technologies had credit costs, prerequisite chains, and
could only be researched at specific settlement types. This created a
progression system beyond simple credit accumulation.

## Key Types

### `Tech` (16 variants)
Root: `BasicTrading` (free, always unlocked)

Tier 1 (children of BasicTrading):
- `AdvancedPropulsion` (28k) -- engine upgrades beyond L1
- `StructuralEngineering` (16k) -- fuel tank and cargo hold upgrades
- `AstrodynamicsComputing` (24k) -- navigation upgrades
- `Contraband` (30k) -- smuggler hold modules

Tier 2+:
- `LifeSupport` (10k, needs StructuralEngineering) -- passenger berths
- `Cryogenics` (40k, needs LifeSupport) -- cryopod modules
- `MiningOperations` (18k, needs StructuralEngineering) -- mining rigs
- `HeavyHulls` (35k, needs StructuralEngineering) -- Freighter/Hauler classes
- `LongRangeScanning` (12k, needs AstrodynamicsComputing) -- radar modules
- `SubspaceComm` (8k, needs AstrodynamicsComputing) -- radio modules
- `RoutePlanning` (14k, needs AstrodynamicsComputing) -- multi-hop routes
- `RadiationHardening` (50k, needs AdvancedPropulsion) -- radiation shields
- `LightweightDesign` (22k, needs AdvancedPropulsion) -- Courier class
- `ExplorationSystems` (45k, needs LongRangeScanning + AdvancedPropulsion) -- Explorer
- `LuxuryAccommodation` (60k, needs LifeSupport + Cryogenics) -- Liner class

Each tech had: `name()`, `description()`, `research_cost()`, `prerequisites()`,
`save_name()`, `from_save_name()`, and `research_locations()`.

### `TechState`
- `has(tech) -> bool`, `can_research(tech) -> bool`
- `research(tech) -> bool` -- unlock if prerequisites met
- `available() -> Vec<Tech>` -- all researchable techs
- `upgrade_unlocked(UpgradeType) -> bool`
- `module_unlocked(ModuleType) -> bool`
- `ship_unlocked(ShipClass) -> bool`
- `research_locations(tech) -> &[SettlementType]`
- `can_research_at(tech, settlement) -> bool`
- `all_unlocked() -> Self` -- for sandbox mode

The tree was verified to be acyclic and fully reachable from BasicTrading.

## Integration Points

### `game.rs`
- `tech: TechState` field on `Game`
- Tech gated: upgrade purchases, module installations, ship purchases
- Research triggered from tech panel at eligible settlements

### `render.rs`
- `UiPanel::Tech` and `Modal::Tech` for tech tree display
- Research button per available tech
- Prerequisites and costs shown
- Settlement requirement displayed

### `save.rs`
- `researched_techs` table: tech_name strings

### Dependencies
- Required `ShipClass`, `ModuleType` from ship.rs
- Required `UpgradeType` from ship.rs
- Required settlement types for research locations

## Re-adding

1. Restore `src/tech.rs` from `014b16b`
2. Add `mod tech;` to `lib.rs`
3. Add `tech: TechState` to `Game`
4. Gate upgrade/module/ship purchases on `tech.upgrade_unlocked()` etc.
5. Requires ship class and module systems (see ship_simplification.md)
6. Add `UiPanel::Tech`, `Modal::Tech` to render.rs
7. Add researched_techs table to save schema
