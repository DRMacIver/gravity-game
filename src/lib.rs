//! `gravity_game` - A space trading game with realistic orbital mechanics.
//!
//! Features a procedurally generated solar system with hundreds of inhabited
//! bodies, Keplerian orbital mechanics, rocket-equation based travel, and
//! a resource trading economy.

// Game logic modules are consumed via the feature-gated `run()` entry point and tests.
// Items used only in tests or reserved for future use appear as dead code.
#![allow(dead_code)]

mod economy;
mod game;
#[cfg(feature = "gui")]
mod input_state;
mod orbit;
#[cfg(feature = "gui")]
mod render;
mod rng;
mod route;
mod save;
mod ship;
mod transfer;
mod world;

/// Library version.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Application screen state for the main game loop.
#[cfg(feature = "gui")]
#[allow(missing_docs)]
pub enum AppScreen {
    MainMenu,
    NewGameConfig(game::NewGameSettings),
    Playing(Box<game::Game>),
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

    use game::NotificationLevel;
    use render::{
        draw_main_menu, draw_new_game_config, run_game_frame, FrameResult, MenuChoice,
        NewGameConfigResult,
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
                            Ok(game) => *screen = AppScreen::Playing(Box::new(game)),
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
                MenuChoice::Quit => {
                    return true;
                }
                MenuChoice::None => {}
            }
        }
        AppScreen::NewGameConfig(ref mut settings) => match draw_new_game_config(settings, input) {
            NewGameConfigResult::Start(seed) => {
                *screen = AppScreen::Playing(Box::new(game::Game::new(seed)));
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

/// Re-exports for the screenshot integration test binary.
#[cfg(feature = "gui")]
#[doc(hidden)]
#[allow(missing_docs)]
pub mod test_harness {
    pub use crate::economy::{Market, ProcessingRecipe, Resource, SettlementType};
    pub use crate::game::{
        Camera, DragState, Game, GameState, Modal, NewGameSettings, NotificationLevel,
        PendingTrade, SuggestedTransfer, UiPanel,
    };
    pub use crate::input_state::InputState;
    pub use crate::render::{
        draw_arrowhead, draw_main_menu, draw_new_game_config, menu_button, run_game_frame,
        wrap_text, FrameResult, MenuChoice, NewGameConfigResult,
    };
    pub use crate::route::{Route, RouteHop};
    pub use crate::save::{default_save_path, save_exists, save_game};
    pub use crate::transfer::{compute_slingshot_transfers, compute_transfers, TransferOption};
    pub use crate::world::BodyType;
    pub use crate::{step_app, window_conf, AppScreen};
}
