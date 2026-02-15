//! Gravity Game binary entry point.

fn window_conf() -> macroquad::prelude::Conf {
    gravity_game::window_conf()
}

#[macroquad::main(window_conf)]
async fn main() {
    if std::env::var("RUST_BACKTRACE").is_err() {
        std::env::set_var("RUST_BACKTRACE", "1");
    }
    gravity_game::run().await;
}
