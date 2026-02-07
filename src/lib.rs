//! `gravity_game` - A space trading game with realistic orbital mechanics.
//!
//! Features a procedurally generated solar system with hundreds of inhabited
//! bodies, Keplerian orbital mechanics, rocket-equation based travel, and
//! a resource trading economy.

// Game logic modules are consumed via the feature-gated `run()` entry point and tests.
// Items used only in tests or reserved for future use appear as dead code.
#![allow(dead_code)]

mod economy;
mod events;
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
mod tutorial;
mod world;

/// Library version.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Run the game with the graphical interface.
///
/// This launches the main menu and game loop with full rendering.
/// Requires the `gui` feature to be enabled.
#[cfg(feature = "gui")]
pub async fn run() {
    render::run_app().await;
}

/// Re-exports for the screenshot integration test binary.
#[cfg(feature = "gui")]
#[doc(hidden)]
#[allow(missing_docs)]
pub mod test_harness {
    pub use crate::economy::Resource;
    pub use crate::events::{Event, EventType, Mission};
    pub use crate::game::{Camera, DragState, Game, GameState, SuggestedTransfer, UiPanel};
    pub use crate::input_state::InputState;
    pub use crate::render::{run_game_frame, run_tutorial_frame, FrameResult};
    pub use crate::ship::UpgradeType;
    pub use crate::tutorial::{TutorialPhase, TutorialState, TutorialStep};
}
