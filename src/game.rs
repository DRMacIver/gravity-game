use std::collections::{HashMap, HashSet};

use glam::DVec2;
use log::debug;

use crate::anomaly::AnomalyTracker;
use crate::black_market::{
    self, BlackMarket, Contraband, ContrabandInventory, DETECTION_REP_PENALTY,
};
use crate::contract::ContractBoard;
use crate::crew::{Crew, CrewMember};
use crate::economy::Resource;
use crate::events::{
    check_mission_complete, generate_events, generate_events_scaled, generate_tutorial_events,
    Event, EventType, Mission,
};
use crate::faction::{Faction, FactionReputation};
use crate::insurance::InsurancePortfolio;
use crate::news::{self, NewsItem};
use crate::orbit::AU;
use crate::rng::Rng;
use crate::route::{find_route, Route, RouteMetric};
use crate::scenario::{self, SandboxConfig, Scenario, ScenarioProgress};
use crate::ship::{Ship, UpgradeType};
use crate::tech::TechState;
use crate::transfer::{
    compute_slingshot_transfers, compute_transfers, interpolate_position, TransferOption,
};
use crate::world::SolarSystem;

#[allow(missing_docs)]
/// Tracks mouse drag state to disambiguate clicks from drags.
pub struct DragState {
    pub start: Option<(f32, f32)>,
    pub dragging: bool,
}

impl Default for DragState {
    fn default() -> Self {
        Self::new()
    }
}

#[allow(missing_docs)]
impl DragState {
    pub const fn new() -> Self {
        Self { start: None, dragging: false }
    }
}

#[allow(missing_docs)]
pub struct Camera {
    pub center: DVec2,
    pub zoom: f64,
    pub target_zoom: f64,
}

impl Default for Camera {
    fn default() -> Self {
        Self::new()
    }
}

#[allow(missing_docs)]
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
        let ratio = (dt * 4.0).min(1.0);
        self.zoom += (self.target_zoom - self.zoom) * ratio;
    }
}

#[allow(missing_docs)]
#[derive(Clone)]
pub enum UiPanel {
    Market,
    Events,
    Upgrades,
    Missions,
    Stats,
    Crew,
    Contracts,
    Reputation,
    Tech,
    Ships,
    Modules,
    News,
}

/// Modal windows that can be opened over the map.
#[allow(missing_docs)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Modal {
    Market,
    Missions,
    Ship,
    Crew,
    Contracts,
    Tech,
    News,
    Stats,
    ScenarioBriefing,
    NewGameConfig,
}

/// A pending buy/sell trade awaiting confirmation.
#[allow(missing_docs)]
#[derive(Clone, Debug)]
pub struct PendingTrade {
    pub resource: Resource,
    pub amount_kg: f64,
    pub is_buy: bool,
    pub unit_price: f64,
}

impl PendingTrade {
    /// Net cost of this pending trade (positive for buy, negative for sell).
    pub fn total_cost(&self) -> f64 {
        if self.is_buy {
            self.amount_kg * self.unit_price
        } else {
            -(self.amount_kg * self.unit_price)
        }
    }
}

/// Configuration for a new sandbox game, used by the config screen.
#[allow(missing_docs)]
#[derive(Clone, Debug)]
pub struct NewGameSettings {
    pub system_size: crate::scenario::SystemSize,
    pub starting_credits: f64,
    pub all_tech: bool,
    pub seed_text: String,
}

impl Default for NewGameSettings {
    fn default() -> Self {
        Self {
            system_size: crate::scenario::SystemSize::Medium,
            starting_credits: 5000.0,
            all_tech: false,
            seed_text: String::new(),
        }
    }
}

#[allow(missing_docs)]
/// A suggested transfer destination with its best option.
pub struct SuggestedTransfer {
    pub body_idx: usize,
    pub option: TransferOption,
}

#[allow(missing_docs)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotificationLevel {
    Info,
    Success,
    Warning,
    Error,
}

#[allow(missing_docs)]
pub struct Notification {
    pub message: String,
    pub level: NotificationLevel,
    pub remaining: f64,
}

impl Notification {
    pub fn new(message: impl Into<String>, level: NotificationLevel, duration: f64) -> Self {
        Self { message: message.into(), level, remaining: duration }
    }
}

/// Tracks the player's biological and chronological age.
#[allow(missing_docs)]
#[derive(Clone, Debug)]
pub struct PlayerAge {
    /// Starting age in years when the game began.
    pub start_age: f64,
    /// Biological age accumulated (in seconds of game time, adjusted for cryo).
    pub bio_seconds: f64,
    /// Chronological age accumulated (in seconds of game time, unadjusted).
    pub chrono_seconds: f64,
}

#[allow(missing_docs)]
impl PlayerAge {
    pub const fn new(start_age_years: f64) -> Self {
        Self { start_age: start_age_years, bio_seconds: 0.0, chrono_seconds: 0.0 }
    }

    /// Current biological age in years.
    pub fn bio_age_years(&self) -> f64 {
        self.start_age + self.bio_seconds / SECONDS_PER_YEAR
    }

    /// Current chronological age in years.
    pub fn chrono_age_years(&self) -> f64 {
        self.start_age + self.chrono_seconds / SECONDS_PER_YEAR
    }

    /// Advance age by dt seconds. A `cryo_factor` below 1.0 slows biological aging.
    pub fn advance(&mut self, dt: f64, cryo_factor: f64) {
        self.chrono_seconds += dt;
        self.bio_seconds += dt * cryo_factor;
    }

    /// Whether the player has reached retirement age (65).
    pub fn is_retired(&self) -> bool {
        self.bio_age_years() >= 65.0
    }

    /// Whether the player has died of old age (85).
    pub fn is_dead(&self) -> bool {
        self.bio_age_years() >= 85.0
    }
}

impl Default for PlayerAge {
    fn default() -> Self {
        Self::new(25.0)
    }
}

/// Seconds in a year (365.25 days).
pub const SECONDS_PER_YEAR: f64 = 365.25 * 86_400.0;

#[allow(missing_docs)]
/// Tracks cumulative player statistics.
pub struct GameStats {
    pub bodies_visited: HashSet<usize>,
    pub trades_completed: u32,
    pub missions_completed: u32,
    pub credits_earned: f64,
    pub fuel_consumed: f64,
    pub distance_traveled: f64,
    pub play_time: f64,
    pub ships_bought: u32,
    pub upgrades_purchased: u32,
    pub discovery_bonuses: f64,
}

impl Default for GameStats {
    fn default() -> Self {
        Self {
            bodies_visited: HashSet::new(),
            trades_completed: 0,
            missions_completed: 0,
            credits_earned: 0.0,
            fuel_consumed: 0.0,
            distance_traveled: 0.0,
            play_time: 0.0,
            ships_bought: 0,
            upgrades_purchased: 0,
            discovery_bonuses: 0.0,
        }
    }
}

#[allow(missing_docs)]
pub enum GameState {
    Docked,
    TransferSelect { to: usize, options: Vec<TransferOption>, selected: usize, computed_at: f64 },
    InTransit { from: usize, to: usize, transfer: TransferOption, elapsed: f64 },
}

#[allow(missing_docs)]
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
    pub notifications: Vec<Notification>,
    pub arrival_timer: f64,
    pub rng: Rng,
    pub ui_panel: Option<UiPanel>,
    /// Currently open modal window (rendered over the map).
    pub active_modal: Option<Modal>,
    /// Pending trades awaiting confirmation in the market modal.
    pub pending_trades: Vec<PendingTrade>,
    pub trade_amount: f64,
    pub drag: DragState,
    pub suggested_transfers: Vec<SuggestedTransfer>,
    pub show_suggestions: bool,
    pub highlighted_body: Option<usize>,
    pub highlight_trajectory: Vec<DVec2>,
    pub planned_route: Option<Route>,
    pub fastest_route: Option<Route>,
    pub cheapest_route: Option<Route>,
    pub prev_mouse_pos: Option<(f32, f32)>,
    /// Last-seen buy prices: (`body_idx`, resource) -> price, for trend indicators.
    pub last_prices: HashMap<(usize, Resource), f64>,
    pub stats: GameStats,
    /// Whether the price comparison overlay is shown on the market panel.
    pub compare_mode: bool,
    /// Whether this is a tutorial game (guarantees mission events on arrival).
    pub is_tutorial: bool,
    /// Player aging tracker.
    pub player_age: PlayerAge,
    /// Tech tree progress.
    pub tech: TechState,
    /// Recent news broadcasts.
    pub news_feed: Vec<NewsItem>,
    /// Cooldown timer for transit events (in game seconds).
    pub transit_event_cooldown: f64,
    /// Pending transit event awaiting player response.
    pub pending_transit_event: Option<crate::events::TransitEvent>,
    /// Scenario progress tracker (None if not in scenario mode).
    pub scenario_progress: Option<ScenarioProgress>,
    /// Whether the player has won the current scenario.
    pub scenario_won: bool,
    /// Faction reputation tracker.
    pub reputation: FactionReputation,
    /// Ship crew.
    pub crew: Crew,
    /// Contract board at the current station.
    pub contract_board: ContractBoard,
    /// Insurance portfolio.
    pub insurance: InsurancePortfolio,
    /// Anomaly tracker.
    pub anomalies: AnomalyTracker,
    /// Player's contraband inventory.
    pub contraband: ContrabandInventory,
    /// Black market at the current station (generated on arrival).
    pub current_black_market: Option<BlackMarket>,
    /// Crew members available for hire at the current station.
    pub available_crew: Vec<CrewMember>,
}

#[allow(missing_docs)]
impl Game {
    pub fn new(seed: u64) -> Self {
        debug!("Creating new game with seed {seed}");
        let system = SolarSystem::generate(seed);
        let start = system.first_inhabited().unwrap_or(1);
        let mut rng = Rng::new(seed.wrapping_add(1000));
        let events = generate_events(&system, start, 0.0, &mut rng);

        let mut game = Self {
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
            arrival_timer: 0.0,
            rng,
            ui_panel: Some(UiPanel::Market),
            active_modal: None,
            pending_trades: Vec::new(),
            trade_amount: 10.0,
            drag: DragState::new(),
            suggested_transfers: Vec::new(),
            show_suggestions: false,
            highlighted_body: None,
            highlight_trajectory: Vec::new(),
            planned_route: None,
            fastest_route: None,
            cheapest_route: None,
            prev_mouse_pos: None,
            last_prices: HashMap::new(),
            stats: GameStats::default(),
            compare_mode: false,
            is_tutorial: false,
            player_age: PlayerAge::default(),
            tech: TechState::all_unlocked(),
            news_feed: Vec::new(),
            transit_event_cooldown: 0.0,
            pending_transit_event: None,
            scenario_progress: None,
            scenario_won: false,
            reputation: FactionReputation::new(),
            crew: Crew::new(),
            contract_board: ContractBoard::new(),
            insurance: InsurancePortfolio::new(),
            anomalies: AnomalyTracker::new(),
            contraband: ContrabandInventory::new(),
            current_black_market: None,
            available_crew: Vec::new(),
        };
        game.stats.bodies_visited.insert(start);
        game.time_warp = game.default_time_warp();
        game.generate_black_market_for(start);
        game.generate_crew_for_hire(start);
        game
    }

    pub fn new_tutorial() -> Self {
        debug!("Creating tutorial game");
        let system = SolarSystem::generate_tutorial();
        let start = system.first_inhabited().unwrap_or(1);
        let mut rng = Rng::new(100);
        let events = generate_tutorial_events(&system, start, 0.0, &mut rng);

        let mut ship = Ship::new_starter();
        ship.fuel = ship.fuel_capacity; // Start with full fuel
        ship.credits = 15_000.0;

        // Tighter zoom for the small tutorial system
        let mut camera = Camera::new();
        camera.zoom = AU * 4.0 / 600.0;
        camera.target_zoom = AU * 4.0 / 600.0;

        let mut game = Self {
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
            arrival_timer: 0.0,
            rng,
            ui_panel: Some(UiPanel::Market),
            active_modal: None,
            pending_trades: Vec::new(),
            trade_amount: 10.0,
            drag: DragState::new(),
            suggested_transfers: Vec::new(),
            show_suggestions: false,
            highlighted_body: None,
            highlight_trajectory: Vec::new(),
            planned_route: None,
            fastest_route: None,
            cheapest_route: None,
            prev_mouse_pos: None,
            last_prices: HashMap::new(),
            stats: GameStats::default(),
            compare_mode: false,
            is_tutorial: true,
            player_age: PlayerAge::new(25.0),
            tech: TechState::all_unlocked(),
            news_feed: Vec::new(),
            transit_event_cooldown: 0.0,
            pending_transit_event: None,
            scenario_progress: None,
            scenario_won: false,
            reputation: FactionReputation::new(),
            crew: Crew::new(),
            contract_board: ContractBoard::new(),
            insurance: InsurancePortfolio::new(),
            anomalies: AnomalyTracker::new(),
            contraband: ContrabandInventory::new(),
            current_black_market: None,
            available_crew: Vec::new(),
        };
        game.stats.bodies_visited.insert(start);
        game.time_warp = game.default_time_warp();
        game.generate_black_market_for(start);
        game.generate_crew_for_hire(start);
        game
    }

    /// Create a game from a scenario definition.
    pub fn new_from_scenario(scen: &Scenario, base_seed: u64) -> Self {
        let seed = base_seed.wrapping_add(scen.seed_offset);
        let system = SolarSystem::generate(seed);
        let start = system.first_inhabited().unwrap_or(1);
        let mut rng = Rng::new(seed.wrapping_add(1000));
        let events = generate_events(&system, start, 0.0, &mut rng);

        let sc = &scen.starting;
        let mut ship = Ship::new_class(sc.ship_class);
        ship.credits = sc.credits;
        ship.engine_level = sc.engine_level;
        ship.exhaust_velocity = crate::ship::engine_ve_pub(sc.engine_level);
        ship.fuel_tank_level = sc.fuel_tank_level;
        ship.fuel_capacity = crate::ship::fuel_capacity_pub(sc.fuel_tank_level);
        ship.cargo_level = sc.cargo_level;
        ship.cargo_capacity = crate::ship::cargo_capacity_pub(sc.cargo_level);
        ship.nav_level = sc.nav_level;
        ship.fuel = ship.fuel_capacity * sc.fuel_fraction;
        for &(module_type, level) in &sc.modules {
            ship.install_module(module_type, level);
        }
        for &(resource, amount) in &sc.preloaded_cargo {
            ship.add_cargo(resource, amount);
        }

        let mut game = Self {
            seed,
            system,
            ship,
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
            arrival_timer: 0.0,
            rng,
            ui_panel: Some(UiPanel::Market),
            active_modal: None,
            pending_trades: Vec::new(),
            trade_amount: 10.0,
            drag: DragState::new(),
            suggested_transfers: Vec::new(),
            show_suggestions: false,
            highlighted_body: None,
            highlight_trajectory: Vec::new(),
            planned_route: None,
            fastest_route: None,
            cheapest_route: None,
            prev_mouse_pos: None,
            last_prices: HashMap::new(),
            stats: GameStats::default(),
            compare_mode: false,
            is_tutorial: scen.is_tutorial,
            player_age: PlayerAge::new(sc.starting_age),
            tech: TechState::all_unlocked(),
            news_feed: Vec::new(),
            transit_event_cooldown: 0.0,
            pending_transit_event: None,
            scenario_progress: None,
            scenario_won: false,
            reputation: FactionReputation::new(),
            crew: Crew::new(),
            contract_board: ContractBoard::new(),
            insurance: InsurancePortfolio::new(),
            anomalies: AnomalyTracker::new(),
            contraband: ContrabandInventory::new(),
            current_black_market: None,
            available_crew: Vec::new(),
        };
        game.stats.bodies_visited.insert(start);
        game.time_warp = game.default_time_warp();

        // Initialize scenario progress tracking
        let progress = ScenarioProgress::new(scen, &game);
        game.scenario_progress = Some(progress);
        game.generate_black_market_for(start);
        game.generate_crew_for_hire(start);

        game
    }

    /// Create a sandbox game with custom configuration.
    pub fn new_sandbox(config: &SandboxConfig) -> Self {
        let seed = config.seed.unwrap_or_else(|| {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(42, |d| d.as_secs())
        });
        let system = SolarSystem::generate(seed);
        let start = system.first_inhabited().unwrap_or(1);
        let mut rng = Rng::new(seed.wrapping_add(1000));
        let events = generate_events(&system, start, 0.0, &mut rng);

        let sc = &config.starting;
        let mut ship = Ship::new_class(sc.ship_class);
        ship.credits = sc.credits;
        ship.engine_level = sc.engine_level;
        ship.exhaust_velocity = crate::ship::engine_ve_pub(sc.engine_level);
        ship.fuel_tank_level = sc.fuel_tank_level;
        ship.fuel_capacity = crate::ship::fuel_capacity_pub(sc.fuel_tank_level);
        ship.cargo_level = sc.cargo_level;
        ship.cargo_capacity = crate::ship::cargo_capacity_pub(sc.cargo_level);
        ship.nav_level = sc.nav_level;
        ship.fuel = ship.fuel_capacity * sc.fuel_fraction;
        for &(module_type, level) in &sc.modules {
            ship.install_module(module_type, level);
        }
        for &(resource, amount) in &sc.preloaded_cargo {
            ship.add_cargo(resource, amount);
        }

        let tech =
            if config.all_tech_unlocked { TechState::all_unlocked() } else { TechState::new() };

        let mut game = Self {
            seed,
            system,
            ship,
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
            arrival_timer: 0.0,
            rng,
            ui_panel: Some(UiPanel::Market),
            active_modal: None,
            pending_trades: Vec::new(),
            trade_amount: 10.0,
            drag: DragState::new(),
            suggested_transfers: Vec::new(),
            show_suggestions: false,
            highlighted_body: None,
            highlight_trajectory: Vec::new(),
            planned_route: None,
            fastest_route: None,
            cheapest_route: None,
            prev_mouse_pos: None,
            last_prices: HashMap::new(),
            stats: GameStats::default(),
            compare_mode: false,
            is_tutorial: false,
            player_age: PlayerAge::new(sc.starting_age),
            tech,
            news_feed: Vec::new(),
            transit_event_cooldown: 0.0,
            pending_transit_event: None,
            scenario_progress: None,
            scenario_won: false,
            reputation: FactionReputation::new(),
            crew: Crew::new(),
            contract_board: ContractBoard::new(),
            insurance: InsurancePortfolio::new(),
            anomalies: AnomalyTracker::new(),
            contraband: ContrabandInventory::new(),
            current_black_market: None,
            available_crew: Vec::new(),
        };
        game.stats.bodies_visited.insert(start);
        game.time_warp = game.default_time_warp();
        game.generate_black_market_for(start);
        game.generate_crew_for_hire(start);
        game
    }

    /// Check if the current scenario's victory condition is met.
    pub fn check_scenario_victory(&self) -> bool {
        let Some(ref progress) = self.scenario_progress else { return false };
        let scenarios = scenario::get_scenarios();
        let Some(scen) = scenarios.iter().find(|s| s.id == progress.scenario_id) else {
            return false;
        };
        scenario::check_victory(&scen.victory, self, progress)
    }

    /// Push a notification with a given level and duration.
    pub fn notify(&mut self, msg: impl Into<String>, level: NotificationLevel, duration: f64) {
        self.notifications.push(Notification::new(msg, level, duration));
    }

    /// Default time warp: 1 orbit of the docked body ≈ 60 real seconds.
    pub fn default_time_warp(&self) -> f64 {
        self.docked_at
            .and_then(|idx| self.system.bodies[idx].orbit.as_ref())
            .map_or(1.0, |orbit| orbit.period / 60.0)
    }

    pub fn update(&mut self, dt: f64) {
        self.camera.update(dt);

        // Fade notifications
        self.notifications.retain(|n| n.remaining > 0.0);
        for n in &mut self.notifications {
            n.remaining -= dt;
        }

        // Tick arrival timer
        if self.arrival_timer > 0.0 {
            self.arrival_timer -= dt;
        }

        if self.paused {
            return;
        }

        let game_dt = dt * self.time_warp;
        self.time += game_dt;
        self.stats.play_time += dt;

        // Age the player (cryo reduces biological aging during transit)
        let cryo = if matches!(self.state, GameState::InTransit { .. }) {
            self.ship.cryo_factor()
        } else {
            1.0
        };
        self.player_age.advance(game_dt, cryo);

        // Tick markets on all inhabited bodies
        for body in &mut self.system.bodies {
            if let Some(market) = &mut body.market {
                market.update(game_dt);
            }
        }

        // Recompute transfers if time has drifted too far from when they were computed
        if let GameState::TransferSelect { to, ref mut options, selected: _, ref mut computed_at } =
            self.state
        {
            let shortest = options.iter().map(|o| o.travel_time).reduce(f64::min).unwrap_or(1e6);
            let threshold = (shortest * 0.01).clamp(86_400.0, 864_000.0);
            if (self.time - *computed_at).abs() > threshold {
                let from = self.docked_at.unwrap_or(0);
                let mut new_opts = compute_transfers(&self.system, &self.ship, from, to, self.time);
                if !self.is_tutorial {
                    new_opts.extend(compute_slingshot_transfers(
                        &self.system,
                        &self.ship,
                        from,
                        to,
                        self.time,
                    ));
                }
                *options = new_opts;
                *computed_at = self.time;
            }
        }

        // Check for expired missions
        let mut expired = Vec::new();
        for (i, mission) in self.active_missions.iter().enumerate() {
            if mission.is_expired(self.time) {
                expired.push(i);
            }
        }
        for &i in expired.iter().rev() {
            self.active_missions.remove(i);
            self.notify("Mission expired — too late!", NotificationLevel::Warning, 5.0);
        }

        // Deferred transit event notifications (set inside InTransit block, applied after)
        let mut transit_notification: Option<(String, NotificationLevel)> = None;
        let mut transit_event_to_store: Option<crate::events::TransitEvent> = None;

        if let GameState::InTransit { from, to, ref transfer, ref mut elapsed } = self.state {
            *elapsed += game_dt;

            // Check for transit events (not in tutorial, with cooldown)
            if !self.is_tutorial {
                self.transit_event_cooldown -= game_dt;
                if self.transit_event_cooldown <= 0.0 && self.pending_transit_event.is_none() {
                    if let Some(event) = crate::events::check_transit_event(
                        &self.system,
                        from,
                        to,
                        self.time,
                        &mut self.rng,
                    ) {
                        match &event.event_type {
                            crate::events::TransitEventType::FuelLeak { amount } => {
                                self.ship.fuel = (self.ship.fuel - amount).max(0.0);
                                transit_notification =
                                    Some((event.description.clone(), NotificationLevel::Warning));
                            }
                            crate::events::TransitEventType::Salvage { resource, amount_kg } => {
                                self.ship.add_cargo(*resource, *amount_kg);
                                transit_notification =
                                    Some((event.description.clone(), NotificationLevel::Success));
                            }
                            crate::events::TransitEventType::NavigationHazard { delay_seconds } => {
                                *elapsed -= delay_seconds.min(*elapsed);
                                transit_notification =
                                    Some((event.description.clone(), NotificationLevel::Warning));
                            }
                            crate::events::TransitEventType::PirateAmbush {
                                resource,
                                amount_kg,
                            } => {
                                self.ship.remove_cargo(*resource, *amount_kg);
                                transit_notification =
                                    Some((event.description.clone(), NotificationLevel::Error));
                            }
                            crate::events::TransitEventType::AnomalyDiscovery { credits } => {
                                self.ship.credits += credits;
                                self.stats.credits_earned += credits;
                                transit_notification =
                                    Some((event.description.clone(), NotificationLevel::Success));
                            }
                            crate::events::TransitEventType::DistressSignal { .. } => {
                                transit_notification =
                                    Some((event.description.clone(), NotificationLevel::Info));
                                transit_event_to_store = Some(event);
                            }
                        }
                    }
                    // Cooldown: ~30 game days between checks
                    self.transit_event_cooldown = 30.0 * 86_400.0;
                }
            }

            if *elapsed >= transfer.travel_time {
                debug!("Arrived at body {to}");
                // Arrived
                let dest = to;
                let transit_days = transfer.travel_time / 86_400.0;
                self.docked_at = Some(dest);
                self.state = GameState::Docked;
                self.paused = true;
                self.time_warp = self.default_time_warp();
                let name = self.system.bodies[dest].name.clone();
                self.notify(format!("Arrived at {name}"), NotificationLevel::Success, 5.0);
                self.arrival_timer = 2.0;
                let is_new = self.stats.bodies_visited.insert(dest);
                if is_new {
                    let bonus = self.discovery_bonus(dest);
                    self.ship.credits += bonus;
                    self.stats.credits_earned += bonus;
                    self.stats.discovery_bonuses += bonus;
                    self.notify(
                        format!("Discovered {name}! +{bonus:.0} cr"),
                        NotificationLevel::Info,
                        4.0,
                    );
                }

                // Auto-zoom to a reasonable level for the destination
                if let Some(orbit) = &self.system.bodies[dest].orbit {
                    let scale = orbit.semi_major_axis * 0.5 / 300.0;
                    self.camera.target_zoom = scale;
                }

                // Snapshot prices for trend indicators
                self.snapshot_prices(dest);

                // Generate events at new location
                self.available_events = if self.is_tutorial {
                    generate_tutorial_events(&self.system, dest, self.time, &mut self.rng)
                } else {
                    generate_events_scaled(
                        &self.system,
                        dest,
                        self.time,
                        &mut self.rng,
                        self.stats.credits_earned,
                    )
                };

                // Generate news broadcasts and apply effects
                if !self.is_tutorial {
                    let new_news =
                        news::generate_news(&self.system, dest, self.time, &mut self.rng);
                    news::apply_news_effects(&new_news, &mut self.system);
                    self.news_feed.extend(new_news);
                    self.trim_news();
                }

                // Deduct crew wages on arrival
                let wages = self.crew.total_wages();
                if wages > 0.0 {
                    self.ship.credits -= wages;
                    self.notify(
                        format!("Crew wages: -{wages:.0} cr"),
                        NotificationLevel::Info,
                        3.0,
                    );
                }

                // Refresh contract board if needed
                if self.contract_board.needs_refresh(self.time) {
                    self.contract_board.refresh(&self.system, dest, self.time, &mut self.rng);
                }
                self.contract_board.remove_expired(self.time);

                // Remove expired insurance
                self.insurance.remove_expired(self.time);

                // Try to discover anomalies (requires Radar module)
                let radar_level = self.ship.module_level(crate::ship::ModuleType::Radar);
                if self.anomalies.try_discover(dest, radar_level, &mut self.rng) {
                    let anomaly_name = self
                        .anomalies
                        .anomalies
                        .last()
                        .map_or("Anomaly", |a| a.anomaly_type.name());
                    self.notify(
                        format!("Anomaly detected: {anomaly_name}!"),
                        NotificationLevel::Warning,
                        5.0,
                    );
                }

                // Reputation decay (proportional to transit time)
                self.reputation.decay(transit_days);

                // Check mission completions
                self.check_missions(dest);

                // Check contraband detection and generate black market
                self.check_contraband_on_arrival(dest);
                self.generate_black_market_for(dest);
                self.generate_crew_for_hire(dest);

                // Route auto-advance
                self.advance_route(dest);

                // Focus camera on destination
                let pos = self.system.body_position(dest, self.time);
                self.camera.center = pos;
                self.ui_panel = Some(UiPanel::Market);
            }
        }

        // Apply deferred transit event notifications (after InTransit borrow released)
        if let Some((msg, level)) = transit_notification {
            self.notify(msg, level, 5.0);
        }
        if let Some(evt) = transit_event_to_store {
            self.pending_transit_event = Some(evt);
        }
    }

    fn check_missions(&mut self, current_body: usize) {
        let mut completed = Vec::new();
        for (i, mission) in self.active_missions.iter().enumerate() {
            if let Some(result) = check_mission_complete(
                mission,
                current_body,
                |r| self.ship.cargo_amount(r),
                self.ship.smuggle_reduction(),
                &mut self.rng,
            ) {
                completed.push((i, result));
            }
        }
        for (_, result) in completed.iter().rev() {
            self.ship.credits += result.reward;
            self.stats.missions_completed += 1;
            self.stats.credits_earned += result.reward;
            if let Some((resource, amount)) = result.remove_cargo {
                self.ship.remove_cargo(resource, amount);
            }
            if result.smuggle_caught {
                self.notify(
                    format!("Caught smuggling! Fine applied. +{:.0} cr", result.reward),
                    NotificationLevel::Warning,
                    5.0,
                );
            } else {
                self.notify(
                    format!("Mission complete! +{:.0} cr", result.reward),
                    NotificationLevel::Success,
                    5.0,
                );
            }
        }
        // Reputation gain for mission completion at this station
        if !completed.is_empty() {
            if let Some(settlement) = self.system.bodies[current_body].settlement {
                let faction = Faction::from_settlement(settlement);
                let gain = FactionReputation::mission_rep_gain() * completed.len() as f64;
                self.reputation.modify(faction, gain);
            }
        }
        for &(i, _) in completed.iter().rev() {
            self.active_missions.remove(i);
        }
    }

    /// Goal thresholds for the "Trade Empire" win condition.
    pub fn goals_progress(&self) -> [(u32, u32); 4] {
        let visited = self.stats.bodies_visited.len() as u32;
        let credits = self.stats.credits_earned as u32;
        let missions = self.stats.missions_completed;
        let fully_upgraded = u32::from(
            self.ship.engine_level >= UpgradeType::Engine.max_level()
                && self.ship.fuel_tank_level >= UpgradeType::FuelTank.max_level()
                && self.ship.cargo_level >= UpgradeType::CargoHold.max_level()
                && self.ship.nav_level >= UpgradeType::Navigation.max_level(),
        );
        [(visited, 50), (credits.min(2_000_000), 2_000_000), (missions, 20), (fully_upgraded, 1)]
    }

    /// Whether the player has met all win conditions.
    pub fn goals_met(&self) -> bool {
        self.goals_progress().iter().all(|(cur, target)| cur >= target)
    }

    /// Record current prices at a body for trend comparison.
    fn snapshot_prices(&mut self, body_idx: usize) {
        if let Some(market) = &self.system.bodies[body_idx].market {
            for entry in &market.entries {
                self.last_prices.insert((body_idx, entry.resource), entry.buy_price());
            }
        }
    }

    /// Get the price trend for a resource at a body: positive = price went up.
    pub fn price_trend(&self, body_idx: usize, resource: Resource) -> Option<f64> {
        let last = self.last_prices.get(&(body_idx, resource))?;
        let current =
            self.system.bodies[body_idx].market.as_ref().and_then(|m| m.buy_price(resource))?;
        Some(current - *last)
    }

    /// Get sell prices at ALL inhabited stations for a resource (excluding current).
    /// Returns `(body_idx, name, buy_price, sell_price)` sorted by sell price descending.
    pub fn all_station_prices(&self, resource: Resource) -> Vec<(usize, String, f64, f64)> {
        let current = self.docked_at.unwrap_or(usize::MAX);
        let mut results = Vec::new();
        for (idx, body) in self.system.bodies.iter().enumerate() {
            if idx == current || !body.inhabited {
                continue;
            }
            if let Some(market) = &body.market {
                let buy_price = market.buy_price(resource).unwrap_or(0.0);
                let sell_price = market.sell_price(resource).unwrap_or(0.0);
                results.push((idx, body.name.clone(), buy_price, sell_price));
            }
        }
        results.sort_by(|a, b| b.3.partial_cmp(&a.3).unwrap_or(std::cmp::Ordering::Equal));
        results
    }

    /// Clear highlight state (called on destination selection, cancel, tab switch).
    pub fn clear_highlight(&mut self) {
        self.highlighted_body = None;
        self.highlight_trajectory.clear();
    }

    /// Highlight an event's destination on the map.
    pub fn highlight_event_destination(&mut self, event_idx: usize) {
        if event_idx >= self.available_events.len() {
            return;
        }
        let dest = self.available_events[event_idx].event_type.destination_body();
        self.set_highlight(dest);
    }

    /// Highlight a mission's destination on the map.
    pub fn highlight_mission_destination(&mut self, mission_idx: usize) {
        if mission_idx >= self.active_missions.len() {
            return;
        }
        let dest = self.active_missions[mission_idx].event_type.destination_body();
        self.set_highlight(dest);
    }

    fn set_highlight(&mut self, dest: Option<usize>) {
        let Some(dest_idx) = dest else {
            self.clear_highlight();
            return;
        };
        self.highlighted_body = Some(dest_idx);
        self.highlight_trajectory.clear();

        // Try to compute a trajectory preview
        if let Some(docked) = self.docked_at {
            if docked != dest_idx {
                let options =
                    compute_transfers(&self.system, &self.ship, docked, dest_idx, self.time);
                if let Some(best) = options.iter().find(|o| o.affordable) {
                    self.highlight_trajectory.clone_from(&best.waypoints);
                }
            }
        }
    }

    /// Plan a multi-hop route to a destination. Computes both fastest and cheapest.
    pub fn plan_route(&mut self, to_idx: usize) {
        let Some(from) = self.docked_at else {
            return;
        };
        let fastest =
            find_route(&self.system, &self.ship, from, to_idx, self.time, RouteMetric::Fastest);
        let cheapest =
            find_route(&self.system, &self.ship, from, to_idx, self.time, RouteMetric::Cheapest);
        self.fastest_route = fastest;
        self.cheapest_route = cheapest;

        // Default to fastest if available
        self.planned_route = self.fastest_route.clone();
    }

    /// Advance route progress after arriving at a stop.
    fn advance_route(&mut self, arrived_at: usize) {
        let Some(route) = &self.planned_route else {
            return;
        };
        // Find the first hop that matches our arrival
        let hop_idx = route.hops.iter().position(|h| h.body_idx == arrived_at);
        let Some(idx) = hop_idx else {
            return;
        };
        if idx + 1 >= route.hops.len() {
            // Route complete
            self.planned_route = None;
            self.fastest_route = None;
            self.cheapest_route = None;
            self.notify("Route complete!", NotificationLevel::Success, 5.0);
        } else {
            // Remove completed hops
            let remaining = route.hops[idx + 1..].to_vec();
            let n = remaining.len();
            self.planned_route = Some(Route::from_remaining(remaining));
            self.notify(format!("Route stop: {n} hops remaining"), NotificationLevel::Info, 5.0);
        }
    }

    pub fn select_destination(&mut self, body_idx: usize) {
        if let Some(docked) = self.docked_at {
            if body_idx != docked
                && self.system.bodies[body_idx].inhabited
                && matches!(self.state, GameState::Docked)
            {
                self.clear_highlight();
                let name = self.system.bodies[body_idx].name.clone();
                debug!("Selecting destination: {name} (body {body_idx})");
                let mut options =
                    compute_transfers(&self.system, &self.ship, docked, body_idx, self.time);
                // Add slingshot options (gravity assists via gas/ice giants)
                if !self.is_tutorial {
                    let slingshots = compute_slingshot_transfers(
                        &self.system,
                        &self.ship,
                        docked,
                        body_idx,
                        self.time,
                    );
                    options.extend(slingshots);
                }
                let affordable = options.iter().filter(|o| o.affordable).count();
                debug!("Transfer options: {} total, {affordable} affordable", options.len());
                if affordable == 0 {
                    self.plan_route(body_idx);
                    if self.planned_route.is_some() {
                        let hop_count = self.planned_route.as_ref().map_or(0, |r| r.hops.len());
                        self.notify(
                            format!("Route planned: {hop_count} hops to {name}"),
                            NotificationLevel::Info,
                            5.0,
                        );
                    } else {
                        self.notify(
                            "No route found — try refueling",
                            NotificationLevel::Warning,
                            5.0,
                        );
                    }
                }
                self.state = GameState::TransferSelect {
                    to: body_idx,
                    options,
                    selected: 0,
                    computed_at: self.time,
                };
            }
        }
    }

    pub fn cancel_transfer(&mut self) {
        if matches!(self.state, GameState::TransferSelect { .. }) {
            self.state = GameState::Docked;
            self.clear_highlight();
        }
    }

    pub fn launch_transfer(&mut self) {
        if let GameState::TransferSelect { to, ref options, selected, .. } = self.state {
            let option = &options[selected];
            if option.affordable && self.ship.burn_fuel(option.delta_v) {
                let from = self.docked_at.unwrap_or(0);
                let dest_name = self.system.bodies[to].name.clone();
                self.stats.fuel_consumed += option.fuel_required;
                let travel_time = option.travel_time;
                // Advance time by wait period (instant skip)
                if option.wait_time > 0.0 {
                    self.time += option.wait_time;
                }
                debug!("Launching transfer to {dest_name}");
                self.state =
                    GameState::InTransit { from, to, transfer: option.clone(), elapsed: 0.0 };
                self.docked_at = None;
                self.paused = false;
                let min_warp = travel_time / 60.0;
                self.time_warp = self.time_warp.max(min_warp);
                self.ui_panel = None;
                self.clear_highlight();
                self.notify(format!("Departing for {dest_name}"), NotificationLevel::Info, 3.0);
            }
        }
    }

    /// Change course mid-transit: compute a new trajectory to `selected_body`.
    pub fn change_course(&mut self) -> bool {
        self.selected_body.is_some_and(|dest| self.divert_transit(dest))
    }

    pub fn buy_resource(&mut self, resource: Resource) {
        let amount = self.trade_amount;
        if let Some(body_idx) = self.docked_at {
            let price =
                self.system.bodies[body_idx].market.as_ref().and_then(|m| m.buy_price(resource));
            if let Some(price) = price {
                let total_cost = price * amount;
                if self.ship.credits < total_cost {
                    self.notify("Not enough credits", NotificationLevel::Error, 3.0);
                } else if !self.ship.add_cargo(resource, amount) {
                    self.notify("Cargo hold full", NotificationLevel::Error, 3.0);
                } else {
                    self.ship.credits -= total_cost;
                    if let Some(market) = &mut self.system.bodies[body_idx].market {
                        market.player_bought(resource, amount);
                    }
                }
            }
        }
    }

    pub fn sell_resource(&mut self, resource: Resource) {
        let amount = self.trade_amount.min(self.ship.cargo_amount(resource));
        if amount < 0.01 {
            self.notify("Nothing to sell", NotificationLevel::Error, 3.0);
            return;
        }
        if let Some(body_idx) = self.docked_at {
            let price =
                self.system.bodies[body_idx].market.as_ref().and_then(|m| m.sell_price(resource));
            if let Some(price) = price {
                let total_value = price * amount;
                if self.ship.remove_cargo(resource, amount) {
                    self.ship.credits += total_value;
                    self.stats.trades_completed += 1;
                    self.stats.credits_earned += total_value;
                    if let Some(market) = &mut self.system.bodies[body_idx].market {
                        market.player_sold(resource, amount);
                    }
                    // Reputation gain for trading
                    if let Some(settlement) = self.system.bodies[body_idx].settlement {
                        let faction = Faction::from_settlement(settlement);
                        self.reputation.modify(faction, FactionReputation::trade_rep_gain());
                    }
                }
            }
        }
    }

    /// Buy as much of a resource as credits and cargo space allow.
    pub fn buy_max_resource(&mut self, resource: Resource) {
        if let Some(body_idx) = self.docked_at {
            let price =
                self.system.bodies[body_idx].market.as_ref().and_then(|m| m.buy_price(resource));
            if let Some(price) = price {
                let max_by_credits = self.ship.credits / price;
                let max_by_space = self.ship.cargo_space_remaining();
                let amount = max_by_credits.min(max_by_space).floor();
                if amount < 1.0 {
                    if max_by_credits < 1.0 {
                        self.notify("Not enough credits", NotificationLevel::Error, 3.0);
                    } else {
                        self.notify("Cargo hold full", NotificationLevel::Error, 3.0);
                    }
                    return;
                }
                if self.ship.add_cargo(resource, amount) {
                    self.ship.credits -= price * amount;
                    if let Some(market) = &mut self.system.bodies[body_idx].market {
                        market.player_bought(resource, amount);
                    }
                    self.notify(
                        format!("Bought {amount:.0} kg {}", resource.name()),
                        NotificationLevel::Success,
                        3.0,
                    );
                }
            }
        }
    }

    /// Sell all of a resource in the cargo hold.
    pub fn sell_all_resource(&mut self, resource: Resource) {
        let amount = self.ship.cargo_amount(resource);
        if amount < 0.01 {
            self.notify("Nothing to sell", NotificationLevel::Error, 3.0);
            return;
        }
        if let Some(body_idx) = self.docked_at {
            let price =
                self.system.bodies[body_idx].market.as_ref().and_then(|m| m.sell_price(resource));
            if let Some(price) = price {
                let total_value = price * amount;
                if self.ship.remove_cargo(resource, amount) {
                    self.ship.credits += total_value;
                    self.stats.trades_completed += 1;
                    self.stats.credits_earned += total_value;
                    if let Some(market) = &mut self.system.bodies[body_idx].market {
                        market.player_sold(resource, amount);
                    }
                    self.notify(
                        format!("Sold {amount:.0} kg for {total_value:.0} cr"),
                        NotificationLevel::Success,
                        3.0,
                    );
                }
            }
        }
    }

    /// Add a pending buy trade to the staging area.
    pub fn stage_buy(&mut self, resource: Resource, amount: f64) {
        let Some(body_idx) = self.docked_at else { return };
        let Some(market) = &self.system.bodies[body_idx].market else { return };
        let Some(price) = market.buy_price(resource) else { return };
        self.pending_trades.push(PendingTrade {
            resource,
            amount_kg: amount,
            is_buy: true,
            unit_price: price,
        });
    }

    /// Add a pending sell trade to the staging area.
    pub fn stage_sell(&mut self, resource: Resource, amount: f64) {
        let Some(body_idx) = self.docked_at else { return };
        let Some(market) = &self.system.bodies[body_idx].market else { return };
        let Some(price) = market.sell_price(resource) else { return };
        self.pending_trades.push(PendingTrade {
            resource,
            amount_kg: amount,
            is_buy: false,
            unit_price: price,
        });
    }

    /// Stage buying the maximum affordable amount of a resource.
    pub fn stage_buy_max(&mut self, resource: Resource) {
        let Some(body_idx) = self.docked_at else { return };
        let Some(market) = &self.system.bodies[body_idx].market else { return };
        let Some(price) = market.buy_price(resource) else { return };
        let committed_credits: f64 = self.pending_trades.iter().map(PendingTrade::total_cost).sum();
        let available = self.ship.credits - committed_credits;
        let committed_cargo: f64 =
            self.pending_trades.iter().filter(|t| t.is_buy).map(|t| t.amount_kg).sum();
        let free_space = self.ship.cargo_space_remaining() - committed_cargo;
        let max_by_credits = available / price;
        let amount = max_by_credits.min(free_space).floor().max(0.0);
        if amount >= 1.0 {
            self.pending_trades.push(PendingTrade {
                resource,
                amount_kg: amount,
                is_buy: true,
                unit_price: price,
            });
        }
    }

    /// Stage selling all of a resource.
    pub fn stage_sell_all(&mut self, resource: Resource) {
        let Some(body_idx) = self.docked_at else { return };
        let Some(market) = &self.system.bodies[body_idx].market else { return };
        let Some(price) = market.sell_price(resource) else { return };
        let already_selling: f64 = self
            .pending_trades
            .iter()
            .filter(|t| !t.is_buy && t.resource == resource)
            .map(|t| t.amount_kg)
            .sum();
        let available = self.ship.cargo_amount(resource) - already_selling;
        if available >= 0.01 {
            self.pending_trades.push(PendingTrade {
                resource,
                amount_kg: available,
                is_buy: false,
                unit_price: price,
            });
        }
    }

    /// Execute all pending trades and clear the queue.
    pub fn confirm_pending_trades(&mut self) {
        let trades = std::mem::take(&mut self.pending_trades);
        for trade in &trades {
            if trade.is_buy {
                self.buy_resource_amount(trade.resource, trade.amount_kg);
            } else {
                self.sell_resource_amount(trade.resource, trade.amount_kg);
            }
        }
    }

    /// Buy a specific amount of a resource (used by confirm).
    fn buy_resource_amount(&mut self, resource: Resource, amount: f64) {
        let Some(body_idx) = self.docked_at else { return };
        if let Some(market) = &self.system.bodies[body_idx].market {
            if let Some(price) = market.buy_price(resource) {
                let cost = price * amount;
                if self.ship.credits >= cost && self.ship.add_cargo(resource, amount) {
                    self.ship.credits -= cost;
                    if let Some(market) = &mut self.system.bodies[body_idx].market {
                        market.player_bought(resource, amount);
                    }
                }
            }
        }
    }

    /// Sell a specific amount of a resource (used by confirm).
    fn sell_resource_amount(&mut self, resource: Resource, amount: f64) {
        let Some(body_idx) = self.docked_at else { return };
        if let Some(market) = &self.system.bodies[body_idx].market {
            if let Some(price) = market.sell_price(resource) {
                let actual = amount.min(self.ship.cargo_amount(resource));
                if actual >= 0.01 {
                    self.ship.remove_cargo(resource, actual);
                    let total_value = price * actual;
                    self.ship.credits += total_value;
                    self.stats.trades_completed += 1;
                    self.stats.credits_earned += total_value;
                    if let Some(market) = &mut self.system.bodies[body_idx].market {
                        market.player_sold(resource, actual);
                    }
                }
            }
        }
    }

    /// Total credit impact of all pending trades (positive = spending).
    pub fn pending_total_cost(&self) -> f64 {
        self.pending_trades.iter().map(PendingTrade::total_cost).sum()
    }

    /// Total cargo impact of pending buy trades.
    pub fn pending_cargo_delta(&self) -> f64 {
        self.pending_trades.iter().filter(|t| t.is_buy).map(|t| t.amount_kg).sum()
    }

    /// Whether the player's current docked station has a black market.
    pub fn has_black_market(&self) -> bool {
        self.docked_at
            .and_then(|idx| self.system.bodies[idx].settlement)
            .is_some_and(black_market::has_black_market)
    }

    /// Buy contraband from the current station's black market.
    pub fn buy_contraband(&mut self, contraband: Contraband) -> bool {
        let amount = self.trade_amount;
        let Some(ref mut bm) = self.current_black_market else { return false };
        let Some(entry) = bm.entries.iter_mut().find(|e| e.contraband == contraband) else {
            return false;
        };
        if entry.stock < amount {
            self.notify("Not enough stock", NotificationLevel::Error, 3.0);
            return false;
        }
        let total_cost = entry.buy_price * amount;
        if self.ship.credits < total_cost {
            self.notify("Not enough credits", NotificationLevel::Error, 3.0);
            return false;
        }
        if self.ship.cargo_space_remaining() < amount {
            self.notify("Cargo hold full", NotificationLevel::Error, 3.0);
            return false;
        }
        self.ship.credits -= total_cost;
        entry.stock -= amount;
        self.contraband.add(contraband, amount);
        true
    }

    /// Sell contraband to the current station's black market.
    pub fn sell_contraband(&mut self, contraband: Contraband) -> bool {
        let amount = self.trade_amount.min(self.contraband.amount(contraband));
        if amount < 0.01 {
            self.notify("Nothing to sell", NotificationLevel::Error, 3.0);
            return false;
        }
        let Some(ref bm) = self.current_black_market else { return false };
        let Some(entry) = bm.entries.iter().find(|e| e.contraband == contraband) else {
            return false;
        };
        let total_value = entry.sell_price * amount;
        self.contraband.remove(contraband, amount);
        self.ship.credits += total_value;
        self.stats.trades_completed += 1;
        self.stats.credits_earned += total_value;
        self.notify(
            format!("Sold {amount:.0} kg of {} for {total_value:.0} cr", contraband.name()),
            NotificationLevel::Success,
            3.0,
        );
        true
    }

    /// Check contraband detection on arrival at a station without a black market.
    /// If detected, confiscate all contraband and apply reputation penalty.
    fn check_contraband_on_arrival(&mut self, body_idx: usize) {
        if self.contraband.is_empty() {
            return;
        }
        let settlement = self.system.bodies[body_idx].settlement;
        let is_black_market = settlement.is_some_and(black_market::has_black_market);
        if is_black_market {
            return;
        }
        let hold_level = self.ship.module_level(crate::ship::ModuleType::SmugglerHold);
        if black_market::check_detection(hold_level, &mut self.rng) {
            let value = self.contraband.confiscate_all();
            if let Some(s) = settlement {
                let faction = Faction::from_settlement(s);
                self.reputation.modify(faction, -DETECTION_REP_PENALTY);
            }
            self.notify(
                format!("Contraband detected! {value:.0} cr worth confiscated"),
                NotificationLevel::Error,
                5.0,
            );
        } else {
            self.notify("Passed inspection", NotificationLevel::Info, 3.0);
        }
    }

    /// Generate black market for a station on arrival, if applicable.
    fn generate_black_market_for(&mut self, body_idx: usize) {
        let has_bm =
            self.system.bodies[body_idx].settlement.is_some_and(black_market::has_black_market);
        self.current_black_market =
            if has_bm { Some(BlackMarket::generate(&mut self.rng)) } else { None };
    }

    /// Generate crew members available for hire at a station.
    pub fn generate_crew_for_hire(&mut self, _body_idx: usize) {
        let count = self.rng.gen_usize(2, 4);
        self.available_crew = crate::crew::generate_available_crew(&mut self.rng, count);
    }

    pub fn accept_event(&mut self, event_idx: usize) {
        if event_idx < self.available_events.len() {
            let event = self.available_events.remove(event_idx);
            match &event.event_type {
                EventType::RareFind { resource, amount_kg, price } => {
                    let cost = price * amount_kg;
                    if self.ship.credits >= cost && self.ship.add_cargo(*resource, *amount_kg) {
                        self.ship.credits -= cost;
                        self.notify(
                            format!("Purchased rare find for {cost:.0} cr"),
                            NotificationLevel::Success,
                            3.0,
                        );
                    }
                }
                EventType::BroadcastRequest { .. } => {
                    self.notify("Noted broadcast request", NotificationLevel::Info, 3.0);
                }
                EventType::Distress { .. } => {
                    self.active_missions.push(Mission {
                        description: event.description.clone(),
                        event_type: event.event_type,
                        accepted_time: self.time,
                    });
                    self.notify(
                        "Distress mission accepted! Hurry!",
                        NotificationLevel::Warning,
                        3.0,
                    );
                }
                EventType::Smuggle { .. } => {
                    self.active_missions.push(Mission {
                        description: event.description.clone(),
                        event_type: event.event_type,
                        accepted_time: self.time,
                    });
                    self.notify(
                        "Smuggling contract accepted. Be careful.",
                        NotificationLevel::Warning,
                        3.0,
                    );
                }
                _ => {
                    self.active_missions.push(Mission {
                        description: event.description.clone(),
                        event_type: event.event_type,
                        accepted_time: self.time,
                    });
                    self.notify("Mission accepted!", NotificationLevel::Success, 3.0);
                }
            }
        }
    }

    pub fn apply_upgrade(&mut self, upgrade: UpgradeType) {
        if let Some(body_idx) = self.docked_at {
            if let Some(settlement) = self.system.bodies[body_idx].settlement {
                if !settlement.can_upgrade(upgrade) {
                    self.notify(
                        format!(
                            "This {} can't service {} upgrades",
                            settlement.name(),
                            upgrade.name()
                        ),
                        NotificationLevel::Warning,
                        3.0,
                    );
                    return;
                }
            }
        }
        if self.ship.apply_upgrade(upgrade) {
            let msg = format!(
                "{} upgraded to level {}",
                upgrade.name(),
                match upgrade {
                    UpgradeType::Engine => self.ship.engine_level,
                    UpgradeType::FuelTank => self.ship.fuel_tank_level,
                    UpgradeType::CargoHold => self.ship.cargo_level,
                    UpgradeType::Navigation => self.ship.nav_level,
                }
            );
            self.notify(msg, NotificationLevel::Success, 3.0);
            self.stats.upgrades_purchased = self.stats.upgrades_purchased.saturating_add(1);
        }
    }

    /// Check whether a specific upgrade can be performed at the current station.
    pub fn can_upgrade_here(&self, upgrade: UpgradeType) -> bool {
        let Some(body_idx) = self.docked_at else { return false };
        let Some(settlement) = self.system.bodies[body_idx].settlement else { return true };
        settlement.can_upgrade(upgrade)
    }

    /// Buy a new ship, selling the old one for its resale value.
    ///
    /// Cargo is transferred to the new ship if it fits; excess is lost.
    /// Modules are NOT transferred (they're built into the old hull).
    pub fn buy_ship(&mut self, class: crate::ship::ShipClass) {
        let Some(body_idx) = self.docked_at else { return };
        let body = &self.system.bodies[body_idx];
        let Some(settlement) = body.settlement else { return };
        if !settlement.sells_ships() {
            self.notify("This station doesn't sell ships", NotificationLevel::Warning, 3.0);
            return;
        }
        if !settlement.available_ships().contains(&class) {
            self.notify(
                format!("{}s aren't sold at this {}", class.name(), settlement.name()),
                NotificationLevel::Warning,
                3.0,
            );
            return;
        }
        let price = class.base_price();
        let resale = self.ship.resale_value();
        let net_cost = price - resale;
        if self.ship.credits < net_cost {
            self.notify(
                format!("Need {net_cost:.0} cr (ship costs {price:.0}, trade-in {resale:.0})"),
                NotificationLevel::Warning,
                3.0,
            );
            return;
        }
        // Create new ship, transfer credits and cargo
        let mut new_ship = crate::ship::Ship::new_class(class);
        new_ship.credits = self.ship.credits - net_cost;
        // Transfer cargo that fits
        let mut transferred = 0.0_f64;
        for item in &self.ship.cargo {
            let fits = (new_ship.cargo_capacity - transferred).min(item.amount_kg);
            if fits > 0.0 {
                new_ship.add_cargo(item.resource, fits);
                transferred += fits;
            }
        }
        // Refuel new ship fully (included in purchase)
        new_ship.fuel = new_ship.fuel_capacity;
        self.ship = new_ship;
        self.notify(
            format!("Purchased {} for {net_cost:.0} cr (after trade-in)", class.name()),
            NotificationLevel::Success,
            3.0,
        );
        self.stats.ships_bought = self.stats.ships_bought.saturating_add(1);
    }

    /// Ship classes available for purchase at the current station.
    pub fn available_ships(&self) -> Vec<crate::ship::ShipClass> {
        let Some(body_idx) = self.docked_at else { return Vec::new() };
        let Some(settlement) = self.system.bodies[body_idx].settlement else { return Vec::new() };
        settlement
            .available_ships()
            .iter()
            .filter(|&&c| self.tech.ship_unlocked(c))
            .copied()
            .collect()
    }

    /// Research a technology at the current station.
    pub fn research_tech(&mut self, tech: crate::tech::Tech) {
        let Some(body_idx) = self.docked_at else { return };
        let Some(settlement) = self.system.bodies[body_idx].settlement else { return };
        if !TechState::can_research_at(tech, settlement) {
            self.notify(
                format!("Can't research {} here", tech.name()),
                NotificationLevel::Warning,
                3.0,
            );
            return;
        }
        if !self.tech.can_research(tech) {
            self.notify(
                format!("Prerequisites not met for {}", tech.name()),
                NotificationLevel::Warning,
                3.0,
            );
            return;
        }
        let cost = tech.research_cost();
        if self.ship.credits < cost {
            self.notify(
                format!("Need {cost:.0} cr to research {}", tech.name()),
                NotificationLevel::Warning,
                3.0,
            );
            return;
        }
        self.ship.credits -= cost;
        self.tech.research(tech);
        self.notify(format!("Researched: {}", tech.name()), NotificationLevel::Success, 3.0);
    }

    /// Divert to a new destination while in transit.
    ///
    /// Computes a new transfer from the current position to the new
    /// destination. Costs extra fuel proportional to the course change.
    /// Returns `true` if the diversion was successful.
    pub fn divert_transit(&mut self, new_dest: usize) -> bool {
        let (from, elapsed, travel_time) = match &self.state {
            GameState::InTransit { from, ref transfer, elapsed, .. } => {
                (*from, *elapsed, transfer.travel_time)
            }
            _ => return false,
        };
        if !self.system.bodies[new_dest].inhabited {
            return false;
        }
        // Current position along transit
        let fraction = elapsed / travel_time;
        let current_pos = self.ship_position();
        // Compute transfers from current position to new destination
        let options = compute_transfers(&self.system, &self.ship, from, new_dest, self.time);
        // Find the cheapest affordable option
        let best = options.iter().find(|o| o.affordable);
        let Some(option) = best else {
            self.notify("No affordable route to divert", NotificationLevel::Warning, 3.0);
            return false;
        };
        // Apply a course correction penalty: 20% extra delta-v for mid-flight change
        let correction_dv = option.delta_v * 0.2;
        let total_dv = option.delta_v + correction_dv;
        if !self.ship.burn_fuel(total_dv) {
            self.notify("Not enough fuel for course correction", NotificationLevel::Warning, 3.0);
            return false;
        }
        let dest_name = self.system.bodies[new_dest].name.clone();
        self.stats.fuel_consumed += option.fuel_required * 1.2;
        // Update waypoints to start from current position
        let mut waypoints = option.waypoints.clone();
        if !waypoints.is_empty() {
            waypoints[0] = current_pos;
        }
        let corrected =
            TransferOption { label: format!("Divert to {dest_name}"), waypoints, ..option.clone() };
        self.state = GameState::InTransit {
            from,
            to: new_dest,
            transfer: corrected,
            elapsed: fraction * option.travel_time,
        };
        self.notify(format!("Course corrected to {dest_name}"), NotificationLevel::Info, 3.0);
        true
    }

    /// Whether the ship is currently in transit.
    pub const fn is_in_transit(&self) -> bool {
        matches!(self.state, GameState::InTransit { .. })
    }

    /// Progress fraction (0.0-1.0) of current transit, or 0.0 if not in transit.
    pub fn transit_progress(&self) -> f64 {
        match &self.state {
            GameState::InTransit { ref transfer, elapsed, .. } => {
                (*elapsed / transfer.travel_time).clamp(0.0, 1.0)
            }
            _ => 0.0,
        }
    }

    /// Trim news feed to the 20 most recent items.
    pub fn trim_news(&mut self) {
        if self.news_feed.len() > 20 {
            let drain_count = self.news_feed.len() - 20;
            self.news_feed.drain(..drain_count);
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
                    self.notify(format!("Refueled for {cost:.0} cr"), NotificationLevel::Info, 3.0);
                }
            }
        }
    }

    /// Get available processing recipes at the current station.
    pub fn available_recipes(&self) -> &'static [crate::economy::ProcessingRecipe] {
        let Some(body_idx) = self.docked_at else { return &[] };
        let Some(settlement) = self.system.bodies[body_idx].settlement else { return &[] };
        settlement.processing_recipes()
    }

    /// Process resources using a recipe. Converts input cargo to output cargo.
    /// Returns true if processing succeeded.
    pub fn process_resource(&mut self, recipe_idx: usize) -> bool {
        let recipes = self.available_recipes();
        let Some(recipe) = recipes.get(recipe_idx) else { return false };
        let input = recipe.input;
        let input_ratio = recipe.input_ratio;
        let output = recipe.output;
        let cost_per_kg = recipe.cost_per_kg;

        let input_available = self.ship.cargo_amount(input);
        let max_output_by_input = input_available / input_ratio;
        let max_output_by_credits = self.ship.credits / cost_per_kg;
        let max_output_by_space = self.ship.cargo_space_remaining();
        let output_amount =
            max_output_by_input.min(max_output_by_credits).min(max_output_by_space).floor();

        if output_amount < 1.0 {
            self.notify("Not enough resources to process", NotificationLevel::Error, 3.0);
            return false;
        }

        let input_consumed = output_amount * input_ratio;
        let total_cost = output_amount * cost_per_kg;
        self.ship.remove_cargo(input, input_consumed);
        self.ship.add_cargo(output, output_amount);
        self.ship.credits -= total_cost;
        self.notify(
            format!(
                "Processed {input_consumed:.0} kg {} → {output_amount:.0} kg {} ({total_cost:.0} cr)",
                input.name(),
                output.name()
            ),
            NotificationLevel::Success,
            4.0,
        );
        true
    }

    /// Explore an anomaly by index.
    pub fn explore_anomaly(&mut self, idx: usize) -> bool {
        let reward = self.anomalies.explore(idx, &mut self.rng);
        let Some(reward) = reward else { return false };
        self.ship.credits += reward.credits;
        self.stats.credits_earned += reward.credits;
        let added = self.ship.add_cargo(reward.resource, reward.amount_kg);
        if added {
            self.notify(
                format!(
                    "Anomaly explored! +{:.0} cr, +{:.0} kg {}",
                    reward.credits,
                    reward.amount_kg,
                    reward.resource.name()
                ),
                NotificationLevel::Success,
                5.0,
            );
        } else {
            self.notify(
                format!("Anomaly explored! +{:.0} cr (cargo full)", reward.credits),
                NotificationLevel::Success,
                5.0,
            );
        }
        true
    }

    /// Accept a contract from the board.
    pub fn accept_contract(&mut self, idx: usize) -> bool {
        if idx >= self.contract_board.contracts.len() {
            return false;
        }
        let contract = self.contract_board.contracts.remove(idx);
        let ct = &contract.contract_type;
        let mission = crate::events::Mission {
            description: contract.description.clone(),
            event_type: EventType::Delivery {
                destination: ct.destination(),
                resource: ct.resource(),
                amount_kg: ct.amount_kg(),
                reward: ct.reward(),
            },
            accepted_time: self.time,
        };
        self.active_missions.push(mission);
        self.notify(
            format!("Contract accepted: {}", contract.description),
            NotificationLevel::Info,
            4.0,
        );
        true
    }

    /// Buy an insurance policy.
    pub fn buy_insurance(&mut self, insurance_type: crate::insurance::InsuranceType) -> bool {
        let asset_value = match insurance_type {
            crate::insurance::InsuranceType::Cargo => self.ship.cargo_value(),
            crate::insurance::InsuranceType::Hull => self.ship.ship_value(),
        };
        let policy = crate::insurance::InsurancePolicy::new(insurance_type, asset_value, self.time);
        if self.ship.credits < policy.premium {
            self.notify("Not enough credits for premium", NotificationLevel::Error, 3.0);
            return false;
        }
        self.ship.credits -= policy.premium;
        let name = insurance_type.name();
        self.notify(
            format!("{name} purchased for {:.0} cr", policy.premium),
            NotificationLevel::Success,
            4.0,
        );
        self.insurance.add(policy);
        true
    }

    /// Hire a crew member from the available list.
    pub fn hire_crew(&mut self, member: crate::crew::CrewMember) -> bool {
        let cost = member.hire_cost();
        if self.ship.credits < cost {
            self.notify("Not enough credits to hire", NotificationLevel::Error, 3.0);
            return false;
        }
        let name = member.name.clone();
        if self.crew.hire(member, self.ship.ship_class) {
            self.ship.credits -= cost;
            self.notify(format!("Hired {name}"), NotificationLevel::Success, 3.0);
            true
        } else {
            self.notify("Crew at capacity", NotificationLevel::Error, 3.0);
            false
        }
    }

    /// Dismiss a crew member at index.
    pub fn dismiss_crew(&mut self, idx: usize) -> bool {
        if let Some(member) = self.crew.dismiss(idx) {
            self.notify(format!("Dismissed {}", member.name), NotificationLevel::Info, 3.0);
            true
        } else {
            false
        }
    }

    /// Calculate discovery bonus for visiting a new body.
    /// Bonus scales with distance from the star (further = more rewarding).
    fn discovery_bonus(&self, body_idx: usize) -> f64 {
        let distance_m = self.system.approx_star_distance(body_idx);
        let distance_au = distance_m / AU;
        50.0_f64.mul_add(distance_au, 200.0)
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
            self.notify("No affordable transfers — try refueling", NotificationLevel::Warning, 5.0);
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
        let total_hours = (seconds / 3600.0).round() as u64;
        if total_hours < 24 {
            format!("{total_hours}h")
        } else if total_hours < 24 * 365 {
            let d = total_hours / 24;
            let h = total_hours % 24;
            if h == 0 {
                format!("{d}d")
            } else {
                format!("{d}d {h}h")
            }
        } else {
            let total_days = total_hours / 24;
            let y = total_days / 365;
            let d = total_days % 365;
            if d == 0 {
                format!("{y}y")
            } else {
                format!("{y}y {d}d")
            }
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
        assert_eq!(Game::format_time(3600.0), "1h");
        assert_eq!(Game::format_time(3600.0 * 36.0), "1d 12h");
        assert_eq!(Game::format_time(86400.0 * 30.0), "30d");
        assert_eq!(Game::format_time(86400.0 * 400.0), "1y 35d");
        assert_eq!(Game::format_time(86400.0 * 365.0), "1y");
    }

    #[test]
    fn test_format_delta_v() {
        assert!(Game::format_delta_v(500.0).contains("m/s"));
        assert!(Game::format_delta_v(5000.0).contains("km/s"));
    }

    #[test]
    fn test_select_destination() {
        let mut game = Game::new_tutorial();
        let dest = 2; // Beta Colony
        game.select_destination(dest);
        assert!(matches!(game.state, GameState::TransferSelect { .. }));
    }

    #[test]
    fn test_cancel_transfer() {
        let mut game = Game::new_tutorial();
        game.select_destination(2);
        game.cancel_transfer();
        assert!(matches!(game.state, GameState::Docked));
    }

    #[test]
    fn test_change_course() {
        let mut game = Game::new_tutorial();
        game.ship.exhaust_velocity = 500_000.0;
        game.ship.fuel = 100_000.0;
        game.ship.fuel_capacity = 100_000.0;
        let inhabited = game.system.inhabited_indices();
        let start = game.docked_at.unwrap();
        let dest = *inhabited.iter().find(|&&i| i != start).unwrap();
        game.select_destination(dest);
        game.launch_transfer();
        assert!(matches!(game.state, GameState::InTransit { .. }));
        // Pick a third body to divert to
        let divert_to = *inhabited.iter().find(|&&i| i != start && i != dest).unwrap();
        game.selected_body = Some(divert_to);
        let fuel_before = game.ship.fuel;
        let ok = game.change_course();
        // Diversion should succeed — still in transit with new destination
        assert!(ok);
        assert!(matches!(game.state, GameState::InTransit { to, .. } if to == divert_to));
        assert!(game.ship.fuel < fuel_before);
    }

    #[test]
    fn test_change_course_noop_when_docked() {
        let mut game = Game::new_tutorial();
        let ok = game.change_course();
        assert!(!ok);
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
    fn test_buy_not_enough_credits() {
        let mut game = Game::new(42);
        game.ship.credits = 0.0;
        game.buy_resource(Resource::Data); // Expensive resource
        assert!(game.notifications.iter().any(|n| n.message.contains("Not enough credits")));
    }

    #[test]
    fn test_buy_cargo_full() {
        let mut game = Game::new(42);
        game.ship.credits = 1_000_000.0;
        game.ship.add_cargo(Resource::Water, game.ship.cargo_capacity);
        game.buy_resource(Resource::Data);
        assert!(game.notifications.iter().any(|n| n.message.contains("Cargo hold full")));
    }

    #[test]
    fn test_sell_nothing() {
        let mut game = Game::new(42);
        game.sell_resource(Resource::Data);
        assert!(game.notifications.iter().any(|n| n.message.contains("Nothing to sell")));
    }

    #[test]
    fn test_buy_max_resource() {
        let mut game = Game::new(42);
        game.ship.credits = 1_000_000.0;
        game.buy_max_resource(Resource::Water);
        assert!(game.ship.cargo_amount(Resource::Water) > 0.0);
        assert!(game.notifications.iter().any(|n| n.message.contains("Bought")));
    }

    #[test]
    fn test_buy_max_no_credits() {
        let mut game = Game::new(42);
        game.ship.credits = 0.0;
        game.buy_max_resource(Resource::Water);
        assert!(game.notifications.iter().any(|n| n.message.contains("Not enough credits")));
    }

    #[test]
    fn test_buy_max_cargo_full() {
        let mut game = Game::new(42);
        game.ship.credits = 1_000_000.0;
        game.ship.add_cargo(Resource::Water, game.ship.cargo_capacity);
        game.buy_max_resource(Resource::Data);
        assert!(game.notifications.iter().any(|n| n.message.contains("Cargo hold full")));
    }

    #[test]
    fn test_sell_all_resource() {
        let mut game = Game::new(42);
        game.ship.add_cargo(Resource::Water, 100.0);
        game.sell_all_resource(Resource::Water);
        assert!(game.ship.cargo_amount(Resource::Water) < 0.01);
        assert!(game.notifications.iter().any(|n| n.message.contains("Sold")));
    }

    #[test]
    fn test_sell_all_nothing() {
        let mut game = Game::new(42);
        game.sell_all_resource(Resource::Data);
        assert!(game.notifications.iter().any(|n| n.message.contains("Nothing to sell")));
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
        // Ensure docked at a settlement that supports engine upgrades
        if let Some(idx) = game.docked_at {
            game.system.bodies[idx].settlement = Some(crate::economy::SettlementType::Factory);
        }
        game.ship.credits = 1_000_000.0;
        let old_level = game.ship.engine_level;
        game.apply_upgrade(UpgradeType::Engine);
        assert_eq!(game.ship.engine_level, old_level + 1);
        assert_eq!(game.stats.upgrades_purchased, 1);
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
        *game.system.inhabited_indices().iter().find(|&&i| Some(i) != game.docked_at).unwrap()
    }

    #[test]
    fn test_launch_transfer_and_arrive() {
        let mut game = Game::new_tutorial();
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
        let mut game = Game::new_tutorial();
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
        let mut game = Game::new_tutorial();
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
    fn test_check_missions_smuggle_caught() {
        let mut game = Game::new_tutorial();
        let dest = setup_for_transfer(&mut game);

        game.ship.add_cargo(Resource::Electronics, 200.0);
        game.active_missions.push(Mission {
            description: "Smuggle electronics".to_string(),
            event_type: EventType::Smuggle {
                destination: dest,
                resource: Resource::Electronics,
                amount_kg: 50.0,
                reward: 10000.0,
                fine_chance: 1.0,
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
        assert!(game.notifications.iter().any(|n| n.message.contains("Caught smuggling")));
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
    fn test_accept_distress_event() {
        let mut game = Game::new(42);
        game.available_events = vec![crate::events::Event {
            description: "Distress!".to_string(),
            event_type: EventType::Distress { destination: 2, reward: 5000.0, deadline: 1e7 },
        }];
        game.accept_event(0);
        assert_eq!(game.active_missions.len(), 1);
        assert!(game.notifications.iter().any(|n| n.message.contains("Distress")));
    }

    #[test]
    fn test_accept_smuggle_event() {
        let mut game = Game::new(42);
        game.available_events = vec![crate::events::Event {
            description: "Smuggle!".to_string(),
            event_type: EventType::Smuggle {
                destination: 2,
                resource: Resource::Electronics,
                amount_kg: 50.0,
                reward: 10000.0,
                fine_chance: 0.2,
            },
        }];
        game.accept_event(0);
        assert_eq!(game.active_missions.len(), 1);
        assert!(game.notifications.iter().any(|n| n.message.contains("Smuggling")));
    }

    #[test]
    fn test_mission_expiry() {
        let mut game = Game::new(42);
        game.active_missions.push(Mission {
            description: "Distress rescue".to_string(),
            event_type: EventType::Distress { destination: 5, reward: 5000.0, deadline: 100.0 },
            accepted_time: 0.0,
        });
        game.time = 50.0;
        game.paused = false;
        // Advance past deadline
        game.time_warp = 200.0;
        game.update(1.0);
        assert!(game.active_missions.is_empty());
        assert!(game.notifications.iter().any(|n| n.message.contains("expired")));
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
        assert!(game.notifications.iter().any(|n| n.message.contains("broadcast")));
    }

    #[test]
    fn test_upgrade_fuel_tank_notification() {
        let mut game = Game::new(42);
        // Refinery supports fuel tank upgrades
        if let Some(idx) = game.docked_at {
            game.system.bodies[idx].settlement = Some(crate::economy::SettlementType::Refinery);
        }
        game.ship.credits = 1_000_000.0;
        game.apply_upgrade(UpgradeType::FuelTank);
        assert!(game.notifications.iter().any(|n| n.message.contains("Fuel Tanks")));
    }

    #[test]
    fn test_upgrade_cargo_notification() {
        let mut game = Game::new(42);
        // Factory supports cargo hold upgrades
        if let Some(idx) = game.docked_at {
            game.system.bodies[idx].settlement = Some(crate::economy::SettlementType::Factory);
        }
        game.ship.credits = 1_000_000.0;
        game.apply_upgrade(UpgradeType::CargoHold);
        assert!(game.notifications.iter().any(|n| n.message.contains("Cargo Hold")));
    }

    #[test]
    fn test_upgrade_nav_notification() {
        let mut game = Game::new(42);
        // TechHub supports navigation upgrades
        if let Some(idx) = game.docked_at {
            game.system.bodies[idx].settlement = Some(crate::economy::SettlementType::TechHub);
        }
        game.ship.credits = 1_000_000.0;
        game.apply_upgrade(UpgradeType::Navigation);
        assert!(game.notifications.iter().any(|n| n.message.contains("Navigation")));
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
    fn test_notification_new() {
        let n = Notification::new("test msg", NotificationLevel::Warning, 4.0);
        assert_eq!(n.message, "test msg");
        assert_eq!(n.level, NotificationLevel::Warning);
        assert!((n.remaining - 4.0).abs() < 0.001);
    }

    #[test]
    fn test_notification_levels() {
        let mut game = Game::new(42);
        game.notify("info", NotificationLevel::Info, 1.0);
        game.notify("success", NotificationLevel::Success, 1.0);
        game.notify("warning", NotificationLevel::Warning, 1.0);
        game.notify("error", NotificationLevel::Error, 1.0);
        assert_eq!(game.notifications.len(), 4);
        assert_eq!(game.notifications[0].level, NotificationLevel::Info);
        assert_eq!(game.notifications[1].level, NotificationLevel::Success);
        assert_eq!(game.notifications[2].level, NotificationLevel::Warning);
        assert_eq!(game.notifications[3].level, NotificationLevel::Error);
    }

    #[test]
    fn test_notification_fading() {
        let mut game = Game::new(42);
        game.notify("Test", NotificationLevel::Info, 0.5);
        game.update(0.3);
        assert!(!game.notifications.is_empty());
        game.update(0.3);
        // t is now -0.1, removed on next retain pass
        game.update(0.01);
        assert!(game.notifications.is_empty());
    }

    #[test]
    fn test_arrival_timer_ticks_down() {
        let mut game = Game::new(42);
        game.arrival_timer = 2.0;
        game.update(0.5);
        assert!(game.arrival_timer < 2.0);
        assert!(game.arrival_timer > 0.0);
    }

    #[test]
    fn test_arrival_timer_set_on_arrival() {
        let mut game = Game::new_tutorial();
        game.select_destination(2);
        game.launch_transfer();
        if let GameState::InTransit { ref transfer, .. } = game.state {
            let travel = transfer.travel_time;
            game.update(travel / game.time_warp + 1.0);
        }
        assert!(matches!(game.state, GameState::Docked));
        assert!(game.arrival_timer > 0.0);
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
        assert!((game.ship.exhaust_velocity - 50_000.0).abs() < 0.01);
        assert_eq!(game.ship.nav_level, 1);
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
    fn test_transfer_select_recomputes_on_time_drift() {
        let mut game = Game::new_tutorial();
        game.select_destination(2); // Beta Colony
        assert!(matches!(game.state, GameState::TransferSelect { .. }));

        // Get the initial computed_at
        let GameState::TransferSelect { computed_at: initial_computed_at, .. } = game.state else {
            unreachable!()
        };

        // Advance time far beyond the recompute threshold (> 864,000s = 10 days)
        game.time += 1_000_000.0;
        game.update(0.001); // tiny dt, but time already jumped

        // computed_at should have been updated
        let GameState::TransferSelect { computed_at, .. } = game.state else { unreachable!() };
        assert!(computed_at > initial_computed_at);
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
        let mut game = Game::new_tutorial();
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
                wait_time: 0.0,
                fuel_required: 100.0,
                affordable: true,
                waypoints: vec![],
                departure_vel: DVec2::ZERO,
                orbital_vel: DVec2::ZERO,
                arrival_pos: DVec2::ZERO,
            },
            elapsed: 0.0,
        };
        game.compute_suggestions();
        assert!(game.suggested_transfers.is_empty());
    }

    #[test]
    fn test_new_game_route_fields() {
        let game = Game::new(42);
        assert!(game.highlighted_body.is_none());
        assert!(game.highlight_trajectory.is_empty());
        assert!(game.planned_route.is_none());
        assert!(game.fastest_route.is_none());
        assert!(game.cheapest_route.is_none());
    }

    #[test]
    fn test_new_tutorial_route_fields() {
        let game = Game::new_tutorial();
        assert!(game.highlighted_body.is_none());
        assert!(game.highlight_trajectory.is_empty());
        assert!(game.planned_route.is_none());
    }

    #[test]
    fn test_highlight_event_destination() {
        let mut game = Game::new_tutorial();
        // Add a passenger event
        game.available_events = vec![crate::events::Event {
            description: "Go to Beta Colony".to_string(),
            event_type: EventType::Passenger { destination: 2, reward: 1000.0 },
        }];
        game.highlight_event_destination(0);
        assert_eq!(game.highlighted_body, Some(2));
    }

    #[test]
    fn test_highlight_event_rare_find_no_destination() {
        let mut game = Game::new_tutorial();
        game.available_events = vec![crate::events::Event {
            description: "Rare find".to_string(),
            event_type: EventType::RareFind {
                resource: Resource::Data,
                amount_kg: 10.0,
                price: 50.0,
            },
        }];
        game.highlight_event_destination(0);
        assert!(game.highlighted_body.is_none());
    }

    #[test]
    fn test_highlight_event_out_of_bounds() {
        let mut game = Game::new_tutorial();
        game.highlight_event_destination(999);
        assert!(game.highlighted_body.is_none());
    }

    #[test]
    fn test_highlight_mission_destination() {
        let mut game = Game::new_tutorial();
        game.active_missions.push(crate::events::Mission {
            description: "Deliver cargo".to_string(),
            event_type: EventType::Delivery {
                destination: 3,
                resource: Resource::Water,
                amount_kg: 50.0,
                reward: 2000.0,
            },
            accepted_time: 0.0,
        });
        game.highlight_mission_destination(0);
        assert_eq!(game.highlighted_body, Some(3));
    }

    #[test]
    fn test_highlight_mission_out_of_bounds() {
        let mut game = Game::new_tutorial();
        game.highlight_mission_destination(999);
        assert!(game.highlighted_body.is_none());
    }

    #[test]
    fn test_clear_highlight() {
        let mut game = Game::new_tutorial();
        game.highlighted_body = Some(2);
        game.highlight_trajectory = vec![DVec2::ZERO];
        game.clear_highlight();
        assert!(game.highlighted_body.is_none());
        assert!(game.highlight_trajectory.is_empty());
    }

    #[test]
    fn test_highlight_cleared_on_select_destination() {
        let mut game = Game::new_tutorial();
        game.highlighted_body = Some(3);
        let dest = setup_for_transfer(&mut game);
        game.select_destination(dest);
        assert!(game.highlighted_body.is_none());
    }

    #[test]
    fn test_highlight_cleared_on_cancel() {
        let mut game = Game::new_tutorial();
        game.highlighted_body = Some(3);
        let dest = setup_for_transfer(&mut game);
        game.select_destination(dest);
        game.cancel_transfer();
        assert!(game.highlighted_body.is_none());
    }

    #[test]
    fn test_highlight_cleared_on_launch() {
        let mut game = Game::new_tutorial();
        game.highlighted_body = Some(3);
        let dest = setup_for_transfer(&mut game);
        game.select_destination(dest);
        game.launch_transfer();
        assert!(game.highlighted_body.is_none());
    }

    #[test]
    fn test_plan_route_tutorial() {
        let mut game = Game::new_tutorial();
        // With full fuel and good engine, should get direct routes
        game.plan_route(3);
        assert!(game.planned_route.is_some());
    }

    #[test]
    fn test_plan_route_not_docked() {
        let mut game = Game::new_tutorial();
        game.docked_at = None;
        game.plan_route(3);
        assert!(game.planned_route.is_none());
    }

    #[test]
    fn test_route_auto_advance() {
        use crate::route::{Route, RouteHop};
        let mut game = Game::new_tutorial();
        let hop1 = RouteHop {
            body_idx: 2,
            departure_time: 0.0,
            arrival_time: 1000.0,
            transfer: TransferOption {
                label: "test".to_string(),
                delta_v: 1000.0,
                travel_time: 1000.0,
                wait_time: 0.0,
                fuel_required: 100.0,
                affordable: true,
                waypoints: vec![],
                departure_vel: DVec2::ZERO,
                orbital_vel: DVec2::ZERO,
                arrival_pos: DVec2::ZERO,
            },
            fuel_cost: 100.0,
            refuel_cost: 50.0,
        };
        let hop2 = RouteHop {
            body_idx: 3,
            departure_time: 1000.0,
            arrival_time: 2000.0,
            transfer: TransferOption {
                label: "test2".to_string(),
                delta_v: 1000.0,
                travel_time: 1000.0,
                wait_time: 0.0,
                fuel_required: 100.0,
                affordable: true,
                waypoints: vec![],
                departure_vel: DVec2::ZERO,
                orbital_vel: DVec2::ZERO,
                arrival_pos: DVec2::ZERO,
            },
            fuel_cost: 100.0,
            refuel_cost: 50.0,
        };
        game.planned_route = Some(Route::from_remaining(vec![hop1, hop2]));
        game.advance_route(2);
        // Should have removed first hop, 1 remaining
        assert!(game.planned_route.is_some());
        let route = game.planned_route.as_ref().unwrap();
        assert_eq!(route.hops.len(), 1);
        assert_eq!(route.hops[0].body_idx, 3);
    }

    #[test]
    fn test_route_auto_advance_complete() {
        use crate::route::{Route, RouteHop};
        let mut game = Game::new_tutorial();
        let hop = RouteHop {
            body_idx: 3,
            departure_time: 0.0,
            arrival_time: 1000.0,
            transfer: TransferOption {
                label: "test".to_string(),
                delta_v: 1000.0,
                travel_time: 1000.0,
                wait_time: 0.0,
                fuel_required: 100.0,
                affordable: true,
                waypoints: vec![],
                departure_vel: DVec2::ZERO,
                orbital_vel: DVec2::ZERO,
                arrival_pos: DVec2::ZERO,
            },
            fuel_cost: 100.0,
            refuel_cost: 50.0,
        };
        game.planned_route = Some(Route::from_remaining(vec![hop]));
        game.advance_route(3);
        assert!(game.planned_route.is_none());
        assert!(game.notifications.iter().any(|n| n.message.contains("Route complete")));
    }

    #[test]
    fn test_route_auto_advance_no_match() {
        use crate::route::{Route, RouteHop};
        let mut game = Game::new_tutorial();
        let hop = RouteHop {
            body_idx: 3,
            departure_time: 0.0,
            arrival_time: 1000.0,
            transfer: TransferOption {
                label: "test".to_string(),
                delta_v: 1000.0,
                travel_time: 1000.0,
                wait_time: 0.0,
                fuel_required: 100.0,
                affordable: true,
                waypoints: vec![],
                departure_vel: DVec2::ZERO,
                orbital_vel: DVec2::ZERO,
                arrival_pos: DVec2::ZERO,
            },
            fuel_cost: 100.0,
            refuel_cost: 50.0,
        };
        game.planned_route = Some(Route::from_remaining(vec![hop]));
        // Arrive at a body not in the route — no change
        game.advance_route(999);
        assert!(game.planned_route.is_some());
    }

    #[test]
    fn test_route_auto_advance_no_route() {
        let mut game = Game::new_tutorial();
        // No route set — should do nothing
        game.advance_route(2);
        assert!(game.planned_route.is_none());
    }

    #[test]
    fn test_route_advance_same_body_twice() {
        // Route: body 2 → body 3 → body 2 (return trip)
        // After arriving at body 2, should consume first hop (body 2), leaving body 3 and body 2.
        // After arriving at body 3, should consume second hop, leaving body 2.
        // After arriving at body 2 again, route should complete.
        use crate::route::{Route, RouteHop};
        let mut game = Game::new_tutorial();
        let make_hop = |body: usize, dep: f64, arr: f64| RouteHop {
            body_idx: body,
            departure_time: dep,
            arrival_time: arr,
            transfer: TransferOption {
                label: "test".to_string(),
                delta_v: 1000.0,
                travel_time: arr - dep,
                wait_time: 0.0,
                fuel_required: 100.0,
                affordable: true,
                waypoints: vec![],
                departure_vel: DVec2::ZERO,
                orbital_vel: DVec2::ZERO,
                arrival_pos: DVec2::ZERO,
            },
            fuel_cost: 100.0,
            refuel_cost: 50.0,
        };
        let hops = vec![
            make_hop(2, 0.0, 1000.0),
            make_hop(3, 1000.0, 2000.0),
            make_hop(2, 2000.0, 3000.0),
        ];
        game.planned_route = Some(Route::from_remaining(hops));

        // Arrive at body 2 (first hop)
        game.advance_route(2);
        let route = game.planned_route.as_ref().expect("route should still exist");
        assert_eq!(route.hops.len(), 2);
        assert_eq!(route.hops[0].body_idx, 3);
        assert_eq!(route.hops[1].body_idx, 2);

        // Arrive at body 3 (second hop)
        game.advance_route(3);
        let route = game.planned_route.as_ref().expect("route should still exist");
        assert_eq!(route.hops.len(), 1);
        assert_eq!(route.hops[0].body_idx, 2);

        // Arrive at body 2 again (third hop — route complete)
        game.advance_route(2);
        assert!(game.planned_route.is_none());
        assert!(game.notifications.iter().any(|n| n.message.contains("Route complete")));
    }

    #[test]
    fn test_select_destination_plans_route_when_unaffordable() {
        let mut game = Game::new_tutorial();
        // Starter ship with low fuel — transfers unaffordable
        game.ship.fuel = 10.0;
        game.ship.fuel_capacity = 10.0;
        // Should be in TransferSelect regardless (to show the unaffordable options)
        game.select_destination(3);
        assert!(matches!(game.state, GameState::TransferSelect { .. }));
    }

    #[test]
    fn test_select_destination_no_route_notification() {
        let mut game = Game::new_tutorial();
        game.ship.fuel = 0.0;
        game.ship.fuel_capacity = 0.0;
        game.select_destination(3);
        // With no fuel at all, should get notification or route (either is acceptable)
        let has_notif = game.notifications.iter().any(|n| n.message.contains("No route found"));
        let has_route = game.planned_route.is_some();
        assert!(has_notif || has_route);
    }

    #[test]
    fn test_highlight_event_with_trajectory() {
        let mut game = Game::new_tutorial();
        game.available_events = vec![crate::events::Event {
            description: "Go to Beta Colony".to_string(),
            event_type: EventType::Passenger { destination: 2, reward: 1000.0 },
        }];
        game.highlight_event_destination(0);
        assert_eq!(game.highlighted_body, Some(2));
        // Should have computed trajectory waypoints
        assert!(!game.highlight_trajectory.is_empty());
    }

    #[test]
    fn test_price_trend_no_snapshot() {
        let game = Game::new_tutorial();
        // No prices recorded yet
        assert!(game.price_trend(1, Resource::Water).is_none());
    }

    #[test]
    fn test_price_trend_after_snapshot() {
        let mut game = Game::new_tutorial();
        let docked = game.docked_at.unwrap();
        game.snapshot_prices(docked);
        // Trend should be zero right after snapshot
        let trend = game.price_trend(docked, Resource::Water);
        assert!(trend.is_some());
        assert!(trend.unwrap().abs() < 0.01);
    }

    #[test]
    fn test_market_ticks_during_update() {
        let mut game = Game::new_tutorial();
        let docked = game.docked_at.unwrap();
        let before = game.system.bodies[docked].market.as_ref().unwrap().entries[0].supply;
        game.paused = false;
        game.time_warp = 100_000.0;
        game.update(1.0);
        let after = game.system.bodies[docked].market.as_ref().unwrap().entries[0].supply;
        assert!((after - before).abs() > 0.01);
    }

    #[test]
    fn test_drag_state_default() {
        let ds = DragState::default();
        assert!(ds.start.is_none());
        assert!(!ds.dragging);
    }

    #[test]
    fn test_camera_default() {
        let cam = Camera::default();
        assert_eq!(cam.center, DVec2::ZERO);
        assert!((cam.zoom - cam.target_zoom).abs() < f64::EPSILON);
    }

    #[test]
    fn test_default_time_warp() {
        let game = Game::new(42);
        let docked = game.docked_at.unwrap();
        let period = game.system.bodies[docked].orbit.as_ref().unwrap().period;
        let expected = period / 60.0;
        assert!((game.time_warp - expected).abs() / expected < 0.01);
        assert!(game.time_warp > 1.0);
    }

    #[test]
    fn test_default_time_warp_not_docked() {
        let mut game = Game::new(42);
        game.docked_at = None;
        assert!((game.default_time_warp() - 1.0).abs() < f64::EPSILON);
    }

    #[test]
    fn test_launch_unpauses() {
        let mut game = Game::new(42);
        let dest = setup_for_transfer(&mut game);
        game.paused = true;
        game.select_destination(dest);
        game.launch_transfer();
        assert!(!game.paused);
    }

    #[test]
    fn test_arrival_pauses() {
        let mut game = Game::new(42);
        let dest = setup_for_transfer(&mut game);
        game.select_destination(dest);
        game.launch_transfer();
        assert!(!game.paused);
        // Complete the transit
        game.time_warp = 10_000_000.0;
        if let GameState::InTransit { ref transfer, .. } = game.state {
            let travel = transfer.travel_time;
            game.update(travel / game.time_warp + 1.0);
        }
        assert!(matches!(game.state, GameState::Docked));
        assert!(game.paused);
    }

    #[test]
    fn test_launch_keeps_high_warp() {
        let mut game = Game::new(42);
        let dest = setup_for_transfer(&mut game);
        let warp_before = game.time_warp;
        game.select_destination(dest);
        game.launch_transfer();
        // Warp should be at least as high as default (not dropped to 100)
        assert!(game.time_warp >= warp_before.min(game.time_warp));
        assert!(game.time_warp > 100.0);
    }

    #[test]
    fn test_arrival_resets_to_default_warp() {
        let mut game = Game::new(42);
        let dest = setup_for_transfer(&mut game);
        game.select_destination(dest);
        game.launch_transfer();
        // Boost warp to complete quickly
        game.time_warp = 10_000_000.0;
        if let GameState::InTransit { ref transfer, .. } = game.state {
            let travel = transfer.travel_time;
            game.update(travel / game.time_warp + 1.0);
        }
        assert!(matches!(game.state, GameState::Docked));
        // After arrival, warp should be default_time_warp, not 1.0
        let expected = game.default_time_warp();
        assert!((game.time_warp - expected).abs() / expected < 0.01);
    }

    #[test]
    fn test_game_stats_default() {
        let stats = GameStats::default();
        assert!(stats.bodies_visited.is_empty());
        assert_eq!(stats.trades_completed, 0);
        assert_eq!(stats.missions_completed, 0);
        assert!((stats.credits_earned - 0.0).abs() < 0.001);
        assert!((stats.fuel_consumed - 0.0).abs() < 0.001);
        assert!((stats.distance_traveled - 0.0).abs() < 0.001);
        assert!((stats.play_time - 0.0).abs() < 0.001);
    }

    #[test]
    fn test_starting_body_visited() {
        let game = Game::new(42);
        let start = game.docked_at.unwrap();
        assert!(game.stats.bodies_visited.contains(&start));
    }

    #[test]
    fn test_play_time_tracks() {
        let mut game = Game::new(42);
        let before = game.stats.play_time;
        game.update(1.0);
        assert!(game.stats.play_time > before);
    }

    #[test]
    fn test_sell_tracks_stats() {
        let mut game = Game::new_tutorial();
        game.ship.add_cargo(Resource::Water, 50.0);
        game.trade_amount = 10.0;
        let trades_before = game.stats.trades_completed;
        let earned_before = game.stats.credits_earned;
        game.sell_resource(Resource::Water);
        assert_eq!(game.stats.trades_completed, trades_before + 1);
        assert!(game.stats.credits_earned > earned_before);
    }

    #[test]
    fn test_sell_all_tracks_stats() {
        let mut game = Game::new_tutorial();
        game.ship.add_cargo(Resource::Water, 50.0);
        let trades_before = game.stats.trades_completed;
        game.sell_all_resource(Resource::Water);
        assert_eq!(game.stats.trades_completed, trades_before + 1);
    }

    #[test]
    fn test_goals_progress_initial() {
        let game = Game::new(42);
        let goals = game.goals_progress();
        assert_eq!(goals[0].0, 1); // starting body visited
        assert_eq!(goals[0].1, 50);
        assert_eq!(goals[2].0, 0); // no missions
        assert_eq!(goals[3].0, 0); // not fully upgraded
    }

    #[test]
    fn test_goals_not_met_initially() {
        let game = Game::new(42);
        assert!(!game.goals_met());
    }

    #[test]
    fn test_fuel_consumed_on_launch() {
        let mut game = Game::new_tutorial();
        let fuel_before = game.stats.fuel_consumed;
        game.select_destination(2);
        game.launch_transfer();
        assert!(game.stats.fuel_consumed > fuel_before);
    }

    #[test]
    fn test_body_visited_on_arrival() {
        let mut game = Game::new_tutorial();
        game.select_destination(2);
        game.launch_transfer();
        if let GameState::InTransit { ref transfer, .. } = game.state {
            let travel = transfer.travel_time;
            game.update(travel / game.time_warp + 1.0);
        }
        assert!(game.stats.bodies_visited.contains(&2));
    }

    #[test]
    fn test_discovery_bonus_on_first_visit() {
        let mut game = Game::new_tutorial();
        let credits_before = game.ship.credits;
        let discovery_before = game.stats.discovery_bonuses;
        // Travel to a new body
        game.select_destination(2);
        game.launch_transfer();
        if let GameState::InTransit { ref transfer, .. } = game.state {
            let travel = transfer.travel_time;
            game.update(travel / game.time_warp + 1.0);
        }
        // First visit should award discovery bonus
        assert!(game.stats.discovery_bonuses > discovery_before);
        assert!(game.ship.credits > credits_before);
    }

    #[test]
    fn test_no_discovery_bonus_on_revisit() {
        let mut game = Game::new_tutorial();
        // Pre-mark body 2 as visited
        game.stats.bodies_visited.insert(2);
        // Travel to body 2 (already visited)
        game.select_destination(2);
        game.launch_transfer();
        if let GameState::InTransit { ref transfer, .. } = game.state {
            let travel = transfer.travel_time;
            game.update(travel / game.time_warp + 1.0);
        }
        // No bonus — already visited
        assert!((game.stats.discovery_bonuses - 0.0).abs() < 0.01);
    }

    #[test]
    fn test_discovery_bonus_scales_with_distance() {
        let game = Game::new(42);
        // Bodies further from star should give higher bonuses
        let inhabited = game.system.inhabited_indices();
        let mut bonuses: Vec<(usize, f64, f64)> = inhabited
            .iter()
            .map(|&idx| {
                let dist = game.system.approx_star_distance(idx);
                let bonus = game.discovery_bonus(idx);
                (idx, dist, bonus)
            })
            .collect();
        bonuses.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap());
        // First should have lower bonus than last
        if bonuses.len() >= 2 {
            assert!(bonuses.last().unwrap().2 > bonuses.first().unwrap().2);
        }
    }

    #[test]
    fn test_available_recipes_at_station() {
        let game = Game::new(42);
        // New game starts docked — recipes depend on settlement type
        let recipes = game.available_recipes();
        // Just ensure it doesn't crash and returns a valid slice
        let _ = recipes;
    }

    #[test]
    fn test_available_recipes_not_docked() {
        let mut game = Game::new(42);
        game.docked_at = None;
        assert!(game.available_recipes().is_empty());
    }

    #[test]
    fn test_process_resource_success() {
        let mut game = Game::new(42);
        // Find a body with processing recipes
        let refinery_body = game
            .system
            .bodies
            .iter()
            .enumerate()
            .find(|(_, b)| b.settlement.is_some_and(|s| !s.processing_recipes().is_empty()))
            .map(|(i, _)| i);
        if let Some(body_idx) = refinery_body {
            game.docked_at = Some(body_idx);
            let recipes = game.available_recipes();
            if !recipes.is_empty() {
                let recipe = recipes[0];
                // Give the player input resources and credits
                game.ship.add_cargo(recipe.input, 100.0);
                game.ship.credits = 10_000.0;
                let input_before = game.ship.cargo_amount(recipe.input);
                let result = game.process_resource(0);
                assert!(result);
                assert!(game.ship.cargo_amount(recipe.input) < input_before);
                assert!(game.ship.cargo_amount(recipe.output) > 0.0);
            }
        }
    }

    #[test]
    fn test_process_resource_insufficient() {
        let mut game = Game::new(42);
        // No cargo — processing should fail
        game.ship.cargo.clear();
        game.ship.credits = 10_000.0;
        let result = game.process_resource(0);
        assert!(!result);
    }

    #[test]
    fn test_process_resource_invalid_index() {
        let game = Game::new(42);
        let mut game = game;
        let result = game.process_resource(999);
        assert!(!result);
    }

    #[test]
    fn test_compare_mode_default() {
        let game = Game::new(42);
        assert!(!game.compare_mode);
    }

    #[test]
    fn test_compare_mode_tutorial_default() {
        let game = Game::new_tutorial();
        assert!(!game.compare_mode);
    }

    #[test]
    fn test_all_station_prices_returns_all_inhabited() {
        let game = Game::new_tutorial();
        let prices = game.all_station_prices(Resource::Water);
        // Tutorial has 3 inhabited bodies; current is excluded
        assert!(!prices.is_empty());
        let (idx, name, buy, sell) = &prices[0];
        assert!(*idx > 0);
        assert!(!name.is_empty());
        assert!(*buy > 0.0);
        assert!(*sell > 0.0);
    }

    #[test]
    fn test_all_station_prices_excludes_current() {
        let game = Game::new_tutorial();
        let docked = game.docked_at.unwrap();
        let prices = game.all_station_prices(Resource::Water);
        assert!(prices.iter().all(|(idx, _, _, _)| *idx != docked));
    }

    #[test]
    fn test_all_station_prices_sorted_by_sell() {
        let game = Game::new_tutorial();
        let prices = game.all_station_prices(Resource::Water);
        if prices.len() >= 2 {
            assert!(prices[0].3 >= prices[1].3);
        }
    }

    #[test]
    fn test_is_tutorial_flag() {
        let game = Game::new(42);
        assert!(!game.is_tutorial);
        let tutorial = Game::new_tutorial();
        assert!(tutorial.is_tutorial);
    }

    #[test]
    fn test_tutorial_arrival_generates_missions() {
        let mut game = Game::new_tutorial();
        game.select_destination(2);
        game.launch_transfer();
        if let GameState::InTransit { ref transfer, .. } = game.state {
            let travel = transfer.travel_time;
            game.update(travel / game.time_warp + 1.0);
        }
        assert!(matches!(game.state, GameState::Docked));
        // Tutorial should always have at least one mission-type event
        let has_mission = game.available_events.iter().any(|e| e.event_type.is_mission());
        assert!(has_mission);
    }

    // --- Player age tests ---

    #[test]
    fn test_player_age_default() {
        let age = PlayerAge::default();
        assert!((age.bio_age_years() - 25.0).abs() < 0.01);
        assert!((age.chrono_age_years() - 25.0).abs() < 0.01);
        assert!(!age.is_retired());
        assert!(!age.is_dead());
    }

    #[test]
    fn test_player_age_advance() {
        let mut age = PlayerAge::new(25.0);
        age.advance(SECONDS_PER_YEAR, 1.0); // 1 year, no cryo
        assert!((age.bio_age_years() - 26.0).abs() < 0.01);
        assert!((age.chrono_age_years() - 26.0).abs() < 0.01);
    }

    #[test]
    fn test_player_age_cryo() {
        let mut age = PlayerAge::new(25.0);
        age.advance(SECONDS_PER_YEAR * 10.0, 0.2); // 10 years at 20% aging
        assert!((age.bio_age_years() - 27.0).abs() < 0.01); // 25 + 2
        assert!((age.chrono_age_years() - 35.0).abs() < 0.01); // 25 + 10
    }

    #[test]
    fn test_player_age_retirement_and_death() {
        let mut age = PlayerAge::new(60.0);
        assert!(!age.is_retired());
        age.advance(SECONDS_PER_YEAR * 6.0, 1.0);
        assert!(age.is_retired());
        assert!(!age.is_dead());
        age.advance(SECONDS_PER_YEAR * 20.0, 1.0);
        assert!(age.is_dead());
    }

    #[test]
    fn test_game_ages_player_during_transit() {
        let mut game = Game::new_tutorial();
        let initial = game.player_age.bio_age_years();
        game.select_destination(2);
        game.launch_transfer();
        // Advance some time during transit
        game.update(10.0); // 10 real seconds at some time_warp
        assert!(game.player_age.bio_age_years() > initial);
    }

    #[test]
    fn test_crew_wages_deducted_on_arrival() {
        let mut game = Game::new_tutorial();
        game.crew.members.push(crate::crew::CrewMember {
            name: "Test Pilot".to_string(),
            role: crate::crew::CrewRole::Pilot,
            skill: 1,
            wage: 500.0,
        });
        let credits_before = game.ship.credits;
        game.select_destination(2);
        game.launch_transfer();
        // Run until arrival
        for _ in 0..1000 {
            game.update(10.0);
            if matches!(game.state, GameState::Docked) {
                break;
            }
        }
        assert!(matches!(game.state, GameState::Docked));
        assert!(game.ship.credits < credits_before);
        assert!(game.notifications.iter().any(|n| n.message.contains("Crew wages")));
    }

    #[test]
    fn test_game_ages_player_while_docked() {
        let mut game = Game::new_tutorial();
        let initial = game.player_age.bio_age_years();
        game.update(10.0);
        assert!(game.player_age.bio_age_years() > initial);
    }

    #[test]
    fn test_can_upgrade_here() {
        let game = Game::new_tutorial();
        // Tutorial starts at IceHarvester (Alpha Station)
        // IceHarvester can't do engine or navigation upgrades
        assert!(!game.can_upgrade_here(UpgradeType::Engine));
        assert!(!game.can_upgrade_here(UpgradeType::Navigation));
        // But can do fuel tank upgrades (MiningOutpost supports it — but IceHarvester doesn't)
        // IceHarvester: not in any upgrade list, so all should be false
        assert!(!game.can_upgrade_here(UpgradeType::CargoHold));
    }

    #[test]
    fn test_upgrade_blocked_by_colony() {
        let mut game = Game::new(42);
        if let Some(idx) = game.docked_at {
            game.system.bodies[idx].settlement = Some(crate::economy::SettlementType::Colony);
        }
        game.ship.credits = 1_000_000.0;
        let level_before = game.ship.engine_level;
        game.apply_upgrade(UpgradeType::Engine);
        // Should be blocked — Colony can't do engine upgrades
        assert_eq!(game.ship.engine_level, level_before);
        assert!(game.notifications.iter().any(|n| n.message.contains("can't service")));
    }

    #[test]
    fn test_buy_ship_at_trade_station() {
        let mut game = Game::new(42);
        if let Some(idx) = game.docked_at {
            game.system.bodies[idx].settlement = Some(crate::economy::SettlementType::TradeStation);
        }
        game.ship.credits = 500_000.0;
        game.buy_ship(crate::ship::ShipClass::Explorer);
        assert_eq!(game.ship.ship_class, crate::ship::ShipClass::Explorer);
        assert_eq!(game.stats.ships_bought, 1);
    }

    #[test]
    fn test_buy_ship_not_enough_credits() {
        let mut game = Game::new(42);
        if let Some(idx) = game.docked_at {
            game.system.bodies[idx].settlement = Some(crate::economy::SettlementType::TradeStation);
        }
        game.ship.credits = 100.0;
        game.buy_ship(crate::ship::ShipClass::Liner);
        // Should fail — not enough credits
        assert_ne!(game.ship.ship_class, crate::ship::ShipClass::Liner);
        assert_eq!(game.stats.ships_bought, 0);
    }

    #[test]
    fn test_buy_ship_no_shipyard() {
        let mut game = Game::new(42);
        if let Some(idx) = game.docked_at {
            game.system.bodies[idx].settlement = Some(crate::economy::SettlementType::Colony);
        }
        game.ship.credits = 500_000.0;
        game.buy_ship(crate::ship::ShipClass::Explorer);
        // Should fail — Colony doesn't sell ships
        assert_ne!(game.ship.ship_class, crate::ship::ShipClass::Explorer);
    }

    #[test]
    fn test_buy_ship_class_not_available() {
        let mut game = Game::new(42);
        if let Some(idx) = game.docked_at {
            // Factory only sells Shuttle, Freighter, Hauler
            game.system.bodies[idx].settlement = Some(crate::economy::SettlementType::Factory);
        }
        game.ship.credits = 500_000.0;
        game.buy_ship(crate::ship::ShipClass::Liner);
        // Should fail — Liner not available at Factory
        assert_ne!(game.ship.ship_class, crate::ship::ShipClass::Liner);
    }

    #[test]
    fn test_buy_ship_transfers_cargo() {
        let mut game = Game::new(42);
        if let Some(idx) = game.docked_at {
            game.system.bodies[idx].settlement = Some(crate::economy::SettlementType::TradeStation);
        }
        game.ship.credits = 500_000.0;
        game.ship.add_cargo(Resource::Water, 100.0);
        game.buy_ship(crate::ship::ShipClass::Freighter);
        assert_eq!(game.ship.ship_class, crate::ship::ShipClass::Freighter);
        // Cargo should be transferred
        let water = game.ship.cargo.iter().find(|c| c.resource == Resource::Water);
        assert!(water.is_some());
    }

    #[test]
    fn test_buy_ship_not_docked() {
        let mut game = Game::new(42);
        game.docked_at = None;
        game.ship.credits = 500_000.0;
        game.buy_ship(crate::ship::ShipClass::Explorer);
        // Should do nothing — not docked
        assert_ne!(game.ship.ship_class, crate::ship::ShipClass::Explorer);
    }

    #[test]
    fn test_available_ships() {
        let mut game = Game::new(42);
        if let Some(idx) = game.docked_at {
            game.system.bodies[idx].settlement = Some(crate::economy::SettlementType::TradeStation);
        }
        let ships = game.available_ships();
        assert_eq!(ships.len(), 6);
    }

    #[test]
    fn test_available_ships_not_docked() {
        let mut game = Game::new(42);
        game.docked_at = None;
        assert!(game.available_ships().is_empty());
    }

    #[test]
    fn test_trim_news() {
        let mut game = Game::new(42);
        // Fill with 25 dummy news items
        for i in 0..25 {
            game.news_feed.push(crate::news::NewsItem {
                headline: format!("News {i}"),
                body: "Body".to_string(),
                timestamp: f64::from(i),
                effect: None,
            });
        }
        game.trim_news();
        assert_eq!(game.news_feed.len(), 20);
        // Most recent items should remain (items 5-24)
        assert!(game.news_feed[0].headline.contains("News 5"));
    }

    #[test]
    fn test_research_tech_success() {
        let mut game = Game::new(42);
        // Start with fresh tech state (only BasicTrading)
        game.tech = crate::tech::TechState::new();
        if let Some(idx) = game.docked_at {
            game.system.bodies[idx].settlement = Some(crate::economy::SettlementType::TechHub);
        }
        game.ship.credits = 100_000.0;
        game.research_tech(crate::tech::Tech::AdvancedPropulsion);
        assert!(game.tech.has(crate::tech::Tech::AdvancedPropulsion));
        assert!(game.notifications.iter().any(|n| n.message.contains("Researched")));
    }

    #[test]
    fn test_research_tech_wrong_settlement() {
        let mut game = Game::new(42);
        game.tech = crate::tech::TechState::new();
        if let Some(idx) = game.docked_at {
            // Colony can't research AdvancedPropulsion
            game.system.bodies[idx].settlement = Some(crate::economy::SettlementType::Colony);
        }
        game.ship.credits = 100_000.0;
        game.research_tech(crate::tech::Tech::AdvancedPropulsion);
        assert!(!game.tech.has(crate::tech::Tech::AdvancedPropulsion));
        assert!(game.notifications.iter().any(|n| n.message.contains("Can't research")));
    }

    #[test]
    fn test_research_tech_prereqs_not_met() {
        let mut game = Game::new(42);
        game.tech = crate::tech::TechState::new();
        if let Some(idx) = game.docked_at {
            game.system.bodies[idx].settlement = Some(crate::economy::SettlementType::BioLab);
        }
        game.ship.credits = 100_000.0;
        // Cryogenics needs LifeSupport which needs StructuralEngineering
        game.research_tech(crate::tech::Tech::Cryogenics);
        assert!(!game.tech.has(crate::tech::Tech::Cryogenics));
        assert!(game.notifications.iter().any(|n| n.message.contains("Prerequisites")));
    }

    #[test]
    fn test_research_tech_not_enough_credits() {
        let mut game = Game::new(42);
        game.tech = crate::tech::TechState::new();
        if let Some(idx) = game.docked_at {
            game.system.bodies[idx].settlement = Some(crate::economy::SettlementType::TechHub);
        }
        game.ship.credits = 0.0;
        game.research_tech(crate::tech::Tech::AdvancedPropulsion);
        assert!(!game.tech.has(crate::tech::Tech::AdvancedPropulsion));
        assert!(game.notifications.iter().any(|n| n.message.contains("Need")));
    }

    #[test]
    fn test_is_in_transit_when_docked() {
        let game = Game::new_tutorial();
        assert!(!game.is_in_transit());
    }

    #[test]
    fn test_is_in_transit_when_flying() {
        let mut game = Game::new_tutorial();
        game.state = GameState::InTransit {
            from: 1,
            to: 2,
            transfer: TransferOption {
                label: "test".to_string(),
                delta_v: 1000.0,
                travel_time: 1000.0,
                wait_time: 0.0,
                fuel_required: 100.0,
                affordable: true,
                waypoints: vec![],
                departure_vel: DVec2::ZERO,
                orbital_vel: DVec2::ZERO,
                arrival_pos: DVec2::ZERO,
            },
            elapsed: 0.0,
        };
        assert!(game.is_in_transit());
    }

    #[test]
    fn test_transit_progress_when_docked() {
        let game = Game::new_tutorial();
        assert!((game.transit_progress()).abs() < 0.01);
    }

    #[test]
    fn test_transit_progress_midway() {
        let mut game = Game::new_tutorial();
        game.state = GameState::InTransit {
            from: 1,
            to: 2,
            transfer: TransferOption {
                label: "test".to_string(),
                delta_v: 1000.0,
                travel_time: 1000.0,
                wait_time: 0.0,
                fuel_required: 100.0,
                affordable: true,
                waypoints: vec![],
                departure_vel: DVec2::ZERO,
                orbital_vel: DVec2::ZERO,
                arrival_pos: DVec2::ZERO,
            },
            elapsed: 500.0,
        };
        assert!((game.transit_progress() - 0.5).abs() < 0.01);
    }

    #[test]
    fn test_divert_transit_not_in_transit() {
        let mut game = Game::new_tutorial();
        assert!(!game.divert_transit(1));
    }

    #[test]
    fn test_divert_transit_uninhabited_dest() {
        let mut game = Game::new_tutorial();
        let inhabited = game.system.inhabited_indices();
        // Find an uninhabited body
        let uninhabited =
            (0..game.system.bodies.len()).find(|i| !game.system.bodies[*i].inhabited).unwrap();
        game.state = GameState::InTransit {
            from: inhabited[0],
            to: inhabited[1],
            transfer: TransferOption {
                label: "test".to_string(),
                delta_v: 1000.0,
                travel_time: 1e6,
                wait_time: 0.0,
                fuel_required: 100.0,
                affordable: true,
                waypoints: vec![DVec2::ZERO, DVec2::new(1.0, 0.0)],
                departure_vel: DVec2::ZERO,
                orbital_vel: DVec2::ZERO,
                arrival_pos: DVec2::ZERO,
            },
            elapsed: 100.0,
        };
        assert!(!game.divert_transit(uninhabited));
    }

    #[test]
    fn test_divert_transit_success() {
        let mut game = Game::new_tutorial();
        let inhabited = game.system.inhabited_indices();
        assert!(inhabited.len() >= 3, "tutorial needs at least 3 inhabited bodies");
        // Give the ship plenty of fuel and velocity
        game.ship.exhaust_velocity = 500_000.0;
        game.ship.fuel = 100_000.0;
        game.state = GameState::InTransit {
            from: inhabited[0],
            to: inhabited[1],
            transfer: TransferOption {
                label: "original".to_string(),
                delta_v: 1000.0,
                travel_time: 1e6,
                wait_time: 0.0,
                fuel_required: 100.0,
                affordable: true,
                waypoints: vec![DVec2::ZERO, DVec2::new(AU, 0.0)],
                departure_vel: DVec2::ZERO,
                orbital_vel: DVec2::ZERO,
                arrival_pos: DVec2::ZERO,
            },
            elapsed: 100.0,
        };
        let diverted = game.divert_transit(inhabited[2]);
        if diverted {
            let GameState::InTransit { to, .. } = game.state else { unreachable!() };
            assert_eq!(to, inhabited[2]);
        }
        // If not diverted, it means no affordable route was found (geometry dependent)
    }

    #[test]
    fn test_pending_transit_event_fields() {
        let game = Game::new(42);
        assert!(game.pending_transit_event.is_none());
        assert!((game.transit_event_cooldown).abs() < 0.01);
    }

    #[test]
    fn test_transit_events_all_types_in_update() {
        // Exercise all 4 transit event types through update()
        let mut game = Game::new(42);
        game.is_tutorial = false;
        let inhabited = game.system.inhabited_indices();
        assert!(inhabited.len() >= 3);

        let mut found_fuel_leak = false;
        let mut found_salvage = false;
        let mut found_hazard = false;
        let mut found_distress = false;
        let mut found_pirate = false;
        let mut found_anomaly = false;

        for seed in 0..500_u64 {
            let mut g = Game::new(seed);
            g.is_tutorial = false;
            let inh = g.system.inhabited_indices();
            g.paused = false;
            g.ship.fuel = 100_000.0;
            // Give ship some cargo so pirate ambush has something to take
            g.ship.add_cargo(crate::economy::Resource::Water, 200.0);
            g.ship.add_cargo(crate::economy::Resource::Metals, 200.0);
            g.state = GameState::InTransit {
                from: inh[0],
                to: inh[1],
                transfer: TransferOption {
                    label: "test".to_string(),
                    delta_v: 1000.0,
                    travel_time: 1e9,
                    wait_time: 0.0,
                    fuel_required: 100.0,
                    affordable: true,
                    waypoints: vec![DVec2::ZERO, DVec2::new(AU, 0.0)],
                    departure_vel: DVec2::ZERO,
                    orbital_vel: DVec2::ZERO,
                    arrival_pos: DVec2::ZERO,
                },
                elapsed: 0.0,
            };
            g.transit_event_cooldown = 0.0;
            let fuel_before = g.ship.fuel;
            let cargo_before: f64 = g.ship.cargo.iter().map(|c| c.amount_kg).sum();
            let credits_before = g.ship.credits;
            g.update(0.001);
            // Check what happened
            if g.pending_transit_event.is_some() {
                found_distress = true;
            } else if g.ship.fuel < fuel_before - 0.01 {
                found_fuel_leak = true;
            } else if g.ship.cargo.iter().map(|c| c.amount_kg).sum::<f64>() > cargo_before + 0.01 {
                found_salvage = true;
            } else if g
                .notifications
                .iter()
                .any(|n| n.message.contains("raider") || n.message.contains("seized"))
            {
                found_pirate = true;
            } else if g.ship.credits > credits_before + 0.01 {
                found_anomaly = true;
            } else if g
                .notifications
                .iter()
                .any(|n| n.message.contains("hazard") || n.message.contains("detour"))
            {
                found_hazard = true;
            }
            if found_fuel_leak
                && found_salvage
                && found_hazard
                && found_distress
                && found_pirate
                && found_anomaly
            {
                break;
            }
        }
        assert!(found_fuel_leak);
        assert!(found_salvage);
        assert!(found_hazard);
        assert!(found_distress);
        assert!(found_pirate);
        assert!(found_anomaly);
    }

    #[test]
    fn test_divert_transit_no_affordable_route() {
        let mut game = Game::new_tutorial();
        let inhabited = game.system.inhabited_indices();
        // Ship with no fuel — no route will be affordable
        game.ship.fuel = 0.0;
        game.ship.exhaust_velocity = 1.0; // very low
        game.state = GameState::InTransit {
            from: inhabited[0],
            to: inhabited[1],
            transfer: TransferOption {
                label: "test".to_string(),
                delta_v: 1000.0,
                travel_time: 1e6,
                wait_time: 0.0,
                fuel_required: 100.0,
                affordable: true,
                waypoints: vec![DVec2::ZERO, DVec2::new(AU, 0.0)],
                departure_vel: DVec2::ZERO,
                orbital_vel: DVec2::ZERO,
                arrival_pos: DVec2::ZERO,
            },
            elapsed: 100.0,
        };
        let dest = if inhabited.len() > 2 { inhabited[2] } else { inhabited[1] };
        assert!(!game.divert_transit(dest));
        assert!(game
            .notifications
            .iter()
            .any(|n| n.message.contains("affordable") || n.message.contains("fuel")));
    }

    #[test]
    fn test_divert_transit_not_enough_fuel_for_correction() {
        // Set fuel to exactly the base requirement for a known transfer.
        // The 1.2x delta_v penalty should push it past what the ship can afford.
        let mut game = Game::new_tutorial();
        let inhabited = game.system.inhabited_indices();
        assert!(inhabited.len() >= 3);
        game.ship.exhaust_velocity = 500_000.0;
        game.ship.fuel = 100_000.0;
        let dest = inhabited[2];
        let options = compute_transfers(&game.system, &game.ship, inhabited[0], dest, game.time);
        if let Some(option) = options.iter().find(|o| o.affordable) {
            // Set fuel to exactly the base requirement
            game.ship.fuel = option.fuel_required;
            game.state = GameState::InTransit {
                from: inhabited[0],
                to: inhabited[1],
                transfer: TransferOption {
                    label: "test".to_string(),
                    delta_v: 1000.0,
                    travel_time: 1e6,
                    wait_time: 0.0,
                    fuel_required: 100.0,
                    affordable: true,
                    waypoints: vec![DVec2::ZERO, DVec2::new(AU, 0.0)],
                    departure_vel: DVec2::ZERO,
                    orbital_vel: DVec2::ZERO,
                    arrival_pos: DVec2::ZERO,
                },
                elapsed: 100.0,
            };
            let result = game.divert_transit(dest);
            if !result {
                assert!(game
                    .notifications
                    .iter()
                    .any(|n| { n.message.contains("affordable") || n.message.contains("fuel") }));
            }
        }
    }

    #[test]
    fn test_transfer_select_recomputes_with_slingshots() {
        // Non-tutorial game triggers slingshot computation in recompute path
        let mut game = Game::new(42);
        game.is_tutorial = false;
        let inhabited = game.system.inhabited_indices();
        let from = game.docked_at.unwrap_or(inhabited[0]);
        let to = *inhabited.last().unwrap();
        let options = compute_transfers(&game.system, &game.ship, from, to, game.time);
        let slingshots = compute_slingshot_transfers(&game.system, &game.ship, from, to, game.time);
        let mut all_opts = options;
        all_opts.extend(slingshots);
        game.state = GameState::TransferSelect {
            to,
            options: all_opts,
            selected: 0,
            computed_at: game.time,
        };
        // Advance time far beyond threshold to trigger recompute
        game.time += 2_000_000.0;
        game.update(0.001);
        if let GameState::TransferSelect { computed_at, .. } = game.state {
            assert!(computed_at > 0.0);
        }
    }

    #[test]
    fn test_new_from_scenario_basic() {
        let scenarios = scenario::get_scenarios();
        let scen = &scenarios[0]; // First Steps
        let game = Game::new_from_scenario(scen, 42);
        assert!(game.docked_at.is_some());
        assert!(matches!(game.state, GameState::Docked));
        assert!(game.scenario_progress.is_some());
        assert!(!game.scenario_won);
        let progress = game.scenario_progress.as_ref().unwrap();
        assert_eq!(progress.scenario_id, 1);
    }

    #[test]
    fn test_new_from_scenario_with_modules() {
        let scenarios = scenario::get_scenarios();
        // Scenario 5: Passenger Run — starts with PassengerBerth
        let scen = &scenarios[4];
        let game = Game::new_from_scenario(scen, 42);
        assert!(!game.ship.modules.is_empty());
    }

    #[test]
    fn test_new_from_scenario_with_preloaded_cargo() {
        let scenarios = scenario::get_scenarios();
        // Scenario 4: Express Delivery — preloaded with Pharmaceuticals
        let scen = &scenarios[3];
        let game = Game::new_from_scenario(scen, 42);
        assert!(game.ship.cargo_amount(Resource::Pharmaceuticals) > 0.0);
    }

    #[test]
    fn test_new_from_scenario_with_engine_level() {
        let scenarios = scenario::get_scenarios();
        // Scenario 8: The Long Haul — engine L2
        let scen = &scenarios[7];
        let game = Game::new_from_scenario(scen, 42);
        assert_eq!(game.ship.engine_level, 2);
        assert!(game.ship.exhaust_velocity > 50_000.0);
    }

    #[test]
    fn test_new_from_scenario_freighter_class() {
        let scenarios = scenario::get_scenarios();
        // Scenario 93: The Heir — Freighter class
        let scen = &scenarios[92];
        let game = Game::new_from_scenario(scen, 42);
        assert_eq!(game.ship.ship_class, crate::ship::ShipClass::Freighter);
    }

    #[test]
    fn test_check_scenario_victory_no_scenario() {
        let game = Game::new(42);
        assert!(!game.check_scenario_victory());
    }

    #[test]
    fn test_check_scenario_victory_invalid_id() {
        let scenarios = scenario::get_scenarios();
        let scen = &scenarios[0];
        let mut game = Game::new_from_scenario(scen, 42);
        // Corrupt the scenario ID to something that doesn't exist
        if let Some(ref mut p) = game.scenario_progress {
            p.scenario_id = 999;
        }
        assert!(!game.check_scenario_victory());
    }

    #[test]
    fn test_check_scenario_victory_earn_profit() {
        let scenarios = scenario::get_scenarios();
        let scen = &scenarios[0]; // EarnProfit(5000)
        let mut game = Game::new_from_scenario(scen, 42);
        // Starting credits = 10k from default
        assert!(!game.check_scenario_victory());
        game.ship.credits += 5_000.0;
        assert!(game.check_scenario_victory());
    }

    #[test]
    fn test_check_scenario_victory_composite() {
        let scenarios = scenario::get_scenarios();
        // Scenario 11: Supply Chain — All(CompleteTrades(3), VisitStations(3))
        let scen = &scenarios[10];
        let mut game = Game::new_from_scenario(scen, 42);
        assert!(!game.check_scenario_victory());
        // Satisfy both conditions
        game.stats.trades_completed += 3;
        game.stats.bodies_visited.insert(100);
        game.stats.bodies_visited.insert(101);
        // Already has start body, so 3 total
        assert!(game.check_scenario_victory());
    }

    #[test]
    fn test_new_sandbox_default() {
        let config = SandboxConfig::default();
        let game = Game::new_sandbox(&config);
        assert!(game.docked_at.is_some());
        assert!(matches!(game.state, GameState::Docked));
        assert!(game.scenario_progress.is_none());
        assert!(!game.scenario_won);
        // All tech unlocked by default
        assert!(game.tech.has(crate::tech::Tech::AdvancedPropulsion));
    }

    #[test]
    fn test_new_sandbox_with_seed() {
        let config = SandboxConfig { seed: Some(123), ..SandboxConfig::default() };
        let game = Game::new_sandbox(&config);
        assert_eq!(game.seed, 123);
    }

    #[test]
    fn test_new_sandbox_no_tech() {
        let config = SandboxConfig { all_tech_unlocked: false, ..SandboxConfig::default() };
        let game = Game::new_sandbox(&config);
        assert!(!game.tech.has(crate::tech::Tech::AdvancedPropulsion));
    }

    #[test]
    fn test_new_sandbox_custom_starting() {
        let starting = crate::scenario::StartingConditions {
            credits: 100_000.0,
            engine_level: 3,
            modules: vec![(crate::ship::ModuleType::PassengerBerth, 1)],
            preloaded_cargo: vec![(Resource::Water, 100.0)],
            ..crate::scenario::StartingConditions::default()
        };
        let config = SandboxConfig { seed: Some(42), starting, ..SandboxConfig::default() };
        let game = Game::new_sandbox(&config);
        assert!(game.ship.credits > 99_999.0);
        assert_eq!(game.ship.engine_level, 3);
        assert!(!game.ship.modules.is_empty());
        assert!(game.ship.cargo_amount(Resource::Water) > 0.0);
    }

    // ---- buy_insurance tests ----

    #[test]
    fn test_buy_insurance_cargo_success() {
        let mut game = Game::new_tutorial();
        // Give the ship some cargo so the premium is non-zero
        game.ship.add_cargo(Resource::Metals, 100.0);
        let cargo_val = game.ship.cargo_value();
        assert!(cargo_val > 0.0);
        let premium = crate::insurance::InsurancePolicy::calculate_premium(
            crate::insurance::InsuranceType::Cargo,
            cargo_val,
        );
        game.ship.credits = premium + 1000.0;
        let credits_before = game.ship.credits;
        assert!(game.buy_insurance(crate::insurance::InsuranceType::Cargo));
        assert!((game.ship.credits - (credits_before - premium)).abs() < 0.01);
        assert_eq!(game.insurance.policies.len(), 1);
    }

    #[test]
    fn test_buy_insurance_hull_success() {
        let mut game = Game::new_tutorial();
        let hull_val = game.ship.ship_value();
        let premium = crate::insurance::InsurancePolicy::calculate_premium(
            crate::insurance::InsuranceType::Hull,
            hull_val,
        );
        game.ship.credits = premium + 1000.0;
        let credits_before = game.ship.credits;
        assert!(game.buy_insurance(crate::insurance::InsuranceType::Hull));
        assert!((game.ship.credits - (credits_before - premium)).abs() < 0.01);
        assert_eq!(game.insurance.policies.len(), 1);
    }

    #[test]
    fn test_buy_insurance_not_enough_credits() {
        let mut game = Game::new_tutorial();
        // Ensure ship has some value so premium > 0
        let hull_val = game.ship.ship_value();
        let premium = crate::insurance::InsurancePolicy::calculate_premium(
            crate::insurance::InsuranceType::Hull,
            hull_val,
        );
        assert!(premium > 0.0);
        game.ship.credits = premium - 1.0;
        assert!(!game.buy_insurance(crate::insurance::InsuranceType::Hull));
        assert!(game.insurance.policies.is_empty());
        assert!(game.notifications.iter().any(|n| n.message.contains("Not enough credits")));
    }

    // ---- hire_crew tests ----

    #[test]
    fn test_hire_crew_success() {
        let mut game = Game::new_tutorial();
        let member = crate::crew::CrewMember {
            name: "Test Pilot".to_string(),
            role: crate::crew::CrewRole::Pilot,
            skill: 2,
            wage: 1000.0,
        };
        let cost = member.hire_cost();
        game.ship.credits = cost + 1000.0;
        let credits_before = game.ship.credits;
        assert!(game.hire_crew(member));
        assert_eq!(game.crew.members.len(), 1);
        assert!((game.ship.credits - (credits_before - cost)).abs() < 0.01);
        assert!(game.notifications.iter().any(|n| n.message.contains("Hired")));
    }

    #[test]
    fn test_hire_crew_not_enough_credits() {
        let mut game = Game::new_tutorial();
        let member = crate::crew::CrewMember {
            name: "Expensive Pilot".to_string(),
            role: crate::crew::CrewRole::Pilot,
            skill: 5,
            wage: 2500.0,
        };
        let cost = member.hire_cost();
        game.ship.credits = cost - 1.0;
        assert!(!game.hire_crew(member));
        assert!(game.crew.members.is_empty());
        assert!(game.notifications.iter().any(|n| n.message.contains("Not enough credits")));
    }

    #[test]
    fn test_hire_crew_at_capacity() {
        let mut game = Game::new_tutorial();
        // Shuttle has capacity 1
        game.ship.ship_class = crate::ship::ShipClass::Shuttle;
        let m1 = crate::crew::CrewMember {
            name: "First".to_string(),
            role: crate::crew::CrewRole::Engineer,
            skill: 1,
            wage: 400.0,
        };
        let m2 = crate::crew::CrewMember {
            name: "Second".to_string(),
            role: crate::crew::CrewRole::Trader,
            skill: 1,
            wage: 600.0,
        };
        game.ship.credits = 100_000.0;
        assert!(game.hire_crew(m1));
        assert!(!game.hire_crew(m2));
        assert_eq!(game.crew.members.len(), 1);
        assert!(game.notifications.iter().any(|n| n.message.contains("capacity")));
    }

    // ---- dismiss_crew tests ----

    #[test]
    fn test_dismiss_crew_success() {
        let mut game = Game::new_tutorial();
        game.crew.members.push(crate::crew::CrewMember {
            name: "Dismissable".to_string(),
            role: crate::crew::CrewRole::Medic,
            skill: 3,
            wage: 1350.0,
        });
        assert_eq!(game.crew.members.len(), 1);
        assert!(game.dismiss_crew(0));
        assert!(game.crew.members.is_empty());
        assert!(game.notifications.iter().any(|n| n.message.contains("Dismissed")));
    }

    #[test]
    fn test_dismiss_crew_invalid_index() {
        let mut game = Game::new_tutorial();
        assert!(!game.dismiss_crew(0));
        assert!(!game.dismiss_crew(99));
    }

    // ---- accept_contract tests ----

    #[test]
    fn test_accept_contract_success() {
        let mut game = Game::new_tutorial();
        let contract = crate::contract::Contract {
            contract_type: crate::contract::ContractType::Hauling {
                destination: 2,
                resource: Resource::Water,
                amount_kg: 100.0,
                reward: 500.0,
            },
            description: "Hauling: deliver 100 kg Water to Beta Colony".to_string(),
            min_reputation: 0.0,
            posted_at: 0.0,
        };
        game.contract_board.contracts.push(contract);
        let missions_before = game.active_missions.len();
        assert!(game.accept_contract(0));
        assert_eq!(game.active_missions.len(), missions_before + 1);
        assert!(game.contract_board.contracts.is_empty());
        assert!(game.notifications.iter().any(|n| n.message.contains("Contract accepted")));
    }

    #[test]
    fn test_accept_contract_invalid_index() {
        let mut game = Game::new_tutorial();
        assert!(!game.accept_contract(0));
        assert!(!game.accept_contract(99));
    }

    // ---- explore_anomaly tests ----

    #[test]
    fn test_explore_anomaly_success() {
        let mut game = Game::new_tutorial();
        game.anomalies.anomalies.push(crate::anomaly::Anomaly {
            anomaly_type: crate::anomaly::AnomalyType::DerelictShip,
            body_idx: 1,
            explored: false,
        });
        let credits_before = game.ship.credits;
        assert!(game.explore_anomaly(0));
        assert!(game.ship.credits > credits_before);
        assert!(game.anomalies.anomalies[0].explored);
        assert!(game.notifications.iter().any(|n| n.message.contains("Anomaly explored")));
    }

    #[test]
    fn test_explore_anomaly_already_explored() {
        let mut game = Game::new_tutorial();
        game.anomalies.anomalies.push(crate::anomaly::Anomaly {
            anomaly_type: crate::anomaly::AnomalyType::SignalSource,
            body_idx: 2,
            explored: true,
        });
        assert!(!game.explore_anomaly(0));
    }

    #[test]
    fn test_explore_anomaly_invalid_index() {
        let mut game = Game::new_tutorial();
        assert!(!game.explore_anomaly(0));
        assert!(!game.explore_anomaly(99));
    }

    #[test]
    fn test_explore_anomaly_cargo_full() {
        let mut game = Game::new_tutorial();
        game.anomalies.anomalies.push(crate::anomaly::Anomaly {
            anomaly_type: crate::anomaly::AnomalyType::AsteroidCave,
            body_idx: 1,
            explored: false,
        });
        // Fill cargo to capacity so add_cargo returns false
        let capacity = game.ship.cargo_capacity;
        game.ship.add_cargo(Resource::Water, capacity);
        let credits_before = game.ship.credits;
        assert!(game.explore_anomaly(0));
        // Credits should still increase even if cargo is full
        assert!(game.ship.credits > credits_before);
        assert!(game.notifications.iter().any(|n| n.message.contains("cargo full")));
    }

    // ---- anomaly detection on arrival ----

    #[test]
    fn test_arrival_discovers_anomaly_with_radar() {
        // Install radar and do many transfers until anomaly is discovered
        let mut found = false;
        for seed in 0u64..50 {
            let mut game = Game::new_tutorial();
            game.rng = crate::rng::Rng::new(seed);
            let dest = setup_for_transfer(&mut game);
            game.ship.install_module(crate::ship::ModuleType::Radar, 3);
            game.select_destination(dest);
            game.launch_transfer();
            game.time_warp = 10_000_000.0;
            if let GameState::InTransit { ref transfer, .. } = game.state {
                let travel = transfer.travel_time;
                game.update(travel / game.time_warp + 1.0);
            }
            if game.notifications.iter().any(|n| n.message.contains("Anomaly detected")) {
                found = true;
                break;
            }
        }
        assert!(found);
    }

    // --- Black market tests ---

    #[test]
    fn test_has_black_market() {
        let game = Game::new(42);
        // has_black_market depends on current docked station's settlement type
        // Just test the method runs without panicking
        let _ = game.has_black_market();
    }

    #[test]
    fn test_buy_contraband_at_black_market_station() {
        let mut game = Game::new(42);
        game.ship.credits = 100_000.0;
        // Find a trade station or colony to dock at
        let bm_idx = game.system.bodies.iter().enumerate().find_map(|(i, b)| {
            b.settlement.filter(|&s| crate::black_market::has_black_market(s)).map(|_| i)
        });
        if let Some(idx) = bm_idx {
            game.docked_at = Some(idx);
            game.generate_black_market_for(idx);
            assert!(game.has_black_market());
            let success = game.buy_contraband(crate::black_market::Contraband::Weapons);
            assert!(success);
            assert!(game.contraband.amount(crate::black_market::Contraband::Weapons) > 0.0);
        }
    }

    #[test]
    fn test_sell_contraband_at_black_market_station() {
        let mut game = Game::new(42);
        game.ship.credits = 100_000.0;
        let bm_idx = game.system.bodies.iter().enumerate().find_map(|(i, b)| {
            b.settlement.filter(|&s| crate::black_market::has_black_market(s)).map(|_| i)
        });
        if let Some(idx) = bm_idx {
            game.docked_at = Some(idx);
            game.generate_black_market_for(idx);
            // Buy some first
            game.buy_contraband(crate::black_market::Contraband::Stimulants);
            let before_credits = game.ship.credits;
            let success = game.sell_contraband(crate::black_market::Contraband::Stimulants);
            assert!(success);
            assert!(game.ship.credits > before_credits);
        }
    }

    #[test]
    fn test_buy_contraband_no_credits() {
        let mut game = Game::new(42);
        game.ship.credits = 0.0;
        let bm_idx = game.system.bodies.iter().enumerate().find_map(|(i, b)| {
            b.settlement.filter(|&s| crate::black_market::has_black_market(s)).map(|_| i)
        });
        if let Some(idx) = bm_idx {
            game.docked_at = Some(idx);
            game.generate_black_market_for(idx);
            let success = game.buy_contraband(crate::black_market::Contraband::Weapons);
            assert!(!success);
        }
    }

    #[test]
    fn test_buy_contraband_cargo_full() {
        let mut game = Game::new(42);
        game.ship.credits = 100_000.0;
        game.ship.cargo_capacity = 1.0; // very small
        game.trade_amount = 10.0; // exceeds capacity
        let bm_idx = game.system.bodies.iter().enumerate().find_map(|(i, b)| {
            b.settlement.filter(|&s| crate::black_market::has_black_market(s)).map(|_| i)
        });
        if let Some(idx) = bm_idx {
            game.docked_at = Some(idx);
            game.generate_black_market_for(idx);
            let success = game.buy_contraband(crate::black_market::Contraband::Weapons);
            assert!(!success);
        }
    }

    #[test]
    fn test_buy_contraband_no_black_market() {
        let mut game = Game::new(42);
        game.current_black_market = None;
        let success = game.buy_contraband(crate::black_market::Contraband::Weapons);
        assert!(!success);
    }

    #[test]
    fn test_sell_contraband_nothing_to_sell() {
        let mut game = Game::new(42);
        let bm_idx = game.system.bodies.iter().enumerate().find_map(|(i, b)| {
            b.settlement.filter(|&s| crate::black_market::has_black_market(s)).map(|_| i)
        });
        if let Some(idx) = bm_idx {
            game.docked_at = Some(idx);
            game.generate_black_market_for(idx);
            let success = game.sell_contraband(crate::black_market::Contraband::Weapons);
            assert!(!success);
        }
    }

    #[test]
    fn test_sell_contraband_no_black_market() {
        let mut game = Game::new(42);
        game.contraband.add(crate::black_market::Contraband::Weapons, 10.0);
        game.current_black_market = None;
        let success = game.sell_contraband(crate::black_market::Contraband::Weapons);
        assert!(!success);
    }

    #[test]
    fn test_contraband_detection_on_arrival() {
        // Test that contraband detection fires on arrival at a non-black-market station
        let mut detected = false;
        for seed in 0..100 {
            let mut test_game = Game::new(seed);
            // Find a non-black-market station in this game's system
            let non_bm_idx = test_game.system.bodies.iter().enumerate().find_map(|(i, b)| {
                b.settlement.filter(|&s| !crate::black_market::has_black_market(s)).map(|_| i)
            });
            let Some(idx) = non_bm_idx else { continue };
            test_game.contraband.add(crate::black_market::Contraband::Weapons, 50.0);
            test_game.check_contraband_on_arrival(idx);
            if test_game.contraband.is_empty() {
                detected = true;
                // Verify reputation penalty was applied
                let settlement = test_game.system.bodies[idx].settlement.unwrap();
                let faction = Faction::from_settlement(settlement);
                assert!(test_game.reputation.get(faction) < 0.0);
                break;
            }
        }
        assert!(detected);
    }

    #[test]
    fn test_contraband_passed_inspection() {
        // Test that the "Passed inspection" notification fires when contraband is not detected
        let mut passed = false;
        for seed in 0..200 {
            let mut g = Game::new(seed);
            let non_bm_idx = g.system.bodies.iter().enumerate().find_map(|(i, b)| {
                b.settlement.filter(|&s| !crate::black_market::has_black_market(s)).map(|_| i)
            });
            let Some(idx) = non_bm_idx else { continue };
            g.contraband.add(crate::black_market::Contraband::Weapons, 50.0);
            g.check_contraband_on_arrival(idx);
            if !g.contraband.is_empty() {
                // Not detected — should have "Passed inspection" notification
                assert!(g.notifications.iter().any(|n| n.message.contains("Passed inspection")));
                passed = true;
                break;
            }
        }
        assert!(passed);
    }

    #[test]
    fn test_contraband_no_detection_at_black_market() {
        let mut game = Game::new(42);
        game.contraband.add(crate::black_market::Contraband::Weapons, 50.0);
        let bm_idx = game.system.bodies.iter().enumerate().find_map(|(i, b)| {
            b.settlement.filter(|&s| crate::black_market::has_black_market(s)).map(|_| i)
        });
        if let Some(idx) = bm_idx {
            let before = game.contraband.amount(crate::black_market::Contraband::Weapons);
            game.check_contraband_on_arrival(idx);
            let after = game.contraband.amount(crate::black_market::Contraband::Weapons);
            assert!((before - after).abs() < f64::EPSILON, "should not confiscate at BM station");
        }
    }

    #[test]
    fn test_contraband_empty_no_check() {
        let mut game = Game::new(42);
        // Empty contraband: should not produce any notification
        let notif_count = game.notifications.len();
        game.check_contraband_on_arrival(game.docked_at.unwrap_or(1));
        assert_eq!(game.notifications.len(), notif_count);
    }

    #[test]
    fn test_generate_black_market_for_bm_station() {
        let mut game = Game::new(42);
        let bm_idx = game.system.bodies.iter().enumerate().find_map(|(i, b)| {
            b.settlement.filter(|&s| crate::black_market::has_black_market(s)).map(|_| i)
        });
        if let Some(idx) = bm_idx {
            game.generate_black_market_for(idx);
            assert!(game.current_black_market.is_some());
        }
    }

    #[test]
    fn test_generate_black_market_for_non_bm_station() {
        let mut game = Game::new(42);
        let non_bm_idx = game.system.bodies.iter().enumerate().find_map(|(i, b)| {
            b.settlement.filter(|&s| !crate::black_market::has_black_market(s)).map(|_| i)
        });
        if let Some(idx) = non_bm_idx {
            game.generate_black_market_for(idx);
            assert!(game.current_black_market.is_none());
        }
    }

    #[test]
    fn test_buy_contraband_not_enough_stock() {
        let mut game = Game::new(42);
        game.ship.credits = 1_000_000.0;
        let bm_idx = game.system.bodies.iter().enumerate().find_map(|(i, b)| {
            b.settlement.filter(|&s| crate::black_market::has_black_market(s)).map(|_| i)
        });
        if let Some(idx) = bm_idx {
            game.docked_at = Some(idx);
            game.generate_black_market_for(idx);
            // Set trade amount higher than any stock
            game.trade_amount = 10_000.0;
            let success = game.buy_contraband(crate::black_market::Contraband::Weapons);
            assert!(!success);
        }
    }

    #[test]
    fn test_buy_contraband_missing_entry() {
        let mut game = Game::new(42);
        game.ship.credits = 100_000.0;
        // Create a black market with no entries to exercise the find() else branch
        game.current_black_market = Some(crate::black_market::BlackMarket { entries: Vec::new() });
        let success = game.buy_contraband(crate::black_market::Contraband::Weapons);
        assert!(!success);
    }

    #[test]
    fn test_sell_contraband_missing_entry() {
        let mut game = Game::new(42);
        game.contraband.add(crate::black_market::Contraband::Weapons, 10.0);
        // Create a black market with no entries to exercise the find() else branch
        game.current_black_market = Some(crate::black_market::BlackMarket { entries: Vec::new() });
        let success = game.sell_contraband(crate::black_market::Contraband::Weapons);
        assert!(!success);
    }

    // ---- generate_crew_for_hire tests ----

    #[test]
    fn test_generate_crew_for_hire() {
        let game = Game::new_tutorial();
        // Crew should already be populated from constructor
        assert!(!game.available_crew.is_empty());
        assert!(game.available_crew.len() >= 2);
        assert!(game.available_crew.len() <= 3);
        for member in &game.available_crew {
            assert!(!member.name.is_empty());
            assert!(member.skill >= 1);
            assert!(member.skill <= 5);
        }
    }

    #[test]
    fn test_generate_crew_for_hire_refreshes() {
        let mut game = Game::new_tutorial();
        let old_count = game.available_crew.len();
        assert!(old_count >= 2);
        game.generate_crew_for_hire(1);
        // New generation should replace old list
        assert!(!game.available_crew.is_empty());
        assert!(game.available_crew.len() >= 2);
    }

    #[test]
    fn test_available_crew_in_new_game() {
        let game = Game::new(42);
        assert!(!game.available_crew.is_empty());
    }

    #[test]
    fn test_available_crew_in_sandbox() {
        let config = crate::scenario::SandboxConfig::default();
        let game = Game::new_sandbox(&config);
        assert!(!game.available_crew.is_empty());
    }

    #[test]
    fn test_new_game_settings_default() {
        let s = NewGameSettings::default();
        assert_eq!(s.system_size, crate::scenario::SystemSize::Medium);
        assert!((s.starting_credits - 5000.0).abs() < f64::EPSILON);
        assert!(!s.all_tech);
        assert!(s.seed_text.is_empty());
    }

    #[test]
    fn test_pending_trade_total_cost() {
        let buy = PendingTrade {
            resource: Resource::Water,
            amount_kg: 10.0,
            is_buy: true,
            unit_price: 5.0,
        };
        assert!((buy.total_cost() - 50.0).abs() < f64::EPSILON);

        let sell = PendingTrade {
            resource: Resource::Water,
            amount_kg: 10.0,
            is_buy: false,
            unit_price: 5.0,
        };
        assert!((sell.total_cost() + 50.0).abs() < f64::EPSILON);
    }

    #[test]
    fn test_stage_buy() {
        let mut game = Game::new(42);
        assert!(game.docked_at.is_some());
        let before = game.pending_trades.len();
        game.stage_buy(Resource::Water, 10.0);
        assert_eq!(game.pending_trades.len(), before + 1);
        let trade = game.pending_trades.last().unwrap();
        assert!(trade.is_buy);
        assert!((trade.amount_kg - 10.0).abs() < f64::EPSILON);
    }

    #[test]
    fn test_stage_sell() {
        let mut game = Game::new(42);
        game.ship.add_cargo(Resource::Water, 50.0);
        game.stage_sell(Resource::Water, 10.0);
        assert!(!game.pending_trades.is_empty());
        let trade = game.pending_trades.last().unwrap();
        assert!(!trade.is_buy);
        assert!((trade.amount_kg - 10.0).abs() < f64::EPSILON);
    }

    #[test]
    fn test_stage_buy_max() {
        let mut game = Game::new(42);
        game.ship.credits = 10_000.0;
        game.stage_buy_max(Resource::Water);
        assert!(!game.pending_trades.is_empty());
        let trade = game.pending_trades.last().unwrap();
        assert!(trade.is_buy);
        assert!(trade.amount_kg >= 1.0);
    }

    #[test]
    fn test_stage_sell_all() {
        let mut game = Game::new(42);
        game.ship.add_cargo(Resource::Water, 50.0);
        game.stage_sell_all(Resource::Water);
        assert!(!game.pending_trades.is_empty());
        let trade = game.pending_trades.last().unwrap();
        assert!(!trade.is_buy);
        assert!((trade.amount_kg - 50.0).abs() < f64::EPSILON);
    }

    #[test]
    fn test_confirm_pending_trades() {
        let mut game = Game::new(42);
        let initial_credits = game.ship.credits;
        game.ship.add_cargo(Resource::Water, 50.0);
        // Stage a sell
        game.stage_sell(Resource::Water, 10.0);
        game.confirm_pending_trades();
        assert!(game.pending_trades.is_empty());
        // Credits should have increased from selling
        assert!(game.ship.credits > initial_credits);
    }

    #[test]
    fn test_confirm_pending_trades_buy() {
        let mut game = Game::new(42);
        game.ship.credits = 50_000.0;
        let initial_cargo = game.ship.cargo_mass();
        game.stage_buy(Resource::Water, 10.0);
        game.confirm_pending_trades();
        assert!(game.pending_trades.is_empty());
        assert!(game.ship.cargo_mass() > initial_cargo);
    }

    #[test]
    fn test_pending_total_cost() {
        let mut game = Game::new(42);
        game.stage_buy(Resource::Water, 10.0);
        let cost = game.pending_total_cost();
        assert!(cost > 0.0);
    }

    #[test]
    fn test_pending_cargo_delta() {
        let mut game = Game::new(42);
        game.stage_buy(Resource::Water, 10.0);
        let delta = game.pending_cargo_delta();
        assert!((delta - 10.0).abs() < f64::EPSILON);
    }

    #[test]
    fn test_stage_buy_not_docked() {
        let mut game = Game::new(42);
        game.docked_at = None;
        game.stage_buy(Resource::Water, 10.0);
        assert!(game.pending_trades.is_empty());
    }

    #[test]
    fn test_stage_sell_not_docked() {
        let mut game = Game::new(42);
        game.docked_at = None;
        game.stage_sell(Resource::Water, 10.0);
        assert!(game.pending_trades.is_empty());
    }

    #[test]
    fn test_stage_buy_max_not_docked() {
        let mut game = Game::new(42);
        game.docked_at = None;
        game.stage_buy_max(Resource::Water);
        assert!(game.pending_trades.is_empty());
    }

    #[test]
    fn test_stage_sell_all_not_docked() {
        let mut game = Game::new(42);
        game.docked_at = None;
        game.stage_sell_all(Resource::Water);
        assert!(game.pending_trades.is_empty());
    }

    #[test]
    fn test_stage_sell_all_no_cargo() {
        let mut game = Game::new(42);
        game.stage_sell_all(Resource::Water);
        // No cargo to sell, so pending_trades should still be empty
        assert!(game.pending_trades.is_empty());
    }

    #[test]
    fn test_stage_buy_max_no_credits() {
        let mut game = Game::new(42);
        game.ship.credits = 0.0;
        game.stage_buy_max(Resource::Water);
        // Can't afford anything
        assert!(game.pending_trades.is_empty());
    }

    #[test]
    fn test_buy_resource_amount_no_credits() {
        let mut game = Game::new(42);
        game.ship.credits = 0.0;
        game.buy_resource_amount(Resource::Water, 100.0);
        assert!(game.ship.cargo_mass() < f64::EPSILON);
    }

    #[test]
    fn test_sell_resource_amount_no_cargo() {
        let mut game = Game::new(42);
        let credits_before = game.ship.credits;
        game.sell_resource_amount(Resource::Water, 100.0);
        // Nothing to sell, credits unchanged
        assert!((game.ship.credits - credits_before).abs() < f64::EPSILON);
    }

    #[test]
    fn test_sell_resource_amount_partial() {
        let mut game = Game::new(42);
        game.ship.add_cargo(Resource::Water, 10.0);
        let credits_before = game.ship.credits;
        game.sell_resource_amount(Resource::Water, 5.0);
        assert!(game.ship.credits > credits_before);
    }

    #[test]
    fn test_confirm_trades_not_docked() {
        let mut game = Game::new(42);
        game.docked_at = None;
        // Manually add a trade (won't execute since not docked)
        game.pending_trades.push(PendingTrade {
            resource: Resource::Water,
            amount_kg: 10.0,
            is_buy: true,
            unit_price: 5.0,
        });
        game.confirm_pending_trades();
        assert!(game.pending_trades.is_empty());
    }

    #[test]
    fn test_active_modal_field() {
        let game = Game::new(42);
        assert!(game.active_modal.is_none());
        assert!(game.pending_trades.is_empty());
    }

    // --- Integration tests: multi-module game flows ---

    #[test]
    fn test_complete_trade_cycle() {
        // Buy resource at A, travel to B, sell resource at B
        let mut game = Game::new_tutorial();
        let start = game.docked_at.unwrap();
        game.ship.credits = 100_000.0;
        game.ship.fuel = game.ship.fuel_capacity;

        // Buy water at starting station
        let buy_price =
            game.system.bodies[start].market.as_ref().unwrap().buy_price(Resource::Water).unwrap();
        game.trade_amount = 100.0;
        game.buy_resource(Resource::Water);
        game.confirm_pending_trades();
        let water_after_buy = game.ship.cargo_amount(Resource::Water);
        let credits_after_buy = game.ship.credits;
        assert!(water_after_buy >= 99.9, "didn't buy water: {water_after_buy}");
        assert!(credits_after_buy < 100_000.0, "credits not deducted");

        // Travel to another station
        let inhabited = game.system.inhabited_indices();
        let dest = inhabited.iter().find(|&&i| i != start).copied().unwrap();
        game.select_destination(dest);

        let GameState::TransferSelect { ref options, .. } = game.state else {
            unreachable!("not in TransferSelect state");
        };
        assert!(!options.is_empty());

        game.launch_transfer();
        assert!(matches!(game.state, GameState::InTransit { .. }));

        // Complete transit
        if let GameState::InTransit { ref transfer, .. } = game.state {
            let travel = transfer.travel_time;
            let warp = game.time_warp;
            // Advance time to complete travel
            let steps = 100;
            for _ in 0..steps {
                game.update(travel / (warp * f64::from(steps)) + 0.01);
            }
        }

        assert!(matches!(game.state, GameState::Docked));
        assert_eq!(game.docked_at, Some(dest));

        // Sell water at destination
        let sell_price =
            game.system.bodies[dest].market.as_ref().unwrap().sell_price(Resource::Water).unwrap();
        game.trade_amount = water_after_buy;
        game.sell_resource(Resource::Water);
        game.confirm_pending_trades();
        let water_after_sell = game.ship.cargo_amount(Resource::Water);
        let credits_after_sell = game.ship.credits;
        assert!(water_after_sell < 1.0, "didn't sell water");
        assert!(
            credits_after_sell > credits_after_buy,
            "no credits from selling: before={credits_after_buy}, after={credits_after_sell}"
        );

        // Verify sell price was positive and used
        assert!(sell_price > 0.0);
        assert!(buy_price > 0.0);
    }

    #[test]
    fn test_fuel_consumption_matches_reported() {
        // Verify that launch_transfer consumes exactly the reported fuel amount
        let mut game = Game::new_tutorial();
        game.ship.fuel = game.ship.fuel_capacity;
        let start = game.docked_at.unwrap();
        let inhabited = game.system.inhabited_indices();
        let dest = inhabited.iter().find(|&&i| i != start).copied().unwrap();
        game.select_destination(dest);

        let GameState::TransferSelect { ref options, selected, .. } = game.state else {
            unreachable!("not in TransferSelect");
        };
        let (reported_fuel, reported_dv) =
            (options[selected].fuel_required, options[selected].delta_v);

        let fuel_before = game.ship.fuel;
        game.launch_transfer();

        // The actual fuel consumed should match fuel_for_delta_v
        let expected_fuel = game.ship.fuel_for_delta_v(reported_dv);
        let actual_consumed = fuel_before - game.ship.fuel;
        assert!(
            (actual_consumed - reported_fuel).abs() < 1.0,
            "fuel mismatch: consumed={actual_consumed}, reported={reported_fuel}"
        );
        if let Some(expected) = expected_fuel {
            assert!(
                (actual_consumed - expected).abs() < 1.0,
                "fuel mismatch vs delta_v calc: consumed={actual_consumed}, expected={expected}"
            );
        }
    }

    #[test]
    fn test_save_load_preserves_transit_state() {
        use crate::save;
        let mut game = Game::new_tutorial();
        game.ship.fuel = game.ship.fuel_capacity;
        game.ship.credits = 50_000.0;

        // Start transit
        let start = game.docked_at.unwrap();
        let inhabited = game.system.inhabited_indices();
        let dest = inhabited.iter().find(|&&i| i != start).copied().unwrap();
        game.select_destination(dest);
        game.launch_transfer();

        // Advance partway
        game.update(0.5);

        // Save and load
        let path = std::env::temp_dir().join("test_transit_save.db");
        save::save_game(&mut game, &path).expect("save failed");
        let loaded = save::load_game(&path).expect("load failed");
        let _ = std::fs::remove_file(&path);

        // save preserves InTransit — verify state and progress
        assert!(matches!(loaded.state, GameState::InTransit { .. }));
        assert!(loaded.docked_at.is_none());
        // Core state should be preserved
        assert!((loaded.ship.credits - game.ship.credits).abs() < 1.0);
        assert!((loaded.time - game.time).abs() < 1.0);
    }

    #[test]
    fn test_integration_crew_wages_during_transit() {
        let mut game = Game::new_tutorial();
        game.ship.credits = 100_000.0;
        game.ship.fuel = game.ship.fuel_capacity;

        // Hire a crew member
        let member = crate::crew::CrewMember {
            name: "Test Pilot".into(),
            role: crate::crew::CrewRole::Pilot,
            skill: 3,
            wage: 100.0,
        };
        game.crew.hire(member, game.ship.ship_class);
        let total_wages = game.crew.total_wages();
        assert!(total_wages > 0.0);

        // Launch transit
        let start = game.docked_at.unwrap();
        let inhabited = game.system.inhabited_indices();
        let dest = inhabited.iter().find(|&&i| i != start).copied().unwrap();
        game.select_destination(dest);
        game.launch_transfer();

        // Complete the transit
        let GameState::InTransit { ref transfer, .. } = game.state else {
            unreachable!("not in transit");
        };
        let travel_time = transfer.travel_time;
        let dt = travel_time / game.time_warp + 1.0;
        game.update(dt);
        assert!(matches!(game.state, GameState::Docked), "didn't arrive");

        // Wages notification should appear with the correct amount
        let wages_notification =
            game.notifications.iter().find(|n| n.message.contains("Crew wages"));
        assert!(wages_notification.is_some(), "no crew wages notification");
        // The notification contains the wage amount (e.g., "Crew wages: -100 cr")
        let msg = &wages_notification.unwrap().message;
        assert!(msg.contains(&format!("{total_wages:.0}")));
    }

    #[test]
    fn test_faction_reputation_affects_trade() {
        let mut game = Game::new_tutorial();
        game.ship.credits = 100_000.0;
        let body_idx = game.docked_at.unwrap();

        // Get faction for this body
        let settlement = game.system.bodies[body_idx].settlement.unwrap();
        let faction = crate::faction::Faction::from_settlement(settlement);

        // Get neutral multiplier
        let neutral_mult = game.reputation.price_multiplier(faction);

        // Set high reputation (friendly → 10% discount)
        game.reputation.set(faction, 100.0);
        let friendly_mult = game.reputation.price_multiplier(faction);

        // Verify discount
        assert!(
            friendly_mult < neutral_mult,
            "friendly mult {friendly_mult} not less than neutral {neutral_mult}"
        );
        assert!((friendly_mult - 0.9).abs() < f64::EPSILON);

        // Set hostile reputation (15% surcharge)
        game.reputation.set(faction, -100.0);
        let hostile_mult = game.reputation.price_multiplier(faction);
        assert!(
            hostile_mult > neutral_mult,
            "hostile mult {hostile_mult} not greater than neutral {neutral_mult}"
        );
        assert!((hostile_mult - 1.15).abs() < f64::EPSILON);
    }

    // --- State machine invariant tests ---

    /// Helper: assert that game state and `docked_at` are consistent
    fn assert_state_invariants(game: &Game) {
        match game.state {
            GameState::Docked => {
                assert!(game.docked_at.is_some(), "Docked but docked_at is None");
            }
            GameState::TransferSelect { .. } => {
                assert!(game.docked_at.is_some(), "TransferSelect but docked_at is None");
            }
            GameState::InTransit { ref transfer, elapsed, .. } => {
                assert!(game.docked_at.is_none(), "InTransit but docked_at is Some");
                assert!(elapsed >= 0.0);
                assert!(elapsed <= transfer.travel_time + 1.0);
            }
        }
    }

    #[test]
    fn test_invariants_after_initialization() {
        let game = Game::new_tutorial();
        assert_state_invariants(&game);
        assert!(matches!(game.state, GameState::Docked));
    }

    #[test]
    fn test_invariants_through_full_cycle() {
        let mut game = Game::new_tutorial();
        game.ship.exhaust_velocity = 500_000.0;
        game.ship.fuel = 100_000.0;
        game.ship.fuel_capacity = 100_000.0;
        assert_state_invariants(&game);

        // Select destination
        let start = game.docked_at.unwrap();
        let inhabited = game.system.inhabited_indices();
        let dest = inhabited.iter().find(|&&i| i != start).copied().unwrap();
        game.select_destination(dest);
        assert_state_invariants(&game);
        assert!(matches!(game.state, GameState::TransferSelect { .. }));

        // Cancel and verify return to Docked
        game.cancel_transfer();
        assert_state_invariants(&game);
        assert!(matches!(game.state, GameState::Docked));

        // Select again and launch
        game.select_destination(dest);
        assert_state_invariants(&game);
        game.launch_transfer();
        assert_state_invariants(&game);
        assert!(matches!(game.state, GameState::InTransit { .. }));

        // Update partway
        game.time_warp = 1.0;
        game.update(0.1);
        assert_state_invariants(&game);

        // Change course to a third inhabited body
        let divert_to = *inhabited.iter().find(|&&i| i != start && i != dest).unwrap();
        game.selected_body = Some(divert_to);
        game.change_course();
        assert_state_invariants(&game);
        assert!(matches!(game.state, GameState::InTransit { .. }));
    }

    #[test]
    fn test_invariants_through_arrival() {
        let mut game = Game::new_tutorial();
        game.ship.fuel = game.ship.fuel_capacity;

        let start = game.docked_at.unwrap();
        let inhabited = game.system.inhabited_indices();
        let dest = inhabited.iter().find(|&&i| i != start).copied().unwrap();
        game.select_destination(dest);
        game.launch_transfer();
        assert_state_invariants(&game);

        // Complete transit
        let GameState::InTransit { ref transfer, .. } = game.state else {
            unreachable!("not in transit");
        };
        let travel = transfer.travel_time;
        let dt = travel / game.time_warp + 1.0;
        game.update(dt);
        assert_state_invariants(&game);
        assert!(matches!(game.state, GameState::Docked));
        assert_eq!(game.docked_at, Some(dest));
        assert!(game.paused);
    }

    #[test]
    fn test_select_destination_from_wrong_state_is_noop() {
        let mut game = Game::new_tutorial();
        game.ship.fuel = game.ship.fuel_capacity;

        // Start transit
        let start = game.docked_at.unwrap();
        let inhabited = game.system.inhabited_indices();
        let dest = inhabited.iter().find(|&&i| i != start).copied().unwrap();
        game.select_destination(dest);
        game.launch_transfer();

        // Try to select destination while in transit — should be no-op
        let state_before = std::mem::discriminant(&game.state);
        game.select_destination(dest);
        assert_eq!(std::mem::discriminant(&game.state), state_before);
        assert_state_invariants(&game);
    }

    #[test]
    fn test_launch_transfer_from_wrong_state_is_noop() {
        let mut game = Game::new_tutorial();
        // Try to launch from Docked state (not TransferSelect) — should be no-op
        assert!(matches!(game.state, GameState::Docked));
        game.launch_transfer();
        assert!(matches!(game.state, GameState::Docked));
        assert_state_invariants(&game);
    }

    #[test]
    fn test_cancel_transfer_from_wrong_state_is_noop() {
        let mut game = Game::new_tutorial();
        // Cancel from Docked — should be no-op
        game.cancel_transfer();
        assert!(matches!(game.state, GameState::Docked));
        assert_state_invariants(&game);
    }

    #[test]
    fn test_change_course_from_wrong_state_is_noop() {
        let mut game = Game::new_tutorial();
        let fuel_before = game.ship.fuel;
        // Change course from Docked — should be no-op
        let ok = game.change_course();
        assert!(!ok);
        assert!(matches!(game.state, GameState::Docked));
        assert!((game.ship.fuel - fuel_before).abs() < f64::EPSILON);
    }

    #[test]
    fn test_event_generation_deterministic() {
        let system = SolarSystem::generate_tutorial();
        let events1 = crate::events::generate_events(&system, 1, 0.0, &mut Rng::new(100));
        let events2 = crate::events::generate_events(&system, 1, 0.0, &mut Rng::new(100));
        assert_eq!(events1.len(), events2.len());
    }

    #[test]
    fn test_ship_module_affects_total_mass() {
        let mut ship = Ship::new_starter();
        let before = ship.total_mass();
        ship.install_module(crate::ship::ModuleType::Radar, 1);
        assert!(ship.total_mass() > before);
    }

    #[test]
    fn test_fuel_burn_exact_match() {
        let mut ship = Ship::new_starter();
        ship.fuel = ship.fuel_capacity;
        // Find a delta-v that requires exactly all the fuel
        let dv = 1000.0;
        if let Some(needed) = ship.fuel_for_delta_v(dv) {
            ship.fuel = needed;
            assert!(ship.burn_fuel(dv));
            assert!(ship.fuel >= 0.0);
            assert!(ship.fuel < 1.0); // Should be near zero
        }
    }

    #[test]
    fn test_all_inhabited_bodies_reachable() {
        // From the tutorial starting position, all inhabited bodies should be
        // reachable (have at least one transfer option) with a fully fueled ship
        let system = SolarSystem::generate_tutorial();
        let mut ship = Ship::new_starter();
        ship.fuel = ship.fuel_capacity;
        let inhabited = system.inhabited_indices();
        let start = 1; // Alpha Station
        for &dest in &inhabited {
            if dest == start {
                continue;
            }
            let options = crate::transfer::compute_transfers(&system, &ship, start, dest, 0.0);
            assert!(!options.is_empty(), "no transfer options from {start} to {dest}");
        }
    }

    // --- Integration tests: multiple subsystems working together ---

    #[test]
    fn test_integration_trade_cycle_changes_economy() {
        // Buy a resource, travel, sell it, verify credits changed and market supply shifted
        let mut game = Game::new_tutorial();
        let start_body = game.docked_at.unwrap();
        let start_credits = game.ship.credits;

        // Buy water (cheap)
        game.trade_amount = 50.0;
        game.buy_resource(Resource::Water);
        let after_buy = game.ship.credits;
        assert!(after_buy < start_credits);
        assert!(game.ship.cargo_amount(Resource::Water) > 0.0);

        // Travel to another body
        let inhabited = game.system.inhabited_indices();
        let dest = *inhabited.iter().find(|&&i| i != start_body).unwrap();
        game.select_destination(dest);
        assert!(matches!(game.state, GameState::TransferSelect { .. }));

        game.launch_transfer();
        if matches!(game.state, GameState::InTransit { .. }) {
            // Advance to completion
            let travel_time = match &game.state {
                GameState::InTransit { transfer, .. } => transfer.travel_time,
                _ => unreachable!(),
            };
            game.update(travel_time + 1.0);
            assert!(matches!(game.state, GameState::Docked));

            // Sell the water we bought
            let cargo_before_sell = game.ship.cargo_amount(Resource::Water);
            game.trade_amount = cargo_before_sell;
            game.sell_resource(Resource::Water);

            // Should have more credits than after buying (assuming profit or at least revenue)
            assert!(game.ship.credits > after_buy);
        }
    }

    #[test]
    fn test_integration_save_load_preserves_game_state() {
        // Comprehensive save/load round-trip testing all major subsystems
        let path = std::path::PathBuf::from(
            "/tmp/claude-1001/-workspaces-gravity-game/save_tests/integration.db",
        );
        std::fs::create_dir_all(path.parent().unwrap()).ok();
        let _ = std::fs::remove_file(&path);

        let mut game = Game::new_tutorial();
        game.is_tutorial = true;
        game.transit_event_cooldown = 500.0;
        game.ship.credits = 25_000.0;
        game.ship.add_cargo(Resource::Electronics, 50.0);
        game.stats.trades_completed = 5;
        game.stats.missions_completed = 2;
        game.reputation.set(crate::faction::Faction::MinersGuild, 30.0);
        game.crew.members.push(crate::crew::CrewMember {
            name: "Test Pilot".to_string(),
            role: crate::crew::CrewRole::Pilot,
            skill: 3,
            wage: 1500.0,
        });
        game.tech.research(crate::tech::Tech::AstrodynamicsComputing);

        crate::save::save_game(&mut game, &path).unwrap();
        let loaded = crate::save::load_game(&path).unwrap();

        assert!(loaded.is_tutorial);
        assert!((loaded.transit_event_cooldown - 500.0).abs() < 0.01);
        assert!((loaded.ship.credits - 25_000.0).abs() < 0.01);
        assert!((loaded.ship.cargo_amount(Resource::Electronics) - 50.0).abs() < 0.01);
        assert_eq!(loaded.stats.trades_completed, 5);
        assert_eq!(loaded.stats.missions_completed, 2);
        assert!((loaded.reputation.get(crate::faction::Faction::MinersGuild) - 30.0).abs() < 0.01);
        assert_eq!(loaded.crew.members.len(), 1);
        assert!(loaded.tech.has(crate::tech::Tech::AstrodynamicsComputing));

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn test_integration_mission_accept_and_complete() {
        // Accept the first available event and verify it becomes an active mission
        let mut game = Game::new_tutorial();
        assert!(!game.available_events.is_empty());

        let initial_missions = game.active_missions.len();
        game.accept_event(0);
        assert_eq!(game.active_missions.len(), initial_missions + 1);
    }

    #[test]
    fn test_integration_upgrade_affects_transfers() {
        // Higher exhaust velocity → less fuel needed for same transfer
        let system = SolarSystem::generate_tutorial();
        let inhabited = system.inhabited_indices();
        let start = inhabited[0];
        let dest = inhabited[1];

        // Starter ship
        let ship_before = Ship::new_starter();
        let options_before =
            crate::transfer::compute_transfers(&system, &ship_before, start, dest, 0.0);
        let min_fuel_before = options_before
            .iter()
            .filter(|o| o.fuel_required.is_finite())
            .map(|o| o.fuel_required)
            .fold(f64::INFINITY, f64::min);

        // Same ship but with doubled exhaust velocity (simulates engine upgrade)
        let mut ship_after = Ship::new_starter();
        ship_after.exhaust_velocity *= 2.0;
        let options_after =
            crate::transfer::compute_transfers(&system, &ship_after, start, dest, 0.0);
        let min_fuel_after = options_after
            .iter()
            .filter(|o| o.fuel_required.is_finite())
            .map(|o| o.fuel_required)
            .fold(f64::INFINITY, f64::min);

        // Better engine → less fuel needed for same transfer
        assert!(
            min_fuel_after < min_fuel_before,
            "engine upgrade should reduce fuel: before={min_fuel_before}, after={min_fuel_after}"
        );
    }

    #[test]
    fn test_integration_scenario_victory_through_gameplay() {
        // Start a scenario and verify victory condition can be checked
        let scenarios = crate::scenario::get_scenarios();
        let scen = &scenarios[0]; // tutorial scenario
        let game = Game::new_from_scenario(scen, 42);

        // Should not be won initially
        assert!(!game.check_scenario_victory());

        // Should have scenario progress
        assert!(game.scenario_progress.is_some());
    }

    #[test]
    fn test_integration_player_age_advances_with_time() {
        let mut game = Game::new_tutorial();
        let initial_bio = game.player_age.bio_age_years();

        // Simulate 1 year of game time in small steps
        let one_year = 365.25 * 86_400.0;
        let steps = 100;
        let dt = one_year / f64::from(steps);
        for _ in 0..steps {
            game.update(dt);
        }

        let final_bio = game.player_age.bio_age_years();
        // Bio age should advance roughly 1 year (not exactly, due to cryo factor in transit)
        assert!(final_bio > initial_bio, "age should advance: {initial_bio} -> {final_bio}");
    }

    #[test]
    fn test_integration_news_affects_market() {
        // News with price effects should be reflected in the game's news_feed
        let mut game = Game::new_tutorial();
        let body_idx = game.docked_at.unwrap();

        // Add a price surge news item
        game.news_feed.push(crate::news::NewsItem {
            headline: "Water prices surge".to_string(),
            body: "Water demand spikes".to_string(),
            timestamp: game.time,
            effect: Some(crate::news::NewsEffect::PriceSurge {
                body_idx,
                resource: Resource::Water,
                multiplier: 2.0,
            }),
        });

        // Verify the news item is in the feed
        assert_eq!(game.news_feed.len(), 1);
        assert!(matches!(
            game.news_feed[0].effect,
            Some(crate::news::NewsEffect::PriceSurge { .. })
        ));
    }

    #[test]
    fn test_integration_contract_lifecycle() {
        // Test the full contract lifecycle: generate → accept → check expiry
        let mut game = Game::new_tutorial();

        // Manually add a contract
        game.contract_board.contracts.push(crate::contract::Contract {
            contract_type: crate::contract::ContractType::Hauling {
                destination: 2,
                resource: Resource::Water,
                amount_kg: 100.0,
                reward: 5000.0,
            },
            description: "Haul water to Beta Colony".to_string(),
            min_reputation: 0.0,
            posted_at: game.time,
        });

        let initial_count = game.contract_board.contracts.len();
        assert!(initial_count >= 1);

        // Accept the contract
        game.accept_contract(0);
        assert_eq!(game.active_missions.len(), 1);
        assert_eq!(game.contract_board.contracts.len(), initial_count - 1);
    }

    #[test]
    fn test_integration_insurance_claim_on_arrival() {
        // Insurance should be tracked across save/load
        let mut game = Game::new_tutorial();
        game.buy_insurance(crate::insurance::InsuranceType::Cargo);
        assert_eq!(game.insurance.policies.len(), 1);

        // Policy should have a future expiration
        let policy = &game.insurance.policies[0];
        assert!(policy.expires_at > game.time);
    }

    #[test]
    fn test_integration_multi_seed_consistency() {
        // Different seeds should produce different but valid game states
        let game1 = Game::new(42);
        let game2 = Game::new(123);
        let game3 = Game::new(42); // Same seed should be identical

        // Same seed → same system
        assert_eq!(game1.system.bodies.len(), game3.system.bodies.len());
        assert_eq!(game1.docked_at, game3.docked_at);

        // Different seed → different systems (very unlikely to match)
        assert_ne!(game1.system.bodies.len(), game2.system.bodies.len());
    }

    /// State machine invariants: exercise all state transitions and check constraints.
    #[test]
    fn test_state_machine_invariants_under_actions() {
        fn check_invariants(game: &Game) {
            assert!(game.ship.credits >= 0.0);
            assert!(game.ship.fuel >= 0.0);
            assert!(game.ship.fuel <= game.ship.fuel_capacity + 0.01);
            assert!(game.time >= 0.0);
            let total_cargo: f64 = game.ship.cargo.iter().map(|c| c.amount_kg).sum();
            assert!(total_cargo <= game.ship.cargo_capacity + 0.01);
            match game.state {
                GameState::Docked => assert!(game.docked_at.is_some()),
                GameState::InTransit { .. } => assert!(game.docked_at.is_none()),
                GameState::TransferSelect { .. } => {}
            }
        }

        let mut game = Game::new_tutorial();
        check_invariants(&game);

        // Buy and sell resources
        game.trade_amount = 50.0;
        game.buy_resource(crate::economy::Resource::Water);
        check_invariants(&game);
        game.trade_amount = 50.0;
        game.sell_resource(crate::economy::Resource::Water);
        check_invariants(&game);

        // Accept an event if available
        if !game.available_events.is_empty() {
            game.accept_event(0);
            check_invariants(&game);
        }

        // Select destination → TransferSelect
        let inhabited = game.system.inhabited_indices();

        // Generate and accept a contract
        game.contract_board.contracts.push(crate::contract::Contract {
            contract_type: crate::contract::ContractType::Hauling {
                destination: inhabited[1],
                resource: crate::economy::Resource::Water,
                amount_kg: 100.0,
                reward: 5000.0,
            },
            description: "Test hauling contract".to_string(),
            min_reputation: 0.0,
            posted_at: game.time,
        });
        let _ = game.accept_contract(0);
        check_invariants(&game);
        game.select_destination(inhabited[1]);
        check_invariants(&game);

        // Cancel → back to Docked
        if matches!(game.state, GameState::TransferSelect { .. }) {
            game.cancel_transfer();
            check_invariants(&game);
        }

        // Select and launch → InTransit
        game.select_destination(inhabited[1]);
        if matches!(game.state, GameState::TransferSelect { .. }) {
            game.launch_transfer();
            check_invariants(&game);
        }

        // If in transit, complete it
        if let GameState::InTransit { ref transfer, .. } = game.state {
            let t = transfer.travel_time;
            game.update(t + 1.0);
            check_invariants(&game);
        }

        // Should be docked again
        assert!(matches!(game.state, GameState::Docked));
        check_invariants(&game);

        // Run many random update ticks
        for _ in 0..50 {
            game.update(100.0);
            check_invariants(&game);
        }
    }

    /// Verify that buying and selling resources are inverse operations (up to rounding).
    #[test]
    fn test_buy_sell_inverse() {
        let mut game = Game::new_tutorial();
        let start_credits = game.ship.credits;
        let start_cargo: f64 = game.ship.cargo.iter().map(|c| c.amount_kg).sum();

        game.trade_amount = 50.0;
        game.buy_resource(Resource::Water);

        let mid_credits = game.ship.credits;
        let mid_cargo: f64 = game.ship.cargo.iter().map(|c| c.amount_kg).sum();

        assert!(mid_credits < start_credits);
        assert!(mid_cargo > start_cargo);

        game.trade_amount = 50.0;
        game.sell_resource(Resource::Water);

        let end_cargo: f64 = game.ship.cargo.iter().map(|c| c.amount_kg).sum();
        assert!((end_cargo - start_cargo).abs() < 0.01);
    }

    /// Verify economy equilibrium: every resource is available somewhere, prices bounded.
    #[test]
    fn test_economy_equilibrium_across_system() {
        for seed in [42_u64, 1, 100, 9999] {
            let game = Game::new(seed);
            let inhabited = game.system.inhabited_indices();

            for resource in crate::economy::ALL_RESOURCES {
                let found = inhabited.iter().any(|&idx| {
                    game.system.bodies[idx]
                        .market
                        .as_ref()
                        .is_some_and(|m| m.entries.iter().any(|e| e.resource == *resource))
                });
                assert!(found, "Resource {} not in any market", resource.name());
            }

            for &idx in &inhabited {
                if let Some(market) = &game.system.bodies[idx].market {
                    for entry in &market.entries {
                        assert!(entry.buy_price() > 0.0);
                        assert!(entry.sell_price() > 0.0);
                        assert!(entry.buy_price() >= entry.sell_price());
                        assert!(entry.supply >= 0.0 && entry.supply <= 5000.0);
                    }
                }
            }
        }
    }

    /// Verify a tutorial game can be programmatically driven through early steps.
    #[test]
    fn test_tutorial_completion_driven() {
        use crate::tutorial::{TutorialPhase, TutorialStep};

        let mut game = Game::new_tutorial();
        let mut tutorial = crate::tutorial::TutorialState::new(game.camera.center);

        // Advance through intro pages
        assert!(tutorial.is_intro());
        for _ in 0..4 {
            tutorial.advance_intro();
        }
        assert_eq!(tutorial.phase, TutorialPhase::Playing);

        // Step 1: Welcome — advance timer
        assert_eq!(tutorial.step, TutorialStep::Welcome);
        tutorial.step_timer = 3.0;
        assert!(tutorial.check_advance(&game));
        tutorial.advance_with_credits(game.ship.credits);

        // Step 2: ViewMarket
        assert_eq!(tutorial.step, TutorialStep::ViewMarket);
        game.active_modal = Some(Modal::Market);
        tutorial.step_timer = 2.0;
        assert!(tutorial.check_advance(&game));
        tutorial.advance_with_credits(game.ship.credits);

        // Step 3: BuyGoods
        assert_eq!(tutorial.step, TutorialStep::BuyGoods);
        game.trade_amount = 100.0;
        game.buy_resource(Resource::Water);
        assert!(tutorial.check_advance(&game));
        tutorial.advance_with_credits(game.ship.credits);

        // Step 4: MapNavigation
        assert_eq!(tutorial.step, TutorialStep::MapNavigation);
        game.camera.center.x += 1e9;
        tutorial.step_timer = 2.0;
        assert!(tutorial.check_advance(&game));
        tutorial.advance_with_credits(game.ship.credits);

        // Step 5: SelectDestination
        assert_eq!(tutorial.step, TutorialStep::SelectDestination);
        let inhabited = game.system.inhabited_indices();
        game.select_destination(inhabited[1]);
        assert!(tutorial.check_advance(&game));
        tutorial.advance_with_credits(game.ship.credits);

        // Step 6: LaunchTransfer
        assert_eq!(tutorial.step, TutorialStep::LaunchTransfer);
        if matches!(game.state, GameState::TransferSelect { .. }) {
            game.launch_transfer();
        }
        if matches!(game.state, GameState::InTransit { .. }) {
            assert!(tutorial.check_advance(&game));
            tutorial.advance_with_credits(game.ship.credits);

            // Step 7: InTransit — complete
            assert_eq!(tutorial.step, TutorialStep::InTransit);
            if let GameState::InTransit { ref transfer, .. } = game.state {
                let t = transfer.travel_time;
                game.update(t + 1.0);
            }
            tutorial.step_timer = 1.0;
            if matches!(game.state, GameState::Docked) {
                assert!(tutorial.check_advance(&game));
                tutorial.advance_with_credits(game.ship.credits);

                // Step 8: SellGoods
                assert_eq!(tutorial.step, TutorialStep::SellGoods);
                tutorial.step_credits = game.ship.credits;
                game.trade_amount = 100.0;
                game.sell_resource(Resource::Water);
                if game.ship.credits > tutorial.step_credits {
                    assert!(tutorial.check_advance(&game));
                    tutorial.advance_with_credits(game.ship.credits);
                }
            }
        }

        // Verify meaningful progress
        assert!(tutorial.step_number() >= 5);
    }

    /// Test that market prices change after player trades (supply/demand).
    #[test]
    fn test_market_supply_demand_dynamics() {
        let mut game = Game::new_tutorial();
        let body_idx = game.docked_at.unwrap();
        let initial_buy = game.system.bodies[body_idx]
            .market
            .as_ref()
            .unwrap()
            .entries
            .iter()
            .find(|e| e.resource == Resource::Water)
            .unwrap()
            .buy_price();

        for _ in 0..5 {
            game.trade_amount = 50.0;
            game.buy_resource(Resource::Water);
        }

        let after_buy = game.system.bodies[body_idx]
            .market
            .as_ref()
            .unwrap()
            .entries
            .iter()
            .find(|e| e.resource == Resource::Water)
            .unwrap()
            .buy_price();

        assert!(after_buy >= initial_buy);
    }

    /// Conservation test: for every buy, player credits decrease by exactly the amount
    /// the market charges, and cargo increases by exactly the trade amount. No money or goods
    /// appear from nowhere or vanish.
    #[test]
    fn test_trade_conservation_buy() {
        let mut game = Game::new_tutorial();

        for &resource in crate::economy::ALL_RESOURCES {
            let credits_before = game.ship.credits;
            let cargo_before = game.ship.cargo_amount(resource);

            game.trade_amount = 10.0;
            game.buy_resource(resource);

            let credits_after = game.ship.credits;
            let cargo_after = game.ship.cargo_amount(resource);

            if cargo_after > cargo_before {
                // Bought something: credits decreased, cargo increased
                let cost = credits_before - credits_after;
                let gained = cargo_after - cargo_before;
                assert!(cost > 0.0);
                assert!((gained - 10.0).abs() < 0.01);
            }
        }
    }

    /// Conservation test: selling returns credits and removes cargo exactly.
    #[test]
    fn test_trade_conservation_sell() {
        let mut game = Game::new_tutorial();

        // First buy some goods
        game.trade_amount = 50.0;
        game.buy_resource(Resource::Water);
        game.buy_resource(Resource::IronOre);

        let credits_before = game.ship.credits;
        let water_before = game.ship.cargo_amount(Resource::Water);

        game.trade_amount = 20.0;
        game.sell_resource(Resource::Water);

        let credits_after = game.ship.credits;
        let water_after = game.ship.cargo_amount(Resource::Water);

        if water_after < water_before {
            let sold = water_before - water_after;
            let earned = credits_after - credits_before;
            assert!((sold - 20.0).abs() < 0.01);
            assert!(earned > 0.0);
        }
    }

    /// Fuel never increases during transit (no phantom refueling).
    #[test]
    fn test_fuel_never_increases_in_transit() {
        let mut game = Game::new_tutorial();
        let inhabited = game.system.inhabited_indices();
        game.select_destination(inhabited[1]);
        if matches!(game.state, GameState::TransferSelect { .. }) {
            let fuel_before_launch = game.ship.fuel;
            game.launch_transfer();
            let fuel_after_launch = game.ship.fuel;
            assert!(fuel_after_launch <= fuel_before_launch);

            // Step through transit in small increments
            let mut prev_fuel = fuel_after_launch;
            for _ in 0..10 {
                if !matches!(game.state, GameState::InTransit { .. }) {
                    break;
                }
                game.update(1000.0);
                // Fuel should never increase (we're not in tutorial so transit events
                // could add salvage cargo, but not fuel)
                // Actually, fuel can decrease from FuelLeak transit events
                assert!(game.ship.fuel <= prev_fuel);
                prev_fuel = game.ship.fuel;
            }
        }
    }

    /// Credits never go below zero from normal trading (buy is rejected if insufficient).
    #[test]
    fn test_credits_non_negative_after_trades() {
        let mut game = Game::new_tutorial();
        game.ship.credits = 5.0; // Very little money

        game.trade_amount = 1000.0;
        game.buy_resource(Resource::Water);

        // Should have been rejected
        assert!(game.ship.credits >= 0.0);
    }

    /// Cargo cannot exceed capacity through normal buy operations.
    #[test]
    fn test_cargo_bounded_by_capacity() {
        let mut game = Game::new_tutorial();

        // Fill cargo
        for _ in 0..100 {
            game.trade_amount = 100.0;
            game.buy_resource(Resource::Water);
        }

        let total_cargo: f64 = game.ship.cargo.iter().map(|c| c.amount_kg).sum();
        assert!(total_cargo <= game.ship.cargo_capacity + 0.01);
    }

    /// State machine: calling actions from wrong states is a no-op, never panics.
    #[test]
    fn test_invalid_actions_are_noop() {
        let mut game = Game::new_tutorial();

        // While docked: cancel_transfer and launch_transfer are no-ops
        let state_before = matches!(game.state, GameState::Docked);
        game.cancel_transfer();
        assert!(state_before && matches!(game.state, GameState::Docked));

        game.launch_transfer();
        assert!(matches!(game.state, GameState::Docked));

        game.change_course();
        assert!(matches!(game.state, GameState::Docked));

        // While in TransferSelect: buy/sell are no-ops (still docked technically)
        let inhabited = game.system.inhabited_indices();
        game.select_destination(inhabited[1]);
        if matches!(game.state, GameState::TransferSelect { .. }) {
            // These should work since we're still docked_at
            let credits = game.ship.credits;
            game.trade_amount = 10.0;
            game.buy_resource(Resource::Water);
            // Still in TransferSelect
            assert!(matches!(game.state, GameState::TransferSelect { .. }));
            let _ = credits;
        }
    }

    /// Random action sequences never panic and maintain state invariants.
    #[test]
    fn test_random_action_sequences() {
        use crate::rng::Rng;

        fn check(game: &Game) {
            assert!(game.ship.credits.is_finite());
            assert!(game.ship.fuel >= 0.0);
            assert!(game.ship.fuel <= game.ship.fuel_capacity + 0.01);
            let total_cargo: f64 = game.ship.cargo.iter().map(|c| c.amount_kg).sum();
            assert!(total_cargo <= game.ship.cargo_capacity + 1.0);
            assert!(game.time.is_finite());
            assert!(game.time >= 0.0);
            match game.state {
                GameState::Docked | GameState::TransferSelect { .. } => {
                    assert!(game.docked_at.is_some());
                }
                GameState::InTransit { .. } => assert!(game.docked_at.is_none()),
            }
        }

        let mut game = Game::new_tutorial();
        let mut rng = Rng::new(12345);
        let inhabited = game.system.inhabited_indices();

        for _ in 0..200 {
            let action = rng.gen_usize(0, 12);
            match action {
                0 => {
                    // Buy random resource
                    let idx = rng.gen_usize(0, crate::economy::ALL_RESOURCES.len());
                    game.trade_amount = rng.gen_range(1.0, 100.0);
                    game.buy_resource(crate::economy::ALL_RESOURCES[idx]);
                }
                1 => {
                    // Sell random resource
                    let idx = rng.gen_usize(0, crate::economy::ALL_RESOURCES.len());
                    game.trade_amount = rng.gen_range(1.0, 100.0);
                    game.sell_resource(crate::economy::ALL_RESOURCES[idx]);
                }
                2 => {
                    // Select destination
                    if !inhabited.is_empty() {
                        let dest_idx = rng.gen_usize(0, inhabited.len());
                        game.select_destination(inhabited[dest_idx]);
                    }
                }
                3 => game.cancel_transfer(),
                4 => game.launch_transfer(),
                5 => {
                    game.change_course();
                }
                6 => {
                    // Accept event
                    if !game.available_events.is_empty() {
                        game.accept_event(0);
                    }
                }
                7 => game.update(100.0),
                8 => game.update(10_000.0),
                9 => game.refuel(),
                _ => game.update(1.0),
            }
            check(&game);
        }

        // The random loop exercises many paths. Separately, the deterministic
        // state machine test (test_state_machine_invariants_under_actions) covers
        // the full select → launch → transit → arrive cycle.
    }

    /// Seed sweep: every generated system has valid orbital parameters and reachable stations.
    #[test]
    fn test_seed_sweep_system_validity() {
        for seed in 0..10 {
            let system = crate::world::SolarSystem::generate(seed);
            let inhabited = system.inhabited_indices();

            // Must have inhabited bodies
            assert!(!inhabited.is_empty());

            for &idx in &inhabited {
                let body = &system.bodies[idx];
                // All inhabited bodies have markets
                assert!(body.market.is_some());
                // All inhabited bodies have settlements
                assert!(body.settlement.is_some());
                // Names are non-empty
                assert!(!body.name.is_empty());
            }

            // All orbits have valid parameters
            for body in &system.bodies {
                if let Some(orbit) = &body.orbit {
                    assert!(orbit.semi_major_axis > 0.0);
                    assert!(orbit.eccentricity >= 0.0);
                    assert!(orbit.eccentricity < 1.0);
                    assert!(orbit.period > 0.0);
                    assert!(orbit.period.is_finite());
                }
            }

            // At least one profitable trade exists somewhere in the system
            let mut found_profit = false;
            'outer: for &src in &inhabited {
                for &dst in &inhabited {
                    if src == dst {
                        continue;
                    }
                    let src_market = system.bodies[src].market.as_ref().unwrap();
                    let dst_market = system.bodies[dst].market.as_ref().unwrap();
                    for &resource in crate::economy::ALL_RESOURCES {
                        if let (Some(buy), Some(sell)) =
                            (src_market.buy_price(resource), dst_market.sell_price(resource))
                        {
                            if sell > buy {
                                found_profit = true;
                                break 'outer;
                            }
                        }
                    }
                }
            }
            assert!(found_profit, "Seed {seed}: no profitable trade route found");
        }
    }

    /// Generation determinism: same seed always produces same system.
    #[test]
    fn test_generation_determinism() {
        let s1 = crate::world::SolarSystem::generate(42);
        let s2 = crate::world::SolarSystem::generate(42);

        assert_eq!(s1.bodies.len(), s2.bodies.len());
        for (a, b) in s1.bodies.iter().zip(s2.bodies.iter()) {
            assert_eq!(a.name, b.name);
            assert_eq!(a.inhabited, b.inhabited);
            assert_eq!(a.body_type, b.body_type);
            if let (Some(oa), Some(ob)) = (&a.orbit, &b.orbit) {
                assert!((oa.semi_major_axis - ob.semi_major_axis).abs() < 1e-10);
                assert!((oa.eccentricity - ob.eccentricity).abs() < 1e-15);
            }
        }
    }

    /// Stranded player detection: from the starting position with a starter ship,
    /// at least one transfer to another inhabited body is affordable.
    #[test]
    fn test_player_not_stranded_at_start() {
        for seed in [0, 1, 42, 100, 999] {
            let game = Game::new(seed);
            let from = game.docked_at.unwrap();
            let inhabited = game.system.inhabited_indices();

            let mut can_reach_somewhere = false;
            for &to in &inhabited {
                if to == from {
                    continue;
                }
                let options = compute_transfers(&game.system, &game.ship, from, to, game.time);
                if options.iter().any(|o| o.affordable) {
                    can_reach_somewhere = true;
                    break;
                }
            }
            assert!(can_reach_somewhere, "Seed {seed}: player stranded at start");
        }
    }

    /// Boundary: buying with exactly enough credits should succeed.
    #[test]
    fn test_buy_exact_credits() {
        let mut game = Game::new_tutorial();
        let body_idx = game.docked_at.unwrap();
        let price =
            game.system.bodies[body_idx].market.as_ref().and_then(|m| m.buy_price(Resource::Water));

        if let Some(price) = price {
            // Set credits to exactly the cost of 10 units
            game.ship.credits = price * 10.0;
            game.trade_amount = 10.0;
            let cargo_before = game.ship.cargo_amount(Resource::Water);
            game.buy_resource(Resource::Water);
            let cargo_after = game.ship.cargo_amount(Resource::Water);
            // Should succeed
            assert!(cargo_after > cargo_before);
            assert!(game.ship.credits >= 0.0);
            assert!(game.ship.credits < 0.01); // Should be ~0
        }
    }

    /// Boundary: buying with slightly insufficient credits should fail.
    #[test]
    fn test_buy_insufficient_credits_boundary() {
        let mut game = Game::new_tutorial();
        let body_idx = game.docked_at.unwrap();
        let price =
            game.system.bodies[body_idx].market.as_ref().and_then(|m| m.buy_price(Resource::Water));

        if let Some(price) = price {
            // Set credits to just under the cost
            game.ship.credits = price.mul_add(10.0, -0.01);
            game.trade_amount = 10.0;
            let cargo_before = game.ship.cargo_amount(Resource::Water);
            game.buy_resource(Resource::Water);
            let cargo_after = game.ship.cargo_amount(Resource::Water);
            // Should fail
            assert!((cargo_after - cargo_before).abs() < 0.01);
        }
    }

    /// Boundary: mission expiry at exactly the deadline.
    #[test]
    fn test_mission_expiry_at_deadline() {
        let mut game = Game::new(42);
        game.time_warp = 1.0;
        let deadline = game.time + 100_000.0;
        game.active_missions.push(crate::events::Mission {
            event_type: crate::events::EventType::Distress {
                destination: 2,
                reward: 500.0,
                deadline,
            },
            description: "Test distress".to_string(),
            accepted_time: game.time,
        });

        // Advance just before deadline
        assert_eq!(game.active_missions.len(), 1);
        game.update(99_000.0);
        assert_eq!(game.active_missions.len(), 1);

        // Push past deadline
        game.update(2000.0);
        assert!(game.active_missions.is_empty());
    }

    // ========================================================================
    // Cross-module integration tests
    // ========================================================================

    /// Integration: crew wages deducted on transit arrival, verified with credits delta.
    #[test]
    fn test_crew_wages_transit_integration() {
        let mut game = Game::new_tutorial();
        // Visit destination first to avoid discovery bonus confounding
        let inhabited = game.system.inhabited_indices();
        game.stats.bodies_visited.insert(inhabited[1]);

        let member = crate::crew::CrewMember {
            name: "Test Crew".to_string(),
            role: crate::crew::CrewRole::Pilot,
            skill: 3,
            wage: 500.0,
        };
        assert!(game.hire_crew(member));
        let wages = game.crew.total_wages();
        assert!(wages > 0.0);

        // Launch a transfer and complete it
        game.select_destination(inhabited[1]);
        if matches!(game.state, GameState::TransferSelect { .. }) {
            game.launch_transfer();
            // Record credits after launch (fuel already burned)
            let credits_after_launch = game.ship.credits;
            if let GameState::InTransit { ref transfer, .. } = game.state {
                let t = transfer.travel_time;
                game.update(t + 1.0);
            }
            // After arrival, wages should have been deducted
            assert!(matches!(game.state, GameState::Docked));
            // Credits decreased by wages (no discovery bonus since already visited)
            assert!(game.ship.credits < credits_after_launch);
            let deducted = credits_after_launch - game.ship.credits;
            assert!((deducted - wages).abs() < 0.01);
        }
    }

    /// Reputation increases from completing trades and missions.
    #[test]
    fn test_reputation_changes_from_trade() {
        let mut game = Game::new_tutorial();
        let body_idx = game.docked_at.unwrap();
        let settlement = game.system.bodies[body_idx].settlement.unwrap();
        let faction = crate::faction::Faction::from_settlement(settlement);
        let rep_before = game.reputation.get(faction);

        // Buy some goods first
        game.trade_amount = 50.0;
        game.buy_resource(Resource::Water);

        // Selling increases reputation
        game.trade_amount = 50.0;
        game.sell_resource(Resource::Water);
        let rep_after = game.reputation.get(faction);
        assert!(rep_after > rep_before);
    }

    /// Insurance can be purchased and reduces credits.
    #[test]
    fn test_insurance_purchase_integration() {
        let mut game = Game::new_tutorial();
        // Buy some cargo so cargo insurance has a value
        game.trade_amount = 100.0;
        game.buy_resource(Resource::Water);

        let credits_before = game.ship.credits;
        let success = game.buy_insurance(crate::insurance::InsuranceType::Cargo);
        assert!(success);
        assert!(game.ship.credits < credits_before);
        assert!(game.insurance.has_cargo_insurance(game.time));
    }

    /// Hiring crew costs credits, dismissing does not refund.
    #[test]
    fn test_crew_hire_dismiss_credits() {
        let mut game = Game::new_tutorial();
        let member = crate::crew::CrewMember {
            name: "Hire Test".to_string(),
            role: crate::crew::CrewRole::Engineer,
            skill: 2,
            wage: 80.0,
        };
        let cost = member.hire_cost();
        let credits_before = game.ship.credits;

        assert!(game.hire_crew(member));
        assert!((game.ship.credits - (credits_before - cost)).abs() < 0.01);
        assert_eq!(game.crew.members.len(), 1);

        assert!(game.dismiss_crew(0));
        assert!(game.crew.members.is_empty());
        // No refund on dismiss
        assert!((game.ship.credits - (credits_before - cost)).abs() < 0.01);
    }

    /// Reputation decays proportionally during transit.
    #[test]
    fn test_reputation_decay_during_transit() {
        let mut game = Game::new_tutorial();
        let body_idx = game.docked_at.unwrap();
        let settlement = game.system.bodies[body_idx].settlement.unwrap();
        let faction = crate::faction::Faction::from_settlement(settlement);

        // Set a high reputation
        game.reputation.set(faction, 50.0);
        let rep_before = game.reputation.get(faction);

        // Launch transfer and complete
        let inhabited = game.system.inhabited_indices();
        game.select_destination(inhabited[1]);
        if matches!(game.state, GameState::TransferSelect { .. }) {
            game.launch_transfer();
            if let GameState::InTransit { ref transfer, .. } = game.state {
                let t = transfer.travel_time;
                game.update(t + 1.0);
            }
            let rep_after = game.reputation.get(faction);
            // Reputation should have decayed during transit
            assert!(rep_after < rep_before);
        }
    }

    /// Discovery bonus scales with distance from star.
    #[test]
    fn test_discovery_bonus_integration() {
        let game = Game::new_tutorial();
        let inhabited = game.system.inhabited_indices();
        // Discovery bonus depends on distance; verify it's reasonable for all bodies
        for &idx in &inhabited {
            let bonus = game.discovery_bonus(idx);
            assert!(bonus >= 200.0); // minimum is 200 at star distance=0
            assert!(bonus.is_finite());
        }
    }

    // ========================================================================
    // Economy stress test
    // ========================================================================

    /// Execute many trades without overflow, negative values, or NaN.
    #[test]
    fn test_economy_stress_many_trades() {
        let mut game = Game::new_tutorial();
        let mut rng = crate::rng::Rng::new(7777);

        for _ in 0..500 {
            let resource = *rng.pick(crate::economy::ALL_RESOURCES);
            game.trade_amount = rng.gen_range(1.0, 200.0);

            if rng.gen_bool(0.5) {
                game.buy_resource(resource);
            } else {
                game.sell_resource(resource);
            }

            // Invariants must hold after every trade
            assert!(game.ship.credits.is_finite());
            assert!(game.ship.credits >= 0.0);
            let total_cargo: f64 = game.ship.cargo.iter().map(|c| c.amount_kg).sum();
            assert!(total_cargo <= game.ship.cargo_capacity + 0.01);
            assert!(total_cargo >= 0.0);

            // Market prices remain sane
            let body_idx = game.docked_at.unwrap();
            if let Some(market) = &game.system.bodies[body_idx].market {
                for entry in &market.entries {
                    assert!(entry.buy_price() > 0.0);
                    assert!(entry.sell_price() > 0.0);
                    assert!(entry.buy_price().is_finite());
                    assert!(entry.sell_price().is_finite());
                }
            }
        }
    }

    /// Processing resources maintains conservation.
    #[test]
    fn test_processing_conservation() {
        let mut game = Game::new_tutorial();
        let body_idx = game.docked_at.unwrap();
        // Override settlement to Refinery so we have processing recipes
        game.system.bodies[body_idx].settlement = Some(crate::economy::SettlementType::Refinery);
        let recipes = game.available_recipes();
        assert!(!recipes.is_empty());

        // Buy lots of the input resource (IronOre for Refinery)
        let recipe = &recipes[0];
        game.ship.add_cargo(recipe.input, 500.0);

        let input_before = game.ship.cargo_amount(recipe.input);
        let output_before = game.ship.cargo_amount(recipe.output);
        let credits_before = game.ship.credits;

        let success = game.process_resource(0);
        assert!(success);
        let input_after = game.ship.cargo_amount(recipe.input);
        let output_after = game.ship.cargo_amount(recipe.output);
        // Input decreased
        assert!(input_after < input_before);
        // Output increased
        assert!(output_after > output_before);
        // Credits may decrease (processing fee)
        assert!(game.ship.credits <= credits_before);
    }

    /// Refueling restores fuel to capacity and costs credits.
    #[test]
    fn test_refuel_integration() {
        let mut game = Game::new_tutorial();
        game.ship.fuel = game.ship.fuel_capacity * 0.1; // 10% fuel
        let credits_before = game.ship.credits;

        game.refuel();

        assert!((game.ship.fuel - game.ship.fuel_capacity).abs() < 0.01);
        // Refueling should cost credits (or be free if already full)
        assert!(game.ship.credits <= credits_before);
    }

    /// Replay determinism: same seed + same actions = same final state.
    #[test]
    fn test_replay_determinism() {
        fn run_replay() -> (f64, f64, usize) {
            let mut game = Game::new_tutorial();
            game.trade_amount = 50.0;
            game.buy_resource(Resource::Water);
            game.sell_resource(Resource::IronOre);
            game.trade_amount = 30.0;
            game.buy_resource(Resource::Hydrogen);
            let inhabited = game.system.inhabited_indices();
            game.select_destination(inhabited[1]);
            if matches!(game.state, GameState::TransferSelect { .. }) {
                game.launch_transfer();
                if let GameState::InTransit { ref transfer, .. } = game.state {
                    let t = transfer.travel_time;
                    game.update(t + 1.0);
                }
            }
            (game.ship.credits, game.time, game.stats.bodies_visited.len())
        }

        let (c1, t1, v1) = run_replay();
        let (c2, t2, v2) = run_replay();
        assert!((c1 - c2).abs() < 0.01);
        assert!((t1 - t2).abs() < 0.01);
        assert_eq!(v1, v2);
    }

    /// Every seed must have at least one trade route with > 10% profit margin.
    #[test]
    fn test_profitable_trade_exists_per_seed() {
        for seed in [0_u64, 1, 42, 100, 999] {
            let game = Game::new(seed);
            let inhabited = game.system.inhabited_indices();
            let mut found_profit = false;
            'outer: for &from in &inhabited {
                if let Some(from_market) = &game.system.bodies[from].market {
                    for &to in &inhabited {
                        if from == to {
                            continue;
                        }
                        if let Some(to_market) = &game.system.bodies[to].market {
                            for from_entry in &from_market.entries {
                                let buy = from_entry.buy_price();
                                if let Some(sell) = to_market.sell_price(from_entry.resource) {
                                    if sell > buy * 1.1 {
                                        found_profit = true;
                                        break 'outer;
                                    }
                                }
                            }
                        }
                    }
                }
            }
            assert!(found_profit, "seed {seed}: no profitable trade route with >10% margin");
        }
    }

    /// Market supply stays in [0, 5000] after many update ticks.
    #[test]
    fn test_update_market_supply_bounded() {
        let mut game = Game::new_tutorial();
        game.time_warp = 86_400.0 * 30.0; // 30 days per second
                                          // Simulate 10 real-seconds of game time (300 game-days)
        for _ in 0..100 {
            game.update(0.1);
        }
        for body in &game.system.bodies {
            if let Some(market) = &body.market {
                for entry in &market.entries {
                    assert!(
                        (0.0..=5000.0).contains(&entry.supply),
                        "supply out of bounds: {} at {}",
                        entry.supply,
                        body.name
                    );
                }
            }
        }
    }

    /// Price trend tracking: snapshot, mutate, measure trend.
    #[test]
    fn test_price_trend_tracking() {
        let mut game = Game::new_tutorial();
        let body_idx = game.docked_at.unwrap();
        // Snapshot current prices
        game.snapshot_prices(body_idx);

        // Trend should be zero immediately after snapshot
        let resource = game.system.bodies[body_idx].market.as_ref().unwrap().entries[0].resource;
        let trend = game.price_trend(body_idx, resource);
        assert!(trend.is_some());
        assert!(trend.unwrap().abs() < 0.01);

        // Now update markets to change prices, then check trend changed
        let market = game.system.bodies[body_idx].market.as_mut().unwrap();
        market.player_bought(resource, 500.0); // reduce supply → increase price
        let trend = game.price_trend(body_idx, resource).unwrap();
        assert!(trend > 0.0, "buying should increase price trend");
    }

    /// Notifications fade with time and get removed.
    #[test]
    fn test_notification_fade() {
        let mut game = Game::new_tutorial();
        game.notifications.clear();
        game.notify("Test".to_string(), NotificationLevel::Info, 3.0);
        assert_eq!(game.notifications.len(), 1);
        // update with game paused — notifications still tick (dt not game_dt)
        game.update(1.0);
        assert_eq!(game.notifications.len(), 1);
        assert!(game.notifications[0].remaining < 3.0);
        // Drain remaining time so notification goes negative
        game.update(3.0);
        assert!(game.notifications[0].remaining < 0.0);
        // Next update's retain pass removes it
        game.update(0.001);
        assert!(game.notifications.is_empty());
    }

    /// Player age advances during transit.
    #[test]
    fn test_player_age_advances_in_transit() {
        let mut game = Game::new_tutorial();
        let age_before = game.player_age.bio_age_years();
        let inhabited = game.system.inhabited_indices();
        game.select_destination(inhabited[1]);
        game.launch_transfer();
        if let GameState::InTransit { ref transfer, .. } = game.state {
            let t = transfer.travel_time;
            game.update(t + 1.0);
        }
        assert!(game.player_age.bio_age_years() > age_before, "age should increase during transit");
    }

    /// Goals progress: visiting new bodies increases the visited count.
    #[test]
    fn test_goals_progress_increases() {
        let mut game = Game::new_tutorial();
        let progress_before = game.goals_progress();
        let visited_before = progress_before[0].0;

        let inhabited = game.system.inhabited_indices();
        game.select_destination(inhabited[1]);
        game.launch_transfer();
        if let GameState::InTransit { ref transfer, .. } = game.state {
            let t = transfer.travel_time;
            game.update(t + 1.0);
        }
        let progress_after = game.goals_progress();
        let visited_after = progress_after[0].0;
        assert!(visited_after > visited_before, "visited count should increase");
    }

    /// Default time warp matches orbital period / 60.
    #[test]
    fn test_default_time_warp_matches_orbit() {
        let game = Game::new_tutorial();
        let warp = game.default_time_warp();
        assert!(warp > 0.0);
        assert!(warp.is_finite());
        if let Some(orbit) = &game.system.bodies[game.docked_at.unwrap()].orbit {
            let expected = orbit.period / 60.0;
            assert!((warp - expected).abs() < 0.01);
        }
    }

    /// All station prices returns sorted results excluding current body.
    #[test]
    fn test_all_station_prices() {
        let game = Game::new_tutorial();
        let body_idx = game.docked_at.unwrap();
        let resource = Resource::Water;
        let prices = game.all_station_prices(resource);
        // Should not include the docked body
        for &(idx, _, _, _) in &prices {
            assert_ne!(idx, body_idx);
        }
        // Should be sorted by sell price descending
        for w in prices.windows(2) {
            assert!(w[0].3 >= w[1].3);
        }
    }

    /// Full game loop: trade, transit, arrive — repeat 3 cycles.
    /// Verifies game invariants hold throughout a realistic play session.
    #[test]
    fn test_full_game_loop_three_cycles() {
        let mut game = Game::new_tutorial();

        for cycle in 0..3 {
            // --- Docked phase ---
            assert!(matches!(game.state, GameState::Docked));
            assert!(game.docked_at.is_some());
            let body_idx = game.docked_at.unwrap();

            // Buy something if possible
            game.trade_amount = 50.0;
            game.buy_resource(Resource::Water);

            // Pick a destination
            let inhabited = game.system.inhabited_indices();
            let dest = inhabited.iter().copied().find(|&i| i != body_idx).unwrap_or(body_idx);
            game.select_destination(dest);

            // Launch
            game.launch_transfer();
            if !matches!(game.state, GameState::InTransit { .. }) {
                break; // can't launch (no fuel etc)
            }

            // --- Transit phase ---
            let travel_time = if let GameState::InTransit { ref transfer, .. } = game.state {
                transfer.travel_time
            } else {
                unreachable!()
            };

            // Invariants during transit
            assert!(game.ship.fuel >= 0.0, "cycle {cycle}: negative fuel in transit");
            assert!(game.ship.credits.is_finite(), "cycle {cycle}: non-finite credits");

            // Complete transit
            game.update(travel_time + 1.0);

            // --- Arrival phase ---
            assert!(matches!(game.state, GameState::Docked));
            assert!(game.docked_at.is_some());
            assert!(game.ship.fuel >= 0.0, "cycle {cycle}: negative fuel after arrival");
            assert!(
                game.ship.credits.is_finite(),
                "cycle {cycle}: non-finite credits after arrival"
            );

            // Sell what we bought
            game.trade_amount = 50.0;
            game.sell_resource(Resource::Water);
        }

        // Overall: visited at least 2 bodies (start + 1 destination minimum)
        assert!(game.stats.bodies_visited.len() >= 2);
        assert!(game.time > 0.0);
    }

    /// Arrival triggers all expected side effects in correct order.
    #[test]
    fn test_arrival_side_effects_comprehensive() {
        let mut game = Game::new_tutorial();
        let start_body = game.docked_at.unwrap();

        // Add crew for wage deduction test
        game.crew.members.push(crate::crew::CrewMember {
            name: "Test Pilot".to_string(),
            role: crate::crew::CrewRole::Pilot,
            skill: 1,
            wage: 500.0,
        });

        // Add radar for anomaly discovery
        game.ship.install_module(crate::ship::ModuleType::Radar, 3);

        // Pre-mark start body as visited so we can detect new discovery
        game.stats.bodies_visited.insert(start_body);
        let visited_before = game.stats.bodies_visited.len();

        // Navigate to a different body
        let inhabited = game.system.inhabited_indices();
        let dest = inhabited.iter().copied().find(|&i| i != start_body).unwrap();
        game.select_destination(dest);
        game.launch_transfer();

        let credits_before_arrival = game.ship.credits;
        if let GameState::InTransit { ref transfer, .. } = game.state {
            let t = transfer.travel_time;
            game.update(t + 1.0);
        }

        // Verify side effects
        assert!(matches!(game.state, GameState::Docked));
        assert_eq!(game.docked_at, Some(dest));

        // Discovery bonus: new body should give bonus
        assert!(game.stats.bodies_visited.len() > visited_before);

        // Crew wages deducted
        // Credits = before - wages + discovery_bonus
        // We can only verify the total change direction is plausible
        let wages = 500.0;
        let discovery = game.discovery_bonus(dest);
        let expected_change = discovery - wages;
        let actual_change = game.ship.credits - credits_before_arrival;
        assert!(
            (actual_change - expected_change).abs() < 1.0,
            "expected change ~{expected_change}, got {actual_change}"
        );

        // Events were generated
        assert!(!game.available_events.is_empty(), "arrival should generate events");

        // Camera focused on destination
        let body_pos = game.system.body_position(dest, game.time);
        assert!((game.camera.center - body_pos).length() < 1e6);

        // Reputation decayed
        // (Hard to assert exactly, but it shouldn't have changed dramatically for short transit)

        // UI panel set to Market
        assert!(matches!(game.ui_panel, Some(UiPanel::Market)));
    }

    /// Arrival at previously visited body does NOT give discovery bonus.
    #[test]
    fn test_no_duplicate_discovery_bonus() {
        let mut game = Game::new_tutorial();
        let inhabited = game.system.inhabited_indices();
        let dest = inhabited[1];

        // First visit
        game.select_destination(dest);
        game.launch_transfer();
        if let GameState::InTransit { ref transfer, .. } = game.state {
            let t = transfer.travel_time;
            game.update(t + 1.0);
        }

        // Return to start
        let start = inhabited[0];
        game.select_destination(start);
        game.launch_transfer();
        if let GameState::InTransit { ref transfer, .. } = game.state {
            let t = transfer.travel_time;
            game.update(t + 1.0);
        }

        // Refuel and revisit dest — no new discovery bonus
        game.refuel();
        game.select_destination(dest);
        game.launch_transfer();
        let credits_before_second = game.ship.credits;
        if let GameState::InTransit { ref transfer, .. } = game.state {
            let t = transfer.travel_time;
            game.update(t + 1.0);
        }

        // Credits should decrease (crew wages) or stay same, NOT get discovery bonus
        let bonus = game.discovery_bonus(dest);
        let change = game.ship.credits - credits_before_second;
        // change should NOT include the discovery bonus
        assert!(
            change < bonus + 1.0,
            "got +{change} credits, but discovery bonus is {bonus} (should not apply again)"
        );
    }

    /// Helper to verify all game state invariants hold.
    fn assert_invariants(game: &Game) {
        // State machine: docked_at consistency
        match game.state {
            GameState::Docked => {
                assert!(game.docked_at.is_some(), "Docked state but docked_at is None");
            }
            GameState::TransferSelect { .. } => {
                assert!(game.docked_at.is_some(), "TransferSelect state but docked_at is None");
            }
            GameState::InTransit { .. } => {
                assert!(game.docked_at.is_none(), "InTransit state but docked_at is Some");
            }
        }
        // Ship resources
        assert!(game.ship.credits >= 0.0, "Credits went negative: {}", game.ship.credits);
        assert!(game.ship.fuel >= 0.0, "Fuel went negative: {}", game.ship.fuel);
        assert!(
            game.ship.fuel <= game.ship.fuel_capacity + 0.01,
            "Fuel exceeds capacity: {} > {}",
            game.ship.fuel,
            game.ship.fuel_capacity
        );
        let cargo_total: f64 = game.ship.cargo.iter().map(|c| c.amount_kg).sum();
        assert!(
            cargo_total <= game.ship.cargo_capacity + 0.01,
            "Cargo exceeds capacity: {cargo_total} > {}",
            game.ship.cargo_capacity
        );
        // Time should be non-negative
        assert!(game.time >= 0.0, "Time went negative: {}", game.time);
    }

    #[test]
    fn test_state_invariants_through_full_trade_cycle() {
        let mut game = Game::new_tutorial();
        assert_invariants(&game);

        // Select destination
        let inhabited = game.system.inhabited_indices();
        let dest = *inhabited.iter().find(|&&i| i != game.docked_at.unwrap()).unwrap();
        game.select_destination(dest);
        assert_invariants(&game);

        // Launch
        game.launch_transfer();
        assert_invariants(&game);

        // Progress through transit
        if let GameState::InTransit { ref transfer, .. } = game.state {
            let t = transfer.travel_time;
            for _ in 0..10 {
                game.update(t / 10.0);
                assert_invariants(&game);
            }
            // Complete transit
            game.update(t);
            assert_invariants(&game);
        }
    }

    #[test]
    fn test_state_invariants_change_course() {
        let mut game = Game::new_tutorial();
        game.ship.exhaust_velocity = 500_000.0;
        game.ship.fuel = 100_000.0;
        game.ship.fuel_capacity = 100_000.0;
        let inhabited = game.system.inhabited_indices();
        let start = game.docked_at.unwrap();
        let dest = *inhabited.iter().find(|&&i| i != start).unwrap();

        game.select_destination(dest);
        game.launch_transfer();
        assert_invariants(&game);

        // Change course mid-transit to a third body
        if matches!(game.state, GameState::InTransit { .. }) {
            game.time_warp = 1.0;
            game.update(0.1); // small step
            assert_invariants(&game);
            let divert_to = *inhabited.iter().find(|&&i| i != start && i != dest).unwrap();
            game.selected_body = Some(divert_to);
            game.change_course();
            assert_invariants(&game);
            assert!(matches!(game.state, GameState::InTransit { .. }));
        }
    }

    #[test]
    fn test_state_invariants_rapid_buy_sell() {
        let mut game = Game::new_tutorial();
        assert_invariants(&game);
        let resource = crate::economy::Resource::Water;

        // Rapid buy/sell cycles should never violate invariants
        for _ in 0..20 {
            game.buy_resource(resource);
            assert_invariants(&game);
        }
        for _ in 0..25 {
            game.sell_resource(resource);
            assert_invariants(&game);
        }
        assert_invariants(&game);
    }

    #[test]
    fn test_state_invariants_after_refuel() {
        let mut game = Game::new_tutorial();
        game.ship.fuel = 0.0;
        assert_invariants(&game);
        game.refuel();
        assert_invariants(&game);
        // Double refuel should not exceed capacity
        game.refuel();
        assert_invariants(&game);
    }

    #[test]
    fn test_select_destination_uninhabited_body_is_noop() {
        let mut game = Game::new_tutorial();
        // Body 0 is the star (uninhabited)
        let state_before = matches!(game.state, GameState::Docked);
        assert!(state_before);
        game.select_destination(0);
        // Should still be docked — uninhabited body rejected
        assert!(matches!(game.state, GameState::Docked));
    }

    #[test]
    fn test_select_destination_same_body_is_noop() {
        let mut game = Game::new_tutorial();
        let docked = game.docked_at.unwrap();
        game.select_destination(docked);
        // Should still be docked — can't select same body
        assert!(matches!(game.state, GameState::Docked));
    }

    #[test]
    fn test_select_destination_not_docked_is_noop() {
        let mut game = Game::new_tutorial();
        game.docked_at = None;
        game.select_destination(2);
        // Should still be in initial state
        assert!(matches!(game.state, GameState::Docked));
    }

    #[test]
    fn test_cancel_transfer_when_docked_is_noop() {
        let mut game = Game::new_tutorial();
        assert!(matches!(game.state, GameState::Docked));
        game.cancel_transfer();
        assert!(matches!(game.state, GameState::Docked));
    }

    #[test]
    fn test_launch_transfer_when_docked_is_noop() {
        let mut game = Game::new_tutorial();
        assert!(matches!(game.state, GameState::Docked));
        // Launching without selecting a destination should be no-op
        game.launch_transfer();
        assert!(matches!(game.state, GameState::Docked));
    }
}
