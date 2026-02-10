# Contract System

Removed in commit `41e080c`. Source: `git show 014b16b:src/contract.rs`

## What It Did

Station contract boards that offered persistent hauling, express delivery, and
bulk supply jobs. Unlike random events (which appeared once), contracts refreshed
every 30 game-days and could require minimum faction reputation to accept.

## Key Types

### `ContractType` (3 variants)
- `Hauling { destination, resource, amount_kg, reward }` -- standard delivery,
  no rep requirement
- `Express { destination, resource, amount_kg, reward, deadline }` -- timed
  delivery with higher pay, requires rep >= 10
- `BulkSupply { destination, resource, amount_kg, reward }` -- large quantity
  delivery, requires rep >= 25

Shared accessors: `destination()`, `reward()`, `resource()`, `amount_kg()`,
`deadline()`, `label()`.

### `Contract`
- `contract_type: ContractType`
- `description: String` -- human-readable summary
- `min_reputation: f64` -- faction rep requirement
- `posted_at: f64` -- when it appeared

### `ContractBoard`
- `contracts: Vec<Contract>` -- 3-6 contracts per station
- `last_refresh: f64` -- timestamp of last generation

Key methods:
- `needs_refresh(game_time) -> bool` -- every 30 days
- `refresh(system, body_idx, game_time, rng)` -- regenerate contracts
- `remove_expired(game_time)` -- drop expired express contracts

Contracts never pointed back to the origin station (enforced in generation).

## Integration Points

### `game.rs`
- `contract_board: ContractBoard` field on `Game`
- Board refreshed on docking if stale
- Contract acceptance checked faction rep requirement
- Completion tracked by delivery to destination with cargo

### `render.rs`
- `UiPanel::Contracts` panel at docked stations
- Listed contracts with type, destination, reward, and rep requirement
- Accept button (greyed out if rep too low)

### `save.rs`
- `contracts` table: kind, destination, resource, amount, reward, deadline,
  description, min_reputation, posted_at
- `contract_board_meta` table: last_refresh timestamp

## Re-adding

1. Restore `src/contract.rs` from `014b16b`
2. Add `mod contract;` to `lib.rs`
3. Add `contract_board: ContractBoard` to `Game`
4. Call `refresh()` on docking if `needs_refresh()` is true
5. Requires faction system for rep-gated contracts
6. Add `UiPanel::Contracts` and contract panel to render.rs
7. Add contracts and contract_board_meta tables to save schema
