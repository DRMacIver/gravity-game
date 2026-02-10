# News System

Removed in commit `41e080c`. Source: `git show 014b16b:src/news.rs`

## What It Did

Procedurally generated news broadcasts delivered when docking at stations. News
provided both flavor text and gameplay effects (price surges, crashes, demand
spikes, supply gluts). Gave players market intelligence to inform trading
decisions.

## Key Types

### `NewsItem`
- `headline: String` -- short title
- `body: String` -- detailed description
- `timestamp: f64` -- game time when generated
- `effect: Option<NewsEffect>` -- optional market impact

### `NewsEffect` (4 variants)
- `PriceSurge { body_idx, resource, multiplier }` -- multiply buy/sell prices
- `PriceCrash { body_idx, resource, multiplier }` -- reduce prices
- `DemandSpike { settlement_type, resource }` -- boost consumption 1.5x
- `SupplyGlut { body_idx, resource }` -- increase supply up to 5000

### `NewsCategory` (internal, 4 variants)
- `Market` (35%) -- price surge/crash with effects
- `Settlement` (20%) -- settlement-specific flavor (per SettlementType templates)
- `Flavor` (25%) -- system-wide atmosphere text
- `Foreshadow` (20%) -- hints at future events

### Key Functions
- `generate_news(system, body_idx, time, rng) -> Vec<NewsItem>` -- 0-3 items
- `apply_news_effects(news, system)` -- mutates market prices/supply
- `format_timestamp(time) -> String` -- "Y1 D42" style date formatting

### Helper Functions
- `generate_market_news()` -- picks random body + resource, surge or crash
- `generate_settlement_news()` -- template-based per settlement type
  (2 templates per each of 10 settlement types = 20 unique headlines)
- `generate_flavor_news()` -- 8 generic system-wide templates
- `generate_foreshadow_news()` -- 8 mystery/rumor templates

## Integration Points

### `game.rs`
- `news_feed: Vec<NewsItem>` field on `Game`
- News generated on docking, effects applied to system markets
- News feed displayed in reverse chronological order

### `render.rs`
- `UiPanel::News` and `Modal::News` for news display
- Scrollable news feed with headline + body
- Timestamps formatted as game dates

### `save.rs`
- `news_items` table: headline, body, timestamp, effect fields
  (effect_type, effect_body_idx, effect_resource, effect_multiplier,
  effect_settlement_type)

## Re-adding

1. Restore `src/news.rs` from `014b16b`
2. Add `mod news;` to `lib.rs`
3. Add `news_feed: Vec<NewsItem>` to `Game`
4. Call `generate_news()` and `apply_news_effects()` on docking in game.rs
5. Add `UiPanel::News` and `Modal::News` variants
6. Add news panel rendering to render.rs
7. Add news_items table to save schema
