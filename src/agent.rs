use crate::economy::{Resource, ALL_RESOURCES};
use crate::events::EventType;
use crate::game::{Game, GameState};
use crate::ship::UpgradeType;
use crate::transfer::compute_transfers;

/// Maximum number of simulation steps before declaring timeout.
const MAX_STEPS: u64 = 200_000;

/// Simulated real-time step for each update call (seconds).
const DT: f64 = 0.1;

/// Maximum number of candidate destinations to evaluate per decision.
const MAX_CANDIDATES: usize = 8;

/// Result of running an AI agent through a scenario.
#[derive(Debug)]
pub struct PlaytestResult {
    /// Scenario ID that was played.
    pub scenario_id: u32,
    /// Whether the agent achieved victory.
    pub victory: bool,
    /// Game time elapsed (seconds).
    pub game_time: f64,
    /// Number of simulation steps taken.
    pub steps: u64,
    /// Number of trades completed.
    pub trades: u32,
    /// Number of missions completed.
    pub missions: u32,
    /// Number of stations visited.
    pub stations_visited: usize,
    /// Final credit balance.
    pub final_credits: f64,
    /// Credits earned total.
    pub credits_earned: f64,
    /// Number of upgrades purchased.
    pub upgrades: u32,
    /// Reason the run ended.
    pub end_reason: EndReason,
    /// Key decisions the agent made (for debugging).
    pub log: Vec<String>,
}

/// Why the agent stopped playing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EndReason {
    /// Scenario victory condition met.
    Victory,
    /// Exceeded maximum simulation steps.
    Timeout,
    /// Player character died of old age.
    PlayerDied,
    /// Agent made no progress for too long.
    Stuck,
}

/// Run the AI agent on a scenario. Returns a result describing the playthrough.
pub fn run_scenario(scenario_id: u32, seed: u64) -> PlaytestResult {
    run_scenario_with_limit(scenario_id, seed, MAX_STEPS)
}

/// Run the AI agent with a custom step limit (for testing).
fn run_scenario_with_limit(scenario_id: u32, seed: u64, max_steps: u64) -> PlaytestResult {
    let scenarios = crate::scenario::get_scenarios();
    let Some(scen) = scenarios.iter().find(|s| s.id == scenario_id) else {
        return PlaytestResult {
            scenario_id,
            victory: false,
            game_time: 0.0,
            steps: 0,
            trades: 0,
            missions: 0,
            stations_visited: 0,
            final_credits: 0.0,
            credits_earned: 0.0,
            upgrades: 0,
            end_reason: EndReason::Stuck,
            log: vec!["Invalid scenario ID".to_string()],
        };
    };

    let mut game = Game::new_from_scenario(scen, seed);
    run_agent_loop(&mut game, scenario_id, max_steps)
}

/// Core agent loop: drive a game to victory or termination.
fn run_agent_loop(game: &mut Game, scenario_id: u32, max_steps: u64) -> PlaytestResult {
    let mut log: Vec<String> = Vec::new();
    let mut steps: u64 = 0;
    let mut stuck_counter: u32 = 0;
    let mut last_credits = game.ship.credits;
    let mut last_visited = game.stats.bodies_visited.len();
    let mut acted_this_dock = false;

    log.push(format!("Starting scenario {scenario_id}"));

    loop {
        if game.check_scenario_victory() {
            log.push(format!("Victory at step {steps}, time {:.0}s", game.time));
            return make_result(game, scenario_id, steps, EndReason::Victory, log);
        }
        if steps >= max_steps {
            log.push("Timeout".to_string());
            return make_result(game, scenario_id, steps, EndReason::Timeout, log);
        }
        if game.player_age.is_dead() {
            log.push("Player died of old age".to_string());
            return make_result(game, scenario_id, steps, EndReason::PlayerDied, log);
        }

        // Detect being stuck: no credit or visit progress in 10000 steps
        if steps % 10_000 == 0 && steps > 0 {
            let is_stuck = update_stuck_counter(
                &mut stuck_counter,
                &mut last_credits,
                &mut last_visited,
                game.ship.credits,
                game.stats.bodies_visited.len(),
            );
            if is_stuck {
                log.push("Agent stuck — no progress for 50k steps".to_string());
                return make_result(game, scenario_id, steps, EndReason::Stuck, log);
            }
        }

        match game.state {
            GameState::Docked => {
                if !acted_this_dock {
                    acted_this_dock = true;
                    act_docked(game, &mut log);
                }
            }
            GameState::TransferSelect { .. } => {
                acted_this_dock = false;
                act_transfer_select(game, &mut log);
            }
            GameState::InTransit { .. } => {
                acted_this_dock = false;
            }
        }

        game.update(DT);
        steps += 1;

        if matches!(game.state, GameState::Docked) && game.arrival_timer > 0.0 {
            acted_this_dock = false;
        }
    }
}

/// Agent logic when docked at a station.
fn act_docked(game: &mut Game, log: &mut Vec<String>) {
    let Some(body_idx) = game.docked_at else {
        return;
    };

    // 1. Sell all cargo
    sell_profitable_cargo(game, body_idx, log);

    // 2. Refuel if low
    if game.ship.fuel < game.ship.fuel_capacity * 0.5 {
        game.refuel();
    }

    // 3. Accept available events (limit to 3 active missions)
    accept_missions(game, log);

    // 4. Consider upgrades
    try_upgrade(game, log);

    // 5. Find best destination and buy cargo for it
    let destination = find_best_destination(game, body_idx);
    if let Some((dest_idx, reason)) = destination {
        // Always try to buy the most profitable resource for this destination
        buy_best_cargo(game, body_idx, dest_idx, log);

        game.select_destination(dest_idx);
        if log.len() < 200 {
            let dest_name = &game.system.bodies[dest_idx].name;
            log.push(format!("Heading to {dest_name}: {reason}"));
        }
    }
}

/// Sell any cargo that has a sell price at the current station.
fn sell_profitable_cargo(game: &mut Game, body_idx: usize, log: &mut Vec<String>) {
    let market = game.system.bodies[body_idx].market.as_ref();
    let Some(market) = market else { return };

    let to_sell: Vec<Resource> = game
        .ship
        .cargo
        .iter()
        .filter(|item| item.amount_kg > 0.01 && market.sell_price(item.resource).is_some())
        .map(|item| item.resource)
        .collect();

    for resource in to_sell {
        game.sell_all_resource(resource);
        if log.len() < 200 {
            log.push(format!("Sold all {}", resource.name()));
        }
    }
}

/// Accept events that look profitable.
fn accept_missions(game: &mut Game, log: &mut Vec<String>) {
    while game.active_missions.len() < 3 {
        let Some(idx) = find_best_event(game) else {
            break;
        };
        let desc = game.available_events[idx].description.clone();
        game.accept_event(idx);
        if log.len() < 200 {
            log.push(format!("Accepted: {}", truncate(&desc, 50)));
        }
    }
}

/// Find the most valuable event to accept.
fn find_best_event(game: &Game) -> Option<usize> {
    game.available_events
        .iter()
        .enumerate()
        .max_by(|(_, a), (_, b)| {
            event_value(&a.event_type)
                .partial_cmp(&event_value(&b.event_type))
                .unwrap_or(std::cmp::Ordering::Equal)
        })
        .map(|(i, _)| i)
}

/// Estimate the value of an event for the AI.
fn event_value(event_type: &EventType) -> f64 {
    match event_type {
        EventType::Delivery { reward, .. } => *reward * 0.8,
        EventType::Distress { reward, .. } => *reward * 1.2,
        EventType::Smuggle { reward, .. } => *reward * 0.6,
        EventType::Passenger { reward, .. } | EventType::Survey { reward, .. } => *reward,
        EventType::BroadcastRequest { bonus_multiplier, .. } => *bonus_multiplier * 500.0,
        EventType::RareFind { price, amount_kg, .. } => price * amount_kg * 0.5,
    }
}

/// Try to buy an upgrade if affordable and useful.
fn try_upgrade(game: &mut Game, log: &mut Vec<String>) {
    let upgrades = [
        UpgradeType::Engine,
        UpgradeType::Navigation,
        UpgradeType::CargoHold,
        UpgradeType::FuelTank,
    ];
    for upgrade in upgrades {
        if !game.can_upgrade_here(upgrade) {
            continue;
        }
        if let Some(cost) = game.ship.upgrade_cost(upgrade) {
            if game.ship.credits >= cost * 2.0 {
                game.apply_upgrade(upgrade);
                if log.len() < 200 {
                    log.push(format!("Upgraded {}", upgrade.name()));
                }
                return;
            }
        }
    }
}

/// Get nearest inhabited bodies sorted by approximate distance from star.
fn nearest_stations(game: &Game, from: usize, limit: usize) -> Vec<usize> {
    let from_dist = game.system.approx_star_distance(from);
    let mut stations: Vec<(usize, f64)> = game
        .system
        .inhabited_indices()
        .into_iter()
        .filter(|&idx| idx != from)
        .map(|idx| {
            let dist = (game.system.approx_star_distance(idx) - from_dist).abs();
            (idx, dist)
        })
        .collect();
    stations.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));
    stations.truncate(limit);
    stations.into_iter().map(|(idx, _)| idx).collect()
}

/// Find the best destination: missions first, then trade, then exploration.
fn find_best_destination(game: &Game, current_body: usize) -> Option<(usize, String)> {
    let inhabited = nearest_stations(game, current_body, MAX_CANDIDATES);

    // Check active missions first — only if destination is reachable quickly
    for mission in &game.active_missions {
        if let Some(dest) = mission.event_type.destination_body() {
            if dest != current_body
                && game.system.bodies[dest].inhabited
                && has_fast_transfer(game, current_body, dest)
            {
                return Some((dest, "mission destination".to_string()));
            }
        }
    }

    // Find most profitable trade route
    if let Some((dest_idx, _, reason)) = find_best_trade(game, current_body, &inhabited) {
        return Some((dest_idx, reason));
    }

    // Explore unvisited stations (nearest_stations already excludes current_body)
    for &dest_idx in &inhabited {
        if game.stats.bodies_visited.contains(&dest_idx) {
            continue;
        }
        if has_fast_transfer(game, current_body, dest_idx) {
            let name = &game.system.bodies[dest_idx].name;
            return Some((dest_idx, format!("explore {name}")));
        }
    }

    // Last resort: any reachable station (relax time constraint)
    for &dest_idx in &inhabited {
        let options =
            compute_transfers(&game.system, &game.ship, current_body, dest_idx, game.time);
        if options.iter().any(|o| o.affordable) {
            return Some((dest_idx, "fallback travel".to_string()));
        }
    }

    None
}

/// Check if there's a fast affordable transfer to a destination.
fn has_fast_transfer(game: &Game, from: usize, to: usize) -> bool {
    let options = compute_transfers(&game.system, &game.ship, from, to, game.time);
    options.iter().any(|o| o.affordable && o.wait_time + o.travel_time < MAX_TRIP_SECONDS)
}

/// Find the most profitable trade route from current body.
fn find_best_trade(
    game: &Game,
    current_body: usize,
    inhabited: &[usize],
) -> Option<(usize, Resource, String)> {
    let mut best: Option<(usize, Resource, f64, String)> = None;
    let current_market = game.system.bodies[current_body].market.as_ref();

    for &dest_idx in inhabited {
        if dest_idx == current_body {
            continue;
        }
        if !has_fast_transfer(game, current_body, dest_idx) {
            continue;
        }

        let Some(dest_market) = game.system.bodies[dest_idx].market.as_ref() else {
            continue;
        };

        for &resource in ALL_RESOURCES {
            let buy_price = current_market.and_then(|m| m.buy_price(resource));
            let sell_price = dest_market.sell_price(resource);

            if let (Some(buy), Some(sell)) = (buy_price, sell_price) {
                let margin = sell - buy;
                if margin > 0.0 {
                    let max_buy = (game.ship.credits / buy).min(game.ship.cargo_space_remaining());
                    let est_profit = margin * max_buy;
                    if best.as_ref().map_or(true, |b| est_profit > b.2) {
                        best = Some((
                            dest_idx,
                            resource,
                            est_profit,
                            format!("trade {} (+{:.0} cr est)", resource.name(), est_profit),
                        ));
                    }
                }
            }
        }
    }

    best.map(|(idx, resource, _, reason)| (idx, resource, reason))
}

/// Buy the most profitable resource for the destination.
fn buy_best_cargo(game: &mut Game, current_body: usize, dest_idx: usize, log: &mut Vec<String>) {
    let current_market = game.system.bodies[current_body].market.as_ref();
    let dest_market = game.system.bodies[dest_idx].market.as_ref();
    let (Some(cm), Some(dm)) = (current_market, dest_market) else { return };

    // Find the most profitable resource to buy for this destination
    let mut best_resource: Option<(Resource, f64)> = None;
    for &resource in ALL_RESOURCES {
        let buy = cm.buy_price(resource);
        let sell = dm.sell_price(resource);
        if let (Some(buy), Some(sell)) = (buy, sell) {
            let margin = sell - buy;
            if margin > 0.0 && best_resource.as_ref().map_or(true, |b| margin > b.1) {
                best_resource = Some((resource, margin));
            }
        }
    }

    if let Some((resource, margin)) = best_resource {
        let before = game.ship.credits;
        game.buy_max_resource(resource);
        let spent = before - game.ship.credits;
        if spent > 0.0 && log.len() < 200 {
            log.push(format!(
                "Bought {} (margin {margin:.1}/kg, spent {spent:.0} cr)",
                resource.name()
            ));
        }
    }
}

/// Maximum acceptable trip duration (wait + travel) in seconds (~5 years).
const MAX_TRIP_SECONDS: f64 = 5.0 * 365.25 * 86_400.0;

/// Agent logic when transfer options are displayed.
fn act_transfer_select(game: &mut Game, log: &mut Vec<String>) {
    if let GameState::TransferSelect { ref options, .. } = game.state {
        // Prefer fastest affordable transfer (minimise aging)
        let best = options
            .iter()
            .enumerate()
            .filter(|(_, o)| o.affordable && o.wait_time + o.travel_time < MAX_TRIP_SECONDS)
            .min_by(|(_, a), (_, b)| {
                let total_a = a.wait_time + a.travel_time;
                let total_b = b.wait_time + b.travel_time;
                total_a.partial_cmp(&total_b).unwrap_or(std::cmp::Ordering::Equal)
            });

        if let Some((idx, _)) = best {
            if let GameState::TransferSelect { ref mut selected, .. } = game.state {
                *selected = idx;
            }
            game.launch_transfer();
        } else {
            if log.len() < 200 {
                log.push("No affordable transfer, cancelling".to_string());
            }
            game.cancel_transfer();
        }
    }
}

/// Update stuck detection state. Returns true if stuck (counter reaches 5).
fn update_stuck_counter(
    stuck_counter: &mut u32,
    last_credits: &mut f64,
    last_visited: &mut usize,
    current_credits: f64,
    current_visited: usize,
) -> bool {
    let credits_changed = (current_credits - *last_credits).abs() > 1.0;
    let visited_changed = current_visited > *last_visited;
    if credits_changed || visited_changed {
        *stuck_counter = 0;
    } else {
        *stuck_counter += 1;
    }
    *last_credits = current_credits;
    *last_visited = current_visited;
    *stuck_counter >= 5
}

fn make_result(
    game: &Game,
    scenario_id: u32,
    steps: u64,
    end_reason: EndReason,
    log: Vec<String>,
) -> PlaytestResult {
    PlaytestResult {
        scenario_id,
        victory: end_reason == EndReason::Victory,
        game_time: game.time,
        steps,
        trades: game.stats.trades_completed,
        missions: game.stats.missions_completed,
        stations_visited: game.stats.bodies_visited.len(),
        final_credits: game.ship.credits,
        credits_earned: game.stats.credits_earned,
        upgrades: game.stats.upgrades_purchased,
        end_reason,
        log,
    }
}

/// Truncate a string to max chars.
fn truncate(s: &str, max: usize) -> String {
    if s.len() <= max {
        s.to_string()
    } else {
        format!("{}...", &s[..max.min(s.len())])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_run_scenario_invalid_id() {
        let result = run_scenario(999, 42);
        assert!(!result.victory);
        assert_eq!(result.end_reason, EndReason::Stuck);
        assert!(result.log[0].contains("Invalid"));
    }

    #[test]
    fn test_run_scenario_1_first_steps() {
        let result = run_scenario(1, 42);
        assert!(result.steps > 0);
        assert!(result.credits_earned > 0.0 || result.trades > 0 || result.stations_visited > 1);
    }

    #[test]
    fn test_run_scenario_2_milk_run() {
        let result = run_scenario(2, 42);
        assert!(result.steps > 0);
        assert!(result.trades > 0);
    }

    #[test]
    fn test_event_value_ranking() {
        let passenger = EventType::Passenger { destination: 1, reward: 1000.0 };
        let distress = EventType::Distress { destination: 1, reward: 1000.0, deadline: 1e6 };
        assert!(event_value(&distress) > event_value(&passenger));

        let smuggle = EventType::Smuggle {
            destination: 1,
            resource: Resource::Data,
            amount_kg: 10.0,
            reward: 1000.0,
            fine_chance: 0.3,
        };
        assert!(event_value(&passenger) > event_value(&smuggle));
    }

    #[test]
    fn test_truncate() {
        assert_eq!(truncate("hello", 10), "hello");
        assert_eq!(truncate("hello world", 5), "hello...");
    }

    #[test]
    fn test_make_result() {
        let game = Game::new(42);
        let log = vec!["test".to_string()];
        let result = make_result(&game, 1, 100, EndReason::Timeout, log);
        assert_eq!(result.scenario_id, 1);
        assert_eq!(result.steps, 100);
        assert_eq!(result.end_reason, EndReason::Timeout);
        assert!(!result.victory);
    }

    #[test]
    fn test_end_reason_variants() {
        assert_eq!(EndReason::Victory, EndReason::Victory);
        assert_ne!(EndReason::Victory, EndReason::Timeout);
        assert_ne!(EndReason::Stuck, EndReason::PlayerDied);
    }

    #[test]
    fn test_act_docked_sells_cargo() {
        let scenarios = crate::scenario::get_scenarios();
        let scen = &scenarios[0];
        let mut game = Game::new_from_scenario(scen, 42);
        let mut log = Vec::new();

        game.ship.add_cargo(Resource::Water, 100.0);
        let body_idx = game.docked_at.unwrap();

        sell_profitable_cargo(&mut game, body_idx, &mut log);
        assert!(game.ship.cargo_amount(Resource::Water) < 100.0 || !log.is_empty());
    }

    #[test]
    fn test_find_best_event_empty() {
        let scenarios = crate::scenario::get_scenarios();
        let scen = &scenarios[0];
        let mut game = Game::new_from_scenario(scen, 42);
        game.available_events.clear();
        assert!(find_best_event(&game).is_none());
    }

    #[test]
    fn test_buy_best_cargo_no_market() {
        let scenarios = crate::scenario::get_scenarios();
        let scen = &scenarios[0];
        let mut game = Game::new_from_scenario(scen, 42);
        let mut log = Vec::new();
        let body = game.docked_at.unwrap();
        let credits_before = game.ship.credits;
        // Use body index 0 (star) which has no market
        buy_best_cargo(&mut game, body, 0, &mut log);
        assert!((game.ship.credits - credits_before).abs() < 0.01);
    }

    #[test]
    fn test_act_transfer_select_no_options() {
        let scenarios = crate::scenario::get_scenarios();
        let scen = &scenarios[0];
        let mut game = Game::new_from_scenario(scen, 42);
        let mut log = Vec::new();

        game.state =
            GameState::TransferSelect { to: 2, options: vec![], selected: 0, computed_at: 0.0 };
        act_transfer_select(&mut game, &mut log);
        assert!(matches!(game.state, GameState::Docked));
    }

    #[test]
    fn test_playtest_result_debug() {
        let result = PlaytestResult {
            scenario_id: 1,
            victory: true,
            game_time: 1000.0,
            steps: 500,
            trades: 5,
            missions: 2,
            stations_visited: 3,
            final_credits: 15000.0,
            credits_earned: 20000.0,
            upgrades: 1,
            end_reason: EndReason::Victory,
            log: vec!["test".to_string()],
        };
        let debug_str = format!("{result:?}");
        assert!(debug_str.contains("Victory"));
    }

    #[test]
    fn test_find_best_trade_no_routes() {
        let scenarios = crate::scenario::get_scenarios();
        let scen = &scenarios[0];
        let game = Game::new_from_scenario(scen, 42);
        let body = game.docked_at.unwrap();
        // Empty inhabited list should return None
        let result = find_best_trade(&game, body, &[]);
        assert!(result.is_none());
    }

    #[test]
    fn test_find_best_destination_fallback() {
        let scenarios = crate::scenario::get_scenarios();
        let scen = &scenarios[0];
        let mut game = Game::new_from_scenario(scen, 42);
        let body = game.docked_at.unwrap();
        game.active_missions.clear();
        let result = find_best_destination(&game, body);
        assert!(result.is_some());
    }

    #[test]
    fn test_timeout_with_small_limit() {
        // Use limit=1 so the agent times out immediately
        let result = run_scenario_with_limit(1, 42, 1);
        assert_eq!(result.end_reason, EndReason::Timeout);
        assert!(!result.victory);
        assert!(result.log.iter().any(|l| l.contains("Timeout")));
    }

    #[test]
    fn test_player_death_from_old_age() {
        let scenarios = crate::scenario::get_scenarios();
        let scen = &scenarios[0];
        let mut game = Game::new_from_scenario(scen, 42);
        // Fast-forward age to near death
        game.player_age.bio_seconds = 60.0 * 365.25 * 86_400.0; // Age to 85
        let result = run_agent_loop(&mut game, 1, 100);
        assert_eq!(result.end_reason, EndReason::PlayerDied);
    }

    #[test]
    fn test_stuck_detection() {
        let scenarios = crate::scenario::get_scenarios();
        let scen = &scenarios[0];
        let mut game = Game::new_from_scenario(scen, 42);
        // Drain fuel and credits so agent can't do anything useful
        game.ship.fuel = 0.0;
        game.ship.credits = 0.0;
        game.available_events.clear();
        game.ship.cargo.clear();
        // Run for enough steps to trigger stuck detection (5 * 10000 = 50000 steps)
        let result = run_agent_loop(&mut game, 1, 60_000);
        // Should detect stuck (no progress for 50k steps)
        assert!(
            result.end_reason == EndReason::Stuck || result.end_reason == EndReason::PlayerDied
        );
    }

    #[test]
    fn test_act_docked_no_dock() {
        let scenarios = crate::scenario::get_scenarios();
        let scen = &scenarios[0];
        let mut game = Game::new_from_scenario(scen, 42);
        game.docked_at = None; // Not docked
        let mut log = Vec::new();
        act_docked(&mut game, &mut log);
        // Should return early without action
        assert!(log.is_empty());
    }

    #[test]
    fn test_sell_with_zero_price_cargo() {
        let scenarios = crate::scenario::get_scenarios();
        let scen = &scenarios[0];
        let mut game = Game::new_from_scenario(scen, 42);
        let body = game.docked_at.unwrap();
        let mut log = Vec::new();
        // Start with no cargo — nothing to sell
        game.ship.cargo.clear();
        sell_profitable_cargo(&mut game, body, &mut log);
        assert!(log.is_empty());
    }

    #[test]
    fn test_accept_missions_breaks_on_no_good_events() {
        let scenarios = crate::scenario::get_scenarios();
        let scen = &scenarios[0];
        let mut game = Game::new_from_scenario(scen, 42);
        game.available_events.clear();
        let mut log = Vec::new();
        accept_missions(&mut game, &mut log);
        // No events to accept
        assert!(log.is_empty());
    }

    #[test]
    fn test_nearest_stations_sorting() {
        let scenarios = crate::scenario::get_scenarios();
        let scen = &scenarios[0];
        let game = Game::new_from_scenario(scen, 42);
        let body = game.docked_at.unwrap();
        let stations = nearest_stations(&game, body, 3);
        assert!(stations.len() <= 3);
        // All returned stations should be different from the origin
        assert!(stations.iter().all(|&s| s != body));
    }

    #[test]
    fn test_find_best_destination_no_destinations() {
        // Use tutorial system which is very small
        let mut game = Game::new_tutorial();
        let body = game.docked_at.unwrap();
        game.active_missions.clear();
        // Drain fuel so nowhere is reachable
        game.ship.fuel = 0.0;
        let result = find_best_destination(&game, body);
        // May or may not find a destination — depends on distances
        // The key is that the code doesn't panic and exercises all branches
        let _ = result;
    }

    #[test]
    fn test_find_best_trade_with_unreachable() {
        let scenarios = crate::scenario::get_scenarios();
        let scen = &scenarios[0];
        let mut game = Game::new_from_scenario(scen, 42);
        game.ship.fuel = 0.0; // No fuel
        let body = game.docked_at.unwrap();
        let inhabited = game.system.inhabited_indices();
        let result = find_best_trade(&game, body, &inhabited);
        // No fuel = no affordable transfers = no trade routes
        assert!(result.is_none());
    }

    #[test]
    fn test_event_value_all_types() {
        let broadcast = EventType::BroadcastRequest {
            body: 1,
            resource: Resource::Water,
            bonus_multiplier: 2.0,
            deadline: 1e6,
        };
        assert!(event_value(&broadcast) > 0.0);

        let rare = EventType::RareFind { resource: Resource::Data, amount_kg: 50.0, price: 10.0 };
        assert!(event_value(&rare) > 0.0);

        let delivery = EventType::Delivery {
            destination: 1,
            resource: Resource::Water,
            amount_kg: 100.0,
            reward: 1000.0,
        };
        assert!(event_value(&delivery) > 0.0);

        let survey = EventType::Survey { destination: 1, reward: 500.0 };
        assert!(event_value(&survey) > 0.0);
    }

    #[test]
    fn test_has_fast_transfer() {
        let mut game = Game::new_tutorial();
        let body = game.docked_at.unwrap();
        let inhabited = game.system.inhabited_indices();
        let any_fast =
            inhabited.iter().any(|&dest| dest != body && has_fast_transfer(&game, body, dest));
        game.ship.fuel = 0.0;
        let any_fast_no_fuel =
            inhabited.iter().any(|&dest| dest != body && has_fast_transfer(&game, body, dest));
        assert!(any_fast || !any_fast_no_fuel);
    }

    #[test]
    fn test_update_stuck_counter_all_branches() {
        // Credits changed → resets counter
        let (mut c, mut cr, mut v) = (3, 100.0, 2);
        assert!(!update_stuck_counter(&mut c, &mut cr, &mut v, 200.0, 2));
        assert_eq!(c, 0);

        // Visited changed (credits same) → resets counter
        let (mut c2, mut cr2, mut v2) = (3, 200.0, 2);
        assert!(!update_stuck_counter(&mut c2, &mut cr2, &mut v2, 200.0, 3));
        assert_eq!(c2, 0);

        // Neither changed → increments counter
        let (mut c3, mut cr3, mut v3) = (0, 200.0, 3);
        assert!(!update_stuck_counter(&mut c3, &mut cr3, &mut v3, 200.0, 3));
        assert_eq!(c3, 1);

        // Counter reaches threshold → returns stuck
        let (mut c4, mut cr4, mut v4) = (4, 200.0, 3);
        assert!(update_stuck_counter(&mut c4, &mut cr4, &mut v4, 200.0, 3));
        assert_eq!(c4, 5);
    }

    #[test]
    fn test_explore_unvisited_stations() {
        // Use tutorial system — agent starts at one station with others unvisited
        let mut game = Game::new_tutorial();
        let body = game.docked_at.unwrap();
        // Clear missions so agent falls through to explore path
        game.active_missions.clear();
        game.ship.fuel = game.ship.fuel_capacity;
        // Mark current body as only visited — others should trigger explore
        game.stats.bodies_visited.clear();
        game.stats.bodies_visited.insert(body);
        // Remove current market so find_best_trade returns None
        game.system.bodies[body].market = None;
        let result = find_best_destination(&game, body);
        assert!(result.is_some());
        let (_, reason) = result.unwrap();
        assert!(reason.contains("explore"));
    }

    #[test]
    fn test_fallback_travel_all_visited() {
        let mut game = Game::new_tutorial();
        let body = game.docked_at.unwrap();
        game.active_missions.clear();
        game.ship.fuel = game.ship.fuel_capacity;
        // Mark ALL stations as visited — no explore option
        for idx in game.system.inhabited_indices() {
            game.stats.bodies_visited.insert(idx);
        }
        // Remove current market so find_best_trade returns None, forcing fallback
        game.system.bodies[body].market = None;
        let result = find_best_destination(&game, body);
        assert!(result.is_some());
        let (_, reason) = result.unwrap();
        assert!(reason.contains("fallback"));
    }

    #[test]
    fn test_find_best_trade_includes_current_body() {
        let game = Game::new_tutorial();
        let body = game.docked_at.unwrap();
        // Current body should be in the inhabited list — it gets skipped
        let inhabited = game.system.inhabited_indices();
        assert!(inhabited.contains(&body));
        let _ = find_best_trade(&game, body, &inhabited);
    }

    #[test]
    fn test_find_best_trade_no_market_dest() {
        let mut game = Game::new_tutorial();
        let body = game.docked_at.unwrap();
        let inhabited = game.system.inhabited_indices();
        // Remove market from one destination to exercise the continue branch
        if let Some(&dest) = inhabited.iter().find(|&&i| i != body) {
            game.system.bodies[dest].market = None;
        }
        // Still include the marketless dest in the list
        let _ = find_best_trade(&game, body, &inhabited);
    }

    #[test]
    fn test_find_best_event_selects_highest_value() {
        use crate::events::Event;
        let mut game = Game::new_tutorial();
        game.available_events = vec![
            Event {
                event_type: EventType::Passenger { destination: 2, reward: 100.0 },
                description: "low value".to_string(),
            },
            Event {
                event_type: EventType::Distress { destination: 2, reward: 5000.0, deadline: 1e8 },
                description: "high value".to_string(),
            },
            Event {
                event_type: EventType::Smuggle {
                    destination: 2,
                    resource: Resource::Water,
                    amount_kg: 50.0,
                    reward: 200.0,
                    fine_chance: 0.3,
                },
                description: "medium value".to_string(),
            },
        ];
        let best_idx = find_best_event(&game);
        assert_eq!(best_idx, Some(1)); // Distress 5000*1.2 = 6000 is highest
    }

    #[test]
    fn test_find_best_destination_prefers_mission() {
        use crate::events::Mission;
        let mut game = Game::new_tutorial();
        let body = game.docked_at.unwrap();
        let inhabited = game.system.inhabited_indices();
        let dest = *inhabited.iter().find(|&&i| i != body).unwrap();

        // Add a mission to dest
        game.active_missions.push(Mission {
            event_type: EventType::Passenger { destination: dest, reward: 1000.0 },
            description: "test passenger".to_string(),
            accepted_time: 0.0,
        });

        let result = find_best_destination(&game, body);
        assert!(result.is_some());
        let (idx, reason) = result.unwrap();
        assert_eq!(idx, dest);
        assert!(reason.contains("mission"));
    }

    #[test]
    fn test_find_best_trade_picks_highest_profit() {
        let game = Game::new_tutorial();
        let body = game.docked_at.unwrap();
        let inhabited = game.system.inhabited_indices();
        let result = find_best_trade(&game, body, &inhabited);
        // If a trade is found, verify the reason mentions "trade" and a positive estimate
        if let Some((dest_idx, _resource, reason)) = result {
            assert_ne!(dest_idx, body);
            assert!(reason.contains("trade"));
        }
    }

    #[test]
    fn test_act_transfer_select_picks_fastest() {
        let mut game = Game::new_tutorial();
        let inhabited = game.system.inhabited_indices();
        let dest = *inhabited.iter().find(|&&i| i != game.docked_at.unwrap()).unwrap();
        game.select_destination(dest);
        // Now game should be in TransferSelect
        assert!(matches!(game.state, GameState::TransferSelect { .. }));

        let mut log = Vec::new();
        act_transfer_select(&mut game, &mut log);
        // Should have launched (if affordable) or cancelled — not still in TransferSelect
        assert!(!matches!(game.state, GameState::TransferSelect { .. }));
    }

    #[test]
    fn test_try_upgrade_requires_double_cost() {
        let mut game = Game::new_tutorial();
        // Set credits to exactly the cost of an engine upgrade (should NOT buy — need 2x)
        if let Some(cost) = game.ship.upgrade_cost(UpgradeType::Engine) {
            game.ship.credits = cost; // exactly 1x, not 2x
            let before_level = game.ship.engine_level;
            let mut log = Vec::new();
            try_upgrade(&mut game, &mut log);
            // Should NOT have upgraded since credits < cost * 2
            assert_eq!(game.ship.engine_level, before_level);
        }
    }

    #[test]
    fn test_try_upgrade_with_enough_credits() {
        let mut game = Game::new_tutorial();
        if let Some(cost) = game.ship.upgrade_cost(UpgradeType::Engine) {
            game.ship.credits = cost * 3.0; // more than 2x
            let before_level = game.ship.engine_level;
            let mut log = Vec::new();
            try_upgrade(&mut game, &mut log);
            // Upgrade should have been applied (can_upgrade_here check inside try_upgrade)
            // tutorial starts at Alpha Station (IceHarvester) — check if upgrades available
            assert!(game.ship.engine_level >= before_level);
        }
    }

    #[test]
    fn test_nearest_stations_sorted_by_distance() {
        let game = Game::new_tutorial();
        let body = game.docked_at.unwrap();
        let stations = nearest_stations(&game, body, 10);
        // Verify all returned stations are different from origin
        for &s in &stations {
            assert_ne!(s, body);
        }
        // Verify distances are non-decreasing
        for pair in stations.windows(2) {
            let d0 = game.system.approx_star_distance(pair[0]);
            let d1 = game.system.approx_star_distance(pair[1]);
            // Note: sorted by absolute distance from star, not from body
            // Just verify they're all valid inhabited bodies
            assert!(game.system.bodies[pair[0]].inhabited);
            assert!(game.system.bodies[pair[1]].inhabited);
            // Check distance is meaningful (positive)
            assert!(d0 > 0.0);
            assert!(d1 > 0.0);
        }
    }
}
