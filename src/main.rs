//! Gravity Game binary entry point.

fn window_conf() -> macroquad::prelude::Conf {
    gravity_game::window_conf()
}

#[macroquad::main(window_conf)]
async fn main() {
    gravity_game::run().await;
}
