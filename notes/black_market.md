# Black Market System

Removed in commit `41e080c`. Source: `git show 014b16b:src/black_market.rs`

## What It Did

Contraband trading at select stations (TradeStation, Colony). Players could buy
and sell illegal goods for high profit but risked detection when docking at
legitimate stations. The smuggler hold ship module reduced detection chance.

## Key Types

### `Contraband` (3 variants)
- `Weapons` -- 500 cr/kg, 5 kg/unit
- `Stimulants` -- 300 cr/kg, 0.5 kg/unit
- `CounterfeitGoods` -- 200 cr/kg, 1.0 kg/unit

### `ContrabandInventory`
Player's illegal cargo:
- `add(contraband, amount_kg)` -- stacks same type
- `remove(contraband, amount_kg) -> f64` -- returns actual removed
- `amount(contraband) -> f64`, `total_weight() -> f64`
- `confiscate_all() -> f64` -- returns total value lost

### `BlackMarketEntry`
Per-contraband listing: buy_price, sell_price, stock level.

### `BlackMarket`
Station-level black market:
- `generate(rng)` -- randomized prices (0.8-1.5x buy, 0.5-0.9x sell)
- `buy_price(contraband) -> Option<f64>` (None if out of stock)
- `sell_price(contraband) -> Option<f64>`

### Key Functions
- `check_detection(smuggler_hold_level, rng) -> bool` -- 30% base chance,
  reduced by smuggler hold module (L1: -30%, L2: -60%)
- `has_black_market(settlement) -> bool` -- TradeStation and Colony only
- `DETECTION_REP_PENALTY: f64 = 15.0` -- faction rep penalty on detection

## Integration Points

### `game.rs`
- `contraband: ContrabandInventory` field on `Game`
- `current_black_market: Option<BlackMarket>` -- generated on docking
- Detection check ran when docking at non-black-market stations
- Detection caused confiscation + reputation penalty

### `render.rs`
- Black market tab at eligible stations
- Buy/sell contraband interface with price display
- Detection warning notification

### `save.rs`
- `contraband_inventory` table: contraband_type, amount_kg

### Dependencies
- `ship::smuggle_detection_reduction()` -- from ship module system
- `faction::FactionReputation` -- reputation penalty on detection

## Re-adding

1. Restore `src/black_market.rs` from `014b16b`
2. Add `mod black_market;` to `lib.rs`
3. Add `contraband` and `current_black_market` fields to `Game`
4. Requires ship module system (smuggler hold) from ship.rs
5. Requires faction reputation system for detection penalties
6. Add contraband_inventory table to save schema
7. Add black market panel to render.rs
