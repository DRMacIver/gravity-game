use glam::DVec2;
use log::debug;

use crate::ephemeris::EphemerisCache;
use crate::orbit::AU;
use crate::planner::{self, PlannerConfig};
use crate::rng::Rng;
use crate::ship::{Ship, ShipConfig};
use crate::timeline::{TimelineExtension, WorldTimeline};
use crate::transfer::TransferOption;
use crate::worker::{BackgroundWorker, CancelToken};
use crate::world::SolarSystem;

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
#[derive(Clone)]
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

/// Full configuration for creating a new game.
#[allow(missing_docs)]
#[derive(Clone, Debug)]
pub struct GameConfig {
    pub seed: u64,
    pub ship: ShipConfig,
}

impl Default for GameConfig {
    fn default() -> Self {
        Self { seed: 42, ship: ShipConfig::default() }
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

#[allow(missing_docs)]
pub enum GameState {
    Docked,
    TransferSelect {
        to: usize,
        options: Vec<TransferOption>,
        selected: usize,
        computed_at: f64,
        /// Current fuel slider position (kg).
        fuel_slider: f64,
        /// Cheapest option's fuel requirement (slider minimum).
        fuel_min: f64,
        /// Ship's total fuel capacity (slider maximum).
        fuel_max: f64,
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

/// Saved state when the navcomputer modal is open.
/// Stores the camera position and follow target so they can be restored on close.
pub struct NavComputerState {
    pub saved_camera: Camera,
    pub saved_follow: Option<CameraFollow>,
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
    pub notifications: Vec<Notification>,
    pub rng: Rng,
    pub drag: DragState,
    pub suggested_transfers: Vec<SuggestedTransfer>,
    pub show_suggestions: bool,
    pub highlighted_body: Option<usize>,
    pub highlight_trajectory: Vec<DVec2>,
    pub prev_mouse_pos: Option<(f32, f32)>,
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
    /// Background worker for fine-grid refinement around the selected transfer.
    pub refine_worker: Option<BackgroundWorker<Vec<TransferOption>>>,
    /// When the fuel slider was last moved (for debounce before refinement).
    pub slider_last_moved: Option<std::time::Instant>,
    /// Navcomputer modal state. `Some` when the modal is open.
    pub navcomputer: Option<NavComputerState>,
    /// Whether the pause menu modal is open.
    pub show_pause_menu: bool,
    /// Preview time for the time slider (nav computer).
    /// When set, body positions are drawn at this time instead of `self.time`.
    pub preview_time: Option<f64>,
    /// Animation timer for correction step reveal in the navcomputer.
    /// Counts up from 0.0 when a new option is selected, used to
    /// progressively reveal Newton-Raphson convergence trajectories.
    pub correction_anim_timer: f64,
    /// The selected option index when the correction animation started.
    /// Reset when the selection changes to restart the animation.
    pub correction_anim_option: usize,
}

/// Pick a sensible time warp using logarithmic scaling.
///
/// - Linear below 1 year: 30 real seconds for 1 year of travel, proportional below.
/// - Logarithmic above 1 year: `30 * (1 + ln(T / T_year))`, continuous gradient at 1 year.
fn transit_time_warp(travel_time: f64) -> f64 {
    const ONE_YEAR: f64 = 365.25 * 86400.0;
    const BASE_SECONDS: f64 = 30.0;

    let real_time = if travel_time <= ONE_YEAR {
        BASE_SECONDS * travel_time / ONE_YEAR
    } else {
        BASE_SECONDS * (1.0 + (travel_time / ONE_YEAR).ln())
    };

    if real_time < 0.5 {
        return 1.0;
    }
    (travel_time / real_time).max(1.0)
}

/// Maximum fuel gap (kg) for the frontier to be considered dense.
/// Below this threshold, no further gap-filling is needed.
/// Set to half the slider granularity (1kg) since smaller gaps aren't visible.
const MAX_FRONTIER_GAP_KG: f64 = 0.5;

/// Returns `true` if the Pareto frontier is dense enough that no further
/// refinement is needed: every adjacent pair of options differs by at most
/// `MAX_FRONTIER_GAP_KG` fuel.
fn frontier_is_dense(options: &[TransferOption]) -> bool {
    if options.len() < 2 {
        return true;
    }
    for i in 0..options.len() - 1 {
        let gap = (options[i + 1].fuel_required - options[i].fuel_required).abs();
        if gap > MAX_FRONTIER_GAP_KG {
            return false;
        }
    }
    true
}

/// Find the index of the largest fuel gap between adjacent Pareto options.
/// Returns `(lo_idx, hi_idx, gap_kg)` or `None` if fewer than 2 options.
fn largest_fuel_gap(options: &[TransferOption]) -> Option<(usize, usize, f64)> {
    if options.len() < 2 {
        return None;
    }
    let mut best_gap = 0.0_f64;
    let mut best_lo = 0;
    for i in 0..options.len() - 1 {
        let gap = (options[i + 1].fuel_required - options[i].fuel_required).abs();
        if gap > best_gap {
            best_gap = gap;
            best_lo = i;
        }
    }
    Some((best_lo, best_lo + 1, best_gap))
}

/// Greedy furthest-point selection of trajectory indices for rendering.
///
/// Always includes `selected` and the extremes. Fills up to `max_count`
/// by repeatedly choosing the option whose arrival time is furthest from
/// any already-chosen point.
pub fn select_trajectory_indices(
    options: &[TransferOption],
    selected: usize,
    max_count: usize,
) -> Vec<usize> {
    let n = options.len();
    if n <= max_count {
        return (0..n).collect();
    }
    let arrival = |i: usize| options[i].travel_time + options[i].wait_time;

    let mut chosen: Vec<usize> = Vec::with_capacity(max_count);
    chosen.push(selected);
    if !chosen.contains(&0) {
        chosen.push(0);
    }
    if !chosen.contains(&(n - 1)) {
        chosen.push(n - 1);
    }

    while chosen.len() < max_count {
        let mut best_idx = None;
        let mut best_min_dist = 0.0_f64;
        for i in 0..n {
            if chosen.contains(&i) {
                continue;
            }
            let t = arrival(i);
            let min_dist =
                chosen.iter().map(|&c| (t - arrival(c)).abs()).fold(f64::INFINITY, f64::min);
            if min_dist > best_min_dist {
                best_min_dist = min_dist;
                best_idx = Some(i);
            }
        }
        let Some(idx) = best_idx else { break };
        chosen.push(idx);
    }
    chosen.sort_unstable();
    chosen
}

#[allow(missing_docs)]
impl Game {
    /// Create a game from a pre-built solar system (used by scenarios).
    pub fn new_scenario(config: GameConfig, system: SolarSystem) -> Self {
        Self::from_system(config, system)
    }

    fn from_system(config: GameConfig, system: SolarSystem) -> Self {
        let seed = config.seed;
        let start = system.first_inhabited().unwrap_or(1);
        let rng = Rng::new(seed.wrapping_add(1000));
        // 2-year horizon, dt=3600 (1-hour samples). Only massive bodies are
        // REBOUND-integrated; passive bodies use analytical Keplerian orbits.
        let mut timeline = WorldTimeline::new(&system, 0.0, 86_400.0 * 365.0 * 2.0, 3600.0);
        // Extend with daily sampling so orbit rendering covers full periods.
        timeline.ensure_orbit_coverage_at(0.0);

        let mut game = Self {
            seed,
            system,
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
            drag: DragState::new(),
            suggested_transfers: Vec::new(),
            show_suggestions: false,
            highlighted_body: None,
            highlight_trajectory: Vec::new(),
            prev_mouse_pos: None,
            config,
            timeline,
            label_rects: Vec::new(),
            camera_follow: Some(CameraFollow::Body(start)),
            destination_worker: None,
            suggestions_worker: None,
            timeline_worker: None,
            recompute_worker: None,
            refine_worker: None,
            slider_last_moved: None,
            navcomputer: None,
            show_pause_menu: false,
            preview_time: None,
            correction_anim_timer: 0.0,
            correction_anim_option: usize::MAX,
        };
        game.time_warp = game.default_time_warp();
        game
    }

    pub fn new_simple() -> Self {
        debug!("Creating simple test game");
        let system = SolarSystem::generate_simple();
        let start = system.first_inhabited().unwrap_or(1);
        let rng = Rng::new(100);
        let mut timeline = WorldTimeline::new(&system, 0.0, 86_400.0 * 365.0 * 2.0, 3600.0);
        timeline.ensure_orbit_coverage_at(0.0);

        let mut ship = Ship::new_starter();
        ship.fuel = ship.fuel_capacity; // Start with full fuel

        // Tighter zoom for the small system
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
            paused: true,
            docked_at: Some(start),
            selected_body: None,
            notifications: Vec::new(),
            rng,
            drag: DragState::new(),
            suggested_transfers: Vec::new(),
            show_suggestions: false,
            highlighted_body: None,
            highlight_trajectory: Vec::new(),
            prev_mouse_pos: None,
            config: GameConfig::default(),
            timeline,
            label_rects: Vec::new(),
            camera_follow: Some(CameraFollow::Body(start)),
            destination_worker: None,
            suggestions_worker: None,
            timeline_worker: None,
            recompute_worker: None,
            refine_worker: None,
            slider_last_moved: None,
            navcomputer: None,
            show_pause_menu: false,
            preview_time: None,
            correction_anim_timer: 0.0,
            correction_anim_option: usize::MAX,
        };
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
        self.poll_refine_worker();
        self.check_proactive_refine();

        // Fade notifications
        self.notifications.retain(|n| n.remaining > 0.0);
        for n in &mut self.notifications {
            n.remaining -= dt;
        }

        // Advance correction step animation (UI animation, runs even when paused)
        if let GameState::TransferSelect { selected, .. } = self.state {
            if selected != self.correction_anim_option {
                self.correction_anim_timer = 0.0;
                self.correction_anim_option = selected;
            }
            self.correction_anim_timer += dt;
        }

        if self.paused {
            return;
        }

        let game_dt = dt * self.time_warp;
        self.time += game_dt;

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
                self.ensure_planner_coverage(from, to);
                let cache = EphemerisCache::from_timeline_data(
                    &self.system,
                    self.timeline.massive_body_data(),
                );
                let system = self.system.clone();
                let ship = self.ship.clone();
                let time = self.time;
                self.recompute_worker = Some(BackgroundWorker::spawn(move |_cancel| {
                    crate::assert_not_main_thread("transfer_recompute");
                    let planner_config = PlannerConfig::default().for_transfer(&system, from, to);
                    let slingshot_cache = cache.clone();
                    let mut options = planner::porkchop_pipeline(
                        &system,
                        &ship,
                        from,
                        to,
                        time,
                        &planner_config,
                        Some(cache),
                    );
                    let slingshot_config = PlannerConfig {
                        deadline: Some(
                            std::time::Instant::now() + std::time::Duration::from_secs(3),
                        ),
                        ..planner_config
                    };
                    let slingshot = planner::plan_route(
                        &system,
                        &ship,
                        from,
                        to,
                        time,
                        Some(slingshot_cache),
                        &slingshot_config,
                    );
                    if !slingshot.is_empty() {
                        Self::merge_options(&mut options, slingshot);
                    }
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
                *burns_completed += 1;
            }

            if *elapsed >= transfer.travel_time {
                // ============================================================
                // CRITICAL INVARIANT: ARRIVAL POSITION CHECK
                // This assertion MUST NEVER be removed. It prevents ships from
                // teleporting to destinations they didn't actually reach.
                // If this assertion fires, the trajectory is broken — fix the
                // trajectory, do NOT remove the check.
                // Guarded by scripts/check-invariants.py (run in `just check`).
                // ============================================================
                // Use the planned arrival time (not self.time which may overshoot
                // by up to one frame).  The trajectory endpoint was computed for
                // exactly this time.
                let overshoot = *elapsed - transfer.travel_time;
                let arrival_time = self.time - overshoot;
                let dest_pos = self.timeline.body_position(to, arrival_time);
                let ship_pos = transfer.trajectory.endpoint();
                let orbit_r = dest_pos.length().max(1.0);
                let error_ratio = ship_pos.distance(dest_pos) / orbit_r;
                assert!(
                    error_ratio < 0.005,
                    "arrival teleport guard: ratio={error_ratio:.6}, overshoot={overshoot:.1}" // DO NOT REMOVE: arrival teleport guard
                );

                debug!("Arrived at body {to}");
                let dest = to;
                self.docked_at = Some(dest);
                self.state = GameState::Docked;
                self.paused = true;
                self.camera_follow = Some(CameraFollow::Body(dest));
                self.time_warp = self.default_time_warp();
                let name = self.system.bodies[dest].name.clone();
                self.notify(format!("Arrived at {name}"), NotificationLevel::Success, 5.0);

                // Auto-refuel at inhabited bodies
                self.refuel();

                // Auto-zoom to a reasonable level for the destination
                if let Some(orbit) = &self.system.bodies[dest].orbit {
                    let scale = orbit.semi_major_axis * 0.5 / 300.0;
                    self.camera.target_zoom = scale;
                }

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

    /// Ensure the timeline covers the planner horizon for a transfer between two bodies.
    fn ensure_planner_coverage(&mut self, from: usize, to: usize) {
        let planner_config = PlannerConfig::default().for_transfer(&self.system, from, to);
        let needed_end = self.time + planner_config.horizon;
        if needed_end > self.timeline.end_time() {
            self.timeline.extend_with_dt(needed_end - self.timeline.end_time(), 3600.0);
        }
    }

    pub fn select_destination(&mut self, body_idx: usize) {
        if let Some(docked) = self.docked_at {
            if body_idx != docked
                && self.system.bodies[body_idx].inhabited
                && matches!(self.state, GameState::Docked | GameState::TransferSelect { .. })
            {
                self.clear_highlight();
                self.refine_worker = None;
                self.slider_last_moved = None;

                // Enter TransferSelect with empty options immediately (shows loading)
                self.state = GameState::TransferSelect {
                    to: body_idx,
                    options: vec![],
                    selected: 0,
                    computed_at: self.time,
                    fuel_slider: 0.0,
                    fuel_min: 0.0,
                    fuel_max: self.ship.fuel,
                };

                // Extend timeline to cover planner horizon, then build cache
                self.ensure_planner_coverage(docked, body_idx);
                let cache = EphemerisCache::from_timeline_data(
                    &self.system,
                    self.timeline.massive_body_data(),
                );

                // Spawn background worker
                let system = self.system.clone();
                let ship = self.ship.clone();
                let time = self.time;
                let from = docked;
                self.destination_worker = Some(BackgroundWorker::spawn(move |_cancel| {
                    crate::assert_not_main_thread("select_destination");
                    Self::compute_destination(system, ship, from, body_idx, time, cache)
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
        cache: EphemerisCache,
    ) -> DestinationResult {
        let planner_config = PlannerConfig::default().for_transfer(&system, from, to);
        let slingshot_cache = cache.clone();
        let mut options = planner::porkchop_pipeline(
            &system,
            &ship,
            from,
            to,
            time,
            &planner_config,
            Some(cache),
        );
        let affordable = options.iter().filter(|o| o.affordable).count();
        debug!("Porkchop options: {} total, {affordable} affordable", options.len());

        // Also compute slingshot/flyby options with a 5-second deadline
        let slingshot_config = PlannerConfig {
            deadline: Some(std::time::Instant::now() + std::time::Duration::from_secs(5)),
            ..planner_config
        };
        let slingshot = planner::plan_route(
            &system,
            &ship,
            from,
            to,
            time,
            Some(slingshot_cache),
            &slingshot_config,
        );
        if !slingshot.is_empty() {
            debug!("Slingshot options: {}", slingshot.len());
            Self::merge_options(&mut options, slingshot);
        }

        DestinationResult { body_idx: to, options }
    }

    /// Open the navcomputer modal. Saves camera state, auto-zooms to show
    /// both the source and destination orbits, then enters `TransferSelect`.
    pub fn open_navcomputer(&mut self, dest: usize, sw: f32, sh: f32) {
        let saved_camera = self.camera.clone();
        let saved_follow = self.camera_follow;
        self.navcomputer = Some(NavComputerState { saved_camera, saved_follow });

        // Auto-zoom: center on star, zoom to fit both orbits
        let star_pos = self.timeline.body_position(0, self.time);
        self.camera.center = star_pos;
        self.camera_follow = None;

        let src_sma = self
            .docked_at
            .and_then(|i| self.system.bodies[i].orbit.as_ref())
            .map_or(AU, |o| o.semi_major_axis);
        let dest_sma = self.system.bodies[dest].orbit.as_ref().map_or(AU, |o| o.semi_major_axis);
        let panel_w = 400.0_f64;
        let usable_w = f64::from(sw) - panel_w;
        let usable_h = f64::from(sh);
        let max_sma = src_sma.max(dest_sma);
        let zoom = max_sma * 2.5 / usable_w.min(usable_h);
        self.camera.zoom = zoom;
        self.camera.target_zoom = zoom;

        self.select_destination(dest);
    }

    /// Close the navcomputer modal. Restores camera state and cancels any
    /// active transfer selection.
    pub fn close_navcomputer(&mut self) {
        if let Some(nc) = self.navcomputer.take() {
            self.camera = nc.saved_camera;
            self.camera_follow = nc.saved_follow;
            self.cancel_transfer();
        }
    }

    pub fn cancel_transfer(&mut self) {
        if matches!(self.state, GameState::TransferSelect { .. }) {
            self.state = GameState::Docked;
            self.clear_highlight();
            self.destination_worker = None;
            self.recompute_worker = None;
            self.refine_worker = None;
            self.slider_last_moved = None;
            self.preview_time = None;
            // Also close the navcomputer modal (restore camera state)
            if let Some(nc) = self.navcomputer.take() {
                self.camera = nc.saved_camera;
                self.camera_follow = nc.saved_follow;
            }
        }
    }

    /// Find the rightmost option with `fuel_required` <= budget (binary search).
    /// Options must be sorted by `fuel_required` ascending.
    pub fn selected_for_budget(options: &[TransferOption], budget: f64) -> usize {
        let idx = options.partition_point(|o| o.fuel_required <= budget);
        idx.saturating_sub(1)
    }

    /// Jump the fuel slider directly to a specific option's fuel value.
    pub fn jump_to_option(&mut self, option_idx: usize) {
        if let GameState::TransferSelect {
            ref options,
            ref mut fuel_slider,
            ref mut selected,
            ..
        } = self.state
        {
            if let Some(opt) = options.get(option_idx) {
                *fuel_slider = opt.fuel_required;
                *selected = option_idx;
                self.slider_last_moved = Some(std::time::Instant::now());
                self.refine_worker = None;
            }
        }
    }

    /// Update the fuel slider and recompute selected option.
    ///
    /// Resets the debounce timer and cancels any in-progress refinement.
    pub fn update_fuel_slider(&mut self, new_val: f64) {
        if let GameState::TransferSelect {
            ref options,
            ref mut fuel_slider,
            fuel_min,
            fuel_max,
            ref mut selected,
            ..
        } = self.state
        {
            // Guard against fuel_min > fuel_max (cheapest option > ship fuel)
            let lo = fuel_min.min(fuel_max);
            let hi = fuel_min.max(fuel_max);
            *fuel_slider = new_val.clamp(lo, hi);
            *selected = Self::selected_for_budget(options, *fuel_slider);

            // Reset debounce timer and cancel any in-progress refinement
            self.slider_last_moved = Some(std::time::Instant::now());
            self.refine_worker = None;
        }
    }

    pub fn launch_transfer(&mut self) {
        if let GameState::TransferSelect { to, ref options, selected, .. } = self.state {
            let option = &options[selected];
            if option.affordable {
                self.navcomputer = None;
                self.preview_time = None;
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
        use std::sync::atomic::{AtomicU64, Ordering};
        static COUNTER: AtomicU64 = AtomicU64::new(0);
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
            GameState::TransferSelect {
                to, options, selected, computed_at, fuel_slider, ..
            } => {
                let _ = writeln!(s, "State: TransferSelect");
                let _ = writeln!(s, "  To: {} (idx {to})", self.system.bodies[*to].name);
                let _ = writeln!(s, "  Options: {}", options.len());
                let _ = writeln!(s, "  Selected: {selected}");
                let _ = writeln!(s, "  Computed at: {computed_at:.2}s");
                let _ = writeln!(s, "  Fuel slider: {fuel_slider:.1}");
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
        let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = format!("crash_dump_{wall_ms}_{seq}.txt");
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
            if worker.is_done() {
                self.destination_worker = None;
            }
            return;
        };
        let body_idx = result.body_idx;

        // Only apply if we're still selecting the same destination
        if let GameState::TransferSelect { to, .. } = self.state {
            if to == body_idx {
                let fuel_min = result.options.first().map_or(0.0, |o| o.fuel_required);
                let fuel_max = self.ship.fuel;
                self.state = GameState::TransferSelect {
                    to: body_idx,
                    options: result.options,
                    selected: 0,
                    computed_at: self.time,
                    fuel_slider: fuel_min,
                    fuel_min,
                    fuel_max,
                };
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
            if worker.is_done() {
                self.suggestions_worker = None;
            }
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
        let result = self.timeline_worker.as_mut().and_then(BackgroundWorker::take_result);
        let Some(result) = result else {
            if self.timeline_worker.as_mut().is_some_and(BackgroundWorker::is_done) {
                self.timeline_worker = None;
            }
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
        if let GameState::TransferSelect {
            ref mut options,
            ref mut computed_at,
            ref mut fuel_slider,
            ref mut fuel_min,
            ref mut selected,
            ..
        } = self.state
        {
            let new_min = result.options.first().map_or(0.0, |o| o.fuel_required);
            *options = result.options;
            *computed_at = result.computed_at;
            *fuel_min = new_min;
            *fuel_slider = new_min;
            *selected = 0;
        }
        self.recompute_worker = None;
    }

    /// Poll the refinement worker for results and merge into current options.
    ///
    /// Defers taking results if the fuel slider was moved within the last 500ms
    /// to prevent the selected option from jumping while the user is dragging.
    fn poll_refine_worker(&mut self) {
        let Some(ref mut worker) = self.refine_worker else {
            return;
        };
        // Defer while slider is being dragged (within 500ms) — don't even
        // take the result so it stays in the channel for next poll.
        if let Some(last_moved) = self.slider_last_moved {
            if last_moved.elapsed() < std::time::Duration::from_millis(500) {
                return;
            }
        }
        let Some(refined) = worker.take_result() else {
            // Worker still running, or finished without result (panic).
            // If done but no result, clear the worker so a new one can start.
            if worker.is_done() {
                self.refine_worker = None;
            }
            return;
        };
        if let GameState::TransferSelect {
            ref mut options,
            ref mut fuel_slider,
            ref mut fuel_min,
            ref mut fuel_max,
            ref mut selected,
            ..
        } = self.state
        {
            // Remember the currently selected option's fuel value before merge.
            // Merge re-indexes the list, so we restore selection by fuel value
            // rather than by index, preventing the slider from jumping.
            let old_fuel = options.get(*selected).map_or(*fuel_slider, |o| o.fuel_required);

            Self::merge_options(options, refined);
            let new_min = options.first().map_or(0.0, |o| o.fuel_required);
            *fuel_min = new_min;
            // fuel_max stays at ship fuel capacity — don't let refinement push it higher
            *fuel_slider = old_fuel.clamp(new_min, *fuel_max);
            *selected = Self::selected_for_budget(options, *fuel_slider);
        }
        self.refine_worker = None;
    }

    /// Two-phase proactive refinement:
    /// Phase 1: Slider debounce — if slider was recently moved and 300ms have elapsed,
    ///          spawn a refinement worker around the selected option (unless the local gap
    ///          is already < 1 hour).
    /// Phase 2: Gap-fill — if no debounce pending and no worker running, find the largest
    ///          gap on the Pareto frontier and spawn a refinement at its midpoint (if > 1 hour).
    fn check_proactive_refine(&mut self) {
        // Phase 1: slider debounce
        if let Some(last_moved) = self.slider_last_moved {
            if last_moved.elapsed() < std::time::Duration::from_millis(300) {
                return;
            }
            if self.refine_worker.is_some() {
                return;
            }
            self.slider_last_moved = None;
            self.spawn_slider_refinement();
            return;
        }

        // Phase 2: frontier-fill (only when idle and in TransferSelect)
        if self.refine_worker.is_some() {
            return;
        }
        self.spawn_frontier_fill();
    }

    /// Spawn a refinement worker around the currently selected option.
    fn spawn_slider_refinement(&mut self) {
        let (from, to, t_dep, t_arr, p_from) =
            if let GameState::TransferSelect { to, ref options, selected, .. } = self.state {
                let Some(opt) = options.get(selected) else {
                    return;
                };
                let from = self.docked_at.unwrap_or(0);
                let t_dep = self.time + opt.wait_time;
                let t_arr = t_dep + opt.travel_time;
                let p_from =
                    self.system.bodies[from].orbit.as_ref().map_or(opt.travel_time, |o| o.period);
                (from, to, t_dep, t_arr, p_from)
            } else {
                return;
            };

        let config = PlannerConfig::for_refinement(t_dep, t_arr, p_from);
        let cache =
            EphemerisCache::from_timeline_data(&self.system, self.timeline.massive_body_data());
        let system = self.system.clone();
        let ship = self.ship.clone();
        let time = self.time;
        self.refine_worker = Some(BackgroundWorker::spawn(move |_cancel| {
            crate::assert_not_main_thread("slider_refine");
            planner::porkchop_pipeline(&system, &ship, from, to, time, &config, Some(cache))
        }));
    }

    /// Fill the largest gap on the Pareto frontier by searching the time range
    /// between the two adjacent options that bound the gap.
    ///
    /// Stops when the frontier is dense (every adjacent pair ≤ `MAX_FRONTIER_GAP_KG` apart)
    /// or there are already 200+ options.
    /// Enforces a 3-second cooldown between fills to avoid constant CPU usage.
    fn spawn_frontier_fill(&mut self) {
        let GameState::TransferSelect { to, ref options, .. } = self.state else {
            return;
        };
        if options.len() >= 200 || options.len() < 2 || frontier_is_dense(options) {
            return;
        }
        let Some((lo, hi, _gap)) = largest_fuel_gap(options) else {
            unreachable!();
        };
        let from = self.docked_at.unwrap_or(0);

        // Compute departure/arrival time ranges from the gap endpoints.
        // The gap in fuel corresponds to a gap in departure/arrival times —
        // search the full range between the two bounding options.
        let opt_lo = &options[lo];
        let opt_hi = &options[hi];
        let t_dep_lo = self.time + opt_lo.wait_time;
        let t_dep_hi = self.time + opt_hi.wait_time;
        let t_arr_lo = t_dep_lo + opt_lo.travel_time;
        let t_arr_hi = t_dep_hi + opt_hi.travel_time;

        // Widen each endpoint by 20% of the range to search slightly beyond
        let dep_range = (t_dep_lo - t_dep_hi).abs();
        let arr_range = (t_arr_lo - t_arr_hi).abs();
        // Enforce minimum padding: 5% of orbital period for departures,
        // 10% of transfer time for arrivals. Without this, adjacent Pareto
        // options with similar departure times produce a near-zero search
        // window that finds nothing.
        let p_from = self.system.bodies[from].orbit.as_ref().map_or(86_400.0 * 365.0, |o| o.period);
        let dep_pad = (dep_range * 0.2).max(p_from * 0.05);
        let min_arr_pad = opt_lo.travel_time.max(opt_hi.travel_time) * 0.1;
        let arr_pad = (arr_range * 0.2).max(min_arr_pad);

        let config = PlannerConfig {
            n_depart: 50,
            n_arrive: 50,
            dep_window: Some((t_dep_lo.min(t_dep_hi) - dep_pad, t_dep_lo.max(t_dep_hi) + dep_pad)),
            arr_window: Some((t_arr_lo.min(t_arr_hi) - arr_pad, t_arr_lo.max(t_arr_hi) + arr_pad)),
            ..PlannerConfig::default()
        };
        let cache =
            EphemerisCache::from_timeline_data(&self.system, self.timeline.massive_body_data());
        let system = self.system.clone();
        let ship = self.ship.clone();
        let time = self.time;
        self.refine_worker = Some(BackgroundWorker::spawn(move |_cancel| {
            crate::assert_not_main_thread("frontier_fill");
            planner::porkchop_pipeline(&system, &ship, from, to, time, &config, Some(cache))
        }));
    }

    /// Merge refined transfer options into existing ones, maintaining Pareto order.
    ///
    /// Combines both lists, sorts by fuel ascending, and retains only
    /// Pareto-optimal points (each successive option must have shorter total time).
    pub fn merge_options(existing: &mut Vec<TransferOption>, refined: Vec<TransferOption>) {
        existing.extend(refined);
        crate::transfer::pareto_filter(existing);
    }

    /// Whether any user-initiated background worker is active.
    /// Used for the "COMPUTING..." loading indicator.
    pub const fn has_pending_computation(&self) -> bool {
        self.destination_worker.is_some() || self.recompute_worker.is_some()
    }

    /// Whether any background worker (including proactive refinement) is active.
    pub const fn has_active_workers(&self) -> bool {
        self.has_pending_computation()
            || self.suggestions_worker.is_some()
            || self.timeline_worker.is_some()
            || self.refine_worker.is_some()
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
            self.poll_refine_worker();
            if !self.has_active_workers() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }

    /// Return the time to use for rendering body positions.
    /// If a preview time is set (time slider active), use that; otherwise use `self.time`.
    pub fn display_time(&self) -> f64 {
        self.preview_time.unwrap_or(self.time)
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

    /// Create a default game from the simple system for unit tests.
    fn test_game() -> Game {
        let system = crate::world::SolarSystem::generate_simple();
        let config = GameConfig::default();
        Game::from_system(config, system)
    }

    /// Small 4-body game with boosted ship stats for transfer tests.
    /// Uses simple system geometry (~0.1s for `select_destination` vs ~6.5s with full system).
    /// The simple system has no gas giants, so `identify_flyby_candidates` returns empty
    /// immediately — slingshot search is exercised but returns no results.
    fn setup_transit_game() -> Game {
        let system = crate::world::SolarSystem::generate_simple();
        let config = GameConfig { seed: 0, ..GameConfig::default() };
        let mut game = Game::from_system(config, system);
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
            correction_steps: vec![],
        }
    }

    /// Put a game directly into `TransferSelect` state without running physics.
    fn setup_game_in_transfer_select(game: &mut Game, to: usize) {
        let from_pos =
            game.docked_at.map_or(DVec2::ZERO, |i| game.timeline.body_position(i, game.time));
        let to_pos = game.timeline.body_position(to, game.time);
        let opt = mock_transfer_option(from_pos, to_pos);
        let fuel_req = opt.fuel_required;
        game.state = GameState::TransferSelect {
            to,
            options: vec![opt],
            selected: 0,
            computed_at: game.time,
            fuel_slider: fuel_req,
            fuel_min: fuel_req,
            fuel_max: game.ship.fuel,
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
        let g = test_game();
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
        let g = test_game();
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

    // === Notification ===

    #[test]
    fn notification_new() {
        let n = Notification::new("hello", NotificationLevel::Warning, 5.0);
        assert_eq!(n.message, "hello");
        assert_eq!(n.level, NotificationLevel::Warning);
        assert!((n.remaining - 5.0).abs() < 0.01);
    }

    // === Game creation ===

    #[test]
    fn game_from_system() {
        let g = test_game();
        assert!(g.docked_at.is_some());
        assert!(matches!(g.state, GameState::Docked));
        assert!(g.paused);
        assert!(g.time_warp > 0.0);
        assert!(g.label_rects.is_empty());
    }

    #[test]
    fn game_new_simple() {
        let g = Game::new_simple();
        assert!(g.docked_at.is_some());
        assert!(g.ship.fuel > 0.0);
    }

    #[test]
    fn game_notify() {
        let mut g = test_game();
        g.notify("msg", NotificationLevel::Info, 3.0);
        assert_eq!(g.notifications.len(), 1);
        assert_eq!(g.notifications[0].message, "msg");
    }

    #[test]
    fn game_default_time_warp() {
        let g = test_game();
        assert!(g.default_time_warp() > 0.0);
    }

    // === transit_time_warp ===

    #[test]
    fn transit_time_warp_very_short() {
        // Very short trip (1 second) → real_time < 0.5 → warp = 1.0
        assert!((transit_time_warp(1.0) - 1.0).abs() < f64::EPSILON);
    }

    #[test]
    fn transit_time_warp_one_year() {
        // 1 year → should take exactly 30 real seconds
        let year = 365.25 * 86_400.0;
        let warp = transit_time_warp(year);
        let real_seconds = year / warp;
        assert!((real_seconds - 30.0).abs() < 0.1);
    }

    #[test]
    fn transit_time_warp_half_year() {
        // Half year → linear, should take 15 real seconds
        let half_year = 365.25 * 86_400.0 / 2.0;
        let warp = transit_time_warp(half_year);
        let real_seconds = half_year / warp;
        assert!((real_seconds - 15.0).abs() < 0.1);
    }

    #[test]
    fn transit_time_warp_multi_year() {
        // 10 years → logarithmic, 30*(1+ln(10)) ≈ 99s
        let ten_years = 365.25 * 86_400.0 * 10.0;
        let warp = transit_time_warp(ten_years);
        let real_seconds = ten_years / warp;
        let expected = 30.0 * (1.0 + 10.0_f64.ln());
        assert!((real_seconds - expected).abs() < 0.5);
    }

    #[test]
    fn transit_time_warp_gradient_continuous() {
        // At exactly 1 year, both formulas should give the same value
        let year = 365.25 * 86_400.0;
        let below = transit_time_warp(year * 0.9999);
        let above = transit_time_warp(year * 1.0001);
        // Warps should be very close (continuous)
        let ratio = above / below;
        assert!((ratio - 1.0).abs() < 0.01);
    }

    #[test]
    fn transit_time_warp_always_at_least_one() {
        assert!(transit_time_warp(0.1) >= 1.0);
        assert!(transit_time_warp(100.0) >= 1.0);
        assert!(transit_time_warp(1e10) >= 1.0);
    }

    // === frontier_is_dense ===

    fn make_options_with_times(times: &[f64]) -> Vec<TransferOption> {
        times
            .iter()
            .enumerate()
            .map(|(i, &t)| TransferOption {
                label: format!("Opt {i}"),
                delta_v: 100.0,
                fuel_required: f64::from(i as u32 + 1) * 50.0,
                travel_time: t,
                wait_time: 0.0,
                affordable: true,
                trajectory: crate::transfer::Trajectory::from_waypoints(
                    vec![DVec2::ZERO, DVec2::new(1e10, 0.0)],
                    t,
                ),
                departure_vel: DVec2::ZERO,
                orbital_vel: DVec2::ZERO,
                arrival_pos: DVec2::new(1e10, 0.0),
                via_bodies: vec![],
                burns: vec![],
                fuel_per_burn: vec![],
                burn_fractions: vec![],
                correction_steps: vec![],
            })
            .collect()
    }

    fn make_options_with_fuels(fuels: &[f64]) -> Vec<TransferOption> {
        fuels
            .iter()
            .enumerate()
            .map(|(i, &f)| TransferOption {
                label: format!("Opt {i}"),
                delta_v: 100.0,
                fuel_required: f,
                travel_time: 86_400.0 * f64::from(10 - i as u32),
                wait_time: 0.0,
                affordable: true,
                trajectory: crate::transfer::Trajectory::from_waypoints(
                    vec![DVec2::ZERO, DVec2::new(1e10, 0.0)],
                    86_400.0,
                ),
                departure_vel: DVec2::ZERO,
                orbital_vel: DVec2::ZERO,
                arrival_pos: DVec2::new(1e10, 0.0),
                via_bodies: vec![],
                burns: vec![],
                fuel_per_burn: vec![],
                burn_fractions: vec![],
                correction_steps: vec![],
            })
            .collect()
    }

    #[test]
    fn frontier_dense_empty() {
        assert!(frontier_is_dense(&[]));
    }

    #[test]
    fn frontier_dense_single() {
        let opts = make_options_with_fuels(&[100.0]);
        assert!(frontier_is_dense(&opts));
    }

    #[test]
    fn frontier_dense_tight() {
        let opts = make_options_with_fuels(&[100.0, 100.5, 101.0]);
        assert!(frontier_is_dense(&opts));
    }

    #[test]
    fn frontier_not_dense() {
        let opts = make_options_with_fuels(&[100.0, 200.0, 300.0]);
        assert!(!frontier_is_dense(&opts));
    }

    #[test]
    fn frontier_dense_boundary() {
        // Gap of exactly 0.5 → dense (≤ MAX_FRONTIER_GAP_KG)
        let opts = make_options_with_fuels(&[100.0, 100.5]);
        assert!(frontier_is_dense(&opts));
    }

    #[test]
    fn frontier_dense_just_over() {
        let opts = make_options_with_fuels(&[100.0, 100.6]);
        assert!(!frontier_is_dense(&opts));
    }

    // === select_trajectory_indices ===

    #[test]
    fn select_trajectory_indices_small() {
        let opts = make_options_with_times(&[1000.0, 2000.0, 3000.0]);
        let indices = select_trajectory_indices(&opts, 1, 10);
        assert_eq!(indices, vec![0, 1, 2]);
    }

    #[test]
    fn select_trajectory_indices_capped() {
        let opts =
            make_options_with_times(&(0..20).map(|i| f64::from(i) * 1000.0).collect::<Vec<_>>());
        let indices = select_trajectory_indices(&opts, 5, 10);
        assert_eq!(indices.len(), 10);
        // Must contain selected, first, and last
        assert!(indices.contains(&5));
        assert!(indices.contains(&0));
        assert!(indices.contains(&19));
    }

    #[test]
    fn select_trajectory_indices_spread() {
        let opts =
            make_options_with_times(&(0..100).map(|i| f64::from(i) * 3600.0).collect::<Vec<_>>());
        let indices = select_trajectory_indices(&opts, 50, 10);
        assert_eq!(indices.len(), 10);
        // Should be roughly evenly spread
        for pair in indices.windows(2) {
            assert!(pair[1] > pair[0]); // sorted
        }
    }

    // === jump_to_option ===

    #[test]
    fn jump_to_option_sets_slider() {
        let mut g = test_game();
        let opts = make_options_with_times(&[1000.0, 5000.0]);
        g.state = GameState::TransferSelect {
            to: 1,
            options: opts,
            selected: 0,
            computed_at: 0.0,
            fuel_slider: 50.0,
            fuel_min: 50.0,
            fuel_max: 100.0,
        };
        g.jump_to_option(1);
        if let GameState::TransferSelect { selected, fuel_slider, .. } = g.state {
            assert_eq!(selected, 1);
            assert!((fuel_slider - 100.0).abs() < 0.01);
        }
    }

    #[test]
    fn jump_to_option_out_of_bounds() {
        let mut g = test_game();
        let opts = make_options_with_times(&[1000.0]);
        g.state = GameState::TransferSelect {
            to: 1,
            options: opts,
            selected: 0,
            computed_at: 0.0,
            fuel_slider: 50.0,
            fuel_min: 50.0,
            fuel_max: 50.0,
        };
        g.jump_to_option(5); // out of bounds, should be no-op
        if let GameState::TransferSelect { selected, .. } = g.state {
            assert_eq!(selected, 0);
        }
    }

    // === fuel_max = ship fuel ===

    #[test]
    fn fuel_max_is_ship_fuel() {
        let mut g = setup_transit_game();
        let inhabited = g.system.inhabited_indices();
        let from = g.docked_at.unwrap();
        let dest = *inhabited.iter().find(|&&i| i != from).unwrap();
        g.select_destination(dest);
        g.wait_for_workers();
        if let GameState::TransferSelect { fuel_max, .. } = g.state {
            assert!((fuel_max - g.ship.fuel).abs() < 0.01);
        }
    }

    #[test]
    fn fuel_max_stays_at_ship_fuel_after_refine() {
        let mut g = test_game();
        g.state = GameState::TransferSelect {
            to: 1,
            options: make_options_with_times(&[1000.0]),
            selected: 0,
            computed_at: 0.0,
            fuel_slider: 50.0,
            fuel_min: 50.0,
            fuel_max: g.ship.fuel,
        };
        // Simulate refinement completing with a higher-fuel option
        g.refine_worker =
            Some(crate::worker::BackgroundWorker::spawn(|_| make_options_with_times(&[500.0])));
        g.wait_for_workers();
        g.poll_refine_worker();
        if let GameState::TransferSelect { fuel_max, .. } = g.state {
            // fuel_max should not have grown beyond ship fuel
            assert!(fuel_max <= g.ship.fuel + 0.01);
        }
    }

    #[test]
    fn poll_destination_worker_clears_after_panic() {
        let mut g = test_game();
        g.state = GameState::TransferSelect {
            to: 1,
            options: vec![],
            selected: 0,
            computed_at: 0.0,
            fuel_slider: 0.0,
            fuel_min: 0.0,
            fuel_max: g.ship.fuel,
        };
        g.destination_worker = Some(crate::worker::BackgroundWorker::spawn(|_| {
            panic!("destination crash");
        }));
        std::thread::sleep(std::time::Duration::from_millis(50));
        g.poll_destination_worker();
        assert!(g.destination_worker.is_none());
    }

    #[test]
    fn poll_suggestions_worker_clears_after_panic() {
        let mut g = test_game();
        g.suggestions_worker = Some(crate::worker::BackgroundWorker::spawn(|_| {
            panic!("suggestions crash");
        }));
        std::thread::sleep(std::time::Duration::from_millis(50));
        g.poll_suggestions_worker();
        assert!(g.suggestions_worker.is_none());
    }

    #[test]
    fn poll_timeline_worker_clears_after_panic() {
        let mut g = test_game();
        g.timeline_worker = Some(crate::worker::BackgroundWorker::spawn(|_| {
            panic!("timeline crash");
        }));
        std::thread::sleep(std::time::Duration::from_millis(50));
        g.poll_timeline_worker();
        assert!(g.timeline_worker.is_none());
    }

    #[test]
    fn poll_refine_worker_clears_after_panic() {
        let mut g = test_game();
        g.state = GameState::TransferSelect {
            to: 1,
            options: make_options_with_times(&[1000.0]),
            selected: 0,
            computed_at: 0.0,
            fuel_slider: 50.0,
            fuel_min: 50.0,
            fuel_max: g.ship.fuel,
        };
        // Spawn a worker that panics
        g.refine_worker = Some(crate::worker::BackgroundWorker::spawn(|_| {
            panic!("worker crashed");
        }));
        std::thread::sleep(std::time::Duration::from_millis(50));
        // poll should detect the disconnected channel and clear the worker
        g.poll_refine_worker();
        assert!(g.refine_worker.is_none());
    }

    #[test]
    fn poll_refine_defers_during_slider_drag() {
        let mut g = setup_transit_game();
        let inhabited = g.system.inhabited_indices();
        let from = g.docked_at.unwrap();
        let dest = *inhabited.iter().find(|&&i| i != from).unwrap();
        setup_game_in_transfer_select(&mut g, dest);
        let initial_options = if let GameState::TransferSelect { ref options, .. } = g.state {
            options.len()
        } else {
            unreachable!();
        };
        let from_pos = g.docked_at.map_or(DVec2::ZERO, |i| g.timeline.body_position(i, g.time));
        let to_pos = g.timeline.body_position(dest, g.time);
        let mut refined = mock_transfer_option(from_pos, to_pos);
        refined.fuel_required = 30.0;
        refined.travel_time = 2000.0;
        g.refine_worker = Some(crate::worker::BackgroundWorker::spawn(move |_| vec![refined]));
        std::thread::sleep(std::time::Duration::from_millis(50));
        // Set slider as recently moved — merge should be deferred
        g.slider_last_moved = Some(std::time::Instant::now());
        g.poll_refine_worker();
        // Worker should still be present (result not taken)
        assert!(g.refine_worker.is_some());
        if let GameState::TransferSelect { ref options, .. } = g.state {
            assert_eq!(options.len(), initial_options);
        }
        // Clear slider_last_moved — next poll should merge
        g.slider_last_moved = None;
        g.poll_refine_worker();
        assert!(g.refine_worker.is_none());
        if let GameState::TransferSelect { ref options, .. } = g.state {
            assert!(options.len() >= initial_options);
        }
    }

    // === frontier_fill / proactive_refine ===

    #[test]
    fn frontier_fill_stops_when_dense() {
        let mut g = test_game();
        // All fuel gaps ≤ 1kg → no frontier fill should run
        let opts = make_options_with_fuels(&[100.0, 100.5, 101.0]);
        g.state = GameState::TransferSelect {
            to: 1,
            options: opts,
            selected: 1,
            computed_at: 0.0,
            fuel_slider: 100.5,
            fuel_min: 100.0,
            fuel_max: 101.0,
        };
        g.check_proactive_refine();
        assert!(g.refine_worker.is_none());
    }

    #[test]
    fn largest_fuel_gap_basic() {
        let opts = make_options_with_fuels(&[50.0, 100.0, 200.0]);
        let (lo, hi, gap) = largest_fuel_gap(&opts).unwrap();
        assert_eq!(lo, 1);
        assert_eq!(hi, 2);
        assert!((gap - 100.0).abs() < 0.01);
    }

    #[test]
    fn largest_fuel_gap_single_option() {
        let opts = make_options_with_fuels(&[100.0]);
        assert!(largest_fuel_gap(&opts).is_none());
    }

    #[test]
    fn largest_fuel_gap_uniform() {
        let opts = make_options_with_fuels(&[10.0, 20.0, 30.0]);
        let (lo, hi, gap) = largest_fuel_gap(&opts).unwrap();
        // All gaps are 10, returns first one
        assert_eq!(lo, 0);
        assert_eq!(hi, 1);
        assert!((gap - 10.0).abs() < 0.01);
    }

    #[test]
    fn frontier_fill_skips_single_option() {
        let mut g = test_game();
        let opts = make_options_with_fuels(&[100.0]);
        g.state = GameState::TransferSelect {
            to: 1,
            options: opts,
            selected: 0,
            computed_at: 0.0,
            fuel_slider: 100.0,
            fuel_min: 100.0,
            fuel_max: 100.0,
        };
        g.check_proactive_refine();
        assert!(g.refine_worker.is_none());
    }

    // === update() ===

    #[test]
    fn update_paused_no_time_advance() {
        let mut g = test_game();
        g.paused = true;
        let t = g.time;
        g.update(1.0);
        assert!((g.time - t).abs() < 0.01);
    }

    #[test]
    fn update_time_advance() {
        let mut g = test_game();
        g.paused = false;
        g.time_warp = 10.0;
        let t = g.time;
        g.update(1.0);
        assert!(g.time > t);
    }

    #[test]
    fn update_notifications_fade() {
        let mut g = test_game();
        g.notify("fade", NotificationLevel::Info, 0.5);
        // First update decrements remaining past 0
        g.update(1.0);
        // Second update retains only positive remaining
        g.update(0.01);
        assert!(g.notifications.is_empty());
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
        let mut g = test_game();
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
        let mut g = test_game();
        g.highlighted_body = Some(3);
        g.set_highlight(None);
        assert!(g.highlighted_body.is_none());
    }

    #[test]
    fn set_highlight_same_body() {
        let mut g = test_game();
        let docked = g.docked_at.unwrap();
        g.set_highlight(Some(docked));
        assert_eq!(g.highlighted_body, Some(docked));
        // No trajectory since we're docked at the same body
        assert!(g.highlight_trajectory.is_empty());
    }

    #[test]
    fn set_highlight_not_docked() {
        let mut g = test_game();
        g.docked_at = None;
        g.set_highlight(Some(5));
        assert_eq!(g.highlighted_body, Some(5));
        assert!(g.highlight_trajectory.is_empty());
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
        let mut g = test_game();
        let docked = g.docked_at.unwrap();
        g.select_destination(docked);
        assert!(matches!(g.state, GameState::Docked));
    }

    #[test]
    fn select_destination_uninhabited() {
        let mut g = test_game();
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
    fn select_destination_no_affordable_still_enters_transfer_select() {
        let mut g = setup_transit_game();
        g.ship.fuel = 0.1;
        g.ship.exhaust_velocity = 100.0;
        let inhabited = g.system.inhabited_indices();
        let from = g.docked_at.unwrap();
        let dest = *inhabited.iter().find(|&&i| i != from).unwrap();
        g.select_destination(dest);
        g.wait_for_workers();
        assert!(matches!(g.state, GameState::TransferSelect { .. }));
    }

    #[test]
    fn select_destination_not_docked_at() {
        let mut g = test_game();
        g.docked_at = None;
        g.select_destination(5);
        assert!(matches!(g.state, GameState::Docked));
    }

    // === cancel_transfer ===

    #[test]
    fn cancel_transfer_in_select() {
        let mut g = Game::new_simple();
        let inhabited = g.system.inhabited_indices();
        let from = g.docked_at.unwrap();
        let dest = *inhabited.iter().find(|&&i| i != from).unwrap();
        setup_game_in_transfer_select(&mut g, dest);
        g.cancel_transfer();
        assert!(matches!(g.state, GameState::Docked));
    }

    #[test]
    fn cancel_transfer_when_docked() {
        let mut g = test_game();
        g.cancel_transfer();
        assert!(matches!(g.state, GameState::Docked));
    }

    #[test]
    fn cancel_transfer_closes_navcomputer() {
        let mut g = setup_transit_game();
        let inhabited = g.system.inhabited_indices();
        let from = g.docked_at.unwrap();
        let dest = *inhabited.iter().find(|&&i| i != from).unwrap();
        let original_zoom = g.camera.zoom;
        let original_follow = g.camera_follow;
        g.open_navcomputer(dest, 1920.0, 1080.0);
        assert!(g.navcomputer.is_some());
        // Direct cancel_transfer (as if CANCEL button clicked inside panel)
        g.cancel_transfer();
        assert!(g.navcomputer.is_none());
        assert!(matches!(g.state, GameState::Docked));
        // Camera should be restored to pre-navcomputer state
        assert!((g.camera.zoom - original_zoom).abs() < f64::EPSILON);
        assert_eq!(g.camera_follow, original_follow);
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
        let g = test_game();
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
        let mut g = test_game();
        g.ship.fuel = 100.0;
        g.refuel();
        assert!((g.ship.fuel - g.ship.fuel_capacity).abs() < 0.01);
    }

    #[test]
    fn refuel_not_docked() {
        let mut g = test_game();
        g.docked_at = None;
        g.ship.fuel = 100.0;
        g.refuel();
        assert!((g.ship.fuel - 100.0).abs() < 0.01);
    }

    #[test]
    fn refuel_not_inhabited() {
        let mut g = test_game();
        let uninhabited = g.system.bodies.iter().position(|b| !b.inhabited).unwrap();
        g.docked_at = Some(uninhabited);
        g.ship.fuel = 100.0;
        g.refuel();
        assert!((g.ship.fuel - 100.0).abs() < 0.01);
    }

    // === ship_position ===

    #[test]
    fn ship_position_docked() {
        let g = test_game();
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
        let mut g = test_game();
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
        let mut g = test_game();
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
        let mut g = Game::new_simple();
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
    fn select_destination_simple_no_slingshots() {
        let mut g = Game::new_simple();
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
    fn update_transfer_recompute_simple() {
        let mut g = Game::new_simple();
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
    fn update_time_advances() {
        let mut g = test_game();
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

    // === Navcomputer ===

    #[test]
    fn camera_clone() {
        let mut c = Camera::new();
        c.center = DVec2::new(1.0, 2.0);
        c.zoom = 42.0;
        c.target_zoom = 99.0;
        let c2 = c.clone();
        assert_eq!(c2.center, c.center);
        assert!((c2.zoom - 42.0).abs() < f64::EPSILON);
        assert!((c2.target_zoom - 99.0).abs() < f64::EPSILON);
    }

    #[test]
    fn open_navcomputer() {
        let mut g = setup_transit_game();
        let inhabited = g.system.inhabited_indices();
        let from = g.docked_at.unwrap();
        let dest = *inhabited.iter().find(|&&i| i != from).unwrap();
        let old_zoom = g.camera.zoom;
        g.open_navcomputer(dest, 1920.0, 1080.0);
        assert!(g.navcomputer.is_some());
        assert!(matches!(g.state, GameState::TransferSelect { .. }));
        // Camera should have been auto-zoomed (different from original)
        assert!((g.camera.zoom - old_zoom).abs() > 1.0);
        assert!(g.camera_follow.is_none());
    }

    #[test]
    fn close_navcomputer_restores_camera() {
        let mut g = setup_transit_game();
        let inhabited = g.system.inhabited_indices();
        let from = g.docked_at.unwrap();
        let dest = *inhabited.iter().find(|&&i| i != from).unwrap();
        let saved_zoom = g.camera.zoom;
        let saved_follow = g.camera_follow;
        g.open_navcomputer(dest, 1920.0, 1080.0);
        g.wait_for_workers();
        g.close_navcomputer();
        assert!(g.navcomputer.is_none());
        assert!(matches!(g.state, GameState::Docked));
        assert!((g.camera.zoom - saved_zoom).abs() < f64::EPSILON);
        assert_eq!(g.camera_follow, saved_follow);
    }

    #[test]
    fn close_navcomputer_noop_when_none() {
        let mut g = test_game();
        assert!(g.navcomputer.is_none());
        g.close_navcomputer(); // should not panic
        assert!(matches!(g.state, GameState::Docked));
    }

    #[test]
    fn launch_from_navcomputer() {
        let mut g = setup_transit_game();
        let inhabited = g.system.inhabited_indices();
        let from = g.docked_at.unwrap();
        let dest = *inhabited.iter().find(|&&i| i != from).unwrap();
        g.open_navcomputer(dest, 1920.0, 1080.0);
        g.wait_for_workers();
        setup_game_in_transfer_select(&mut g, dest);
        // Navcomputer still open
        assert!(g.navcomputer.is_some());
        g.launch_transfer();
        // Navcomputer should be cleared after launch
        assert!(g.navcomputer.is_none());
        assert!(matches!(g.state, GameState::InTransit { .. }));
    }

    #[test]
    fn navcomputer_auto_zoom_centers_star() {
        let mut g = setup_transit_game();
        let inhabited = g.system.inhabited_indices();
        let from = g.docked_at.unwrap();
        let dest = *inhabited.iter().find(|&&i| i != from).unwrap();
        g.open_navcomputer(dest, 1920.0, 1080.0);
        // Camera should be centered on the star (body 0)
        let star_pos = g.timeline.body_position(0, g.time);
        assert!((g.camera.center - star_pos).length() < 1.0);
    }

    #[test]
    fn navcomputer_field_none_on_new_game() {
        let g = test_game();
        assert!(g.navcomputer.is_none());
    }

    #[test]
    fn selected_for_budget_binary_search() {
        let mk = |fuel: f64| -> TransferOption {
            TransferOption {
                label: String::new(),
                delta_v: 100.0,
                fuel_required: fuel,
                travel_time: 1000.0,
                wait_time: 0.0,
                affordable: true,
                trajectory: crate::transfer::Trajectory::from_waypoints(vec![DVec2::ZERO], 1.0),
                departure_vel: DVec2::ZERO,
                orbital_vel: DVec2::ZERO,
                arrival_pos: DVec2::ZERO,
                via_bodies: vec![],
                burns: vec![],
                fuel_per_burn: vec![],
                burn_fractions: vec![],
                correction_steps: vec![],
            }
        };
        let options = vec![mk(100.0), mk(200.0), mk(300.0), mk(400.0)];
        assert_eq!(Game::selected_for_budget(&options, 50.0), 0);
        assert_eq!(Game::selected_for_budget(&options, 100.0), 0);
        assert_eq!(Game::selected_for_budget(&options, 250.0), 1);
        assert_eq!(Game::selected_for_budget(&options, 400.0), 3);
        assert_eq!(Game::selected_for_budget(&options, 999.0), 3);
        assert_eq!(Game::selected_for_budget(&[], 100.0), 0);
    }

    #[test]
    fn update_fuel_slider_clamps_and_selects() {
        let mut g = setup_transit_game();
        let inhabited = g.system.inhabited_indices();
        let from = g.docked_at.unwrap();
        let dest = *inhabited.iter().find(|&&i| i != from).unwrap();
        setup_game_in_transfer_select(&mut g, dest);

        // Slider should start at fuel_min
        if let GameState::TransferSelect { fuel_slider, fuel_min, .. } = g.state {
            assert!((fuel_slider - fuel_min).abs() < 0.01);
        }

        // Update slider above max should clamp
        g.update_fuel_slider(f64::MAX);
        if let GameState::TransferSelect { fuel_slider, fuel_max, .. } = g.state {
            assert!((fuel_slider - fuel_max).abs() < 0.01);
        }

        // Update slider below min should clamp
        g.update_fuel_slider(-1.0);
        if let GameState::TransferSelect { fuel_slider, fuel_min, .. } = g.state {
            assert!((fuel_slider - fuel_min).abs() < 0.01);
        }
    }

    #[test]
    fn update_fuel_slider_noop_when_docked() {
        let mut g = test_game();
        g.update_fuel_slider(100.0); // should not panic
        assert!(matches!(g.state, GameState::Docked));
    }

    // === Refinement debounce/merge ===

    #[test]
    fn refinement_config_has_correct_windows() {
        let t_dep = 100_000.0;
        let t_arr = 300_000.0;
        let p_from = 50_000.0;
        let config = PlannerConfig::for_refinement(t_dep, t_arr, p_from);
        assert_eq!(config.n_depart, 50);
        assert_eq!(config.n_arrive, 50);
        let (dep_min, dep_max) = config.dep_window.unwrap();
        assert!((dep_min - (t_dep - p_from * 0.1)).abs() < 1.0);
        assert!((dep_max - (t_dep + p_from * 0.1)).abs() < 1.0);
        let (arr_min, arr_max) = config.arr_window.unwrap();
        let tof = t_arr - t_dep;
        assert!((arr_min - (t_arr - tof * 0.1)).abs() < 1.0);
        assert!((arr_max - (t_arr + tof * 0.1)).abs() < 1.0);
    }

    #[test]
    fn debounce_resets_on_slider_move() {
        let mut g = setup_transit_game();
        let inhabited = g.system.inhabited_indices();
        let from = g.docked_at.unwrap();
        let dest = *inhabited.iter().find(|&&i| i != from).unwrap();
        setup_game_in_transfer_select(&mut g, dest);
        g.slider_last_moved = Some(std::time::Instant::now());
        g.refine_worker = Some(crate::worker::BackgroundWorker::spawn(|_| vec![]));
        g.update_fuel_slider(50.0);
        assert!(g.refine_worker.is_none());
        assert!(g.slider_last_moved.is_some());
    }

    #[test]
    fn debounce_triggers_refinement() {
        let mut g = setup_transit_game();
        let inhabited = g.system.inhabited_indices();
        let from = g.docked_at.unwrap();
        let dest = *inhabited.iter().find(|&&i| i != from).unwrap();
        // Need options with fuel gaps > 0.5kg so frontier_is_dense returns false
        let opts = make_options_with_times(&[10_000.0, 100_000.0]);
        g.state = GameState::TransferSelect {
            to: dest,
            options: opts,
            selected: 0,
            computed_at: g.time,
            fuel_slider: 50.0,
            fuel_min: 50.0,
            fuel_max: g.ship.fuel,
        };
        // Set last_moved to 350ms ago
        g.slider_last_moved = Some(
            std::time::Instant::now().checked_sub(std::time::Duration::from_millis(350)).unwrap(),
        );
        g.update(0.016);
        assert!(g.refine_worker.is_some());
        assert!(g.slider_last_moved.is_none());
    }

    #[test]
    fn debounce_does_not_trigger_when_docked() {
        let mut g = test_game();
        g.slider_last_moved = Some(
            std::time::Instant::now().checked_sub(std::time::Duration::from_millis(350)).unwrap(),
        );
        g.update(0.016);
        assert!(g.refine_worker.is_none());
        assert!(g.slider_last_moved.is_none());
    }

    #[test]
    fn poll_refine_merges_options() {
        let mut g = setup_transit_game();
        let inhabited = g.system.inhabited_indices();
        let from = g.docked_at.unwrap();
        let dest = *inhabited.iter().find(|&&i| i != from).unwrap();
        setup_game_in_transfer_select(&mut g, dest);
        let from_pos = g.docked_at.map_or(DVec2::ZERO, |i| g.timeline.body_position(i, g.time));
        let to_pos = g.timeline.body_position(dest, g.time);
        // Create a refined option with less fuel
        let mut refined = mock_transfer_option(from_pos, to_pos);
        refined.fuel_required = 30.0;
        refined.travel_time = 2000.0;
        g.refine_worker = Some(crate::worker::BackgroundWorker::spawn(move |_| vec![refined]));
        g.wait_for_workers();
        if let GameState::TransferSelect { ref options, .. } = g.state {
            assert!(options.len() >= 2);
            // Options should be sorted by fuel ascending
            for w in options.windows(2) {
                assert!(w[0].fuel_required <= w[1].fuel_required);
            }
        } else {
            unreachable!()
        }
    }

    #[test]
    fn cancel_transfer_clears_refinement() {
        let mut g = setup_transit_game();
        let inhabited = g.system.inhabited_indices();
        let from = g.docked_at.unwrap();
        let dest = *inhabited.iter().find(|&&i| i != from).unwrap();
        setup_game_in_transfer_select(&mut g, dest);
        g.refine_worker = Some(crate::worker::BackgroundWorker::spawn(|_| vec![]));
        g.slider_last_moved = Some(std::time::Instant::now());
        g.cancel_transfer();
        assert!(g.refine_worker.is_none());
        assert!(g.slider_last_moved.is_none());
    }

    #[test]
    fn merge_options_filters_pareto() {
        let pos1 = DVec2::new(AU, 0.0);
        let pos2 = DVec2::new(-AU, 0.0);
        let mut opt1 = mock_transfer_option(pos1, pos2);
        opt1.fuel_required = 50.0;
        opt1.travel_time = 1000.0;
        opt1.wait_time = 0.0;
        let mut opt2 = mock_transfer_option(pos1, pos2);
        opt2.fuel_required = 80.0;
        opt2.travel_time = 500.0;
        opt2.wait_time = 0.0;
        // opt3 is dominated: more fuel AND more time than opt2
        let mut opt3 = mock_transfer_option(pos1, pos2);
        opt3.fuel_required = 90.0;
        opt3.travel_time = 600.0;
        opt3.wait_time = 0.0;

        let mut existing = vec![opt1];
        Game::merge_options(&mut existing, vec![opt2, opt3]);
        // opt3 should be filtered out (dominated by opt2)
        assert_eq!(existing.len(), 2);
        assert!(existing[0].fuel_required < existing[1].fuel_required);
        // Labels should be re-assigned
        assert_eq!(existing[0].label, "Option 1");
        assert_eq!(existing[1].label, "Option 2");
    }

    #[test]
    fn select_destination_clears_refinement() {
        let mut g = setup_transit_game();
        let inhabited = g.system.inhabited_indices();
        let from = g.docked_at.unwrap();
        let dest = *inhabited.iter().find(|&&i| i != from).unwrap();
        setup_game_in_transfer_select(&mut g, dest);
        g.refine_worker = Some(crate::worker::BackgroundWorker::spawn(|_| vec![]));
        g.slider_last_moved = Some(std::time::Instant::now());
        g.select_destination(dest);
        assert!(g.refine_worker.is_none());
        assert!(g.slider_last_moved.is_none());
    }

    #[test]
    fn has_active_workers_includes_refine() {
        let mut g = test_game();
        assert!(!g.has_active_workers());
        g.refine_worker = Some(crate::worker::BackgroundWorker::spawn(|_| vec![]));
        assert!(g.has_active_workers());
        g.wait_for_workers();
        assert!(!g.has_active_workers());
    }

    #[test]
    fn has_pending_computation_excludes_refine() {
        let mut g = test_game();
        assert!(!g.has_pending_computation());
        // Refine worker does NOT count as pending computation
        g.refine_worker = Some(crate::worker::BackgroundWorker::spawn(|_| vec![]));
        assert!(!g.has_pending_computation());
        assert!(g.has_active_workers());
        g.wait_for_workers();
    }

    #[test]
    fn proactive_refine_skips_when_worker_running() {
        let mut g = setup_transit_game();
        let inhabited = g.system.inhabited_indices();
        let from = g.docked_at.unwrap();
        let dest = *inhabited.iter().find(|&&i| i != from).unwrap();
        setup_game_in_transfer_select(&mut g, dest);
        // Set debounce to expired AND worker already running
        g.slider_last_moved = Some(
            std::time::Instant::now().checked_sub(std::time::Duration::from_millis(350)).unwrap(),
        );
        g.refine_worker = Some(crate::worker::BackgroundWorker::spawn(|_| vec![]));
        g.check_proactive_refine();
        // Worker should still be the original one, slider_last_moved unchanged
        assert!(g.refine_worker.is_some());
        assert!(g.slider_last_moved.is_some());
    }

    #[test]
    fn proactive_refine_clears_on_empty_options() {
        let mut g = setup_transit_game();
        let inhabited = g.system.inhabited_indices();
        let from = g.docked_at.unwrap();
        let dest = *inhabited.iter().find(|&&i| i != from).unwrap();
        // TransferSelect with empty options
        g.state = GameState::TransferSelect {
            to: dest,
            options: vec![],
            selected: 0,
            computed_at: g.time,
            fuel_slider: 0.0,
            fuel_min: 0.0,
            fuel_max: g.ship.fuel,
        };
        g.slider_last_moved = Some(
            std::time::Instant::now().checked_sub(std::time::Duration::from_millis(350)).unwrap(),
        );
        g.check_proactive_refine();
        assert!(g.slider_last_moved.is_none());
        assert!(g.refine_worker.is_none());
    }

    #[test]
    fn display_time_uses_preview_when_set() {
        let mut g = Game::new_simple();
        assert!((g.display_time() - g.time).abs() < 1e-10);
        g.preview_time = Some(999_999.0);
        assert!((g.display_time() - 999_999.0).abs() < 1e-10);
        g.preview_time = None;
        assert!((g.display_time() - g.time).abs() < 1e-10);
    }

    #[test]
    fn cancel_transfer_clears_preview_time() {
        let mut g = Game::new_simple();
        let inhabited = g.system.inhabited_indices();
        let to = *inhabited.iter().find(|&&i| g.docked_at != Some(i)).unwrap();
        setup_game_in_transfer_select(&mut g, to);
        g.preview_time = Some(123_456.0);
        g.cancel_transfer();
        assert!(g.preview_time.is_none());
    }

    #[test]
    fn launch_transfer_clears_preview_time() {
        let mut g = Game::new_simple();
        let inhabited = g.system.inhabited_indices();
        let to = *inhabited.iter().find(|&&i| g.docked_at != Some(i)).unwrap();
        setup_game_in_transfer_select(&mut g, to);
        g.preview_time = Some(123_456.0);
        g.launch_transfer();
        assert!(g.preview_time.is_none());
    }

    #[test]
    fn select_destination_extends_timeline_for_planner() {
        // Create a game with a very short timeline (30 days) to force extension
        let system = crate::world::SolarSystem::generate_simple();
        let config = GameConfig { seed: 0, ..GameConfig::default() };
        let seed = config.seed;
        let start = system.first_inhabited().unwrap_or(1);
        let rng = crate::rng::Rng::new(seed.wrapping_add(1000));
        let timeline = crate::timeline::WorldTimeline::new(&system, 0.0, 86_400.0 * 30.0, 3600.0);
        let short_end = timeline.end_time();

        let mut game = Game {
            seed,
            system,
            ship: crate::ship::Ship::new_from_config(&config.ship),
            state: GameState::Docked,
            camera: Camera::new(),
            time: 0.0,
            time_warp: 1.0,
            paused: true,
            docked_at: Some(start),
            selected_body: None,
            notifications: Vec::new(),
            rng,
            drag: DragState::new(),
            suggested_transfers: Vec::new(),
            show_suggestions: false,
            highlighted_body: None,
            highlight_trajectory: Vec::new(),
            prev_mouse_pos: None,
            config,
            timeline,
            label_rects: Vec::new(),
            camera_follow: Some(CameraFollow::Body(start)),
            destination_worker: None,
            suggestions_worker: None,
            timeline_worker: None,
            recompute_worker: None,
            refine_worker: None,
            slider_last_moved: None,
            navcomputer: None,
            show_pause_menu: false,
            preview_time: None,
            correction_anim_timer: 0.0,
            correction_anim_option: usize::MAX,
        };
        game.ship.fuel = 100_000.0;
        game.ship.fuel_capacity = 100_000.0;
        game.ship.exhaust_velocity = 500_000.0;

        let inhabited = game.system.inhabited_indices();
        let from = game.docked_at.unwrap();
        let dest = *inhabited.iter().find(|&&i| i != from).unwrap();

        // Timeline should extend to cover planner horizon
        game.select_destination(dest);
        assert!(game.timeline.end_time() > short_end);
        assert!(matches!(game.state, GameState::TransferSelect { .. }));
    }

    #[test]
    fn ensure_planner_coverage_extends_short_timeline() {
        let system = crate::world::SolarSystem::generate_simple();
        let config = GameConfig { seed: 0, ..GameConfig::default() };
        let mut g = Game::from_system(config, system);
        // Replace timeline with a short 30-day one (no orbit coverage extension)
        g.timeline = crate::timeline::WorldTimeline::new(&g.system, 0.0, 86_400.0 * 30.0, 3600.0);
        let short_end = g.timeline.end_time();
        let from = g.docked_at.unwrap();
        let to = *g.system.inhabited_indices().iter().find(|&&i| i != from).unwrap();
        g.ensure_planner_coverage(from, to);
        // Planner horizon (≥2 years) exceeds 30-day timeline → extended
        assert!(g.timeline.end_time() > short_end);
    }
}
