# Insurance System

Removed in commit `41e080c`. Source: `git show 014b16b:src/insurance.rs`

## What It Did

Two types of insurance policies that players could purchase to mitigate losses
from pirate attacks, hazard events, and ship damage. Policies had premiums,
durations (90 game-days), and coverage percentages.

## Key Types

### `InsuranceType` (2 variants)
- `Cargo` -- 80% coverage of cargo value lost to pirates/hazards, 5% premium
- `Hull` -- 60% coverage of repair costs after damage, 3% premium

### `InsurancePolicy`
- `insurance_type: InsuranceType`
- `premium: f64` -- per-trip cost
- `expires_at: f64` -- game time expiration (90 days from purchase)

Key methods:
- `calculate_premium(type, asset_value) -> f64`
- `new(type, asset_value, game_time) -> Self`
- `is_active(game_time) -> bool`
- `payout(loss_value) -> f64`

### `InsurancePortfolio`
Container for all active policies:
- `add(policy)`, `remove_expired(game_time)`
- `cargo_payout(loss, time) -> f64`, `hull_payout(loss, time) -> f64`
- `has_cargo_insurance(time) -> bool`, `has_hull_insurance(time) -> bool`
- `total_premiums(time) -> f64`

## Integration Points

### `game.rs`
- `insurance: InsurancePortfolio` field on `Game`
- Expired policies cleaned up periodically
- Payouts triggered during pirate/hazard events

### `render.rs`
- Insurance purchase panel at stations
- Active policy display with expiration countdown
- Payout notifications during events

### `save.rs`
- `insurance_policies` table: insurance_type, premium, expires_at

## Re-adding

1. Restore `src/insurance.rs` from `014b16b`
2. Add `mod insurance;` to `lib.rs`
3. Add `insurance: InsurancePortfolio` to `Game`
4. Add insurance_policies table to save schema
5. Wire payouts into transit event handling (pirate/hazard events)
6. Add insurance purchase UI to render.rs dock panels
