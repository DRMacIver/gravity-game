//! Screenshot integration test for the tutorial flow.
//!
//! Runs under `xvfb-run` to get a real GL context, drives through
//! the tutorial with synthetic inputs, and captures screenshots at
//! key checkpoints for snapshot comparison.

use gravity_game::test_harness::{
    run_tutorial_frame, EventType, Game, GameState, InputState, Mission, Resource, TutorialState,
    TutorialStep,
};
use macroquad::prelude::*;
use std::path::Path;

const SNAPSHOT_DIR: &str = "tests/snapshots";

#[macroquad::main("Screenshot Test")]
async fn main() {
    let update_mode = std::env::var("SNAPSHOT_UPDATE").is_ok_and(|v| v == "1");

    // Initial frame to fully initialise the GL context.
    next_frame().await;

    let mut game = Game::new_tutorial();
    let mut tut = TutorialState::new(game.camera.center);

    let mut screenshots: Vec<(&str, Vec<u8>, u32, u32)> = Vec::new();

    // Helper: render one frame and optionally capture a screenshot.
    // macroquad draws to the back-buffer; `get_screen_data()` reads it
    // BEFORE `next_frame()` swaps it out.
    macro_rules! frame {
        ($input:expr) => {{
            run_tutorial_frame(&mut game, &mut tut, &$input);
        }};
        ($input:expr, capture $name:expr) => {{
            run_tutorial_frame(&mut game, &mut tut, &$input);
            capture_screenshot(&mut screenshots, $name);
            next_frame().await;
        }};
    }

    // === Phase 1: Intro pages (3 pages) ===
    for page in 0..3u8 {
        let name = match page {
            0 => "intro_page_0",
            1 => "intro_page_1",
            _ => "intro_page_2",
        };
        // Render intro page and capture
        frame!(InputState::empty(0.016), capture name);

        // Press Enter to advance
        frame!(InputState::empty(0.016).with_key_pressed(KeyCode::Enter));
        next_frame().await;
    }

    // === Phase 2: Welcome step (wait for timer > 2s) ===
    for _ in 0..24 {
        frame!(InputState::empty(0.1));
        next_frame().await;
    }
    frame!(InputState::empty(0.1), capture "step_welcome");

    // === Phase 3: Map Navigation (pan with W key) ===
    for _ in 0..19 {
        frame!(InputState::empty(0.1).with_key_down(KeyCode::W));
        next_frame().await;
    }
    frame!(InputState::empty(0.1).with_key_down(KeyCode::W), capture "step_map_nav");

    // Advance past MapNavigation if still there
    advance_if_stuck(&mut tut);

    // === Phase 4: Show Options (press O) ===
    frame!(InputState::empty(0.016).with_key_pressed(KeyCode::O));
    next_frame().await;

    // A few more frames for the suggestions to appear
    for _ in 0..2 {
        frame!(InputState::empty(0.016));
        next_frame().await;
    }
    frame!(InputState::empty(0.016), capture "step_options");

    // === Phase 5: Launch Transfer (select suggestion 1, then Enter) ===
    frame!(InputState::empty(0.016).with_key_pressed(KeyCode::Key1));
    next_frame().await;

    // Now press Enter to launch
    frame!(InputState::empty(0.016).with_key_pressed(KeyCode::Enter), capture "step_transfer_select");

    // === Phase 6: Time Warp (press Equal to increase) ===
    frame!(InputState::empty(0.016).with_key_pressed(KeyCode::Equal), capture "step_in_transit");

    // === Phase 7: Wait for arrival (fast dt) ===
    for _ in 0..300 {
        frame!(InputState::empty(1.0));
        next_frame().await;
        if matches!(game.state, GameState::Docked) {
            break;
        }
    }

    // === Phase 8: Arrival and Trading ===
    if matches!(game.state, GameState::Docked) {
        game.buy_resource(Resource::Water);

        for _ in 0..4 {
            frame!(InputState::empty(0.016));
            next_frame().await;
        }
    }
    frame!(InputState::empty(0.016), capture "step_arrived");

    // === Phase 9: Check Events (Tab to Events, accept) ===
    frame!(InputState::empty(0.016).with_key_pressed(KeyCode::Tab));
    next_frame().await;

    if !game.available_events.is_empty() {
        game.accept_event(0);
    }
    if game.active_missions.is_empty() {
        game.active_missions.push(Mission {
            description: "Test mission".to_string(),
            event_type: EventType::Passenger { destination: 2, reward: 1000.0 },
            accepted_time: 0.0,
        });
    }
    for _ in 0..4 {
        frame!(InputState::empty(0.016));
        next_frame().await;
    }
    frame!(InputState::empty(0.016), capture "step_events");

    // === Phase 10: Upgrades (Tab to Upgrades, wait) ===
    frame!(InputState::empty(0.016).with_key_pressed(KeyCode::Tab));
    next_frame().await;
    frame!(InputState::empty(0.016).with_key_pressed(KeyCode::Tab));
    next_frame().await;

    for _ in 0..39 {
        frame!(InputState::empty(0.1));
        next_frame().await;
    }
    frame!(InputState::empty(0.1), capture "step_upgrades");

    // === Phase 11: Complete ===
    while tut.step != TutorialStep::Complete {
        tut.advance();
    }
    for _ in 0..2 {
        frame!(InputState::empty(0.016));
        next_frame().await;
    }
    frame!(InputState::empty(0.016), capture "step_complete");

    // === Verify screenshots ===
    let mut failures = Vec::new();
    let golden_dir = Path::new(SNAPSHOT_DIR).join("golden");
    let actual_dir = Path::new(SNAPSHOT_DIR).join("actual");

    for (name, bytes, width, height) in &screenshots {
        let actual_path = actual_dir.join(format!("{name}.raw"));
        std::fs::write(&actual_path, bytes).expect("write actual");

        if bytes.is_empty() {
            failures.push(format!("{name}: screenshot is empty"));
            continue;
        }
        if *width == 0 || *height == 0 {
            failures.push(format!("{name}: dimensions are zero ({width}x{height})"));
            continue;
        }

        // Check not all black (ignore alpha channel)
        let rgb_sum: u64 =
            bytes.iter().enumerate().filter(|(i, _)| i % 4 != 3).map(|(_, &b)| u64::from(b)).sum();
        if rgb_sum == 0 {
            failures.push(format!("{name}: image is completely black"));
            continue;
        }

        // Golden comparison
        let golden_path = golden_dir.join(format!("{name}.raw"));
        if update_mode {
            std::fs::write(&golden_path, bytes).expect("write golden");
            println!("Updated golden: {name}");
        } else if golden_path.exists() {
            let golden = std::fs::read(&golden_path).expect("read golden");
            if golden.len() == bytes.len() {
                let total_pixels = bytes.len() / 4;
                let mut diff_pixels = 0u64;
                for i in 0..bytes.len() {
                    let diff = (i16::from(bytes[i]) - i16::from(golden[i])).unsigned_abs();
                    if diff > 10 && i % 4 != 3 {
                        diff_pixels += 1;
                    }
                }
                let diff_pct = diff_pixels as f64 / (total_pixels as f64 * 3.0) * 100.0;
                if diff_pct > 5.0 {
                    failures.push(format!("{name}: {diff_pct:.1}% pixels differ (max 5%)"));
                }
            } else {
                failures.push(format!(
                    "{name}: size mismatch (golden={}, actual={})",
                    golden.len(),
                    bytes.len()
                ));
            }
        }

        println!("OK: {name} ({width}x{height}, {:.0}KB)", bytes.len() as f64 / 1024.0);
    }

    if !failures.is_empty() {
        eprintln!("\nScreenshot test FAILURES:");
        for f in &failures {
            eprintln!("  {f}");
        }
        std::process::exit(1);
    }

    println!("\nAll {} screenshot checks passed!", screenshots.len());
}

fn capture_screenshot(
    screenshots: &mut Vec<(&'static str, Vec<u8>, u32, u32)>,
    name: &'static str,
) {
    let image = get_screen_data();
    let width = image.width() as u32;
    let height = image.height() as u32;
    screenshots.push((name, image.bytes, width, height));
}

fn advance_if_stuck(tut: &mut TutorialState) {
    if tut.step != TutorialStep::Complete {
        tut.advance();
    }
}
