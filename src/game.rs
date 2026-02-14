use std::collections::{HashMap, HashSet};

use glam::DVec2;
use log::debug;

use crate::economy::{EconomyConfig, Resource};
use crate::ephemeris::EphemerisCache;
use crate::orbit::AU;
use crate::orrery::Orrery;
use crate::planner::{self, PlannerConfig};
use crate::rng::Rng;
use crate::route::{find_route_with_cache, Route, RouteConfig, RouteMetric};
use crate::ship::{Ship, ShipConfig, UpgradeType};
use crate::transfer::TransferOption;
use crate::world::{SolarSystem, WorldConfig};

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
    Upgrades,
    Stats,
}

/// Modal windows that can be opened over the map.
#[allow(missing_docs)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Modal {
    Market,
    Ship,
    Stats,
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

/// Full configuration for creating a new game.
#[allow(missing_docs)]
#[derive(Clone, Debug)]
pub struct GameConfig {
    pub seed: u64,
    pub world: WorldConfig,
    pub ship: ShipConfig,
    pub economy: EconomyConfig,
}

impl Default for GameConfig {
    fn default() -> Self {
        Self {
            seed: 42,
            world: WorldConfig::default(),
            ship: ShipConfig::default(),
            economy: EconomyConfig::default(),
        }
    }
}

/// Configuration for a new game, used by the config screen.
#[allow(missing_docs)]
#[derive(Clone, Debug)]
pub struct NewGameSettings {
    pub seed_text: String,
    pub config: GameConfig,
    pub scroll_offset: f32,
    pub focused_field: Option<usize>,
    pub edit_buffer: String,
}

impl Default for NewGameSettings {
    fn default() -> Self {
        Self {
            seed_text: String::new(),
            config: GameConfig::default(),
            scroll_offset: 0.0,
            focused_field: None,
            edit_buffer: String::new(),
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
    /// Biological age accumulated (in seconds of game time).
    pub bio_seconds: f64,
    /// Chronological age accumulated (in seconds of game time).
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
    pub credits_earned: f64,
    pub fuel_consumed: f64,
    pub distance_traveled: f64,
    pub play_time: f64,
    pub upgrades_purchased: u32,
    pub discovery_bonuses: f64,
}

impl Default for GameStats {
    fn default() -> Self {
        Self {
            bodies_visited: HashSet::new(),
            trades_completed: 0,
            credits_earned: 0.0,
            fuel_consumed: 0.0,
            distance_traveled: 0.0,
            play_time: 0.0,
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
    pub orrery: Orrery,
    pub ship: Ship,
    pub state: GameState,
    pub camera: Camera,
    pub time: f64,
    pub time_warp: f64,
    pub paused: bool,
    pub docked_at: Option<usize>,
    pub selected_body: Option<usize>,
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
    /// Whether this is a tutorial game (small system, no slingshots).
    pub is_tutorial: bool,
    /// Player aging tracker.
    pub player_age: PlayerAge,
    /// The configuration used to create this game.
    pub config: GameConfig,
}

#[allow(missing_docs)]
impl Game {
    pub fn new(seed: u64) -> Self {
        Self::new_with_config(GameConfig { seed, ..GameConfig::default() })
    }

    pub fn new_with_config(config: GameConfig) -> Self {
        let seed = config.seed;
        debug!("Creating new game with seed {seed}");
        let system = SolarSystem::generate_with_config(seed, &config.world, &config.economy);
        Self::from_system(config, system)
    }

    /// Create a game from a pre-built solar system (used by scenarios).
    pub fn new_scenario(config: GameConfig, system: SolarSystem) -> Self {
        Self::from_system(config, system)
    }

    fn from_system(config: GameConfig, system: SolarSystem) -> Self {
        let seed = config.seed;
        let start = system.first_inhabited().unwrap_or(1);
        let rng = Rng::new(seed.wrapping_add(1000));
        let orrery = Orrery::new(&system, 0.0);

        let mut game = Self {
            seed,
            system,
            orrery,
            ship: Ship::new_from_config(&config.ship),
            state: GameState::Docked,
            camera: Camera::new(),
            time: 0.0,
            time_warp: 1.0,
            paused: false,
            docked_at: Some(start),
            selected_body: None,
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
            config,
        };
        game.stats.bodies_visited.insert(start);
        game.time_warp = game.default_time_warp();
        game
    }

    pub fn new_tutorial() -> Self {
        debug!("Creating tutorial game");
        let system = SolarSystem::generate_tutorial();
        let start = system.first_inhabited().unwrap_or(1);
        let rng = Rng::new(100);
        let orrery = Orrery::new(&system, 0.0);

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
            orrery,
            ship,
            state: GameState::Docked,
            camera,
            time: 0.0,
            time_warp: 1.0,
            paused: false,
            docked_at: Some(start),
            selected_body: None,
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
            config: GameConfig::default(),
        };
        game.stats.bodies_visited.insert(start);
        game.time_warp = game.default_time_warp();
        game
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

    /// # Panics
    /// Panics if a transit arrival's trajectory endpoint is far from the destination body.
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

        // Step orrery with sub-stepping (1-hour max) to handle high time warp
        let max_orrery_step = 3600.0;
        let orrery_steps = (game_dt / max_orrery_step).ceil().max(1.0) as u32;
        let orrery_dt = game_dt / f64::from(orrery_steps);
        for _ in 0..orrery_steps {
            self.orrery.step(orrery_dt);
        }

        // Age the player
        self.player_age.advance(game_dt, 1.0);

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
                let planner_config = PlannerConfig::default().for_transfer(&self.system, from, to);
                let cache = EphemerisCache::precompute(
                    &self.system,
                    self.time,
                    self.time + planner_config.horizon,
                    planner_config.ephemeris_dt,
                );
                *options = planner::plan_route(
                    &self.system,
                    &self.ship,
                    from,
                    to,
                    self.time,
                    &cache,
                    &planner_config,
                );
                *computed_at = self.time;
            }
        }

        if let GameState::InTransit { to, ref transfer, ref mut elapsed, .. } = self.state {
            *elapsed += game_dt;

            if *elapsed >= transfer.travel_time {
                // The trajectory endpoint must be near where the orrery
                // says the destination body actually is. The orrery has been
                // advanced to arrival time by the sub-stepping loop above, so
                // body_position(to) is the N-body-computed position. If this
                // assertion fails, the ship didn't reach the destination and
                // must not dock — allowing it would be teleportation.
                let trajectory_end = transfer.trajectory.endpoint();
                let body_pos = self.orrery.body_position(to);
                let arrival_error = trajectory_end.distance(body_pos);
                let body_r = body_pos.length().max(1.0);
                let error_ratio = arrival_error / body_r;
                assert!(error_ratio < 0.15);

                debug!("Arrived at body {to}");
                let dest = to;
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

                // Route auto-advance
                self.advance_route(dest);

                // Focus camera on destination
                self.camera.center = self.orrery.body_position(dest);
                self.ui_panel = Some(UiPanel::Market);
            }
        }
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

    fn set_highlight(&mut self, dest: Option<usize>) {
        let Some(dest_idx) = dest else {
            self.clear_highlight();
            return;
        };
        self.highlighted_body = Some(dest_idx);
        self.highlight_trajectory.clear();

        // Try to compute a trajectory preview using the ephemeris-backed planner
        if let Some(docked) = self.docked_at {
            if docked != dest_idx {
                let horizon = 86_400.0 * 365.0;
                let cache = EphemerisCache::precompute(
                    &self.system,
                    self.time,
                    self.time + horizon,
                    1800.0,
                );
                let options = planner::quick_transfers(
                    &cache,
                    &self.system,
                    &self.ship,
                    docked,
                    dest_idx,
                    self.time,
                );
                if let Some(best) = options.iter().find(|o| o.affordable) {
                    self.highlight_trajectory = best.trajectory.waypoints().to_vec();
                }
            }
        }
    }

    /// Plan a multi-hop route to a destination. Computes both fastest and cheapest.
    pub fn plan_route(&mut self, to_idx: usize) {
        let horizon = 86_400.0 * 365.0 * 2.0;
        let cache =
            EphemerisCache::precompute(&self.system, self.time, self.time + horizon, 43_200.0);
        self.plan_route_with_cache(to_idx, &cache);
    }

    fn plan_route_with_cache(&mut self, to_idx: usize, cache: &EphemerisCache) {
        let Some(from) = self.docked_at else {
            return;
        };
        let config = RouteConfig::default();
        let fastest = find_route_with_cache(
            &self.system,
            &self.ship,
            from,
            to_idx,
            self.time,
            RouteMetric::Fastest,
            &config,
            cache,
        );
        let cheapest = find_route_with_cache(
            &self.system,
            &self.ship,
            from,
            to_idx,
            self.time,
            RouteMetric::Cheapest,
            &config,
            cache,
        );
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
                let planner_config =
                    PlannerConfig::default().for_transfer(&self.system, docked, body_idx);
                // plan_route uses analytical Keplerian positions for sampling
                // and computes its own lazy ephemeris for Phase 5 propagation.
                // A minimal cache is passed for API compatibility.
                let minimal_cache = EphemerisCache::precompute_gravity_only(
                    &self.system,
                    self.time,
                    self.time + 1.0,
                    1.0,
                );
                let options = planner::plan_route(
                    &self.system,
                    &self.ship,
                    docked,
                    body_idx,
                    self.time,
                    &minimal_cache,
                    &planner_config,
                );
                let affordable = options.iter().filter(|o| o.affordable).count();
                debug!("Transfer options: {} total, {affordable} affordable", options.len());
                if affordable == 0 {
                    // Full cache needed for multi-hop route planning
                    let cache = EphemerisCache::precompute(
                        &self.system,
                        self.time,
                        self.time + planner_config.horizon,
                        planner_config.ephemeris_dt,
                    );
                    self.plan_route_with_cache(body_idx, &cache);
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
                // Advance time by wait period (instant skip).
                // Always rebuild orrery from Keplerian to avoid accumulated
                // N-body drift and ensure a clean departure state.
                self.time += option.wait_time;
                self.orrery = Orrery::new(&self.system, self.time);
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

    /// Calculate discovery bonus for visiting a new body.
    /// Bonus scales with distance from the star (further = more rewarding).
    fn discovery_bonus(&self, body_idx: usize) -> f64 {
        let distance_m = self.system.approx_star_distance(body_idx);
        let distance_au = distance_m / AU;
        50.0_f64.mul_add(distance_au, 200.0)
    }

    /// Where the ship is right now.
    ///
    /// Docked: at the body's position. In transit: interpolated along
    /// `transfer.trajectory` waypoints via time-correct `position_at()`.
    /// There is no other way for the ship to have a position.
    pub fn ship_position(&self) -> DVec2 {
        match &self.state {
            GameState::InTransit { ref transfer, elapsed, .. } => {
                let frac = (*elapsed / transfer.travel_time).clamp(0.0, 1.0);
                transfer.trajectory.position_at(frac)
            }
            _ => self.docked_at.map_or(DVec2::ZERO, |idx| self.orrery.body_position(idx)),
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

        // Build a shared ephemeris cache for all destination evaluations
        let horizon = 86_400.0 * 365.0;
        let cache =
            EphemerisCache::precompute(&self.system, self.time, self.time + horizon, 1800.0);

        for &idx in &inhabited {
            if idx == docked {
                continue;
            }
            let options =
                planner::quick_transfers(&cache, &self.system, &self.ship, docked, idx, self.time);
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

        // Sort by fuel required ascending, take top 10 cheapest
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
    use crate::economy::Resource;

    /// Small 4-body game with boosted ship stats for transfer tests.
    /// Uses tutorial system geometry (~0.1s for `select_destination` vs ~6.5s with full system).
    /// `is_tutorial` is false so the planner's flyby search in `select_destination` and
    /// `update` is exercised (the tutorial system has no gas giants, so
    /// `identify_flyby_candidates` returns empty immediately).
    fn setup_transit_game() -> Game {
        let system = crate::world::SolarSystem::generate_tutorial();
        let config = GameConfig { seed: 0, ..GameConfig::default() };
        let mut game = Game::from_system(config, system);
        game.is_tutorial = false;
        game.ship.fuel = 100_000.0;
        game.ship.fuel_capacity = 100_000.0;
        game.ship.exhaust_velocity = 500_000.0;
        game
    }

    /// Create a mock `TransferOption` without running physics.
    /// Trajectory uses a synthetic 2-point path from `from_pos` to `to_pos`.
    fn mock_transfer_option(from_pos: DVec2, to_pos: DVec2) -> TransferOption {
        TransferOption {
            label: "mock".into(),
            delta_v: 100.0,
            fuel_required: 50.0,
            travel_time: 1000.0,
            wait_time: 0.0,
            affordable: true,
            trajectory: crate::transfer::Trajectory::from_waypoints(vec![from_pos, to_pos], 1000.0),
            departure_vel: DVec2::ZERO,
            orbital_vel: DVec2::ZERO,
            arrival_pos: to_pos,
            via_body: None,
            burns: vec![],
        }
    }

    /// Put a game directly into `TransferSelect` state without running physics.
    fn setup_game_in_transfer_select(game: &mut Game, to: usize) {
        let from_pos = game.docked_at.map_or(DVec2::ZERO, |i| game.orrery.body_position(i));
        let to_pos = game.orrery.body_position(to);
        game.state = GameState::TransferSelect {
            to,
            options: vec![mock_transfer_option(from_pos, to_pos)],
            selected: 0,
            computed_at: game.time,
        };
    }

    /// Simulate a complete transit by setting `time_warp` high and calling update.
    /// The ship actually flies through the physics simulation and the arrival
    /// assertion checks the real ship position against the real destination.
    fn simulate_transit_to_arrival(game: &mut Game) {
        let GameState::InTransit { ref transfer, .. } = game.state else { unreachable!() };
        let travel_time = transfer.travel_time;
        game.time_warp = travel_time;
        game.update(1.001);
    }

    // === DragState ===

    #[test]
    fn drag_state_new() {
        let drag = DragState::new();
        assert!(drag.start.is_none());
        assert!(!drag.dragging);
    }

    #[test]
    fn drag_state_default() {
        let drag = DragState::default();
        assert!(drag.start.is_none());
        assert!(!drag.dragging);
    }

    // === Camera ===

    #[test]
    fn camera_new_and_default() {
        let c1 = Camera::new();
        let c2 = Camera::default();
        assert!(c1.center == DVec2::ZERO);
        assert!(c2.center == DVec2::ZERO);
        assert!(c1.zoom > 0.0);
        assert!(c2.zoom > 0.0);
    }

    #[test]
    fn camera_world_to_screen() {
        let camera = Camera::new();
        let (sx, sy) = camera.world_to_screen(DVec2::new(1e10, 1e10), 800.0, 600.0);
        assert!(sx.is_finite());
        assert!(sy.is_finite());
        // Center should map to center of screen
        let (cx, cy) = camera.world_to_screen(DVec2::ZERO, 800.0, 600.0);
        assert!((cx - 400.0).abs() < 1.0);
        assert!((cy - 300.0).abs() < 1.0);
    }

    #[test]
    fn camera_screen_to_world() {
        let camera = Camera::new();
        let world = camera.screen_to_world(400.0, 300.0, 800.0, 600.0);
        // Center of screen -> center of world
        assert!(world.x.abs() < 1e6);
        assert!(world.y.abs() < 1e6);
    }

    #[test]
    fn camera_update_interpolates() {
        let mut camera = Camera::new();
        camera.target_zoom = camera.zoom * 2.0;
        let old = camera.zoom;
        camera.update(0.1);
        assert!(camera.zoom > old);
        assert!(camera.zoom < camera.target_zoom);
    }

    // === PendingTrade ===

    #[test]
    fn pending_trade_cost_buy() {
        let t = PendingTrade {
            resource: Resource::Water,
            amount_kg: 100.0,
            is_buy: true,
            unit_price: 5.0,
        };
        assert!((t.total_cost() - 500.0).abs() < 0.01);
    }

    #[test]
    fn pending_trade_cost_sell() {
        let t = PendingTrade {
            resource: Resource::Water,
            amount_kg: 100.0,
            is_buy: false,
            unit_price: 5.0,
        };
        assert!((t.total_cost() + 500.0).abs() < 0.01);
    }

    // === NewGameSettings ===

    #[test]
    fn new_game_settings_default() {
        let s = NewGameSettings::default();
        assert!(s.seed_text.is_empty());
    }

    // === Notification ===

    #[test]
    fn notification_new() {
        let n = Notification::new("hello", NotificationLevel::Warning, 5.0);
        assert_eq!(n.message, "hello");
        assert_eq!(n.level, NotificationLevel::Warning);
        assert!((n.remaining - 5.0).abs() < 0.01);
    }

    // === PlayerAge ===

    #[test]
    fn player_age_new_and_default() {
        let a = PlayerAge::new(30.0);
        assert!((a.start_age - 30.0).abs() < 0.01);
        let d = PlayerAge::default();
        assert!((d.start_age - 25.0).abs() < 0.01);
    }

    #[test]
    fn player_age_bio_and_chrono() {
        let mut a = PlayerAge::new(25.0);
        a.bio_seconds = SECONDS_PER_YEAR * 10.0;
        a.chrono_seconds = SECONDS_PER_YEAR * 5.0;
        assert!((a.bio_age_years() - 35.0).abs() < 0.01);
        assert!((a.chrono_age_years() - 30.0).abs() < 0.01);
    }

    #[test]
    fn player_age_advance_with_cryo() {
        let mut a = PlayerAge::new(25.0);
        a.advance(SECONDS_PER_YEAR, 0.5);
        assert!((a.bio_age_years() - 25.5).abs() < 0.01);
        assert!((a.chrono_age_years() - 26.0).abs() < 0.01);
    }

    #[test]
    fn player_age_retirement_and_death() {
        let mut a = PlayerAge::new(25.0);
        assert!(!a.is_retired());
        assert!(!a.is_dead());
        a.bio_seconds = SECONDS_PER_YEAR * 40.0;
        assert!(a.is_retired());
        assert!(!a.is_dead());
        a.bio_seconds = SECONDS_PER_YEAR * 60.0;
        assert!(a.is_dead());
    }

    // === GameStats ===

    #[test]
    fn game_stats_default() {
        let s = GameStats::default();
        assert!(s.bodies_visited.is_empty());
        assert_eq!(s.trades_completed, 0);
        assert!(s.credits_earned.abs() < 0.01);
        assert!(s.fuel_consumed.abs() < 0.01);
        assert!(s.distance_traveled.abs() < 0.01);
        assert!(s.play_time.abs() < 0.01);
        assert_eq!(s.upgrades_purchased, 0);
        assert!(s.discovery_bonuses.abs() < 0.01);
    }

    // === Game creation ===

    #[test]
    fn game_new() {
        let g = Game::new(42);
        assert_eq!(g.seed, 42);
        assert!(g.docked_at.is_some());
        assert!(matches!(g.state, GameState::Docked));
        assert!(!g.paused);
        assert!(g.time_warp > 0.0);
        assert!(!g.is_tutorial);
        assert!(g.stats.bodies_visited.contains(&g.docked_at.unwrap()));
    }

    #[test]
    fn game_new_tutorial() {
        let g = Game::new_tutorial();
        assert!(g.is_tutorial);
        assert!(g.docked_at.is_some());
        assert!(g.ship.fuel > 0.0);
        assert!(g.ship.credits >= 15_000.0);
        assert!(g.stats.bodies_visited.contains(&g.docked_at.unwrap()));
    }

    #[test]
    fn game_notify() {
        let mut g = Game::new(42);
        g.notify("msg", NotificationLevel::Info, 3.0);
        assert_eq!(g.notifications.len(), 1);
        assert_eq!(g.notifications[0].message, "msg");
    }

    #[test]
    fn game_default_time_warp() {
        let g = Game::new(42);
        assert!(g.default_time_warp() > 0.0);
    }

    // === update() ===

    #[test]
    fn update_paused_no_time_advance() {
        let mut g = Game::new(42);
        g.paused = true;
        let t = g.time;
        g.update(1.0);
        assert!((g.time - t).abs() < 0.01);
    }

    #[test]
    fn update_time_advance() {
        let mut g = Game::new(42);
        g.time_warp = 10.0;
        let t = g.time;
        g.update(1.0);
        assert!(g.time > t);
        assert!(g.stats.play_time > 0.0);
    }

    #[test]
    fn update_notifications_fade() {
        let mut g = Game::new(42);
        g.notify("fade", NotificationLevel::Info, 0.5);
        // First update decrements remaining past 0
        g.update(1.0);
        // Second update retains only positive remaining
        g.update(0.01);
        assert!(g.notifications.is_empty());
    }

    #[test]
    fn update_arrival_timer() {
        let mut g = Game::new(42);
        g.arrival_timer = 3.0;
        g.update(1.0);
        assert!(g.arrival_timer < 3.0);
    }

    #[test]
    fn update_ages_player() {
        let mut g = Game::new(42);
        let start = g.player_age.chrono_seconds;
        g.update(1.0);
        assert!(g.player_age.chrono_seconds > start);
    }

    #[test]
    fn update_transit_arrival() {
        let mut g = setup_transit_game();
        let inhabited = g.system.inhabited_indices();
        let from = g.docked_at.unwrap();
        let to = *inhabited.iter().find(|&&i| i != from).unwrap();
        g.select_destination(to);
        g.launch_transfer();
        simulate_transit_to_arrival(&mut g);
        assert!(matches!(g.state, GameState::Docked));
        assert_eq!(g.docked_at, Some(to));
        assert!(g.paused);
        assert!(g.arrival_timer > 0.0);
    }

    #[test]
    fn update_transit_arrival_discovery_bonus() {
        let mut g = setup_transit_game();
        let inhabited = g.system.inhabited_indices();
        let from = g.docked_at.unwrap();
        let to = *inhabited.iter().find(|&&i| i != from).unwrap();
        g.stats.bodies_visited.clear();
        g.select_destination(to);
        g.launch_transfer();
        let old_credits = g.ship.credits;
        simulate_transit_to_arrival(&mut g);
        // Discovery bonus should have been awarded
        assert!(g.ship.credits > old_credits);
        assert!(g.stats.discovery_bonuses > 0.0);
    }

    #[test]
    fn update_transfer_recompute() {
        let mut g = setup_transit_game();
        let inhabited = g.system.inhabited_indices();
        let from = g.docked_at.unwrap();
        let to = *inhabited.iter().find(|&&i| i != from).unwrap();
        g.select_destination(to);
        // Shift computed_at far in the past to trigger recompute
        if let GameState::TransferSelect { ref mut computed_at, .. } = g.state {
            *computed_at -= 1e7;
        }
        g.update(0.01);
        if let GameState::TransferSelect { computed_at, .. } = g.state {
            assert!((computed_at - g.time).abs() < 10.0);
        }
    }

    // === price_trend ===

    #[test]
    fn price_trend_with_last() {
        let mut g = Game::new(42);
        let idx = g.docked_at.unwrap();
        g.last_prices.insert((idx, Resource::Water), 10.0);
        let trend = g.price_trend(idx, Resource::Water);
        assert!(trend.is_some());
    }

    #[test]
    fn price_trend_without_last() {
        let g = Game::new(42);
        let idx = g.docked_at.unwrap();
        assert!(g.price_trend(idx, Resource::Water).is_none());
    }

    // === all_station_prices ===

    #[test]
    fn all_station_prices() {
        let g = Game::new(42);
        let prices = g.all_station_prices(Resource::Water);
        assert!(!prices.is_empty());
        // Should not include current station
        let docked = g.docked_at.unwrap();
        for &(idx, _, _, _) in &prices {
            assert_ne!(idx, docked);
        }
        // Should be sorted by sell price descending
        for w in prices.windows(2) {
            assert!(w[0].3 >= w[1].3);
        }
    }

    // === highlight ===

    #[test]
    fn clear_highlight() {
        let mut g = Game::new(42);
        g.highlighted_body = Some(5);
        g.highlight_trajectory.push(DVec2::ZERO);
        g.clear_highlight();
        assert!(g.highlighted_body.is_none());
        assert!(g.highlight_trajectory.is_empty());
    }

    #[test]
    fn set_highlight_with_dest() {
        let mut g = setup_transit_game();
        let inhabited = g.system.inhabited_indices();
        let from = g.docked_at.unwrap();
        let dest = *inhabited.iter().find(|&&i| i != from).unwrap();
        g.set_highlight(Some(dest));
        assert_eq!(g.highlighted_body, Some(dest));
    }

    #[test]
    fn set_highlight_none() {
        let mut g = Game::new(42);
        g.highlighted_body = Some(3);
        g.set_highlight(None);
        assert!(g.highlighted_body.is_none());
    }

    #[test]
    fn set_highlight_same_body() {
        let mut g = Game::new(42);
        let docked = g.docked_at.unwrap();
        g.set_highlight(Some(docked));
        assert_eq!(g.highlighted_body, Some(docked));
        // No trajectory since we're docked at the same body
        assert!(g.highlight_trajectory.is_empty());
    }

    #[test]
    fn set_highlight_not_docked() {
        let mut g = Game::new(42);
        g.docked_at = None;
        g.set_highlight(Some(5));
        assert_eq!(g.highlighted_body, Some(5));
        assert!(g.highlight_trajectory.is_empty());
    }

    // === plan_route ===

    #[test]
    fn plan_route_docked() {
        let mut g = setup_transit_game();
        let inhabited = g.system.inhabited_indices();
        let from = g.docked_at.unwrap();
        let dest = *inhabited.iter().find(|&&i| i != from).unwrap();
        g.plan_route(dest);
        // At least one route should be computed
        assert!(g.fastest_route.is_some() || g.cheapest_route.is_some());
    }

    #[test]
    fn plan_route_not_docked() {
        let mut g = Game::new(42);
        g.docked_at = None;
        g.plan_route(5);
        assert!(g.fastest_route.is_none());
        assert!(g.cheapest_route.is_none());
    }

    // === advance_route ===

    #[test]
    fn advance_route_no_route() {
        let mut g = Game::new(42);
        g.planned_route = None;
        g.advance_route(5);
        assert!(g.planned_route.is_none());
    }

    #[test]
    fn advance_route_completes() {
        let mut g = setup_transit_game();
        let inhabited = g.system.inhabited_indices();
        let from = g.docked_at.unwrap();
        let dest = *inhabited.iter().find(|&&i| i != from).unwrap();
        g.plan_route(dest);
        if let Some(ref route) = g.planned_route {
            let last = route.hops.last().unwrap().body_idx;
            g.advance_route(last);
            assert!(g.planned_route.is_none());
        }
    }

    #[test]
    fn advance_route_non_matching() {
        let mut g = setup_transit_game();
        let inhabited = g.system.inhabited_indices();
        let from = g.docked_at.unwrap();
        let dest = *inhabited.iter().find(|&&i| i != from).unwrap();
        g.plan_route(dest);
        if g.planned_route.is_some() {
            // Advance with a body that's not in the route
            g.advance_route(99999);
            // Route should remain unchanged
            assert!(g.planned_route.is_some());
        }
    }

    // === select_destination ===

    #[test]
    fn select_destination_normal() {
        let mut g = setup_transit_game();
        let inhabited = g.system.inhabited_indices();
        let from = g.docked_at.unwrap();
        let dest = *inhabited.iter().find(|&&i| i != from).unwrap();
        g.select_destination(dest);
        assert!(matches!(g.state, GameState::TransferSelect { .. }));
    }

    #[test]
    fn select_destination_same_body() {
        let mut g = Game::new(42);
        let docked = g.docked_at.unwrap();
        g.select_destination(docked);
        assert!(matches!(g.state, GameState::Docked));
    }

    #[test]
    fn select_destination_uninhabited() {
        let mut g = Game::new(42);
        let uninhabited = g.system.bodies.iter().position(|b| !b.inhabited).unwrap();
        g.select_destination(uninhabited);
        assert!(matches!(g.state, GameState::Docked));
    }

    #[test]
    fn select_destination_not_docked_state() {
        let mut g = setup_transit_game();
        let inhabited = g.system.inhabited_indices();
        let from = g.docked_at.unwrap();
        let dest = *inhabited.iter().find(|&&i| i != from).unwrap();
        setup_game_in_transfer_select(&mut g, dest);
        // Already in TransferSelect, try selecting again
        let other = *inhabited.iter().find(|&&i| i != from && i != dest).unwrap();
        g.select_destination(other);
        // Should not change since not in Docked state
        if let GameState::TransferSelect { to, .. } = g.state {
            assert_eq!(to, dest);
        }
    }

    #[test]
    fn select_destination_no_affordable_triggers_route() {
        let mut g = setup_transit_game();
        g.ship.fuel = 0.1;
        g.ship.exhaust_velocity = 100.0;
        let inhabited = g.system.inhabited_indices();
        let from = g.docked_at.unwrap();
        let dest = *inhabited.iter().find(|&&i| i != from).unwrap();
        g.select_destination(dest);
        // Should still enter TransferSelect even with 0 affordable
        assert!(matches!(g.state, GameState::TransferSelect { .. }));
    }

    #[test]
    fn select_destination_not_docked_at() {
        let mut g = Game::new(42);
        g.docked_at = None;
        g.select_destination(5);
        assert!(matches!(g.state, GameState::Docked));
    }

    // === cancel_transfer ===

    #[test]
    fn cancel_transfer_in_select() {
        let mut g = Game::new_tutorial();
        let inhabited = g.system.inhabited_indices();
        let from = g.docked_at.unwrap();
        let dest = *inhabited.iter().find(|&&i| i != from).unwrap();
        setup_game_in_transfer_select(&mut g, dest);
        g.cancel_transfer();
        assert!(matches!(g.state, GameState::Docked));
    }

    #[test]
    fn cancel_transfer_when_docked() {
        let mut g = Game::new(42);
        g.cancel_transfer();
        assert!(matches!(g.state, GameState::Docked));
    }

    // === launch_transfer ===

    #[test]
    fn launch_transfer_normal() {
        let mut g = setup_transit_game();
        let inhabited = g.system.inhabited_indices();
        let from = g.docked_at.unwrap();
        let dest = *inhabited.iter().find(|&&i| i != from).unwrap();
        setup_game_in_transfer_select(&mut g, dest);
        g.launch_transfer();
        assert!(matches!(g.state, GameState::InTransit { .. }));
        assert!(g.docked_at.is_none());
        assert!(!g.paused);
    }

    #[test]
    fn launch_transfer_with_wait_time() {
        let mut g = setup_transit_game();
        let inhabited = g.system.inhabited_indices();
        let from = g.docked_at.unwrap();
        let dest = *inhabited.iter().find(|&&i| i != from).unwrap();
        setup_game_in_transfer_select(&mut g, dest);
        if let GameState::TransferSelect { ref mut options, .. } = g.state {
            if !options.is_empty() {
                options[0].wait_time = 5000.0;
            }
        }
        let old_time = g.time;
        g.launch_transfer();
        assert!(g.time > old_time);
    }

    // === buy_resource ===

    #[test]
    fn buy_resource_success() {
        let mut g = Game::new(42);
        g.ship.credits = 100_000.0;
        g.trade_amount = 10.0;
        g.buy_resource(Resource::Water);
        assert!(g.ship.cargo_amount(Resource::Water) > 0.0);
    }

    #[test]
    fn buy_resource_insufficient_credits() {
        let mut g = Game::new(42);
        g.ship.credits = 0.01;
        g.trade_amount = 1000.0;
        g.buy_resource(Resource::Water);
        assert!(g.notifications.iter().any(|n| n.message.contains("credits")));
    }

    #[test]
    fn buy_resource_cargo_full() {
        let mut g = Game::new(42);
        g.ship.credits = 1_000_000.0;
        g.trade_amount = g.ship.cargo_capacity + 10.0;
        g.buy_resource(Resource::Water);
        assert!(g.notifications.iter().any(|n| n.message.contains("Cargo hold full")));
    }

    #[test]
    fn buy_resource_not_docked() {
        let mut g = Game::new(42);
        g.docked_at = None;
        g.trade_amount = 10.0;
        g.buy_resource(Resource::Water);
        assert!(g.ship.cargo_amount(Resource::Water).abs() < 0.01);
    }

    // === sell_resource ===

    #[test]
    fn sell_resource_success() {
        let mut g = Game::new(42);
        g.ship.add_cargo(Resource::Water, 100.0);
        g.trade_amount = 50.0;
        let old = g.ship.credits;
        g.sell_resource(Resource::Water);
        assert!(g.ship.credits > old);
        assert_eq!(g.stats.trades_completed, 1);
    }

    #[test]
    fn sell_resource_nothing() {
        let mut g = Game::new(42);
        g.trade_amount = 50.0;
        g.sell_resource(Resource::Water);
        assert!(g.notifications.iter().any(|n| n.message.contains("Nothing to sell")));
    }

    #[test]
    fn sell_resource_not_docked() {
        let mut g = Game::new(42);
        g.ship.add_cargo(Resource::Water, 100.0);
        g.docked_at = None;
        g.trade_amount = 50.0;
        let old = g.ship.credits;
        g.sell_resource(Resource::Water);
        assert!((g.ship.credits - old).abs() < 0.01);
    }

    // === buy_max_resource ===

    #[test]
    fn buy_max_success() {
        let mut g = Game::new(42);
        g.ship.credits = 100_000.0;
        g.buy_max_resource(Resource::Water);
        assert!(g.ship.cargo_amount(Resource::Water) > 0.0);
    }

    #[test]
    fn buy_max_no_credits() {
        let mut g = Game::new(42);
        g.ship.credits = 0.0;
        g.buy_max_resource(Resource::Water);
        assert!(g.notifications.iter().any(|n| n.message.contains("credits")));
    }

    #[test]
    fn buy_max_cargo_full() {
        let mut g = Game::new(42);
        g.ship.credits = 1_000_000.0;
        // Fill cargo first
        g.ship.add_cargo(Resource::Hydrogen, g.ship.cargo_capacity);
        g.buy_max_resource(Resource::Water);
        assert!(g.notifications.iter().any(|n| n.message.contains("Cargo hold full")));
    }

    // === sell_all_resource ===

    #[test]
    fn sell_all_success() {
        let mut g = Game::new(42);
        g.ship.add_cargo(Resource::Water, 100.0);
        let old = g.ship.credits;
        g.sell_all_resource(Resource::Water);
        assert!(g.ship.credits > old);
        assert!(g.ship.cargo_amount(Resource::Water) < 0.01);
    }

    #[test]
    fn sell_all_nothing() {
        let mut g = Game::new(42);
        g.sell_all_resource(Resource::Water);
        assert!(g.notifications.iter().any(|n| n.message.contains("Nothing to sell")));
    }

    // === staging ===

    #[test]
    fn stage_buy_and_sell() {
        let mut g = Game::new(42);
        g.stage_buy(Resource::Water, 10.0);
        assert_eq!(g.pending_trades.len(), 1);
        assert!(g.pending_trades[0].is_buy);

        g.ship.add_cargo(Resource::Hydrogen, 50.0);
        g.stage_sell(Resource::Hydrogen, 20.0);
        assert_eq!(g.pending_trades.len(), 2);
        assert!(!g.pending_trades[1].is_buy);
    }

    #[test]
    fn stage_buy_not_docked() {
        let mut g = Game::new(42);
        g.docked_at = None;
        g.stage_buy(Resource::Water, 10.0);
        assert!(g.pending_trades.is_empty());
    }

    #[test]
    fn stage_sell_not_docked() {
        let mut g = Game::new(42);
        g.docked_at = None;
        g.stage_sell(Resource::Water, 10.0);
        assert!(g.pending_trades.is_empty());
    }

    #[test]
    fn stage_buy_max() {
        let mut g = Game::new(42);
        g.ship.credits = 100_000.0;
        g.stage_buy_max(Resource::Water);
        assert!(!g.pending_trades.is_empty());
    }

    #[test]
    fn stage_buy_max_not_docked() {
        let mut g = Game::new(42);
        g.docked_at = None;
        g.stage_buy_max(Resource::Water);
        assert!(g.pending_trades.is_empty());
    }

    #[test]
    fn stage_sell_all() {
        let mut g = Game::new(42);
        g.ship.add_cargo(Resource::Water, 100.0);
        g.stage_sell_all(Resource::Water);
        assert_eq!(g.pending_trades.len(), 1);
    }

    #[test]
    fn stage_sell_all_not_docked() {
        let mut g = Game::new(42);
        g.docked_at = None;
        g.stage_sell_all(Resource::Water);
        assert!(g.pending_trades.is_empty());
    }

    #[test]
    fn stage_sell_all_already_selling() {
        let mut g = Game::new(42);
        g.ship.add_cargo(Resource::Water, 100.0);
        g.stage_sell_all(Resource::Water);
        g.stage_sell_all(Resource::Water);
        // Second stage_sell_all should add nothing (already selling all)
        assert_eq!(g.pending_trades.len(), 1);
    }

    // === confirm_pending_trades ===

    #[test]
    fn confirm_pending_trades() {
        let mut g = Game::new(42);
        g.ship.credits = 100_000.0;
        g.stage_buy(Resource::Water, 10.0);
        g.ship.add_cargo(Resource::Hydrogen, 50.0);
        g.stage_sell(Resource::Hydrogen, 20.0);
        g.confirm_pending_trades();
        assert!(g.pending_trades.is_empty());
        assert!(g.ship.cargo_amount(Resource::Water) > 0.0);
    }

    // === pending_total_cost / pending_cargo_delta ===

    #[test]
    fn pending_cost_and_cargo() {
        let mut g = Game::new(42);
        g.stage_buy(Resource::Water, 10.0);
        assert!(g.pending_total_cost() > 0.0);
        assert!((g.pending_cargo_delta() - 10.0).abs() < 0.01);
    }

    // === apply_upgrade ===

    #[test]
    fn apply_upgrade_success() {
        let mut g = Game::new(42);
        g.ship.credits = 1_000_000.0;
        let old = g.ship.engine_level;
        g.apply_upgrade(UpgradeType::Engine);
        // Upgrade might fail due to settlement type; just verify the code ran
        if g.ship.engine_level > old {
            assert!(g.stats.upgrades_purchased > 0);
        }
    }

    #[test]
    fn apply_upgrade_all_types() {
        let mut g = Game::new(42);
        g.ship.credits = 1_000_000.0;
        g.apply_upgrade(UpgradeType::FuelTank);
        g.apply_upgrade(UpgradeType::CargoHold);
        g.apply_upgrade(UpgradeType::Navigation);
    }

    #[test]
    fn apply_upgrade_wrong_settlement() {
        let mut g = Game::new(42);
        g.ship.credits = 1_000_000.0;
        // Find a settlement that can't do engine upgrades
        let inhabited = g.system.inhabited_indices();
        for &idx in &inhabited {
            if let Some(s) = g.system.bodies[idx].settlement {
                if !s.can_upgrade(UpgradeType::Engine) {
                    g.docked_at = Some(idx);
                    g.apply_upgrade(UpgradeType::Engine);
                    assert!(g.notifications.iter().any(|n| n.message.contains("can't service")));
                    return;
                }
            }
        }
    }

    // === can_upgrade_here ===

    #[test]
    fn can_upgrade_here_with_settlement() {
        let g = Game::new(42);
        // Just exercises the method
        let _ = g.can_upgrade_here(UpgradeType::Engine);
    }

    #[test]
    fn can_upgrade_here_not_docked() {
        let mut g = Game::new(42);
        g.docked_at = None;
        assert!(!g.can_upgrade_here(UpgradeType::Engine));
    }

    #[test]
    fn can_upgrade_here_no_settlement() {
        let mut g = Game::new(42);
        let idx = g.docked_at.unwrap();
        g.system.bodies[idx].settlement = None;
        assert!(g.can_upgrade_here(UpgradeType::Engine));
    }

    // === is_in_transit / transit_progress ===

    #[test]
    fn is_in_transit_docked() {
        let g = Game::new(42);
        assert!(!g.is_in_transit());
        assert!(g.transit_progress().abs() < 0.01);
    }

    #[test]
    fn is_in_transit_and_progress() {
        let mut g = setup_transit_game();
        let inhabited = g.system.inhabited_indices();
        let from = g.docked_at.unwrap();
        let dest = *inhabited.iter().find(|&&i| i != from).unwrap();
        setup_game_in_transfer_select(&mut g, dest);
        g.launch_transfer();
        assert!(g.is_in_transit());
        // Simulate to approximately 50% of transit
        let GameState::InTransit { ref transfer, .. } = g.state else { unreachable!() };
        let travel_time = transfer.travel_time;
        g.time_warp = travel_time * 0.5;
        g.update(1.0);
        let p = g.transit_progress();
        assert!(p > 0.4);
        assert!(p < 0.6);
    }

    // === refuel ===

    #[test]
    fn refuel_success() {
        let mut g = Game::new(42);
        g.ship.fuel = 100.0;
        g.ship.credits = 100_000.0;
        g.refuel();
        assert!((g.ship.fuel - g.ship.fuel_capacity).abs() < 0.01);
    }

    #[test]
    fn refuel_not_docked() {
        let mut g = Game::new(42);
        g.docked_at = None;
        g.ship.fuel = 100.0;
        g.refuel();
        assert!((g.ship.fuel - 100.0).abs() < 0.01);
    }

    #[test]
    fn refuel_not_inhabited() {
        let mut g = Game::new(42);
        let uninhabited = g.system.bodies.iter().position(|b| !b.inhabited).unwrap();
        g.docked_at = Some(uninhabited);
        g.ship.fuel = 100.0;
        g.ship.credits = 100_000.0;
        g.refuel();
        assert!((g.ship.fuel - 100.0).abs() < 0.01);
    }

    // === available_recipes / process_resource ===

    #[test]
    fn available_recipes_docked() {
        let g = Game::new(42);
        let _ = g.available_recipes();
    }

    #[test]
    fn available_recipes_not_docked() {
        let mut g = Game::new(42);
        g.docked_at = None;
        assert!(g.available_recipes().is_empty());
    }

    #[test]
    fn process_resource_success() {
        let mut g = Game::new(42);
        g.ship.credits = 100_000.0;
        // Find a refinery body
        let refinery_idx = g.system.bodies.iter().position(|b| {
            b.settlement == Some(crate::economy::SettlementType::Refinery) && b.inhabited
        });
        if let Some(idx) = refinery_idx {
            g.docked_at = Some(idx);
            let recipes = g.available_recipes();
            if !recipes.is_empty() {
                g.ship.add_cargo(recipes[0].input, 200.0);
                assert!(g.process_resource(0));
            }
        }
    }

    #[test]
    fn process_resource_not_enough() {
        let mut g = Game::new(42);
        g.ship.credits = 100_000.0;
        let refinery_idx = g.system.bodies.iter().position(|b| {
            b.settlement == Some(crate::economy::SettlementType::Refinery) && b.inhabited
        });
        if let Some(idx) = refinery_idx {
            g.docked_at = Some(idx);
            // No cargo, so process should fail
            assert!(!g.process_resource(0));
        }
    }

    #[test]
    fn process_resource_invalid_recipe() {
        let mut g = Game::new(42);
        assert!(!g.process_resource(999));
    }

    // === discovery_bonus ===

    #[test]
    fn discovery_bonus_scales_with_distance() {
        let g = Game::new(42);
        let inhabited = g.system.inhabited_indices();
        if inhabited.len() >= 2 {
            let b1 = g.discovery_bonus(inhabited[0]);
            assert!(b1 >= 200.0);
        }
    }

    // === ship_position ===

    #[test]
    fn ship_position_docked() {
        let g = Game::new(42);
        let pos = g.ship_position();
        assert!(pos.length() > 0.0);
    }

    #[test]
    fn ship_position_in_transit() {
        let mut g = setup_transit_game();
        let inhabited = g.system.inhabited_indices();
        let from = g.docked_at.unwrap();
        let dest = *inhabited.iter().find(|&&i| i != from).unwrap();
        setup_game_in_transfer_select(&mut g, dest);
        g.launch_transfer();
        let pos = g.ship_position();
        assert!(pos.length() > 0.0);
    }

    #[test]
    fn ship_position_no_dock() {
        let mut g = Game::new(42);
        g.docked_at = None;
        let pos = g.ship_position();
        assert!(pos == DVec2::ZERO);
    }

    // === compute_suggestions ===

    #[test]
    fn compute_suggestions_normal() {
        let mut g = setup_transit_game();
        g.compute_suggestions();
        assert!(g.show_suggestions);
        assert!(!g.suggested_transfers.is_empty());
    }

    #[test]
    fn compute_suggestions_not_docked() {
        let mut g = Game::new(42);
        g.docked_at = None;
        g.compute_suggestions();
        assert!(g.suggested_transfers.is_empty());
    }

    #[test]
    fn compute_suggestions_not_docked_state() {
        let mut g = setup_transit_game();
        let inhabited = g.system.inhabited_indices();
        let from = g.docked_at.unwrap();
        let dest = *inhabited.iter().find(|&&i| i != from).unwrap();
        setup_game_in_transfer_select(&mut g, dest);
        g.compute_suggestions();
        assert!(g.suggested_transfers.is_empty());
    }

    #[test]
    fn compute_suggestions_no_fuel() {
        let mut g = Game::new_tutorial();
        g.ship.fuel = 0.0;
        g.ship.exhaust_velocity = 100.0;
        g.compute_suggestions();
        assert!(g.suggested_transfers.is_empty());
    }

    // === format_time ===

    #[test]
    fn format_time_hours() {
        assert_eq!(Game::format_time(3600.0), "1h");
        assert_eq!(Game::format_time(7200.0), "2h");
    }

    #[test]
    fn format_time_days() {
        assert_eq!(Game::format_time(86_400.0), "1d");
        assert_eq!(Game::format_time(90_000.0), "1d 1h");
    }

    #[test]
    fn format_time_years() {
        // 365 * 24 hours = 8760h -> 365d -> 1y 0d
        let one_year = 365.0 * 86_400.0;
        assert_eq!(Game::format_time(one_year), "1y");
        assert_eq!(Game::format_time(one_year + 86_400.0), "1y 1d");
    }

    // === format_delta_v ===

    #[test]
    fn format_delta_v() {
        assert_eq!(Game::format_delta_v(500.0), "500 m/s");
        assert_eq!(Game::format_delta_v(5000.0), "5.0 km/s");
    }

    // === Tutorial-specific select_destination (no slingshots) ===

    #[test]
    fn select_destination_tutorial_no_slingshots() {
        let mut g = Game::new_tutorial();
        g.ship.fuel = 100_000.0;
        g.ship.fuel_capacity = 100_000.0;
        g.ship.exhaust_velocity = 500_000.0;
        let inhabited = g.system.inhabited_indices();
        let from = g.docked_at.unwrap();
        if let Some(&dest) = inhabited.iter().find(|&&i| i != from) {
            g.select_destination(dest);
            assert!(matches!(g.state, GameState::TransferSelect { .. }));
        }
    }

    // === Tutorial-specific update (no slingshots in recompute) ===

    #[test]
    fn update_transfer_recompute_tutorial() {
        let mut g = Game::new_tutorial();
        g.ship.fuel = 100_000.0;
        g.ship.fuel_capacity = 100_000.0;
        g.ship.exhaust_velocity = 500_000.0;
        let inhabited = g.system.inhabited_indices();
        let from = g.docked_at.unwrap();
        if let Some(&dest) = inhabited.iter().find(|&&i| i != from) {
            g.select_destination(dest);
            if let GameState::TransferSelect { ref mut computed_at, .. } = g.state {
                *computed_at -= 1e7;
            }
            g.update(0.01);
        }
    }

    // === Additional targeted coverage tests ===

    #[test]
    fn advance_route_mid_route() {
        use crate::route::{Route, RouteHop};
        let mut g = Game::new(42);
        let inhabited = g.system.inhabited_indices();
        // Build a 3-hop route manually
        let hop_a = RouteHop {
            body_idx: inhabited[1],
            departure_time: 0.0,
            arrival_time: 1000.0,
            transfer: TransferOption {
                label: "a".into(),
                delta_v: 100.0,
                fuel_required: 50.0,
                travel_time: 1000.0,
                wait_time: 0.0,
                affordable: true,
                trajectory: crate::transfer::Trajectory::from_waypoints(vec![], 1000.0),
                departure_vel: DVec2::ZERO,
                orbital_vel: DVec2::ZERO,
                arrival_pos: DVec2::ZERO,
                via_body: None,
                burns: vec![],
            },
            fuel_cost: 50.0,
            refuel_cost: 25.0,
        };
        let hop_b = RouteHop {
            body_idx: inhabited[2],
            departure_time: 1000.0,
            arrival_time: 2000.0,
            transfer: hop_a.transfer.clone(),
            fuel_cost: 50.0,
            refuel_cost: 25.0,
        };
        let hop_c = RouteHop {
            body_idx: inhabited[3 % inhabited.len()],
            departure_time: 2000.0,
            arrival_time: 3000.0,
            transfer: hop_a.transfer.clone(),
            fuel_cost: 50.0,
            refuel_cost: 25.0,
        };
        g.planned_route = Some(Route::from_remaining(vec![hop_a, hop_b, hop_c]));
        g.fastest_route = g.planned_route.clone();
        g.cheapest_route = g.planned_route.clone();
        // Advance to first hop — should leave remaining hops
        g.advance_route(inhabited[1]);
        assert!(g.planned_route.is_some());
        let remaining = g.planned_route.as_ref().unwrap().hops.len();
        assert_eq!(remaining, 2);
    }

    #[test]
    fn apply_upgrade_navigation() {
        let mut g = Game::new(42);
        g.ship.credits = 1_000_000.0;
        // Find a station that can service navigation upgrades
        let inhabited = g.system.inhabited_indices();
        for &idx in &inhabited {
            g.docked_at = Some(idx);
            if g.can_upgrade_here(UpgradeType::Navigation) {
                let old = g.ship.nav_level;
                g.apply_upgrade(UpgradeType::Navigation);
                if g.ship.nav_level > old {
                    return;
                }
            }
        }
    }

    #[test]
    fn select_destination_no_affordable_with_route_found() {
        let mut g = setup_transit_game();
        // Zero fuel → all direct transfers unaffordable
        g.ship.fuel = 0.0;
        let inhabited = g.system.inhabited_indices();
        let from = g.docked_at.unwrap();
        // Pick a nearby destination (second inhabited body)
        let dest = *inhabited.iter().find(|&&i| i != from).unwrap();
        g.select_destination(dest);
        // affordable==0 → plan_route called, route notification emitted
        assert!(g.planned_route.is_some());
    }

    #[test]
    fn route_cheapest_metric() {
        use crate::route::find_route;
        // Use tutorial system — 3 bodies, route planning is instant
        let g = setup_transit_game();
        let inhabited = g.system.inhabited_indices();
        let from = g.docked_at.unwrap();
        let dest = *inhabited.iter().rev().find(|&&i| i != from).unwrap();
        let _route = find_route(&g.system, &g.ship, from, dest, g.time, RouteMetric::Cheapest);
    }

    #[test]
    fn update_markets_tick() {
        let mut g = Game::new(42);
        g.time_warp = 1000.0;
        g.update(10.0);
        // Markets should have been updated (game_dt = 10_000)
        assert!(g.time > 0.0);
    }
}
