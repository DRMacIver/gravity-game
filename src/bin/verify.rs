//! Verification screenshot binary — produces PNG files Claude can view.
//!
//! Usage: `just verify <scenario>`
//!
//! Scenarios:
//! - `market`   — Docked at Alpha Station, Market panel open
//! - `compare`  — Docked at Alpha Station, price comparison view
//! - `tutorial-trade` — Buy at Alpha, fly to Beta, sell
//! - `transfer-options` — `TransferSelect` screen with labeled options

use gravity_game::test_harness::{
    run_game_frame, run_tutorial_frame, Game, GameState, InputState, Resource, TutorialState,
    UiPanel,
};
use macroquad::prelude::*;
use std::path::Path;

const VERIFY_DIR: &str = "tests/snapshots/verify";

fn save_png(path: &str, rgba: &[u8], width: u32, height: u32) {
    let file = std::fs::File::create(path).expect("create PNG file");
    let mut encoder = png::Encoder::new(file, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().expect("write PNG header");
    writer.write_image_data(rgba).expect("write PNG data");
    println!("Saved: {path}");
}

fn capture_and_save(name: &str) {
    let image = get_screen_data();
    let w = image.width() as u32;
    let h = image.height() as u32;
    let dir = Path::new(VERIFY_DIR);
    std::fs::create_dir_all(dir).expect("create verify dir");
    let path = dir.join(format!("{name}.png"));
    save_png(&path.to_string_lossy(), &image.bytes, w, h);
}

async fn scenario_market() {
    let mut game = Game::new_tutorial();
    game.ui_panel = Some(UiPanel::Market);
    let input = InputState::empty(0.016);
    run_game_frame(&mut game, &input);
    capture_and_save("market");
    next_frame().await;
}

async fn scenario_compare() {
    let mut game = Game::new_tutorial();
    game.compare_mode = true;
    game.ui_panel = Some(UiPanel::Market);
    let input = InputState::empty(0.016);
    run_game_frame(&mut game, &input);
    capture_and_save("compare");
    next_frame().await;
}

async fn scenario_tutorial_trade() {
    let mut game = Game::new_tutorial();
    let mut tut = TutorialState::new(game.camera.center);

    // Skip intro pages
    for _ in 0..4 {
        let enter = InputState::empty(0.016).with_key_pressed(KeyCode::Enter);
        run_tutorial_frame(&mut game, &mut tut, &enter);
        next_frame().await;
    }

    // Advance past Welcome + ViewMarket
    for _ in 0..40 {
        let input = InputState::empty(0.1);
        run_tutorial_frame(&mut game, &mut tut, &input);
        next_frame().await;
    }

    // Buy Water
    game.buy_resource(Resource::Water);
    game.buy_resource(Resource::Water);
    game.buy_resource(Resource::Water);
    let input = InputState::empty(0.016);
    run_game_frame(&mut game, &input);
    capture_and_save("tutorial_trade_01_bought");
    next_frame().await;

    // Select destination (Beta Colony = body 2)
    game.select_destination(2);
    run_game_frame(&mut game, &input);
    capture_and_save("tutorial_trade_02_transfer_select");
    next_frame().await;

    // Launch
    game.launch_transfer();
    run_game_frame(&mut game, &input);
    capture_and_save("tutorial_trade_03_in_transit");
    next_frame().await;

    // Wait for arrival
    for _ in 0..600 {
        let fast = InputState::empty(10.0);
        run_game_frame(&mut game, &fast);
        next_frame().await;
        if matches!(game.state, GameState::Docked) {
            break;
        }
    }

    // Sell Water
    game.sell_all_resource(Resource::Water);
    game.ui_panel = Some(UiPanel::Market);
    run_game_frame(&mut game, &input);
    capture_and_save("tutorial_trade_04_sold");
    next_frame().await;
}

async fn scenario_transfer_options() {
    let mut game = Game::new_tutorial();
    game.ship.nav_level = 3; // Show all 7 transfer options
    let dest = 2; // Beta Colony
    game.select_destination(dest);
    let input = InputState::empty(0.016);
    run_game_frame(&mut game, &input);
    capture_and_save("transfer_options");
    next_frame().await;
}

#[macroquad::main("Verify")]
async fn main() {
    let args: Vec<String> = std::env::args().collect();
    let scenario = args.get(1).map_or("all", String::as_str);

    // Initial frame to init GL context
    next_frame().await;

    match scenario {
        "market" => scenario_market().await,
        "compare" => scenario_compare().await,
        "tutorial-trade" => scenario_tutorial_trade().await,
        "transfer-options" => scenario_transfer_options().await,
        "all" => {
            scenario_market().await;
            scenario_compare().await;
            scenario_tutorial_trade().await;
            scenario_transfer_options().await;
        }
        other => {
            eprintln!("Unknown scenario: {other}");
            eprintln!("Available: market, compare, tutorial-trade, transfer-options, all");
            std::process::exit(1);
        }
    }

    println!("Verification complete.");
}
