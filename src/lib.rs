//! `gravity_game` - A space trading game with realistic orbital mechanics.
//!
//! Features a procedurally generated solar system with hundreds of inhabited
//! bodies, Keplerian orbital mechanics, rocket-equation based travel, and
//! a resource trading economy.

// Game logic modules are consumed via the feature-gated `run()` entry point and tests.
// Items used only in tests or reserved for future use appear as dead code.
#![allow(dead_code)]
// test_support re-exports pub items from private modules — suppress missing_docs.
#![allow(missing_docs)]

mod economy;
mod ephemeris;
mod game;
mod hermite;
#[cfg(feature = "gui")]
mod input_state;
mod orbit;
mod orrery;
mod pareto;
mod planner;
mod planner_types;
mod rebound_ffi;
#[cfg(feature = "gui")]
mod render;
mod rng;
mod route;
mod scenario;
/// Externalized scenario parameters and optimizer.
pub mod scenario_data;
mod ship;
mod timeline;
mod transfer;
mod worker;
mod world;

/// Library version.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Main thread ID, set once at startup.
static MAIN_THREAD_ID: std::sync::OnceLock<std::thread::ThreadId> = std::sync::OnceLock::new();

/// Register the calling thread as the main (UI) thread.
/// Must be called once from `run()`.
fn register_main_thread() {
    MAIN_THREAD_ID.set(std::thread::current().id()).ok();
}

/// Panics (debug-only) if called from the main thread.
/// Used to guard expensive operations that should run on background workers.
fn assert_not_main_thread(op: &str) {
    debug_assert!(
        !MAIN_THREAD_ID.get().is_some_and(|&id| id == std::thread::current().id()),
        "expensive operation `{op}` called on main thread"
    );
}

/// Application screen state for the main game loop.
#[cfg(feature = "gui")]
#[allow(missing_docs)]
pub enum AppScreen {
    MainMenu,
    NewGameConfig(Box<game::NewGameSettings>),
    ScenarioList,
    Playing(Box<game::Game>),
}

/// Process one frame of the application, advancing state based on input.
///
/// Returns `true` if the application should exit (Quit selected).
#[cfg(feature = "gui")]
#[allow(missing_docs)]
pub fn step_app(screen: &mut AppScreen, input: &input_state::InputState) -> bool {
    use macroquad::prelude::*;

    use render::{
        draw_main_menu, draw_new_game_config, draw_scenario_list, run_game_frame, FrameResult,
        MenuChoice, NewGameConfigResult, ScenarioListResult,
    };

    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));

    match screen {
        AppScreen::MainMenu => {
            let choice = draw_main_menu(input);
            match choice {
                MenuChoice::NewGame => {
                    *screen = AppScreen::NewGameConfig(Box::default());
                }
                MenuChoice::Scenarios => {
                    *screen = AppScreen::ScenarioList;
                }
                MenuChoice::Quit => {
                    return true;
                }
                MenuChoice::None => {}
            }
        }
        AppScreen::NewGameConfig(ref mut settings) => match draw_new_game_config(settings, input) {
            NewGameConfigResult::Start(config) => {
                *screen = AppScreen::Playing(Box::new(game::Game::new_with_config(config)));
            }
            NewGameConfigResult::Back => {
                *screen = AppScreen::MainMenu;
            }
            NewGameConfigResult::None => {}
        },
        AppScreen::ScenarioList => match draw_scenario_list(input) {
            ScenarioListResult::Launch(idx) => {
                let all = scenario::scenarios();
                if idx < all.len() {
                    *screen = AppScreen::Playing(Box::new((all[idx].build)()));
                }
            }
            ScenarioListResult::Back => {
                *screen = AppScreen::MainMenu;
            }
            ScenarioListResult::None => {}
        },
        AppScreen::Playing(ref mut game) => {
            let result = run_game_frame(game, input);
            match result {
                FrameResult::BackToMenu => {
                    *screen = AppScreen::MainMenu;
                }
                FrameResult::Continue => {}
            }
        }
    }
    false
}

/// Run the game with the graphical interface.
///
/// This launches the main menu and game loop with full rendering.
/// Requires the `gui` feature to be enabled.
#[cfg(feature = "gui")]
pub async fn run() {
    use macroquad::prelude::*;

    env_logger::init();
    register_main_thread();
    render::init_font();
    let mut screen = AppScreen::MainMenu;
    let max_frames: u64 =
        std::env::var("GRAVITY_GAME_MAX_FRAMES").ok().and_then(|s| s.parse().ok()).unwrap_or(0);
    let mut frame_count: u64 = 0;

    loop {
        let input = input_state::InputState::capture();
        frame_count += 1;
        if step_app(&mut screen, &input) || (max_frames > 0 && frame_count >= max_frames) {
            break;
        }
        next_frame().await;
    }
}

/// Return the macroquad window configuration.
#[cfg(feature = "gui")]
pub fn window_conf() -> macroquad::prelude::Conf {
    macroquad::prelude::Conf {
        window_title: "Gravity Game".to_string(),
        fullscreen: true,
        ..Default::default()
    }
}

/// Re-exports for integration tests in the `tests/` directory.
#[doc(hidden)]
pub mod test_support {
    // --- orbit ---
    pub use crate::orbit::{
        eccentric_to_true, orbital_speed, propagate_kepler, solve_kepler, sphere_of_influence,
        stumpff_c, stumpff_s, OrbitalElements, AU, G,
    };

    // --- transfer ---
    pub use crate::transfer::{
        correct_departure_for_nbody, departure_velocity, escape_delta_v, find_min_energy_time,
        integrate_endpoint, integrate_velocity, newton_lambert, prograde_direction,
        simulate_endpoint_nbody, simulate_transfer, simulate_with_orrery, solve_lambert,
        solve_lambert_fast, solve_lambert_full, star_orbiting_ancestor, BurnMarker, Trajectory,
        TransferOption, MAX_SAMPLE_DT, NUM_SAMPLES,
    };

    // --- orrery ---
    pub use crate::orrery::{is_significant, Orrery};

    // --- world ---
    pub use crate::world::{
        generate_name, generate_planet_name, pick_str, roman, scale_count, unique_name,
        unique_planet_name, Body, BodyType, SolarSystem, WorldConfig, PLANET_PREFIXES,
        PLANET_SUFFIXES, SYLLABLES,
    };

    // --- game ---
    pub use crate::game::{
        Camera, CameraFollow, DragState, Game, GameConfig, GameState, Modal, NewGameSettings,
        NotificationLevel, SuggestedTransfer,
    };

    // --- economy ---
    pub use crate::economy::{SettlementType, ALL_SETTLEMENTS};

    // --- ship ---
    pub use crate::ship::{engine_ve, fuel_capacity, max_thrust, nav_options, Ship, ShipConfig};

    // --- route ---
    pub use crate::route::{
        find_route, find_route_with_cache, find_route_with_config, heuristic, nearest_neighbors,
        try_direct, Route, RouteConfig, RouteHop, RouteMetric,
    };

    // --- planner ---
    pub use crate::ephemeris::EphemerisCache;
    pub use crate::planner::{
        plan_route as planner_plan_route, quick_transfers as planner_quick_transfers, PlannerConfig,
    };

    // --- rng ---
    pub use crate::rng::Rng;

    // --- rebound_ffi ---
    pub use crate::rebound_ffi::RebSimulation;

    // --- scenario ---
    pub use crate::scenario::{
        build_grand_tour_scenario, build_jovian_moons_scenario, build_slingshot_scenario,
        build_triple_giants_scenario, scenarios, Scenario,
    };

    // --- scenario_data ---
    pub use crate::scenario_data::{
        build_system_from_params, inspect_scenario, load_slingshot_params, optimize_scenario,
        optimize_scenario_with_progress, registered_scenarios, BodySummary, ConstraintStatus,
        HopCost, ScenarioParams, ScenarioReport, ScoreResult,
    };

    // --- timeline ---
    pub use crate::timeline::{TimelineExtension, WorldTimeline};

    // --- worker ---
    pub use crate::worker::{BackgroundWorker, CancelToken};
}

/// Re-exports for the screenshot integration test binary.
#[cfg(feature = "gui")]
#[doc(hidden)]
#[allow(missing_docs)]
pub mod test_harness {
    pub use crate::economy::SettlementType;
    pub use crate::ephemeris::EphemerisCache;
    pub use crate::game::{
        Camera, CameraFollow, DestinationResult, DragState, Game, GameConfig, GameState, Modal,
        NewGameSettings, NotificationLevel, SuggestedTransfer,
    };
    pub use crate::input_state::InputState;
    pub use crate::orbit::AU;
    pub use crate::orrery::Orrery;
    pub use crate::planner::{plan_route, PlannerConfig};
    pub use crate::render::{
        drain_text_rects, draw_arrowhead, draw_main_menu, draw_new_game_config, draw_scenario_list,
        gravity_color, init_font, menu_button, run_game_frame, set_collect_text_rects, text_width,
        wrap_text, FrameResult, MenuChoice, NewGameConfigResult, ScenarioListResult,
    };
    pub use crate::route::{Route, RouteHop};
    pub use crate::scenario::{
        build_grand_tour_scenario, build_jovian_moons_scenario, build_slingshot_scenario,
        build_triple_giants_scenario, scenarios, Scenario,
    };
    pub use crate::ship::ShipConfig;
    pub use crate::timeline::WorldTimeline;
    pub use crate::transfer::{BurnMarker, Trajectory, TransferOption};
    pub use crate::worker::BackgroundWorker;
    pub use crate::world::{BodyType, SolarSystem, WorldConfig};
    pub use crate::{step_app, window_conf, AppScreen};
}
