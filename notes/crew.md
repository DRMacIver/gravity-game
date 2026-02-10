# Crew System

Removed in commit `41e080c`. Source: `git show 014b16b:src/crew.rs`

## What It Did

Hireable crew members with four specializations that provided stat bonuses to
the ship. Crew had skill levels (1-5), wages per trip, and upfront hiring costs.
Ship class determined max crew capacity (1 for Shuttle, up to 5 for Liner).

## Key Types

### `CrewRole` (4 variants)
- `Pilot` -- reduces fuel usage by 5% per skill level (floor: 0.5x)
- `Engineer` -- reduces ship dry mass by 3% per skill level (floor: 0.7x)
- `Trader` -- improves buy/sell prices by 2% per skill level (floor: 0.8x)
- `Medic` -- reduces biological aging by 10% per skill level (floor: 0.3x)

### `CrewMember`
- `name: String` -- procedurally generated (20 first names x 20 last names)
- `role: CrewRole`
- `skill: u32` -- 1-5
- `wage: f64` -- base wage * skill level (Pilot: 500, Engineer: 400,
  Trader: 600, Medic: 450 base)
- `hire_cost() -> f64` -- wage * 5

### `Crew`
Ship roster:
- `max_crew(ship_class) -> u32` -- capacity per class
- `hire(member, ship_class) -> bool` -- false if at capacity
- `dismiss(idx) -> Option<CrewMember>`
- `total_wages() -> f64`
- `role_skill(role) -> u32` -- sum of skill for a role
- `fuel_multiplier()`, `mass_multiplier()`, `trade_multiplier()`,
  `aging_factor()` -- stat modifiers

### Key Functions
- `generate_available_crew(rng, count) -> Vec<CrewMember>` -- station hire pool
- `generate_crew_name(rng) -> String` -- random first+last

## Integration Points

### `game.rs`
- `crew: Crew` field on `Game`
- `available_crew: Vec<CrewMember>` -- generated on docking
- Crew bonuses applied to fuel calculations, mass, and trade prices
- Wages deducted per trip

### `render.rs`
- `UiPanel::Crew` and `Modal::Crew` for crew management
- Hire/dismiss interface showing role, skill, wage
- Stat bonus preview

### `save.rs`
- `crew_members` table: name, role, skill, wage

### Dependencies
- Required `ShipClass` from ship.rs for capacity limits

## Re-adding

1. Restore `src/crew.rs` from `014b16b`
2. Add `mod crew;` to `lib.rs`
3. Add `crew: Crew` and `available_crew: Vec<CrewMember>` to `Game`
4. Requires ship class system (see ship_simplification.md) for capacity
5. Apply crew multipliers in fuel/mass/trade/aging calculations
6. Add `UiPanel::Crew`, `Modal::Crew` to render.rs
7. Add crew_members table to save schema
