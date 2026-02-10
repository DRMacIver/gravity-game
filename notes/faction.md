# Faction System

Removed in commit `41e080c`. Source: `git show 014b16b:src/faction.rs`

## What It Did

Four factions mapped to settlement types, with a reputation system ranging from
-100 (Enemy) to +100 (Allied). Reputation affected trade prices (up to 10%
discount when Allied, up to 15% surcharge when Enemy) and decayed slowly toward
neutral over time.

## Key Types

### `Faction` (4 variants)
- `MinersGuild` -- MiningOutpost, IceHarvester
- `IndustrialUnion` -- Refinery, Factory, AgriDome
- `TechConsortium` -- TechHub, ResearchStation, BioLab
- `MerchantAlliance` -- TradeStation, Colony

`Faction::from_settlement(SettlementType) -> Faction` mapped all 10 settlement
types to their faction.

### `FactionReputation`
Internal array of 4 f64 scores, clamped to [-100, 100]:
- `get(faction) -> f64`, `modify(faction, delta)`, `set(faction, value)`
- `price_multiplier(faction) -> f64` -- 0.90 at +100, 1.15 at -100
- `tier(rep) -> &str` -- "Allied"/"Friendly"/"Warm"/"Neutral"/"Cool"/"Hostile"/"Enemy"
- `decay(dt_days)` -- 0.01 per day toward zero
- `trade_rep_gain() -> 2.0` -- per trade at faction settlement
- `mission_rep_gain() -> 5.0` -- per mission for faction
- `scores() -> &[f64; 4]` -- for serialization

## Integration Points

### `game.rs`
- `reputation: FactionReputation` field on `Game`
- Rep gained on trades (+2) and mission completions (+5)
- Rep applied as price modifier to buy/sell transactions
- Contraband detection caused -15 rep penalty

### `render.rs`
- `UiPanel::Reputation` panel showing all 4 factions
- Rep bars with tier labels and price modifier display

### `save.rs`
- `faction_reputation` table: faction name, score
- Loaded/saved per-faction scores

## Re-adding

1. Restore `src/faction.rs` from `014b16b`
2. Add `mod faction;` to `lib.rs`
3. Add `reputation: FactionReputation` to `Game`
4. Apply `price_multiplier()` in buy/sell logic
5. Call `modify()` on trade/mission completion
6. Call `decay()` during time passage
7. Add `UiPanel::Reputation` and faction panel to render.rs
8. Add faction_reputation table to save schema
