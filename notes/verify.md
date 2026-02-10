# Verify Binary

Removed in commit `41e080c`. Source: `git show 014b16b:src/bin/verify.rs`

## What It Did

A GUI binary that produced PNG screenshots of specific game states for visual
regression testing. Claude (the AI assistant) could view these screenshots to
verify UI correctness. Ran under xvfb for headless rendering.

## Usage

```
just verify <scenario>
```

Scenarios:
- `market` -- Docked at Alpha Station, Market panel open
- `compare` -- Docked at Alpha Station, price comparison view
- `tutorial-trade` -- Full buy/fly/sell tutorial flow (4 checkpoints)
- `transfer-options` -- TransferSelect screen with 7 labeled options
- `all` -- Run all scenarios

## Implementation

Used macroquad's `get_screen_data()` to capture the back-buffer before
`next_frame().await`, then encoded as PNG via the `png` crate.

### Scenarios

**`scenario_market`**: Created tutorial game, opened Market panel, captured.

**`scenario_compare`**: Tutorial game with `compare_mode = true`, captured.

**`scenario_tutorial_trade`**: Multi-step flow:
1. Skip intro pages (4x Enter)
2. Advance past Welcome + ViewMarket steps
3. Buy Water 3x, capture `tutorial_trade_01_bought`
4. Select destination (body 2), capture `tutorial_trade_02_transfer_select`
5. Launch transfer, capture `tutorial_trade_03_in_transit`
6. Wait for arrival (up to 600 frames at 10x speed)
7. Sell Water, capture `tutorial_trade_04_sold`

**`scenario_transfer_options`**: Tutorial game with nav_level=3, select body 2.

### Output

PNGs saved to `tests/snapshots/verify/`.

## Dependencies

- `gravity_game::test_harness` re-exports
- macroquad rendering (gui feature)
- `png` crate for encoding
- xvfb for headless execution

## Integration Points

### Coverage pipeline
- Included in merged coverage: `cargo llvm-cov run --bin verify --no-report`

### `lib.rs`
- Used types from `test_harness` module

## Re-adding

1. Restore `src/bin/verify.rs` from `014b16b`
2. Add `[[bin]]` entry to `Cargo.toml` for `verify`
3. Requires test_harness re-exports (tutorial, scenario, etc.)
4. Add `just verify` recipe to Justfile
5. Used in coverage pipeline alongside screenshot_test
