use glam::DVec2;
use log::debug;

use crate::economy::Resource;
use crate::events::{check_mission_complete, generate_events, Event, EventType, Mission};
use crate::orbit::AU;
use crate::rng::Rng;
use crate::ship::{Ship, UpgradeType};
use crate::transfer::{compute_transfers, interpolate_position, TransferOption};
use crate::world::SolarSystem;

/// Tracks mouse drag state to disambiguate clicks from drags.
pub struct DragState {
    pub start: Option<(f32, f32)>,
    pub dragging: bool,
}

impl DragState {
    pub const fn new() -> Self {
        Self { start: None, dragging: false }
    }
}

pub struct Camera {
    pub center: DVec2,
    pub zoom: f64,
    pub target_zoom: f64,
}

impl Camera {
    pub fn new() -> Self {
        Self { center: DVec2::ZERO, zoom: AU * 8.0 / 600.0, target_zoom: AU * 8.0 / 600.0 }
    }

    pub fn world_to_screen(&self, world: DVec2, screen_w: f32, screen_h: f32) -> (f32, f32) {
        let rel = world - self.center;
        let x = (rel.x / self.zoom) as f32 + screen_w / 2.0;
        let y = -(rel.y / self.zoom) as f32 + screen_h / 2.0;
        (x, y)
    }

    pub fn screen_to_world(&self, sx: f32, sy: f32, screen_w: f32, screen_h: f32) -> DVec2 {
        let x = (f64::from(sx) - f64::from(screen_w) / 2.0).mul_add(self.zoom, self.center.x);
        let y = (-(f64::from(sy) - f64::from(screen_h) / 2.0)).mul_add(self.zoom, self.center.y);
        DVec2::new(x, y)
    }

    pub fn update(&mut self, dt: f64) {
        let ratio = (dt * 8.0).min(1.0);
        self.zoom += (self.target_zoom - self.zoom) * ratio;
    }
}

pub enum UiPanel {
    Market,
    Events,
    Upgrades,
    Missions,
}

/// A suggested transfer destination with its best option.
pub struct SuggestedTransfer {
    pub body_idx: usize,
    pub option: TransferOption,
}

pub enum GameState {
    Docked,
    TransferSelect { to: usize, options: Vec<TransferOption>, selected: usize },
    InTransit { from: usize, to: usize, transfer: TransferOption, elapsed: f64 },
}

pub struct Game {
    pub seed: u64,
    pub system: SolarSystem,
    pub ship: Ship,
    pub state: GameState,
    pub camera: Camera,
    pub time: f64,
    pub time_warp: f64,
    pub paused: bool,
    pub docked_at: Option<usize>,
    pub selected_body: Option<usize>,
    pub active_missions: Vec<Mission>,
    pub available_events: Vec<Event>,
    pub notifications: Vec<(String, f64)>,
    pub rng: Rng,
    pub ui_panel: Option<UiPanel>,
    pub trade_amount: f64,
    pub drag: DragState,
    pub suggested_transfers: Vec<SuggestedTransfer>,
    pub show_suggestions: bool,
}

impl Game {
    pub fn new(seed: u64) -> Self {
        debug!("Creating new game with seed {seed}");
        let system = SolarSystem::generate(seed);
        let start = system.first_inhabited().unwrap_or(1);
        let mut rng = Rng::new(seed.wrapping_add(1000));
        let events = generate_events(&system, start, 0.0, &mut rng);

        Self {
            seed,
            system,
            ship: Ship::new_starter(),
            state: GameState::Docked,
            camera: Camera::new(),
            time: 0.0,
            time_warp: 1.0,
            paused: false,
            docked_at: Some(start),
            selected_body: None,
            active_missions: Vec::new(),
            available_events: events,
            notifications: Vec::new(),
            rng,
            ui_panel: Some(UiPanel::Market),
            trade_amount: 10.0,
            drag: DragState::new(),
            suggested_transfers: Vec::new(),
            show_suggestions: false,
        }
    }

    pub fn new_tutorial() -> Self {
        debug!("Creating tutorial game");
        let system = SolarSystem::generate_tutorial();
        let start = system.first_inhabited().unwrap_or(1);
        let mut rng = Rng::new(100);
        let events = generate_events(&system, start, 0.0, &mut rng);

        let mut ship = Ship::new_starter();
        ship.fuel = ship.fuel_capacity; // Start with full fuel
        ship.exhaust_velocity = 100_000.0; // Doubled from starter 50k
        ship.nav_level = 3; // Show all transfer options
        ship.credits = 15_000.0;

        // Tighter zoom for the small tutorial system
        let mut camera = Camera::new();
        camera.zoom = AU * 4.0 / 600.0;
        camera.target_zoom = AU * 4.0 / 600.0;

        Self {
            seed: 0,
            system,
            ship,
            state: GameState::Docked,
            camera,
            time: 0.0,
            time_warp: 1.0,
            paused: false,
            docked_at: Some(start),
            selected_body: None,
            active_missions: Vec::new(),
            available_events: events,
            notifications: Vec::new(),
            rng,
            ui_panel: Some(UiPanel::Market),
            trade_amount: 10.0,
            drag: DragState::new(),
            suggested_transfers: Vec::new(),
            show_suggestions: false,
        }
    }

    pub fn update(&mut self, dt: f64) {
        self.camera.update(dt);

        // Fade notifications
        self.notifications.retain(|(_, t)| *t > 0.0);
        for (_, t) in &mut self.notifications {
            *t -= dt;
        }

        if self.paused {
            return;
        }

        let game_dt = dt * self.time_warp;
        self.time += game_dt;

        if let GameState::InTransit { from: _, to, ref transfer, ref mut elapsed } = self.state {
            *elapsed += game_dt;
            if *elapsed >= transfer.travel_time {
                debug!("Arrived at body {to}");
                // Arrived
                let dest = to;
                self.docked_at = Some(dest);
                self.state = GameState::Docked;
                self.time_warp = 1.0;
                let name = self.system.bodies[dest].name.clone();
                self.notifications.push((format!("Arrived at {name}"), 5.0));

                // Generate events at new location
                self.available_events =
                    generate_events(&self.system, dest, self.time, &mut self.rng);

                // Check mission completions
                self.check_missions(dest);

                // Focus camera on destination
                let pos = self.system.body_position(dest, self.time);
                self.camera.center = pos;
                self.ui_panel = Some(UiPanel::Market);
            }
        }
    }

    fn check_missions(&mut self, current_body: usize) {
        let mut completed = Vec::new();
        for (i, mission) in self.active_missions.iter().enumerate() {
            if let Some(result) =
                check_mission_complete(mission, current_body, |r| self.ship.cargo_amount(r))
            {
                self.ship.credits += result.reward;
                if let Some((resource, amount)) = result.remove_cargo {
                    self.ship.remove_cargo(resource, amount);
                }
                self.notifications
                    .push((format!("Mission complete! +{:.0} cr", result.reward), 5.0));
                completed.push(i);
            }
        }
        for &i in completed.iter().rev() {
            self.active_missions.remove(i);
        }
    }

    pub fn select_destination(&mut self, body_idx: usize) {
        if let Some(docked) = self.docked_at {
            if body_idx != docked
                && self.system.bodies[body_idx].inhabited
                && matches!(self.state, GameState::Docked)
            {
                let name = &self.system.bodies[body_idx].name;
                debug!("Selecting destination: {name} (body {body_idx})");
                let options =
                    compute_transfers(&self.system, &self.ship, docked, body_idx, self.time);
                let affordable = options.iter().filter(|o| o.affordable).count();
                debug!("Transfer options: {} total, {affordable} affordable", options.len());
                self.state = GameState::TransferSelect { to: body_idx, options, selected: 0 };
            }
        }
    }

    pub fn cancel_transfer(&mut self) {
        if matches!(self.state, GameState::TransferSelect { .. }) {
            self.state = GameState::Docked;
        }
    }

    pub fn launch_transfer(&mut self) {
        if let GameState::TransferSelect { to, ref options, selected } = self.state {
            let option = &options[selected];
            if option.affordable && self.ship.burn_fuel(option.delta_v) {
                let from = self.docked_at.unwrap_or(0);
                let dest_name = self.system.bodies[to].name.clone();
                debug!("Launching transfer to {dest_name}");
                self.state =
                    GameState::InTransit { from, to, transfer: option.clone(), elapsed: 0.0 };
                self.docked_at = None;
                self.time_warp = 100.0;
                self.ui_panel = None;
                self.notifications.push((format!("Departing for {dest_name}"), 3.0));
            }
        }
    }

    pub fn buy_resource(&mut self, resource: Resource) {
        let amount = self.trade_amount;
        if let Some(body_idx) = self.docked_at {
            if let Some(market) = &self.system.bodies[body_idx].market {
                if let Some(price) = market.buy_price(resource) {
                    let total_cost = price * amount;
                    if self.ship.credits >= total_cost && self.ship.add_cargo(resource, amount) {
                        self.ship.credits -= total_cost;
                    }
                }
            }
        }
    }

    pub fn sell_resource(&mut self, resource: Resource) {
        let amount = self.trade_amount.min(self.ship.cargo_amount(resource));
        if amount < 0.01 {
            return;
        }
        if let Some(body_idx) = self.docked_at {
            if let Some(market) = &self.system.bodies[body_idx].market {
                if let Some(price) = market.sell_price(resource) {
                    let total_value = price * amount;
                    if self.ship.remove_cargo(resource, amount) {
                        self.ship.credits += total_value;
                    }
                }
            }
        }
    }

    pub fn accept_event(&mut self, event_idx: usize) {
        if event_idx < self.available_events.len() {
            let event = self.available_events.remove(event_idx);
            match &event.event_type {
                EventType::RareFind { resource, amount_kg, price } => {
                    let cost = price * amount_kg;
                    if self.ship.credits >= cost && self.ship.add_cargo(*resource, *amount_kg) {
                        self.ship.credits -= cost;
                        self.notifications
                            .push((format!("Purchased rare find for {cost:.0} cr"), 3.0));
                    }
                }
                EventType::BroadcastRequest { .. } => {
                    self.notifications.push(("Noted broadcast request".to_string(), 3.0));
                }
                _ => {
                    self.active_missions.push(Mission {
                        description: event.description.clone(),
                        event_type: event.event_type,
                        accepted_time: self.time,
                    });
                    self.notifications.push(("Mission accepted!".to_string(), 3.0));
                }
            }
        }
    }

    pub fn apply_upgrade(&mut self, upgrade: UpgradeType) {
        if self.ship.apply_upgrade(upgrade) {
            self.notifications.push((
                format!(
                    "{} upgraded to level {}",
                    upgrade.name(),
                    match upgrade {
                        UpgradeType::Engine => self.ship.engine_level,
                        UpgradeType::FuelTank => self.ship.fuel_tank_level,
                        UpgradeType::CargoHold => self.ship.cargo_level,
                        UpgradeType::Navigation => self.ship.nav_level,
                    }
                ),
                3.0,
            ));
        }
    }

    pub fn refuel(&mut self) {
        if let Some(body_idx) = self.docked_at {
            if self.system.bodies[body_idx].inhabited {
                let needed = self.ship.fuel_capacity - self.ship.fuel;
                let cost = needed * 0.5; // 0.5 cr per kg of fuel
                if self.ship.credits >= cost {
                    self.ship.credits -= cost;
                    self.ship.fuel = self.ship.fuel_capacity;
                    self.notifications.push((format!("Refueled for {cost:.0} cr"), 3.0));
                }
            }
        }
    }

    pub fn ship_position(&self) -> DVec2 {
        match &self.state {
            GameState::InTransit { ref transfer, elapsed, .. } => {
                let fraction = elapsed / transfer.travel_time;
                interpolate_position(&transfer.waypoints, fraction)
            }
            _ => {
                self.docked_at.map_or(DVec2::ZERO, |idx| self.system.body_position(idx, self.time))
            }
        }
    }

    /// Compute suggested transfer destinations from current location.
    pub fn compute_suggestions(&mut self) {
        self.suggested_transfers.clear();
        self.show_suggestions = true;

        let Some(docked) = self.docked_at else {
            return;
        };
        if !matches!(self.state, GameState::Docked) {
            return;
        }

        let inhabited = self.system.inhabited_indices();
        let mut by_fuel: Vec<SuggestedTransfer> = Vec::new();

        for &idx in &inhabited {
            if idx == docked {
                continue;
            }
            let options = compute_transfers(&self.system, &self.ship, docked, idx, self.time);
            // Pick the cheapest affordable option
            if let Some(best) = options.into_iter().filter(|o| o.affordable).min_by(|a, b| {
                a.fuel_required.partial_cmp(&b.fuel_required).unwrap_or(std::cmp::Ordering::Equal)
            }) {
                by_fuel.push(SuggestedTransfer { body_idx: idx, option: best });
            }
        }

        if by_fuel.is_empty() {
            self.notifications.push(("No affordable transfers — try refueling".to_string(), 5.0));
            return;
        }

        // Sort by fuel required ascending, take top 5 cheapest
        by_fuel.sort_by(|a, b| {
            a.option
                .fuel_required
                .partial_cmp(&b.option.fuel_required)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        by_fuel.truncate(10);

        self.suggested_transfers = by_fuel;
        debug!("Computed {} suggestions", self.suggested_transfers.len());
    }

    pub fn format_time(seconds: f64) -> String {
        let days = seconds / 86400.0;
        if days < 1.0 {
            let hours = seconds / 3600.0;
            format!("{hours:.1}h")
        } else if days < 365.0 {
            format!("{days:.1}d")
        } else {
            let years = days / 365.25;
            format!("{years:.2}y")
        }
    }

    pub fn format_delta_v(dv: f64) -> String {
        if dv < 1000.0 {
            format!("{dv:.0} m/s")
        } else {
            format!("{:.1} km/s", dv / 1000.0)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_new_game() {
        let game = Game::new(42);
        assert!(game.docked_at.is_some());
        assert!(matches!(game.state, GameState::Docked));
        assert!(game.ship.credits > 0.0);
    }

    #[test]
    fn test_camera_world_to_screen_center() {
        let cam = Camera::new();
        let (x, y) = cam.world_to_screen(DVec2::ZERO, 800.0, 600.0);
        assert!((x - 400.0).abs() < 1.0);
        assert!((y - 300.0).abs() < 1.0);
    }

    #[test]
    fn test_camera_roundtrip() {
        let cam = Camera::new();
        let world = DVec2::new(AU, -AU * 0.5);
        let (sx, sy) = cam.world_to_screen(world, 800.0, 600.0);
        let back = cam.screen_to_world(sx, sy, 800.0, 600.0);
        assert!((back.x - world.x).abs() / AU < 1e-6);
        assert!((back.y - world.y).abs() / AU < 1e-6);
    }

    #[test]
    fn test_camera_update() {
        let mut cam = Camera::new();
        cam.target_zoom = cam.zoom * 2.0;
        let old_zoom = cam.zoom;
        cam.update(0.1);
        assert!(cam.zoom > old_zoom);
    }

    #[test]
    fn test_format_time() {
        assert!(Game::format_time(3600.0).contains('h'));
        assert!(Game::format_time(86400.0 * 30.0).contains('d'));
        assert!(Game::format_time(86400.0 * 400.0).contains('y'));
    }

    #[test]
    fn test_format_delta_v() {
        assert!(Game::format_delta_v(500.0).contains("m/s"));
        assert!(Game::format_delta_v(5000.0).contains("km/s"));
    }

    #[test]
    fn test_select_destination() {
        let mut game = Game::new(42);
        let inhabited = game.system.inhabited_indices();
        assert!(inhabited.len() >= 2);
        let dest = inhabited.iter().find(|&&i| Some(i) != game.docked_at).unwrap();
        game.select_destination(*dest);
        assert!(matches!(game.state, GameState::TransferSelect { .. }));
    }

    #[test]
    fn test_cancel_transfer() {
        let mut game = Game::new(42);
        let inhabited = game.system.inhabited_indices();
        let dest = inhabited.iter().find(|&&i| Some(i) != game.docked_at).unwrap();
        game.select_destination(*dest);
        game.cancel_transfer();
        assert!(matches!(game.state, GameState::Docked));
    }

    #[test]
    fn test_buy_sell_resource() {
        let mut game = Game::new(42);
        let start_credits = game.ship.credits;
        game.buy_resource(Resource::Water);
        assert!(game.ship.credits < start_credits);
        assert!(game.ship.cargo_amount(Resource::Water) > 0.0);
        game.sell_resource(Resource::Water);
    }

    #[test]
    fn test_refuel() {
        let mut game = Game::new(42);
        game.ship.fuel = 100.0;
        let start_credits = game.ship.credits;
        game.refuel();
        assert!(game.ship.fuel > 100.0);
        assert!(game.ship.credits < start_credits);
    }

    #[test]
    fn test_ship_position_docked() {
        let game = Game::new(42);
        let pos = game.ship_position();
        let docked_pos = game.system.body_position(game.docked_at.unwrap(), game.time);
        assert_eq!(pos, docked_pos);
    }

    #[test]
    fn test_update_no_panic() {
        let mut game = Game::new(42);
        for _ in 0..100 {
            game.update(0.016);
        }
    }

    #[test]
    fn test_accept_event() {
        let mut game = Game::new(42);
        // Generate events until we have some
        for seed in 0..50 {
            game.rng = Rng::new(seed);
            game.available_events =
                generate_events(&game.system, game.docked_at.unwrap(), game.time, &mut game.rng);
            if !game.available_events.is_empty() {
                break;
            }
        }
        if !game.available_events.is_empty() {
            let before = game.available_events.len();
            game.accept_event(0);
            assert!(game.available_events.len() < before);
        }
    }

    #[test]
    fn test_apply_upgrade() {
        let mut game = Game::new(42);
        game.ship.credits = 1_000_000.0;
        let old_level = game.ship.engine_level;
        game.apply_upgrade(UpgradeType::Engine);
        assert_eq!(game.ship.engine_level, old_level + 1);
    }

    #[test]
    fn test_upgrade_types_available() {
        assert!(!crate::ship::ALL_UPGRADES.is_empty());
    }

    #[test]
    fn test_ship_position_not_docked() {
        let game = Game { docked_at: None, ..Game::new(42) };
        let pos = game.ship_position();
        // When not docked and not in transit, returns ZERO
        // This is a fallback case
        assert_eq!(pos, DVec2::ZERO);
    }

    fn setup_for_transfer(game: &mut Game) -> usize {
        // Give the ship powerful engine + lots of fuel so transfers are affordable
        game.ship.exhaust_velocity = 500_000.0;
        game.ship.fuel_capacity = 100_000.0;
        game.ship.fuel = 100_000.0;
        let inhabited = game.system.inhabited_indices();
        *inhabited.iter().find(|&&i| Some(i) != game.docked_at).unwrap()
    }

    #[test]
    fn test_launch_transfer_and_arrive() {
        let mut game = Game::new(42);
        let dest = setup_for_transfer(&mut game);
        game.select_destination(dest);
        assert!(matches!(game.state, GameState::TransferSelect { .. }));
        game.launch_transfer();
        assert!(matches!(game.state, GameState::InTransit { .. }));
        assert!(game.docked_at.is_none());

        // Ship position should work during transit
        let pos = game.ship_position();
        assert!(pos.length() > 0.0 || pos == DVec2::ZERO);

        // Advance time to complete transit
        if let GameState::InTransit { ref transfer, .. } = game.state {
            let travel = transfer.travel_time;
            game.update(travel / game.time_warp + 1.0);
        }
        assert!(matches!(game.state, GameState::Docked));
        assert_eq!(game.docked_at, Some(dest));
        assert!(!game.notifications.is_empty());
    }

    #[test]
    fn test_check_missions_on_arrival() {
        let mut game = Game::new(42);
        let dest = setup_for_transfer(&mut game);

        // Add a passenger mission to the destination
        game.active_missions.push(Mission {
            description: "Test passenger".to_string(),
            event_type: EventType::Passenger { destination: dest, reward: 5000.0 },
            accepted_time: 0.0,
        });

        game.select_destination(dest);
        game.launch_transfer();

        // Complete the transit
        if let GameState::InTransit { ref transfer, .. } = game.state {
            let travel = transfer.travel_time;
            game.update(travel / game.time_warp + 1.0);
        }
        // Mission should have been completed and removed
        assert!(game.active_missions.is_empty());
    }

    #[test]
    fn test_check_missions_delivery_with_cargo() {
        let mut game = Game::new(42);
        let dest = setup_for_transfer(&mut game);

        // Add cargo and delivery mission
        game.ship.add_cargo(Resource::Water, 200.0);
        game.active_missions.push(Mission {
            description: "Deliver water".to_string(),
            event_type: EventType::Delivery {
                destination: dest,
                resource: Resource::Water,
                amount_kg: 100.0,
                reward: 3000.0,
            },
            accepted_time: 0.0,
        });

        game.select_destination(dest);
        game.launch_transfer();

        if let GameState::InTransit { ref transfer, .. } = game.state {
            let travel = transfer.travel_time;
            game.update(travel / game.time_warp + 1.0);
        }
        assert!(game.active_missions.is_empty());
        // Should have consumed 100 kg of water
        assert!(game.ship.cargo_amount(Resource::Water) < 150.0);
    }

    #[test]
    fn test_sell_resource_nothing_to_sell() {
        let mut game = Game::new(42);
        // Try to sell something we don't have
        let credits_before = game.ship.credits;
        game.sell_resource(Resource::Data);
        // Credits should not change
        assert!((game.ship.credits - credits_before).abs() < 0.01);
    }

    #[test]
    fn test_accept_rare_find() {
        let mut game = Game::new(42);
        game.available_events = vec![Event {
            description: "Rare find!".to_string(),
            event_type: EventType::RareFind {
                resource: Resource::Water,
                amount_kg: 10.0,
                price: 1.0,
            },
        }];
        let credits_before = game.ship.credits;
        game.accept_event(0);
        assert!(game.ship.cargo_amount(Resource::Water) > 0.0);
        assert!(game.ship.credits < credits_before);
    }

    #[test]
    fn test_accept_broadcast() {
        let mut game = Game::new(42);
        game.available_events = vec![Event {
            description: "Broadcast!".to_string(),
            event_type: EventType::BroadcastRequest {
                body: 1,
                resource: Resource::Water,
                bonus_multiplier: 2.0,
                deadline: 1e7,
            },
        }];
        game.accept_event(0);
        assert!(game.notifications.iter().any(|(s, _)| s.contains("broadcast")));
    }

    #[test]
    fn test_upgrade_fuel_tank_notification() {
        let mut game = Game::new(42);
        game.ship.credits = 1_000_000.0;
        game.apply_upgrade(UpgradeType::FuelTank);
        assert!(game.notifications.iter().any(|(s, _)| s.contains("Fuel Tanks")));
    }

    #[test]
    fn test_upgrade_cargo_notification() {
        let mut game = Game::new(42);
        game.ship.credits = 1_000_000.0;
        game.apply_upgrade(UpgradeType::CargoHold);
        assert!(game.notifications.iter().any(|(s, _)| s.contains("Cargo Hold")));
    }

    #[test]
    fn test_upgrade_nav_notification() {
        let mut game = Game::new(42);
        game.ship.credits = 1_000_000.0;
        game.apply_upgrade(UpgradeType::Navigation);
        assert!(game.notifications.iter().any(|(s, _)| s.contains("Navigation")));
    }

    #[test]
    fn test_update_paused() {
        let mut game = Game::new(42);
        game.paused = true;
        let time_before = game.time;
        game.update(1.0);
        // Game time should not advance when paused
        assert!((game.time - time_before).abs() < 0.001);
    }

    #[test]
    fn test_notification_fading() {
        let mut game = Game::new(42);
        game.notifications.push(("Test".to_string(), 0.5));
        game.update(0.3);
        assert!(!game.notifications.is_empty());
        game.update(0.3);
        // t is now -0.1, removed on next retain pass
        game.update(0.01);
        assert!(game.notifications.is_empty());
    }

    #[test]
    fn test_drag_state_new() {
        let ds = DragState::new();
        assert!(ds.start.is_none());
        assert!(!ds.dragging);
    }

    #[test]
    fn test_game_has_drag_and_suggestions() {
        let game = Game::new(42);
        assert!(game.drag.start.is_none());
        assert!(!game.drag.dragging);
        assert!(game.suggested_transfers.is_empty());
        assert!(!game.show_suggestions);
    }

    #[test]
    fn test_new_tutorial() {
        let game = Game::new_tutorial();
        assert!(game.docked_at.is_some());
        assert!(matches!(game.state, GameState::Docked));
        assert_eq!(game.system.bodies.len(), 4);
        assert!((game.ship.fuel - game.ship.fuel_capacity).abs() < 0.01);
        assert!((game.ship.exhaust_velocity - 100_000.0).abs() < 0.01);
        assert_eq!(game.ship.nav_level, 3);
        assert!((game.ship.credits - 15_000.0).abs() < 0.01);
    }

    #[test]
    fn test_tutorial_has_affordable_transfer() {
        let game = Game::new_tutorial();
        let docked = game.docked_at.unwrap();
        let inhabited = game.system.inhabited_indices();
        let dest = inhabited.iter().find(|&&i| i != docked).unwrap();
        let options = compute_transfers(&game.system, &game.ship, docked, *dest, game.time);
        assert!(options.iter().any(|o| o.affordable));
    }

    #[test]
    fn test_compute_suggestions_tutorial() {
        let mut game = Game::new_tutorial();
        game.compute_suggestions();
        assert!(game.show_suggestions);
        assert!(!game.suggested_transfers.is_empty());
    }

    #[test]
    fn test_compute_suggestions_normal_system() {
        let mut game = Game::new(42);
        game.ship.exhaust_velocity = 500_000.0;
        game.ship.fuel_capacity = 100_000.0;
        game.ship.fuel = 100_000.0;
        game.compute_suggestions();
        assert!(game.show_suggestions);
        assert!(!game.suggested_transfers.is_empty());
    }

    #[test]
    fn test_compute_suggestions_empty_when_no_fuel() {
        let mut game = Game::new_tutorial();
        game.ship.fuel = 0.0;
        game.compute_suggestions();
        assert!(game.show_suggestions);
        assert!(game.suggested_transfers.is_empty());
    }

    #[test]
    fn test_compute_suggestions_not_docked() {
        let mut game = Game::new_tutorial();
        game.docked_at = None;
        game.compute_suggestions();
        assert!(game.suggested_transfers.is_empty());
    }

    #[test]
    fn test_compute_suggestions_in_transit() {
        let mut game = Game::new_tutorial();
        game.state = GameState::InTransit {
            from: 1,
            to: 2,
            transfer: TransferOption {
                label: "test".to_string(),
                delta_v: 1000.0,
                travel_time: 1000.0,
                fuel_required: 100.0,
                affordable: true,
                waypoints: vec![],
            },
            elapsed: 0.0,
        };
        game.compute_suggestions();
        assert!(game.suggested_transfers.is_empty());
    }
}
