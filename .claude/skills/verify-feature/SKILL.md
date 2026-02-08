# Verify Feature Skill

Visually verify game features by capturing and reviewing PNG screenshots.

## When to Use

Use `/verify-feature` (or invoke this skill) when you need to:
- Check that a UI change looks correct before committing
- Validate that a feature works as intended in-game
- Debug rendering issues

## How It Works

1. **Build and capture** screenshots by running a verification scenario
2. **View** the PNG files with the Read tool (Claude can see images)
3. **Assess** whether the feature meets requirements

## Available Scenarios

| Scenario | What it captures |
|----------|-----------------|
| `market` | Docked at Alpha Station, Market panel showing buy/sell prices and profit column |
| `compare` | Price comparison view showing cross-station prices for all inhabited stations |
| `tutorial-trade` | Full trade loop: buy Water at Alpha, fly to Beta, sell. 4 screenshots |
| `transfer-options` | TransferSelect screen showing all labeled options with time, fuel, delta-v |
| `all` | Runs all scenarios above |

## Steps

### 1. Run the scenario

```bash
just verify <scenario>
```

This builds the verify binary (requires gui feature) and runs it under xvfb, saving PNG files to `tests/snapshots/verify/`.

### 2. View screenshots

Use the Read tool on each PNG file in `tests/snapshots/verify/`:

```
Read tests/snapshots/verify/market.png
Read tests/snapshots/verify/compare.png
```

### 3. Check requirements

For each screenshot, verify:
- [ ] Text is readable (not clipped, overlapping, or too small)
- [ ] Data shown is correct (prices, labels, resource names)
- [ ] Layout makes sense (columns aligned, panels positioned correctly)
- [ ] Colors convey meaning (green = good, red = danger, yellow = warning)
- [ ] Interactive elements are visible (buttons, selection indicators)

### 4. Report findings

List what works and what needs fixing. Be specific about:
- Which screenshot shows the issue
- What's wrong vs what's expected
- Suggested fix if obvious

## Adding New Scenarios

Edit `src/bin/verify.rs` to add a new async function:

```rust
async fn scenario_my_feature() {
    let mut game = Game::new_tutorial();
    // Set up game state...
    let input = InputState::empty(0.016);
    run_game_frame(&mut game, &input);
    capture_and_save("my_feature");
    next_frame().await;
}
```

Then add it to the match in `main()`.

## Notes

- Screenshots are 800x600 (set by xvfb screen size)
- The verify binary uses the same rendering code as the real game
- Tutorial game has 4 bodies (Star, Alpha Station, Beta Colony, Gamma Outpost)
- Always `next_frame().await` after `capture_and_save` to flush the GL pipeline
