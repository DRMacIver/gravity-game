//! Gravity Game binary entry point.

#[macroquad::main("Gravity Game")]
async fn main() {
    gravity_game::run().await;
}
