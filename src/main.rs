//! Gravity Game binary entry point.

use macroquad::prelude::*;

fn window_conf() -> Conf {
    Conf { window_title: "Gravity Game".to_string(), fullscreen: true, ..Default::default() }
}

#[macroquad::main(window_conf)]
async fn main() {
    gravity_game::run().await;
}
