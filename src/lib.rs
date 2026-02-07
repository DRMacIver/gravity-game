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
mod orbit;
#[cfg(feature = "gui")]
mod render;
mod rng;
mod ship;
mod transfer;
mod world;

/// Library version.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Run the game with the graphical interface.
///
/// This launches the main game loop with full rendering.
/// Requires the `gui` feature to be enabled.
#[cfg(feature = "gui")]
pub async fn run() {
    let mut game = game::Game::new(42);
    render::run_game_loop(&mut game).await;
}
