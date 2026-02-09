//! `gravity_game` - A space trading game with realistic orbital mechanics.
//!
//! Features a procedurally generated solar system with hundreds of inhabited
//! bodies, Keplerian orbital mechanics, rocket-equation based travel, and
//! a resource trading economy.

// Game logic modules are consumed via the feature-gated `run()` entry point and tests.
// Items used only in tests or reserved for future use appear as dead code.
#![allow(dead_code)]

mod agent;
mod anomaly;
mod black_market;
mod contract;
mod crew;
mod economy;
mod events;
mod faction;
mod game;
#[cfg(feature = "gui")]
mod input_state;
mod insurance;
mod news;
mod orbit;
#[cfg(feature = "gui")]
mod render;
mod rng;
mod route;
mod save;
mod scenario;
mod ship;
mod tech;
mod transfer;
mod tutorial;
mod world;

/// Library version.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Application screen state for the main game loop.
#[cfg(feature = "gui")]
#[allow(missing_docs)]
pub enum AppScreen {
    MainMenu,
    NewGameConfig(game::NewGameSettings),
    Playing(game::Game),
    Tutorial(game::Game, tutorial::TutorialState),
    ScenarioBrowser { campaign: scenario::CampaignState, scroll: f32 },
}

/// Process one frame of the application, advancing state based on input.
///
/// Returns `true` if the application should exit (Quit selected).
#[cfg(feature = "gui")]
#[allow(missing_docs)]
pub fn step_app(
    screen: &mut AppScreen,
    input: &input_state::InputState,
    save_path: &std::path::Path,
) -> bool {
    use macroquad::prelude::*;

    use game::{Modal, NotificationLevel};
    use render::{
        draw_main_menu, draw_new_game_config, draw_scenario_browser, run_game_frame,
        run_tutorial_frame, FrameResult, MenuChoice, NewGameConfigResult, ScenarioBrowserResult,
    };

    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));

    match screen {
        AppScreen::MainMenu => {
            let has_save = save::save_exists(save_path);
            let choice = draw_main_menu(has_save, input);
            match choice {
                MenuChoice::NewGame => {
                    *screen = AppScreen::NewGameConfig(game::NewGameSettings::default());
                }
                MenuChoice::Continue => {
                    if has_save {
                        match save::load_game(save_path) {
                            Ok(game) => *screen = AppScreen::Playing(game),
                            Err(e) => {
                                draw_text(
                                    &format!("Load failed: {e}"),
                                    screen_width() / 2.0 - 100.0,
                                    screen_height() / 2.0 + 140.0,
                                    20.0,
                                    Color::new(1.0, 0.2, 0.2, 1.0),
                                );
                            }
                        }
                    }
                }
                MenuChoice::Tutorial => {
                    let game = game::Game::new_tutorial();
                    let tut = tutorial::TutorialState::new(game.camera.center);
                    *screen = AppScreen::Tutorial(game, tut);
                }
                MenuChoice::Scenarios => {
                    *screen = AppScreen::ScenarioBrowser {
                        campaign: scenario::CampaignState::new(),
                        scroll: 0.0,
                    };
                }
                MenuChoice::Quit => {
                    return true;
                }
                MenuChoice::None => {}
            }
        }
        AppScreen::NewGameConfig(ref mut settings) => match draw_new_game_config(settings, input) {
            NewGameConfigResult::Start(config) => {
                *screen = AppScreen::Playing(game::Game::new_sandbox(&config));
            }
            NewGameConfigResult::Back => {
                *screen = AppScreen::MainMenu;
            }
            NewGameConfigResult::None => {}
        },
        AppScreen::Playing(ref mut game) => {
            let result = run_game_frame(game, input);
            let ctrl =
                input.is_key_down(KeyCode::LeftControl) || input.is_key_down(KeyCode::RightControl);
            if (ctrl && input.is_key_pressed(KeyCode::S)) || input.is_key_pressed(KeyCode::F5) {
                let _ = save::save_game(game, save_path);
                game.notify("Game saved", NotificationLevel::Info, 3.0);
            }
            match result {
                FrameResult::SaveAndMenu => {
                    if let AppScreen::Playing(ref mut g) = screen {
                        let _ = save::save_game(g, save_path);
                    }
                    *screen = AppScreen::MainMenu;
                }
                FrameResult::Continue => {}
            }
        }
        AppScreen::Tutorial(ref mut game, ref mut tut) => {
            let exit = run_tutorial_frame(game, tut, input);
            if exit {
                *screen = AppScreen::MainMenu;
            }
        }
        AppScreen::ScenarioBrowser { ref campaign, ref mut scroll } => {
            match draw_scenario_browser(campaign, scroll, input) {
                ScenarioBrowserResult::Selected(scen) => {
                    let seed = macroquad::miniquad::date::now() as u64;
                    let mut game = game::Game::new_from_scenario(&scen, seed);
                    game.active_modal = Some(Modal::ScenarioBriefing);
                    *screen = AppScreen::Playing(game);
                }
                ScenarioBrowserResult::Back => {
                    *screen = AppScreen::MainMenu;
                }
                ScenarioBrowserResult::None => {}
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
    let save_path = save::default_save_path();
    let mut screen = AppScreen::MainMenu;
    let max_frames: u64 =
        std::env::var("GRAVITY_GAME_MAX_FRAMES").ok().and_then(|s| s.parse().ok()).unwrap_or(0);
    let mut frame_count: u64 = 0;

    loop {
        let input = input_state::InputState::capture();
        frame_count += 1;
        if step_app(&mut screen, &input, &save_path)
            || (max_frames > 0 && frame_count >= max_frames)
        {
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

/// Public playtest API for AI agent-driven scenario testing.
#[allow(missing_docs)]
pub mod playtest {
    pub use crate::agent::{run_scenario, EndReason, PlaytestResult};
}

/// Re-exports for the screenshot integration test binary.
#[cfg(feature = "gui")]
#[doc(hidden)]
#[allow(missing_docs)]
pub mod test_harness {
    pub use crate::anomaly::{Anomaly, AnomalyTracker, AnomalyType};
    pub use crate::black_market::{BlackMarket, BlackMarketEntry, Contraband, ContrabandInventory};
    pub use crate::contract::{Contract, ContractBoard, ContractType};
    pub use crate::crew::{Crew, CrewMember, CrewRole};
    pub use crate::economy::{Market, ProcessingRecipe, Resource, SettlementType};
    pub use crate::events::{Event, EventType, Mission};
    pub use crate::faction::{Faction, FactionReputation};
    pub use crate::game::{
        Camera, DragState, Game, GameState, Modal, NewGameSettings, NotificationLevel,
        PendingTrade, PlayerAge, SuggestedTransfer, UiPanel,
    };
    pub use crate::input_state::InputState;
    pub use crate::insurance::{InsurancePolicy, InsurancePortfolio, InsuranceType};
    pub use crate::news::{NewsEffect, NewsItem};
    pub use crate::render::{
        draw_arrowhead, draw_main_menu, draw_new_game_config, draw_scenario_browser, menu_button,
        run_game_frame, run_tutorial_frame, wrap_text, FrameResult, MenuChoice,
        NewGameConfigResult, ScenarioBrowserResult,
    };
    pub use crate::route::{Route, RouteHop};
    pub use crate::save::{default_save_path, save_exists, save_game};
    pub use crate::scenario::{
        get_scenarios, CampaignState, SandboxConfig, Scenario, ScenarioProgress,
    };
    pub use crate::ship::{ModuleType, ShipClass, UpgradeType};
    pub use crate::tech::{Tech, TechState};
    pub use crate::transfer::{compute_slingshot_transfers, compute_transfers, TransferOption};
    pub use crate::tutorial::{TutorialPhase, TutorialState, TutorialStep};
    pub use crate::world::BodyType;
    pub use crate::{step_app, window_conf, AppScreen};
}
