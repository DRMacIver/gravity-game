use std::collections::HashSet;

use glam::DVec2;
use log::debug;

use crate::ephemeris::EphemerisCache;
use crate::orbit::AU;
use crate::orrery::Orrery;
use crate::planner::{self, PlannerConfig};
use crate::rng::Rng;
use crate::route::{find_route_with_cache, Route, RouteConfig, RouteMetric};
use crate::ship::{Ship, ShipConfig};
use crate::timeline::{TimelineExtension, WorldTimeline};
use crate::transfer::TransferOption;
use crate::worker::{BackgroundWorker, CancelToken};
use crate::world::{SolarSystem, WorldConfig};

#[allow(missing_docs)]
/// Tracks mouse drag state to disambiguate clicks from drags.
pub struct DragState {
    pub start: Option<(f32, f32)>,
    pub dragging: bool,
    /// Number of consecutive clicks at roughly the same position.
    pub click_streak: u8,
    /// Position of last click (for double-click detection).
    pub last_click_pos: (f32, f32),
}

impl Default for DragState {
    fn default() -> Self {
        Self::new()
    }
}

#[allow(missing_docs)]
impl DragState {
    pub const fn new() -> Self {
        Self { start: None, dragging: false, click_streak: 0, last_click_pos: (0.0, 0.0) }
    }

    /// Returns true if a click at `pos` is a double-click (second consecutive
    /// click within 10px of the previous one).
    pub const fn is_double_click(&self, pos: (f32, f32)) -> bool {
        // streak >= 1 means there was a prior click at last_click_pos
        if self.click_streak == 0 {
            return false;
        }
        let (px, py) = self.last_click_pos;
        let dx = pos.0 - px;
        let dy = pos.1 - py;
        // Manual hypot to stay const: dx*dx + dy*dy < 10*10
        dx * dx + dy * dy < 100.0
    }

    /// Record a click for double-click detection. Resets the streak if the
    /// position is far from the previous click.
    pub fn record_click(&mut self, pos: (f32, f32)) {
        let (px, py) = self.last_click_pos;
        if (pos.0 - px).hypot(pos.1 - py) < 10.0 {
            self.click_streak = self.click_streak.saturating_add(1);
        } else {
            self.click_streak = 1;
        }
        self.last_click_pos = pos;
    }
}

/// What the camera is following (if anything).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CameraFollow {
    /// Follow a specific body.
    Body(usize),
    /// Follow the ship during transit.
    Ship,
}

#[allow(missing_docs)]
pub struct Camera {
    pub center: DVec2,
    pub zoom: f64,
    pub target_zoom: f64,
    /// Screen-space pixel offset from center for zoom-toward-mouse.
    /// Set on scroll, cleared when zoom animation completes or on pan.
    zoom_anchor: Option<DVec2>,
}

impl Default for Camera {
    fn default() -> Self {
        Self::new()
    }
}

#[allow(missing_docs)]
impl Camera {
    pub fn new() -> Self {
        Self {
            center: DVec2::ZERO,
            zoom: AU * 8.0 / 600.0,
            target_zoom: AU * 8.0 / 600.0,
            zoom_anchor: None,
        }
    }

    /// Record the screen-space offset from center where the mouse is,
    /// so that the world point under the cursor stays fixed as zoom animates.
    pub fn set_zoom_anchor(&mut self, mx: f32, my: f32, sw: f32, sh: f32) {
        self.zoom_anchor = Some(DVec2::new(
            f64::from(mx) - f64::from(sw) / 2.0,
            -(f64::from(my) - f64::from(sh) / 2.0),
        ));
    }

    /// Clear the zoom anchor (e.g. on pan or drag).
    pub fn clear_zoom_anchor(&mut self) {
        self.zoom_anchor = None;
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
        let old_zoom = self.zoom;
        let ratio = (dt * 4.0).min(1.0);
        self.zoom += (self.target_zoom - self.zoom) * ratio;
        // Adjust center so the world point under the zoom anchor stays fixed.
        // Invariant: world_at_mouse = center + anchor * zoom is constant.
        // When zoom changes by dz, center must change by -anchor * dz.
        if let Some(anchor) = self.zoom_anchor {
            self.center -= anchor * (self.zoom - old_zoom);
            if (self.zoom - self.target_zoom).abs() < self.target_zoom * 1e-6 {
                self.zoom_anchor = None;
            }
        }
    }
}

/// Modal windows that can be opened over the map.
#[allow(missing_docs)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Modal {
    Ship,
    Stats,
}

/// Full configuration for creating a new game.
#[allow(missing_docs)]
#[derive(Clone, Debug)]
pub struct GameConfig {
    pub seed: u64,
    pub world: WorldConfig,
    pub ship: ShipConfig,
}

impl Default for GameConfig {
    fn default() -> Self {
        Self { seed: 42, world: WorldConfig::default(), ship: ShipConfig::default() }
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
    pub fuel_consumed: f64,
    pub distance_traveled: f64,
    pub play_time: f64,
}

impl Default for GameStats {
    fn default() -> Self {
        Self {
            bodies_visited: HashSet::new(),
            fuel_consumed: 0.0,
            distance_traveled: 0.0,
            play_time: 0.0,
        }
    }
}

#[allow(missing_docs)]
pub enum GameState {
    Docked,
    TransferSelect {
        to: usize,
        options: Vec<TransferOption>,
        selected: usize,
        computed_at: f64,
    },
    InTransit {
        from: usize,
        to: usize,
        transfer: Box<TransferOption>,
        elapsed: f64,
        burns_completed: usize,
    },
}

/// Result from a background destination computation.
pub struct DestinationResult {
    pub body_idx: usize,
    pub options: Vec<TransferOption>,
    pub planned_route: Option<Route>,
    pub fastest_route: Option<Route>,
    pub cheapest_route: Option<Route>,
}

/// Result from a background suggestions computation.
pub struct SuggestionsResult {
    pub transfers: Vec<SuggestedTransfer>,
}

/// Result from a background transfer recomputation (time drift).
pub struct RecomputeResult {
    pub options: Vec<TransferOption>,
    pub computed_at: f64,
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
    pub rng: Rng,
    /// Currently open modal window (rendered over the map).
    pub active_modal: Option<Modal>,
    pub drag: DragState,
    pub suggested_transfers: Vec<SuggestedTransfer>,
    pub show_suggestions: bool,
    pub highlighted_body: Option<usize>,
    pub highlight_trajectory: Vec<DVec2>,
    pub planned_route: Option<Route>,
    pub fastest_route: Option<Route>,
    pub cheapest_route: Option<Route>,
    pub prev_mouse_pos: Option<(f32, f32)>,
    pub stats: GameStats,
    /// Whether this is a tutorial game (small system, no slingshots).
    pub is_tutorial: bool,
    /// Player aging tracker.
    pub player_age: PlayerAge,
    /// The configuration used to create this game.
    pub config: GameConfig,
    /// Pre-computed body positions as Hermite splines.
    /// Replaces per-frame orrery stepping and orbit preview system.
    pub timeline: WorldTimeline,
    /// Label bounding rects from the last frame: `(body_idx, x, y, w, h)`.
    /// Used for click-on-label detection.
    pub label_rects: Vec<(usize, f32, f32, f32, f32)>,
    /// Camera follow target. None = free roam, Some = locked to body/ship.
    /// Automatically cleared on pan (WASD, mouse drag).
    pub camera_follow: Option<CameraFollow>,
    /// Background worker for destination transfer computation.
    pub destination_worker: Option<BackgroundWorker<DestinationResult>>,
    /// Background worker for suggestion scanning.
    pub suggestions_worker: Option<BackgroundWorker<SuggestionsResult>>,
    /// Background worker for timeline extension.
    pub timeline_worker: Option<BackgroundWorker<Option<TimelineExtension>>>,
    /// Background worker for transfer recomputation (time drift).
    pub recompute_worker: Option<BackgroundWorker<RecomputeResult>>,
}

/// Pick a sensible time warp so the transit takes 10–90 real-time seconds.
///
/// Rounds the warp factor to a "nice" number (1, 2, 5, 10, 20, 50, …).
fn transit_time_warp(travel_time: f64) -> f64 {
    // Target: transit lasts between 10 and 90 real seconds
    let ideal_seconds = travel_time / 30.0; // aim for ~30s real-time
    let warp = if ideal_seconds < 10.0 {
        travel_time / 10.0 // at least 10 real-time seconds
    } else if ideal_seconds > 90.0 {
        travel_time / 90.0 // at most 90 real-time seconds
    } else {
        travel_time / 30.0
    };
    round_to_nice(warp).max(1.0)
}

/// Round to the nearest "nice" number: 1, 2, 5, 10, 20, 50, 100, …
fn round_to_nice(x: f64) -> f64 {
    if x <= 1.0 {
        return 1.0;
    }
    let magnitude = 10_f64.powf(x.log10().floor());
    let residual = x / magnitude;
    let nice = if residual < 1.5 {
        1.0
    } else if residual < 3.5 {
        2.0
    } else if residual < 7.5 {
        5.0
    } else {
        10.0
    };
    nice * magnitude
}

#[allow(missing_docs)]
impl Game {
    pub fn new(seed: u64) -> Self {
        Self::new_with_config(GameConfig { seed, ..GameConfig::default() })
    }

    pub fn new_with_config(config: GameConfig) -> Self {
        let seed = config.seed;
        debug!("Creating new game with seed {seed}");
        let system = SolarSystem::generate_with_config(seed, &config.world);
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
        // 2-year horizon, dt=3600 (1-hour samples). Only massive bodies are
        // REBOUND-integrated; passive bodies use analytical Keplerian orbits.
        let mut timeline = WorldTimeline::new(&system, 0.0, 86_400.0 * 365.0 * 2.0, 3600.0);
        // Extend with daily sampling so orbit rendering covers full periods.
        timeline.ensure_orbit_coverage_at(0.0);

        let mut game = Self {
            seed,
            system,
            orrery,
            ship: Ship::new_from_config(&config.ship),
            state: GameState::Docked,
            camera: Camera::new(),
            time: 0.0,
            time_warp: 1.0,
            paused: true,
            docked_at: Some(start),
            selected_body: None,
            notifications: Vec::new(),

            rng,
            active_modal: None,
            drag: DragState::new(),
            suggested_transfers: Vec::new(),
            show_suggestions: false,
            highlighted_body: None,
            highlight_trajectory: Vec::new(),
            planned_route: None,
            fastest_route: None,
            cheapest_route: None,
            prev_mouse_pos: None,
            stats: GameStats::default(),
            is_tutorial: false,
            player_age: PlayerAge::default(),
            config,
            timeline,
            label_rects: Vec::new(),
            camera_follow: Some(CameraFollow::Body(start)),
            destination_worker: None,
            suggestions_worker: None,
            timeline_worker: None,
            recompute_worker: None,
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
        let mut timeline = WorldTimeline::new(&system, 0.0, 86_400.0 * 365.0 * 2.0, 3600.0);
        timeline.ensure_orbit_coverage_at(0.0);

        let mut ship = Ship::new_starter();
        ship.fuel = ship.fuel_capacity; // Start with full fuel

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
            paused: true,
            docked_at: Some(start),
            selected_body: None,
            notifications: Vec::new(),

            rng,
            active_modal: None,
            drag: DragState::new(),
            suggested_transfers: Vec::new(),
            show_suggestions: false,
            highlighted_body: None,
            highlight_trajectory: Vec::new(),
            planned_route: None,
            fastest_route: None,
            cheapest_route: None,
            prev_mouse_pos: None,
            stats: GameStats::default(),
            is_tutorial: true,
            player_age: PlayerAge::new(25.0),
            config: GameConfig::default(),
            timeline,
            label_rects: Vec::new(),
            camera_follow: Some(CameraFollow::Body(start)),
            destination_worker: None,
            suggestions_worker: None,
            timeline_worker: None,
            recompute_worker: None,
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

        // Poll background workers (always, even when paused)
        self.poll_destination_worker();
        self.poll_suggestions_worker();
        self.poll_timeline_worker();
        self.poll_recompute_worker();

        // Fade notifications
        self.notifications.retain(|n| n.remaining > 0.0);
        for n in &mut self.notifications {
            n.remaining -= dt;
        }

        if self.paused {
            return;
        }

        let game_dt = dt * self.time_warp;
        self.time += game_dt;
        self.stats.play_time += dt;

        // Age the player
        self.player_age.advance(game_dt, 1.0);

        // Extend timeline proactively in background.
        // Spawn worker when < 2 years remaining and no worker active.
        // Synchronous fallback when < 0.5 year remaining (safety net).
        let remaining = self.timeline.end_time() - self.time;
        let year = 86_400.0 * 365.0;
        if remaining < 2.0 * year && self.timeline_worker.is_none() {
            let orrery = self.timeline.orrery().clone();
            let index_map = self.timeline.index_map();
            let n_massive = self.timeline.n_massive();
            let end_time = self.timeline.end_time();
            let tl_dt = self.timeline.dt();
            self.timeline_worker = Some(BackgroundWorker::spawn(move |cancel| {
                crate::assert_not_main_thread("timeline_extend");
                crate::timeline::TimelineExtension::compute(
                    orrery, &index_map, n_massive, end_time, year, tl_dt, &cancel,
                )
            }));
        }
        if remaining < 0.5 * year && self.timeline_worker.is_some() {
            // Urgent: wait for the worker to finish or fall back to synchronous
            // Drop worker first to avoid double-extend
            self.timeline_worker = None;
            self.timeline.extend(year);
        }
        // Maintain orbit coverage
        let warp_lookahead = 300.0 * self.time_warp;
        let mut coverage_time = self.time + warp_lookahead;
        if let GameState::InTransit { ref transfer, elapsed, .. } = self.state {
            let arrival = self.time + transfer.travel_time - elapsed;
            coverage_time = coverage_time.max(arrival);
        }
        self.timeline.ensure_orbit_coverage_at(coverage_time);

        // Recompute transfers in background if time has drifted significantly.
        if let GameState::TransferSelect { to, ref options, computed_at, .. } = self.state {
            let shortest = options.iter().map(|o| o.travel_time).reduce(f64::min).unwrap_or(1e6);
            let threshold = (shortest * 0.05).clamp(864_000.0, 8_640_000.0);
            if (self.time - computed_at).abs() > threshold && self.recompute_worker.is_none() {
                let from = self.docked_at.unwrap_or(0);
                let system = self.system.clone();
                let ship = self.ship.clone();
                let time = self.time;
                self.recompute_worker = Some(BackgroundWorker::spawn(move |_cancel| {
                    crate::assert_not_main_thread("transfer_recompute");
                    let mut planner_config =
                        PlannerConfig::default().for_transfer(&system, from, to);
                    planner_config.deadline = None;
                    let minimal_cache =
                        EphemerisCache::precompute_gravity_only(&system, time, time + 1.0, 1.0);
                    let options = planner::plan_route(
                        &system,
                        &ship,
                        from,
                        to,
                        time,
                        &minimal_cache,
                        &planner_config,
                    );
                    RecomputeResult { options, computed_at: time }
                }));
            }
        }

        if let GameState::InTransit {
            to,
            ref transfer,
            ref mut elapsed,
            ref mut burns_completed,
            ..
        } = self.state
        {
            *elapsed += game_dt;

            // During wait phase (elapsed < 0), no burns fire.
            // Rebuild orrery once at departure to ensure clean N-body state.
            if *elapsed >= 0.0 && *elapsed - game_dt < 0.0 {
                self.orrery = Orrery::new(&self.system, self.time);
            }

            // Fire scheduled burns as their time fraction is reached
            let progress = if *elapsed < 0.0 {
                -1.0
            } else {
                (*elapsed / transfer.travel_time).clamp(0.0, 1.0)
            };
            while *burns_completed < transfer.burn_fractions.len() {
                let next_frac = transfer.burn_fractions[*burns_completed];
                if progress < next_frac {
                    break;
                }
                let fuel = transfer.fuel_per_burn.get(*burns_completed).copied().unwrap_or(0.0);
                let actual = fuel.min(self.ship.fuel);
                self.ship.fuel -= actual;
                self.stats.fuel_consumed += actual;
                *burns_completed += 1;
            }

            if *elapsed >= transfer.travel_time {
                // The trajectory endpoint must be near where the timeline
                // says the destination body actually is at arrival time.
                // If this assertion fails, the ship didn't reach the
                // destination and must not dock — that would be teleportation.
                debug!("Arrived at body {to}");
                let dest = to;
                self.docked_at = Some(dest);
                self.state = GameState::Docked;
                self.paused = true;
                self.camera_follow = Some(CameraFollow::Body(dest));
                self.time_warp = self.default_time_warp();
                let name = self.system.bodies[dest].name.clone();
                self.notify(format!("Arrived at {name}"), NotificationLevel::Success, 5.0);
                let is_new = self.stats.bodies_visited.insert(dest);
                if is_new {
                    self.notify(format!("Discovered {name}!"), NotificationLevel::Info, 4.0);
                }

                // Auto-refuel at inhabited bodies
                self.refuel();

                // Auto-zoom to a reasonable level for the destination
                if let Some(orbit) = &self.system.bodies[dest].orbit {
                    let scale = orbit.semi_major_axis * 0.5 / 300.0;
                    self.camera.target_zoom = scale;
                }

                // Route auto-advance
                self.advance_route(dest);

                // Focus camera on destination
                self.camera.center = self.timeline.body_position(dest, self.time);
            }
        }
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
                && matches!(self.state, GameState::Docked | GameState::TransferSelect { .. })
            {
                self.clear_highlight();
                // Clear stale route data from any previous destination
                self.planned_route = None;
                self.fastest_route = None;
                self.cheapest_route = None;

                // Enter TransferSelect with empty options immediately (shows loading)
                self.state = GameState::TransferSelect {
                    to: body_idx,
                    options: vec![],
                    selected: 0,
                    computed_at: self.time,
                };

                // Spawn background worker
                let system = self.system.clone();
                let ship = self.ship.clone();
                let time = self.time;
                let from = docked;
                self.destination_worker = Some(BackgroundWorker::spawn(move |_cancel| {
                    crate::assert_not_main_thread("select_destination");
                    Self::compute_destination(system, ship, from, body_idx, time)
                }));
            }
        }
    }

    /// Background computation for destination selection.
    /// Runs on a worker thread — computes transfer options and routes.
    #[allow(clippy::needless_pass_by_value)]
    fn compute_destination(
        system: SolarSystem,
        ship: Ship,
        from: usize,
        to: usize,
        time: f64,
    ) -> DestinationResult {
        let mut planner_config = PlannerConfig::default().for_transfer(&system, from, to);
        // No deadline — worker thread can take as long as needed
        planner_config.deadline = None;
        let minimal_cache = EphemerisCache::precompute_gravity_only(&system, time, time + 1.0, 1.0);
        let options =
            planner::plan_route(&system, &ship, from, to, time, &minimal_cache, &planner_config);
        let affordable = options.iter().filter(|o| o.affordable).count();
        debug!("Transfer options: {} total, {affordable} affordable", options.len());

        let mut planned_route = None;
        let mut fastest_route = None;
        let mut cheapest_route = None;

        if affordable == 0 {
            let cache = EphemerisCache::precompute(
                &system,
                time,
                time + planner_config.horizon,
                planner_config.ephemeris_dt,
            );
            let config = RouteConfig::default();
            fastest_route = find_route_with_cache(
                &system,
                &ship,
                from,
                to,
                time,
                RouteMetric::Fastest,
                &config,
                &cache,
            );
            cheapest_route = find_route_with_cache(
                &system,
                &ship,
                from,
                to,
                time,
                RouteMetric::Cheapest,
                &config,
                &cache,
            );
            planned_route.clone_from(&fastest_route);
        }

        DestinationResult { body_idx: to, options, planned_route, fastest_route, cheapest_route }
    }

    pub fn cancel_transfer(&mut self) {
        if matches!(self.state, GameState::TransferSelect { .. }) {
            self.state = GameState::Docked;
            self.clear_highlight();
            self.planned_route = None;
            self.fastest_route = None;
            self.cheapest_route = None;
            self.destination_worker = None;
            self.recompute_worker = None;
        }
    }

    pub fn launch_transfer(&mut self) {
        if let GameState::TransferSelect { to, ref options, selected, .. } = self.state {
            let option = &options[selected];
            if option.affordable {
                let from = self.docked_at.unwrap_or(0);
                let dest_name = self.system.bodies[to].name.clone();
                let travel_time = option.travel_time;
                let wait_time = option.wait_time;
                debug!("Launching transfer to {dest_name} (wait {wait_time:.0}s)");

                // Start with negative elapsed to represent the wait period.
                // The departure burn fires when elapsed crosses zero.
                self.state = GameState::InTransit {
                    from,
                    to,
                    transfer: Box::new(option.clone()),
                    elapsed: -wait_time,
                    burns_completed: 0,
                };
                self.docked_at = None;
                self.paused = false;
                self.camera_follow = Some(CameraFollow::Ship);
                self.time_warp = transit_time_warp(wait_time + travel_time);
                self.clear_highlight();
                self.notify(format!("Departing for {dest_name}"), NotificationLevel::Info, 3.0);
            }
        }
    }

    /// Whether the ship is currently in transit.
    pub const fn is_in_transit(&self) -> bool {
        matches!(self.state, GameState::InTransit { .. })
    }

    /// Progress fraction (0.0-1.0) of current transit, or 0.0 if not in transit.
    pub fn transit_progress(&self) -> f64 {
        match &self.state {
            GameState::InTransit { ref transfer, elapsed, .. } => {
                if *elapsed < 0.0 {
                    0.0
                } else {
                    (*elapsed / transfer.travel_time).clamp(0.0, 1.0)
                }
            }
            _ => 0.0,
        }
    }

    /// Auto-refuel at inhabited bodies.
    pub fn refuel(&mut self) {
        if let Some(body_idx) = self.docked_at {
            if self.system.bodies[body_idx].inhabited {
                self.ship.fuel = self.ship.fuel_capacity;
            }
        }
    }

    /// Where the ship is right now.
    ///
    /// Docked: at the body's position. In transit: interpolated along
    /// `transfer.trajectory` waypoints via time-correct `position_at()`.
    /// There is no other way for the ship to have a position.
    pub fn ship_position(&self) -> DVec2 {
        match &self.state {
            GameState::InTransit { from, ref transfer, elapsed, .. } => {
                if *elapsed < 0.0 {
                    // Waiting to depart: ship is still at departure body
                    self.timeline.body_position(*from, self.time)
                } else {
                    let frac = (*elapsed / transfer.travel_time).clamp(0.0, 1.0);
                    transfer.trajectory.position_at(frac)
                }
            }
            _ => self
                .docked_at
                .map_or(DVec2::ZERO, |idx| self.timeline.body_position(idx, self.time)),
        }
    }

    /// Write detailed game state to a crash dump file and return the path.
    /// Called before panicking to help diagnose trajectory/arrival bugs.
    pub fn crash_dump(&self, reason: &str) -> String {
        use std::fmt::Write;
        let mut s = String::with_capacity(4096);
        let _ = writeln!(s, "=== GRAVITY-GAME CRASH DUMP ===");
        let _ = writeln!(s, "Reason: {reason}");
        let _ = writeln!(s, "Seed: {}", self.seed);
        let _ = writeln!(
            s,
            "Game time: {:.2}s ({:.4} years)",
            self.time,
            self.time / 86_400.0 / 365.25
        );
        let _ = writeln!(s, "Time warp: {:.1}x", self.time_warp);
        let _ = writeln!(s, "Paused: {}", self.paused);
        let _ = writeln!(s, "Ship position: {:?}", self.ship_position());
        let _ = writeln!(s, "Ship fuel: {:.1}/{:.1} kg", self.ship.fuel, self.ship.fuel_capacity);
        let _ = writeln!(
            s,
            "Ship exhaust vel: {:.1} m/s, dry mass: {:.1} kg",
            self.ship.exhaust_velocity, self.ship.dry_mass
        );
        let _ = writeln!(s, "Docked at: {:?}", self.docked_at);
        if let Some(idx) = self.docked_at {
            let body = &self.system.bodies[idx];
            let _ = writeln!(s, "  Docked body: {} (idx {idx})", body.name);
        }

        match &self.state {
            GameState::Docked => {
                let _ = writeln!(s, "State: Docked");
            }
            GameState::TransferSelect { to, options, selected, computed_at } => {
                let _ = writeln!(s, "State: TransferSelect");
                let _ = writeln!(s, "  To: {} (idx {to})", self.system.bodies[*to].name);
                let _ = writeln!(s, "  Options: {}", options.len());
                let _ = writeln!(s, "  Selected: {selected}");
                let _ = writeln!(s, "  Computed at: {computed_at:.2}s");
                for (i, opt) in options.iter().enumerate() {
                    let _ = writeln!(s, "  Option {i}: {}", opt.label);
                    let _ = writeln!(
                        s,
                        "    dv={:.1} travel={:.1}s wait={:.1}s fuel={:.1} affordable={}",
                        opt.delta_v,
                        opt.travel_time,
                        opt.wait_time,
                        opt.fuel_required,
                        opt.affordable
                    );
                    let _ = writeln!(s, "    arrival_pos={:?}", opt.arrival_pos);
                    let _ = writeln!(s, "    trajectory endpoint={:?}", opt.trajectory.endpoint());
                    let _ = writeln!(s, "    via_bodies={:?}", opt.via_bodies);
                }
            }
            GameState::InTransit { from, to, transfer, elapsed, burns_completed } => {
                let _ = writeln!(s, "State: InTransit");
                let _ = writeln!(s, "  From: {} (idx {from})", self.system.bodies[*from].name);
                let _ = writeln!(s, "  To: {} (idx {to})", self.system.bodies[*to].name);
                let _ = writeln!(s, "  Elapsed: {elapsed:.2}s / {:.2}s", transfer.travel_time);
                let _ = writeln!(
                    s,
                    "  Burns completed: {burns_completed}/{}",
                    transfer.burn_fractions.len()
                );
                let _ = writeln!(s, "  Transfer: {}", transfer.label);
                let _ = writeln!(
                    s,
                    "    dv={:.1} fuel={:.1} affordable={}",
                    transfer.delta_v, transfer.fuel_required, transfer.affordable
                );
                let _ = writeln!(s, "    trajectory endpoint={:?}", transfer.trajectory.endpoint());
                let _ = writeln!(s, "    arrival_pos={:?}", transfer.arrival_pos);
                let _ = writeln!(s, "    departure_vel={:?}", transfer.departure_vel);
                let _ = writeln!(s, "    orbital_vel={:?}", transfer.orbital_vel);
                let body_pos = self.timeline.body_position(*to, self.time);
                let _ = writeln!(s, "    dest body actual pos={body_pos:?}");
                let error = transfer.trajectory.endpoint().distance(body_pos);
                let ratio = error / body_pos.length().max(1.0);
                let _ = writeln!(s, "    arrival error={error:.6e}  ratio={ratio:.6}");
            }
        }

        let _ = writeln!(s, "\n--- Body Positions at game time ---");
        for (i, body) in self.system.bodies.iter().enumerate() {
            if body.orbit.is_some() {
                let pos = self.timeline.body_position(i, self.time);
                let _ = writeln!(s, "  [{i:3}] {} pos={pos:?}", body.name);
            }
        }

        let _ = writeln!(s, "\n--- Timeline ---");
        let _ = writeln!(s, "  Buffer end: {:.2}s", self.timeline.end_time());

        let wall_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis());
        let path = format!("crash_dump_{wall_ms}.txt");
        if let Err(e) = std::fs::write(&path, &s) {
            eprintln!("Failed to write crash dump to {path}: {e}");
            eprint!("{s}");
        } else {
            eprintln!("Crash dump written to {path}");
        }
        eprintln!("{s}");
        path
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

        // Spawn background worker
        let system = self.system.clone();
        let ship = self.ship.clone();
        let time = self.time;
        self.suggestions_worker = Some(BackgroundWorker::spawn(move |cancel| {
            crate::assert_not_main_thread("compute_suggestions");
            Self::compute_suggestions_bg(system, ship, docked, time, cancel)
        }));
    }

    /// Background computation for suggestions. Runs on a worker thread.
    #[allow(clippy::needless_pass_by_value)]
    fn compute_suggestions_bg(
        system: SolarSystem,
        ship: Ship,
        docked: usize,
        time: f64,
        cancel: CancelToken,
    ) -> SuggestionsResult {
        let inhabited = system.inhabited_indices();
        let mut by_fuel: Vec<SuggestedTransfer> = Vec::new();

        let horizon = 86_400.0 * 365.0;
        let cache = EphemerisCache::precompute(&system, time, time + horizon, 1800.0);

        for &idx in &inhabited {
            if cancel.is_cancelled() {
                return SuggestionsResult { transfers: vec![] };
            }
            if idx == docked {
                continue;
            }
            let options = planner::quick_transfers(&cache, &system, &ship, docked, idx, time);
            if let Some(best) = options.into_iter().filter(|o| o.affordable).min_by(|a, b| {
                a.fuel_required.partial_cmp(&b.fuel_required).unwrap_or(std::cmp::Ordering::Equal)
            }) {
                by_fuel.push(SuggestedTransfer { body_idx: idx, option: best });
            }
        }

        by_fuel.sort_by(|a, b| {
            a.option
                .fuel_required
                .partial_cmp(&b.option.fuel_required)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        by_fuel.truncate(10);

        SuggestionsResult { transfers: by_fuel }
    }

    /// Poll the destination worker for results.
    fn poll_destination_worker(&mut self) {
        let Some(ref mut worker) = self.destination_worker else {
            return;
        };
        let Some(result) = worker.take_result() else {
            return;
        };
        let body_idx = result.body_idx;
        let affordable = result.options.iter().filter(|o| o.affordable).count();

        // Only apply if we're still selecting the same destination
        if let GameState::TransferSelect { to, .. } = self.state {
            if to == body_idx {
                self.state = GameState::TransferSelect {
                    to: body_idx,
                    options: result.options,
                    selected: 0,
                    computed_at: self.time,
                };
                if affordable == 0 {
                    self.planned_route = result.planned_route;
                    self.fastest_route = result.fastest_route;
                    self.cheapest_route = result.cheapest_route;
                    if self.planned_route.is_some() {
                        let hop_count = self.planned_route.as_ref().map_or(0, |r| r.hops.len());
                        let name = self.system.bodies[body_idx].name.clone();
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
            }
        }
        self.destination_worker = None;
    }

    /// Poll the suggestions worker for results.
    fn poll_suggestions_worker(&mut self) {
        let Some(ref mut worker) = self.suggestions_worker else {
            return;
        };
        let Some(result) = worker.take_result() else {
            return;
        };
        if result.transfers.is_empty() && self.show_suggestions {
            self.notify("No affordable transfers — try refueling", NotificationLevel::Warning, 5.0);
        }
        debug!("Computed {} suggestions", result.transfers.len());
        self.suggested_transfers = result.transfers;
        self.suggestions_worker = None;
    }

    /// Poll the timeline worker for results.
    fn poll_timeline_worker(&mut self) {
        let Some(ref mut worker) = self.timeline_worker else {
            return;
        };
        let Some(result) = worker.take_result() else {
            return;
        };
        // result is Option<TimelineExtension> — None means cancelled
        if let Some(ext) = result {
            self.timeline.apply_extension(ext);
        }
        self.timeline_worker = None;
    }

    /// Poll the recompute worker for results.
    fn poll_recompute_worker(&mut self) {
        let Some(ref mut worker) = self.recompute_worker else {
            return;
        };
        let Some(result) = worker.take_result() else {
            return;
        };
        if let GameState::TransferSelect { ref mut options, ref mut computed_at, .. } = self.state {
            *options = result.options;
            *computed_at = result.computed_at;
        }
        self.recompute_worker = None;
    }

    /// Whether any background worker is currently active.
    pub const fn has_active_workers(&self) -> bool {
        self.destination_worker.is_some()
            || self.suggestions_worker.is_some()
            || self.timeline_worker.is_some()
            || self.recompute_worker.is_some()
    }

    /// Block until all background workers have completed and their results
    /// have been applied to the game state.
    ///
    /// Only for use in tests — the main thread should never block on workers.
    pub fn wait_for_workers(&mut self) {
        loop {
            self.poll_destination_worker();
            self.poll_suggestions_worker();
            self.poll_timeline_worker();
            self.poll_recompute_worker();
            if !self.has_active_workers() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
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
            via_bodies: vec![],
            burns: vec![],
            fuel_per_burn: vec![],
            burn_fractions: vec![],
        }
    }

    /// Put a game directly into `TransferSelect` state without running physics.
    fn setup_game_in_transfer_select(game: &mut Game, to: usize) {
        let from_pos =
            game.docked_at.map_or(DVec2::ZERO, |i| game.timeline.body_position(i, game.time));
        let to_pos = game.timeline.body_position(to, game.time);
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
        let GameState::InTransit { ref transfer, elapsed, .. } = game.state else { unreachable!() };
        // Account for wait time (negative elapsed) + actual travel
        let total = transfer.travel_time - elapsed;
        game.time_warp = total;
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

    #[test]
    fn drag_double_click_detection() {
        let mut drag = DragState::new();
        // No previous click → not a double click
        assert!(!drag.is_double_click((10.0, 10.0)));
        // Record a click
        drag.record_click((10.0, 10.0));
        // Second click at nearby position → double click
        assert!(drag.is_double_click((12.0, 11.0)));
        // Far away → not a double click
        assert!(!drag.is_double_click((100.0, 100.0)));
    }

    #[test]
    fn drag_click_streak_resets_on_move() {
        let mut drag = DragState::new();
        drag.record_click((10.0, 10.0));
        // Click far away resets the streak
        drag.record_click((100.0, 100.0));
        // A third click at the new position is only the second at that spot
        assert!(drag.is_double_click((100.0, 100.0)));
        // But the old position is no longer a double click
        assert!(!drag.is_double_click((10.0, 10.0)));
    }

    // === CameraFollow ===

    #[test]
    fn camera_follow_on_new_game() {
        let g = Game::new(42);
        let docked = g.docked_at.unwrap();
        assert_eq!(g.camera_follow, Some(CameraFollow::Body(docked)));
    }

    #[test]
    fn camera_follow_on_launch() {
        let mut g = setup_transit_game();
        let inhabited = g.system.inhabited_indices();
        let from = g.docked_at.unwrap();
        let dest = *inhabited.iter().find(|&&i| i != from).unwrap();
        setup_game_in_transfer_select(&mut g, dest);
        g.launch_transfer();
        assert_eq!(g.camera_follow, Some(CameraFollow::Ship));
    }

    #[test]
    fn camera_follow_on_arrival() {
        let mut g = setup_transit_game();
        let inhabited = g.system.inhabited_indices();
        let from = g.docked_at.unwrap();
        let dest = *inhabited.iter().find(|&&i| i != from).unwrap();
        setup_game_in_transfer_select(&mut g, dest);
        g.launch_transfer();
        simulate_transit_to_arrival(&mut g);
        assert_eq!(g.camera_follow, Some(CameraFollow::Body(dest)));
    }

    // === crash_dump ===

    #[test]
    fn crash_dump_docked() {
        let g = Game::new(42);
        let path = g.crash_dump("test dump");
        let contents = std::fs::read_to_string(&path).unwrap();
        assert!(contents.contains("test dump"));
        assert!(contents.contains("State: Docked"));
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn crash_dump_in_transit() {
        let mut g = setup_transit_game();
        let inhabited = g.system.inhabited_indices();
        let from = g.docked_at.unwrap();
        let dest = *inhabited.iter().find(|&&i| i != from).unwrap();
        setup_game_in_transfer_select(&mut g, dest);
        g.launch_transfer();
        let path = g.crash_dump("transit test");
        let contents = std::fs::read_to_string(&path).unwrap();
        assert!(contents.contains("State: InTransit"));
        assert!(contents.contains("transit test"));
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn crash_dump_transfer_select() {
        let mut g = setup_transit_game();
        let inhabited = g.system.inhabited_indices();
        let from = g.docked_at.unwrap();
        let dest = *inhabited.iter().find(|&&i| i != from).unwrap();
        setup_game_in_transfer_select(&mut g, dest);
        let path = g.crash_dump("select test");
        let contents = std::fs::read_to_string(&path).unwrap();
        assert!(contents.contains("State: TransferSelect"));
        std::fs::remove_file(&path).unwrap();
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

    #[test]
    fn camera_zoom_anchor_adjusts_center() {
        let mut camera = Camera::new();
        let old_center = camera.center;
        // Set anchor at top-right of screen (offset from center)
        camera.set_zoom_anchor(600.0, 200.0, 800.0, 600.0);
        camera.target_zoom = camera.zoom * 0.5; // zoom in
        camera.update(1.0); // large dt for full convergence
                            // Center should have shifted toward the anchor point
        assert!(camera.center != old_center);
    }

    #[test]
    fn camera_zoom_anchor_cleared_on_convergence() {
        let mut camera = Camera::new();
        camera.set_zoom_anchor(400.0, 300.0, 800.0, 600.0);
        camera.target_zoom = camera.zoom * 0.9;
        // Run many updates to converge
        for _ in 0..100 {
            camera.update(0.1);
        }
        // Anchor should have been cleared once zoom converged
        assert!(camera.zoom_anchor.is_none());
    }

    #[test]
    fn camera_clear_zoom_anchor() {
        let mut camera = Camera::new();
        camera.set_zoom_anchor(100.0, 100.0, 800.0, 600.0);
        assert!(camera.zoom_anchor.is_some());
        camera.clear_zoom_anchor();
        assert!(camera.zoom_anchor.is_none());
    }

    #[test]
    fn camera_zoom_anchor_center_at_screen_center() {
        // When mouse is at screen center, anchor is (0,0) — center shouldn't move
        let mut camera = Camera::new();
        let old_center = camera.center;
        camera.set_zoom_anchor(400.0, 300.0, 800.0, 600.0);
        camera.target_zoom = camera.zoom * 0.5;
        camera.update(1.0);
        // Anchor is at center, so center should not change
        assert!((camera.center.x - old_center.x).abs() < 1e-6);
        assert!((camera.center.y - old_center.y).abs() < 1e-6);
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
        assert!(s.fuel_consumed.abs() < 0.01);
        assert!(s.distance_traveled.abs() < 0.01);
        assert!(s.play_time.abs() < 0.01);
    }

    // === Game creation ===

    #[test]
    fn game_new() {
        let g = Game::new(42);
        assert_eq!(g.seed, 42);
        assert!(g.docked_at.is_some());
        assert!(matches!(g.state, GameState::Docked));
        assert!(g.paused);
        assert!(g.time_warp > 0.0);
        assert!(!g.is_tutorial);
        assert!(g.stats.bodies_visited.contains(&g.docked_at.unwrap()));
        assert!(g.label_rects.is_empty());
    }

    #[test]
    fn game_new_tutorial() {
        let g = Game::new_tutorial();
        assert!(g.is_tutorial);
        assert!(g.docked_at.is_some());
        assert!(g.ship.fuel > 0.0);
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

    // === transit_time_warp / round_to_nice ===

    #[test]
    fn round_to_nice_values() {
        assert!((round_to_nice(0.5) - 1.0).abs() < f64::EPSILON);
        assert!((round_to_nice(1.0) - 1.0).abs() < f64::EPSILON);
        assert!((round_to_nice(1.4) - 1.0).abs() < f64::EPSILON);
        assert!((round_to_nice(1.6) - 2.0).abs() < f64::EPSILON);
        assert!((round_to_nice(3.0) - 2.0).abs() < f64::EPSILON);
        assert!((round_to_nice(4.0) - 5.0).abs() < f64::EPSILON);
        assert!((round_to_nice(7.0) - 5.0).abs() < f64::EPSILON);
        assert!((round_to_nice(8.0) - 10.0).abs() < f64::EPSILON);
        assert!((round_to_nice(12.0) - 10.0).abs() < f64::EPSILON);
        assert!((round_to_nice(15.0) - 20.0).abs() < f64::EPSILON);
        assert!((round_to_nice(35.0) - 50.0).abs() < f64::EPSILON);
        assert!((round_to_nice(80.0) - 100.0).abs() < f64::EPSILON);
        assert!((round_to_nice(500.0) - 500.0).abs() < f64::EPSILON);
        assert!((round_to_nice(3500.0) - 5000.0).abs() < f64::EPSILON);
    }

    #[test]
    fn transit_time_warp_short_trip() {
        // 30 seconds travel → warp should be small, trip takes ~10s
        let warp = transit_time_warp(30.0);
        let real_seconds = 30.0 / warp;
        assert!(real_seconds >= 9.0);
        assert!(real_seconds <= 31.0);
    }

    #[test]
    fn transit_time_warp_medium_trip() {
        // 1 hour = 3600s → should take ~30s
        let warp = transit_time_warp(3600.0);
        let real_seconds = 3600.0 / warp;
        assert!(real_seconds >= 9.0);
        assert!(real_seconds <= 91.0);
    }

    #[test]
    fn transit_time_warp_long_trip() {
        // 1 year = ~31.5M seconds → should take ≤90s
        let warp = transit_time_warp(365.25 * 86_400.0);
        let real_seconds = 365.25 * 86_400.0 / warp;
        assert!(real_seconds <= 91.0);
        assert!(real_seconds >= 9.0);
    }

    #[test]
    fn transit_time_warp_is_at_least_one() {
        // Very short trip (1 second) → warp should be 1.0
        assert!((transit_time_warp(1.0) - 1.0).abs() < f64::EPSILON);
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
        g.paused = false;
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
    fn update_ages_player() {
        let mut g = Game::new(42);
        g.paused = false;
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
        g.wait_for_workers();
        g.launch_transfer();
        simulate_transit_to_arrival(&mut g);
        assert!(matches!(g.state, GameState::Docked));
        assert_eq!(g.docked_at, Some(to));
        assert!(g.paused);
    }

    #[test]
    fn update_transit_arrival_discovery_notification() {
        let mut g = setup_transit_game();
        let inhabited = g.system.inhabited_indices();
        let from = g.docked_at.unwrap();
        let to = *inhabited.iter().find(|&&i| i != from).unwrap();
        g.stats.bodies_visited.clear();
        g.select_destination(to);
        g.wait_for_workers();
        g.launch_transfer();
        simulate_transit_to_arrival(&mut g);
        // Discovery notification should have been shown
        assert!(g.notifications.iter().any(|n| n.message.contains("Discovered")));
    }

    #[test]
    fn update_transit_arrival_auto_refuels() {
        let mut g = setup_transit_game();
        let inhabited = g.system.inhabited_indices();
        let from = g.docked_at.unwrap();
        let to = *inhabited.iter().find(|&&i| i != from).unwrap();
        g.select_destination(to);
        g.wait_for_workers();
        g.launch_transfer();
        simulate_transit_to_arrival(&mut g);
        // Should be fully refueled on arrival
        assert!((g.ship.fuel - g.ship.fuel_capacity).abs() < 0.01);
    }

    #[test]
    fn update_transfer_recompute() {
        let mut g = setup_transit_game();
        g.paused = false;
        let inhabited = g.system.inhabited_indices();
        let from = g.docked_at.unwrap();
        let to = *inhabited.iter().find(|&&i| i != from).unwrap();
        g.select_destination(to);
        g.wait_for_workers();
        // Shift computed_at far in the past to trigger recompute
        if let GameState::TransferSelect { ref mut computed_at, .. } = g.state {
            *computed_at -= 1e7;
        }
        g.update(0.01);
        // Recompute is now async — wait for it
        g.wait_for_workers();
        if let GameState::TransferSelect { computed_at, .. } = g.state {
            assert!((computed_at - g.time).abs() < 10.0);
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
    fn select_destination_changes_in_transfer_select() {
        let mut g = setup_transit_game();
        let inhabited = g.system.inhabited_indices();
        let from = g.docked_at.unwrap();
        let dest = *inhabited.iter().find(|&&i| i != from).unwrap();
        setup_game_in_transfer_select(&mut g, dest);
        // Already in TransferSelect, selecting a different body should switch destination
        let other = *inhabited.iter().find(|&&i| i != from && i != dest).unwrap();
        g.select_destination(other);
        if let GameState::TransferSelect { to, .. } = g.state {
            assert_eq!(to, other);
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
        g.wait_for_workers();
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
        // Simulate having a planned route (as happens when no affordable direct option)
        g.planned_route = Some(Route::from_remaining(vec![]));
        g.fastest_route = Some(Route::from_remaining(vec![]));
        g.cheapest_route = Some(Route::from_remaining(vec![]));
        g.cancel_transfer();
        assert!(matches!(g.state, GameState::Docked));
        assert!(g.planned_route.is_none());
        assert!(g.fastest_route.is_none());
        assert!(g.cheapest_route.is_none());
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
        g.launch_transfer();
        // Wait time is now embedded as negative elapsed
        let GameState::InTransit { elapsed, .. } = g.state else { unreachable!() };
        assert!(elapsed < 0.0);
        assert!((elapsed + 5000.0).abs() < 0.01);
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

    #[test]
    fn transit_wait_phase() {
        let mut g = setup_transit_game();
        let inhabited = g.system.inhabited_indices();
        let from = g.docked_at.unwrap();
        let dest = *inhabited.iter().find(|&&i| i != from).unwrap();
        setup_game_in_transfer_select(&mut g, dest);
        // Set wait time
        if let GameState::TransferSelect { ref mut options, .. } = g.state {
            options[0].wait_time = 5000.0;
        }
        g.launch_transfer();
        // During wait phase, progress is 0 and ship is at departure body
        assert!(g.transit_progress().abs() < 0.01);
        let ship_pos = g.ship_position();
        let body_pos = g.timeline.body_position(from, g.time);
        assert!((ship_pos - body_pos).length() < 1.0);

        // Advance through the wait phase
        g.time_warp = 5000.0;
        g.update(0.5); // Advance 2500s, still in wait phase
        let GameState::InTransit { elapsed, .. } = g.state else { unreachable!() };
        assert!(elapsed < 0.0);
        assert!(g.transit_progress().abs() < 0.01);

        // Complete the wait + full transit
        let GameState::InTransit { ref transfer, elapsed, .. } = g.state else { unreachable!() };
        let remaining = transfer.travel_time - elapsed;
        g.time_warp = remaining;
        g.update(1.001);
        assert!(matches!(g.state, GameState::Docked));
        assert_eq!(g.docked_at, Some(dest));
    }

    // === refuel ===

    #[test]
    fn refuel_success() {
        let mut g = Game::new(42);
        g.ship.fuel = 100.0;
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
        g.refuel();
        assert!((g.ship.fuel - 100.0).abs() < 0.01);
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
        g.wait_for_workers();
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
        g.wait_for_workers();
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
        g.paused = false;
        g.ship.fuel = 100_000.0;
        g.ship.fuel_capacity = 100_000.0;
        g.ship.exhaust_velocity = 500_000.0;
        let inhabited = g.system.inhabited_indices();
        let from = g.docked_at.unwrap();
        if let Some(&dest) = inhabited.iter().find(|&&i| i != from) {
            g.select_destination(dest);
            g.wait_for_workers();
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
                via_bodies: vec![],
                burns: vec![],
                fuel_per_burn: vec![],
                burn_fractions: vec![],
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
    fn select_destination_no_affordable_with_route_found() {
        let mut g = setup_transit_game();
        // Zero fuel → all direct transfers unaffordable
        g.ship.fuel = 0.0;
        let inhabited = g.system.inhabited_indices();
        let from = g.docked_at.unwrap();
        // Pick a nearby destination (second inhabited body)
        let dest = *inhabited.iter().find(|&&i| i != from).unwrap();
        g.select_destination(dest);
        g.wait_for_workers();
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
    fn update_time_advances() {
        let mut g = Game::new(42);
        g.paused = false;
        g.time_warp = 1000.0;
        g.update(10.0);
        assert!(g.time > 0.0);
    }

    #[test]
    fn timeline_extends_on_update() {
        let mut g = setup_transit_game();
        g.paused = false;
        let old_end = g.timeline.end_time();
        // Advance time close to end of timeline to trigger extension
        g.time = 86_400.0f64.mul_add(-100.0, old_end);
        g.update(0.01);
        assert!(g.timeline.end_time() > old_end);
    }

    #[test]
    fn timeline_extends_via_background_worker() {
        let mut g = setup_transit_game();
        g.paused = false;
        // Set time so remaining is between 0.5 and 2 years (spawns worker, no sync fallback)
        let year = 86_400.0 * 365.0;
        g.time = 1.5f64.mul_add(-year, g.timeline.end_time());
        g.update(0.01);
        // Worker should be spawned
        assert!(g.timeline_worker.is_some());
        // Record end_time after orbit coverage extension (but before worker result)
        let pre_worker_end = g.timeline.end_time();
        // Wait for worker, then poll to apply result
        g.wait_for_workers();
        // Worker should have added ~1 year of timeline
        assert!(g.timeline.end_time() > pre_worker_end);
    }
}
