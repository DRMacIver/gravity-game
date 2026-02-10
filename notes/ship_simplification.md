# Ship Simplification

Changed in commit `41e080c`. Diff: `git diff 014b16b 41e080c -- src/ship.rs`

## What Changed

The ship system was significantly simplified from a multi-class, module-equipped
vessel system down to a single ship with basic upgrade levels.

## Removed: Ship Classes (`ShipClass`)

6 classes with different stats:

| Class | Dry Mass | Price | Module Slots |
|-------|----------|-------|--------------|
| Shuttle | 5,000 kg | 25,000 cr | 2 |
| Courier | 4,000 kg | 60,000 cr | 2 |
| Freighter | 10,000 kg | 80,000 cr | 3 |
| Explorer | 7,000 kg | 120,000 cr | 4 |
| Hauler | 15,000 kg | 150,000 cr | 3 |
| Liner | 12,000 kg | 200,000 cr | 5 |

Methods: `name()`, `base_price()`, `base_dry_mass()`, `module_slots()`,
`description()`, `from_name()`, `save_name()`.

Ship had `ship_class: ShipClass` field and `Ship::new_class(class)` constructor.

## Removed: Module System (`ModuleType`)

7 module types installable in ship slots:

| Module | Max Level | Effect |
|--------|-----------|--------|
| PassengerBerth | 3 | 2/6/15 passenger capacity |
| Cryopod | 3 | 0.5/0.2/0.05 aging factor |
| MiningRig | 3 | 50/150/400 kg/day mining yield |
| Radar | 3 | 1.0/3.0/8.0 AU scan range |
| Radio | 3 | 2.0/5.0/15.0 AU price receive range |
| RadiationShield | 3 | 0.5/0.3/0.1 AU min solar distance |
| SmugglerHold | 2 | 30%/60% detection reduction |

Each module had mass and cost per level. The `InstalledModule` struct tracked
type + level.

Ship methods removed:
- `install_module()`, `remove_module()`, `free_module_slots()`, `module_level()`
- `passenger_capacity()`, `cryo_factor()`, `can_mine()`, `mining_yield_per_day()`
- `radar_range()`, `radio_range()`, `min_solar_distance()`, `smuggle_reduction()`
- `resale_value()`, `base_dry_mass_with_modules()`

Standalone functions removed:
- `passenger_capacity(level)`, `cryo_aging_factor(level)`, `mining_yield(level)`
- `radar_range(level)`, `radio_range(level)`, `min_solar_distance(level)`
- `smuggle_detection_reduction(level)`

## Simplified: Ship Struct

Before:
```rust
pub struct Ship {
    pub name: String,
    pub ship_class: ShipClass,
    pub dry_mass: f64,
    // ...upgrade levels...
    pub modules: Vec<InstalledModule>,
}
```

After:
```rust
pub struct Ship {
    pub name: String,
    pub dry_mass: f64,
    // ...upgrade levels...
}
```

`ship_value()` changed from `ship_class.base_dry_mass() * 10.0` to
`self.dry_mass * 10.0`.

## What Remains

The simplified ship still has:
- `dry_mass`, `fuel`, `fuel_capacity`, `cargo`, `cargo_capacity`, `exhaust_velocity`
- `engine_level`, `fuel_tank_level`, `cargo_level`, `nav_level`
- `UpgradeType` enum (Engine, FuelTank, CargoHold, Navigation)
- `fuel_for_delta_v()` (Tsiolkovsky equation)
- `upgrade_cost()`, standard cargo operations

## Integration Impact

### `save.rs`
- `ship_class` column removed from saves table
- `ship_modules` table removed

### `game.rs`
- No module installation logic
- No ship purchase/swap logic
- `stats.ships_bought` stat removed

### Other modules affected
- `crew.rs` used `ShipClass` for `Crew::max_crew()`
- `tech.rs` used `ShipClass` and `ModuleType` for unlock checks
- `black_market.rs` used `smuggle_detection_reduction()`
- `anomaly.rs` used radar level from modules
- `scenario.rs` used `ShipClass` and `ModuleType` in starting conditions

## Re-adding

1. Restore `ShipClass`, `ModuleType`, `InstalledModule` and all standalone
   functions from `014b16b`
2. Add `ship_class` and `modules` fields back to `Ship`
3. Restore `Ship::new_class()`, module methods, and class methods
4. Add `ship_class` column and `ship_modules` table to save schema
5. Add `UiPanel::Ships` and `UiPanel::Modules` to render.rs
6. This is a prerequisite for: crew, tech, black_market, anomaly, scenario
