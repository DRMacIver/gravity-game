# Events System

Removed in commit `41e080c`. Source: `git show 014b16b:src/events.rs`

## What It Did

Random events generated when docking at stations, plus mid-transit encounters
during space flight. Station events provided missions (passenger transport,
deliveries, distress calls, smuggling, surveys) and opportunities (rare finds,
broadcast requests). Transit events added danger and rewards during flight.

## Key Types

### `EventType` (7 variants)
- `Passenger { destination, reward }` -- transport to destination
- `Delivery { destination, resource, amount_kg, reward }` -- haul cargo
- `BroadcastRequest { body, resource, bonus_multiplier, deadline }` -- price bonus
- `RareFind { resource, amount_kg, price }` -- cheap cargo purchase
- `Distress { destination, reward, deadline }` -- timed rescue mission
- `Smuggle { destination, resource, amount_kg, reward, fine_chance }` -- illegal haul
- `Survey { destination, reward }` -- visit uninhabited body

### `Event`
- `event_type: EventType`, `description: String`

### `Mission`
Accepted event with tracking:
- `event_type: EventType`, `description: String`, `accepted_time: f64`
- `is_expired(current_time) -> bool` -- only Distress missions expire

### `MissionResult`
Completion result: `reward`, `remove_cargo`, `smuggle_caught`.

### `TransitEventType` (5 variants)
Mid-flight encounters:
- `DistressSignal { body_idx, reward }` -- divert opportunity
- `FuelLeak { amount }` -- lose fuel
- `Salvage { resource, amount_kg }` -- free cargo
- `NavigationHazard { delay_seconds }` -- delayed arrival
- `PirateAmbush { resource, stolen_kg }` -- cargo theft

### `TransitEvent`
- `description: String`, `event_type: TransitEventType`

### Key Functions
- `generate_events(system, body_idx, time, rng) -> Vec<Event>`
- `generate_events_scaled(system, body_idx, time, rng, credits)` -- difficulty scaling
- `generate_tutorial_events()` -- guarantees at least one mission
- `check_mission_complete(mission, body, cargo_fn, smuggle_reduction, rng) -> Option<MissionResult>`
- `generate_transit_event(system, ship, rng) -> Option<TransitEvent>`

Event generation chances: Passenger 40%, Delivery 35%, Broadcast 25%,
RareFind 20%, Distress 15-25%, Smuggle 10-20%, Survey 10%.

Difficulty scaled rewards by credit tier: early (<50k) 1x, mid (50k-500k) 1.5x,
late (>500k) 3x.

## Integration Points

### `game.rs`
- `active_missions: Vec<Mission>` field on `Game`
- `available_events: Vec<Event>` field on `Game`
- `pending_transit_event: Option<TransitEvent>` field
- `transit_event_cooldown: f64` field
- Events generated on docking, missions checked on arrival
- Transit events triggered periodically during flight

### `render.rs`
- `UiPanel::Events` -- available events with Accept buttons
- `UiPanel::Missions` and `Modal::Missions` -- active mission tracking
- Transit event modal during flight
- Mission completion notifications

### `save.rs`
- `missions` table: description, accepted_time, event fields
- `game_flags` table: transit_event_cooldown
- `pending_transit_events` table

## Re-adding

1. Restore `src/events.rs` from `014b16b`
2. Add `mod events;` to `lib.rs`
3. Add `active_missions`, `available_events`, `pending_transit_event`,
   `transit_event_cooldown` fields to `Game`
4. Call `generate_events()` on docking
5. Call `check_mission_complete()` on arrival
6. Add `UiPanel::Events`, `UiPanel::Missions`, `Modal::Missions`
7. Add missions and related tables to save schema
8. Requires smuggle_detection_reduction from ship module system
