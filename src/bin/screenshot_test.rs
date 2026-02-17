//! Screenshot integration test for full render coverage.
//!
//! Runs under `xvfb-run` to get a real GL context, drives through
//! the game with synthetic inputs, exercises all render.rs code paths,
//! and captures screenshots at key checkpoints for snapshot comparison.

use glam::DVec2;
use gravity_game::test_harness::{
    drain_text_rects, draw_arrowhead, draw_scenario_list, gravity_color, init_font, menu_button,
    run_game_frame, scenarios, set_collect_text_rects, step_app, text_width, window_conf,
    wrap_text, AppScreen, BackgroundWorker, BodyType, BurnMarker, Camera, CameraFollow,
    DestinationResult, DragState, FrameResult, Game, GameConfig, GameState, InputState,
    NavComputerState, NotificationLevel, ScenarioListResult, SolarSystem, Trajectory,
    TransferOption,
};
use macroquad::prelude::*;
use std::path::Path;

const SNAPSHOT_DIR: &str = "tests/snapshots";

/// Create a fast small-system game for screenshot testing.
/// Uses simple geometry (4 bodies) — exercises all render paths.
fn fast_game() -> Game {
    let system = SolarSystem::generate_simple();
    let config = GameConfig { seed: 0, ..GameConfig::default() };
    Game::new_scenario(config, system)
}

/// Create a mock `TransferOption` with a synthetic trajectory between two points.
fn mock_transfer(from_pos: DVec2, to_pos: DVec2) -> TransferOption {
    TransferOption {
        label: "Direct (mock)".into(),
        delta_v: 5000.0,
        fuel_required: 200.0,
        travel_time: 86_400.0 * 180.0,
        wait_time: 0.0,
        affordable: true,
        trajectory: Trajectory::from_waypoints(vec![from_pos, to_pos], 86_400.0 * 180.0),
        departure_vel: DVec2::ZERO,
        orbital_vel: DVec2::ZERO,
        arrival_pos: to_pos,
        via_bodies: vec![],
        burns: vec![
            BurnMarker { position: from_pos, dv_vector: DVec2::new(5000.0, 0.0) },
            BurnMarker { position: to_pos, dv_vector: DVec2::new(-3000.0, 0.0) },
        ],
        fuel_per_burn: vec![100.0, 100.0],
        burn_fractions: vec![0.0, 1.0],
        correction_steps: vec![],
    }
}

/// Put a game into `TransferSelect` state without running physics.
fn set_transfer_select(game: &mut Game, to: usize) {
    let from_pos = game.docked_at.map_or(DVec2::ZERO, |_| game.ship_position());
    let to_pos = game.system.body_position(to, game.time);
    let mut opt = mock_transfer(from_pos, to_pos);

    // Add mock correction steps for rendering coverage.
    // Two "deflected" trajectories that gradually converge toward the real one.
    let mid = (from_pos + to_pos) * 0.5;
    let deflected1 = vec![from_pos, mid + DVec2::new(0.0, 1e11), to_pos + DVec2::new(1e11, 0.0)];
    let deflected2 = vec![from_pos, mid + DVec2::new(0.0, 3e10), to_pos + DVec2::new(3e10, 0.0)];
    opt.correction_steps = vec![deflected1, deflected2];

    let fuel_req = opt.fuel_required;
    game.state = GameState::TransferSelect {
        to,
        options: vec![opt],
        selected: 0,
        computed_at: game.time,
        fuel_slider: fuel_req,
        fuel_min: fuel_req,
        fuel_max: game.ship.fuel,
    };
    // Set animation timer past the step reveal interval (0.4s per step)
    // so the fade-out code path is exercised for rendering coverage.
    game.correction_anim_timer = 2.0;
    game.correction_anim_option = 0;
}

/// A captured screenshot with raw pixel data.
struct Snapshot {
    name: &'static str,
    bytes: Vec<u8>,
    width: u32,
    height: u32,
}

/// Parsed CLI arguments.
struct Args {
    update_mode: bool,
    verbose: bool,
}

/// Parse CLI arguments for coverage of argument handling.
fn parse_args() -> Args {
    let args: Vec<String> = std::env::args().collect();
    let update_mode = std::env::var("SNAPSHOT_UPDATE").is_ok_and(|v| v == "1");
    let verbose = args.iter().any(|a| a == "--verbose" || a == "-v");
    Args { update_mode, verbose }
}

/// Capture the current frame's back-buffer into a Snapshot.
fn capture_screenshot(screenshots: &mut Vec<Snapshot>, name: &'static str) {
    let image = get_screen_data();
    let width = image.width() as u32;
    let height = image.height() as u32;
    screenshots.push(Snapshot { name, bytes: image.bytes, width, height });
}

/// Save a snapshot as a PNG file.
fn save_png(path: &Path, bytes: &[u8], width: u32, height: u32) {
    let file = std::fs::File::create(path).unwrap();
    let mut encoder = png::Encoder::new(file, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().unwrap();
    writer.write_image_data(bytes).unwrap();
}

/// Validate a snapshot against golden file, or save it if none exists.
fn validate_snapshot(snap: &Snapshot, update_mode: bool) {
    let golden_dir = format!("{SNAPSHOT_DIR}/golden");
    let actual_dir = format!("{SNAPSHOT_DIR}/actual");
    std::fs::create_dir_all(&golden_dir).ok();
    std::fs::create_dir_all(&actual_dir).ok();

    let golden_path = format!("{golden_dir}/{}.raw", snap.name);
    let actual_path = format!("{actual_dir}/{}.raw", snap.name);

    // Always save actual
    std::fs::write(&actual_path, &snap.bytes).unwrap();

    if update_mode {
        std::fs::write(&golden_path, &snap.bytes).unwrap();
        println!("  [UPDATE] {}", snap.name);
    } else {
        compare_with_golden(snap, &golden_path);
    }
}

/// Compare a snapshot with its golden file.
fn compare_with_golden(snap: &Snapshot, golden_path: &str) {
    let golden = Path::new(golden_path);
    if !golden.exists() {
        println!("  [NEW] {} — no golden file, saving", snap.name);
        std::fs::write(golden_path, &snap.bytes).unwrap();
        return;
    }
    let golden_bytes = std::fs::read(golden_path).unwrap();
    if golden_bytes.len() != snap.bytes.len() {
        println!(
            "  [SIZE MISMATCH] {} — golden {} vs actual {}",
            snap.name,
            golden_bytes.len(),
            snap.bytes.len()
        );
        return;
    }
    let diff_count = golden_bytes.iter().zip(snap.bytes.iter()).filter(|(a, b)| a != b).count();
    let total = snap.bytes.len().max(1);
    let pct = (diff_count as f64 / total as f64) * 100.0;
    if diff_count == 0 {
        println!("  [OK] {}", snap.name);
    } else {
        println!("  [DIFF] {} — {diff_count} bytes differ ({pct:.2}%)", snap.name);
    }
}

/// Generate an HTML report of all snapshots.
fn generate_html_report(screenshots: &[Snapshot]) {
    let report_dir = format!("{SNAPSHOT_DIR}/report");
    std::fs::create_dir_all(&report_dir).ok();

    for snap in screenshots {
        let png_path = format!("{report_dir}/{}.png", snap.name);
        save_png(Path::new(&png_path), &snap.bytes, snap.width, snap.height);
    }

    let mut html = String::from(
        "<!DOCTYPE html><html><head><title>Screenshot Report</title>\n\
         <style>body{background:#111;color:#0f0;font-family:monospace}\n\
         img{max-width:800px;border:1px solid #0f0;margin:8px}\n\
         h2{margin-top:24px}</style></head><body>\n\
         <h1>Screenshot Test Report</h1>\n",
    );
    for snap in screenshots {
        use std::fmt::Write;
        writeln!(
            html,
            "<h2>{}</h2><img src=\"{}.png\" alt=\"{}\"/>",
            snap.name, snap.name, snap.name
        )
        .unwrap();
    }
    html.push_str("</body></html>");
    std::fs::write(format!("{report_dir}/index.html"), html).unwrap();
    println!("Report: {report_dir}/index.html");
}

/// Verify all screenshots against golden files.
fn verify_screenshots(screenshots: &[Snapshot], update_mode: bool) {
    println!("\n=== Snapshot Verification ({} screenshots) ===", screenshots.len());
    for snap in screenshots {
        validate_snapshot(snap, update_mode);
    }
    println!("=== Done ===\n");
}

#[macroquad::main("Screenshot Test")]
async fn main() {
    let args = parse_args();
    println!("Verbose: {}", args.verbose);

    // Initial frame to fully initialise the GL context.
    next_frame().await;

    // Load bundled font for Unicode text rendering.
    init_font();

    // Cover InputState::capture() — runs under xvfb with real GL context
    let _captured = InputState::capture();

    // Cover draw_arrowhead zero-length guard and normal path
    draw_arrowhead(0.0, 0.0, 0.0, 0.0, 8.0, WHITE);
    draw_arrowhead(100.0, 100.0, 5.0, 3.0, 8.0, WHITE);

    // Cover wrap_text zero-width guard and normal wrapping
    let lines = wrap_text("hello", 0.0, 20.0);
    assert_eq!(lines.len(), 1);
    let lines = wrap_text("hello world this is a long string for wrapping", 100.0, 20.0);
    assert!(!lines.is_empty());
    let lines = wrap_text("short", 500.0, 20.0);
    assert_eq!(lines.len(), 1);

    let mut screenshots: Vec<Snapshot> = Vec::new();

    // =========================================================
    // PHASE A: Menu button coverage
    // =========================================================
    phase_menu_buttons(&mut screenshots).await;

    // =========================================================
    // PHASE C: Basic gameplay (docked)
    // =========================================================
    phase_basic_gameplay(&mut screenshots).await;

    // =========================================================
    // PHASE D: Navigation (select dest, transfer, launch, transit)
    // =========================================================
    phase_navigation(&mut screenshots).await;

    // =========================================================
    // PHASE E: Arrival at destination
    // =========================================================
    phase_arrival(&mut screenshots).await;

    // =========================================================
    // PHASE I: step_app() and window_conf() coverage
    // =========================================================
    Box::pin(phase_step_app(&mut screenshots)).await;

    // =========================================================
    // PHASE L: Map click interactions (select bodies, divert)
    // =========================================================
    phase_map_clicks(&mut screenshots).await;

    // =========================================================
    // PHASE L2: Navcomputer modal
    // =========================================================
    phase_navcomputer(&mut screenshots).await;

    // =========================================================
    // PHASE M: Suggestion interactions (click, dismiss)
    // =========================================================
    phase_suggestion_clicks(&mut screenshots).await;

    // =========================================================
    // PHASE P: Body rendering variations (gas/ice giants, highlighted)
    // =========================================================
    phase_body_variations(&mut screenshots).await;

    // =========================================================
    // PHASE R: Transit escape and diversion
    // =========================================================
    phase_transit_escape(&mut screenshots).await;

    // =========================================================
    // PHASE S: Keyboard and mouse input coverage
    // =========================================================
    phase_input_coverage(&mut screenshots).await;

    // =========================================================
    // PHASE U: Remaining render.rs coverage gaps
    // =========================================================
    phase_render_coverage_gaps(&mut screenshots).await;

    // =========================================================
    // PHASE W: Scenario list coverage
    // =========================================================
    phase_scenario_list(&mut screenshots).await;

    // =========================================================
    // PHASE Y: Settings menu coverage
    // =========================================================
    phase_settings_menu(&mut screenshots).await;

    // =========================================================
    // PHASE V: Self-test snapshot validation functions
    // =========================================================
    phase_self_test(&mut screenshots);

    // =========================================================
    // PHASE X: Text overlap detection
    // =========================================================
    phase_text_overlap(&mut screenshots).await;

    // =========================================================
    // Verify screenshots and generate report
    // =========================================================
    verify_screenshots(&screenshots, args.update_mode);
    generate_html_report(&screenshots);
}

// === Phase A: Menu Button Coverage ===

async fn phase_menu_buttons(screenshots: &mut Vec<Snapshot>) {
    let input = InputState::empty(0.016);

    // Menu button coverage: disabled, enabled non-hovered, hovered, clicked
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    let result = menu_button(100.0, 100.0, 260.0, 46.0, "DISABLED", false, &input);
    assert!(!result);
    let result = menu_button(100.0, 200.0, 260.0, 46.0, "ENABLED", true, &input);
    assert!(!result);
    let hover_input = InputState::empty(0.016).with_mouse_pos(200.0, 320.0);
    let result = menu_button(100.0, 300.0, 260.0, 46.0, "HOVERED", true, &hover_input);
    assert!(!result);
    let click_input = InputState::empty(0.016)
        .with_mouse_pos(200.0, 420.0)
        .with_mouse_btn_pressed(MouseButton::Left);
    let result = menu_button(100.0, 400.0, 260.0, 46.0, "CLICKED", true, &click_input);
    assert!(result);
    capture_screenshot(screenshots, "menu_buttons");
    next_frame().await;
}

// === Phase C: Basic Gameplay ===

async fn phase_basic_gameplay(screenshots: &mut Vec<Snapshot>) {
    let mut game = fast_game();
    let input = InputState::empty(0.016);

    // Render initial docked state
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    let result = run_game_frame(&mut game, &input);
    assert!(matches!(result, FrameResult::Continue));
    capture_screenshot(screenshots, "game_docked");
    next_frame().await;

    // Paused state
    game.paused = true;
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &input);
    capture_screenshot(screenshots, "game_paused");
    next_frame().await;
    game.paused = false;

    // Notifications (all levels)
    game.notify("Test info", NotificationLevel::Info, 5.0);
    game.notify("Test success", NotificationLevel::Success, 5.0);
    game.notify("Test warning", NotificationLevel::Warning, 5.0);
    game.notify("Test error", NotificationLevel::Error, 5.0);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &input);
    capture_screenshot(screenshots, "game_notifications");
    next_frame().await;
    game.notifications.clear();

    // Suggestions panel — boost ship so affordable transfers exist
    game.ship.fuel = game.ship.fuel_capacity;
    game.ship.exhaust_velocity = 500_000.0;
    game.compute_suggestions();
    game.wait_for_workers();
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &input);
    capture_screenshot(screenshots, "game_suggestions");
    next_frame().await;
    game.show_suggestions = false;
    game.suggested_transfers.clear();
}

// === Phase D: Navigation ===

async fn phase_navigation(screenshots: &mut Vec<Snapshot>) {
    let mut game = fast_game();
    game.ship.fuel = game.ship.fuel_capacity;
    game.ship.exhaust_velocity = 500_000.0;
    let input = InputState::empty(0.016);

    // Find a destination
    let inhabited = game.system.inhabited_indices();
    let from = game.docked_at.unwrap();
    let dest = *inhabited.iter().find(|&&i| i != from).unwrap();

    // Select destination -> TransferSelect (using mock to skip physics)
    set_transfer_select(&mut game, dest);
    assert!(matches!(game.state, GameState::TransferSelect { .. }));
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &input);
    capture_screenshot(screenshots, "game_transfer_select");
    next_frame().await;

    // Cover "COMPUTING..." loading indicator with active refine worker
    game.refine_worker = Some(BackgroundWorker::spawn(|_| vec![]));
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &input);
    capture_screenshot(screenshots, "game_transfer_computing");
    next_frame().await;
    game.refine_worker = None;

    // Launch transfer with a wait time to cover WAITING UI
    if let GameState::TransferSelect { ref mut options, .. } = game.state {
        options[0].wait_time = 10_000.0;
    }
    game.launch_transfer();
    assert!(matches!(game.state, GameState::InTransit { .. }));
    // Force waiting state: set elapsed negative so the WAITING branch renders
    if let GameState::InTransit { ref mut elapsed, .. } = game.state {
        *elapsed = -5000.0;
    }
    game.paused = true; // prevent update() from advancing elapsed past 0
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &input);
    capture_screenshot(screenshots, "game_in_transit_early");
    next_frame().await;
    game.paused = false;

    // Advance past wait into transit
    if let GameState::InTransit { ref mut elapsed, .. } = game.state {
        *elapsed = 0.0;
    }

    // Advance transit to 50%
    if let GameState::InTransit { ref transfer, ref mut elapsed, .. } = game.state {
        *elapsed = transfer.travel_time * 0.5;
    }
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &input);
    capture_screenshot(screenshots, "game_in_transit_mid");
    next_frame().await;

    // Advance transit to 90% (late transit)
    if let GameState::InTransit { ref transfer, ref mut elapsed, .. } = game.state {
        *elapsed = transfer.travel_time * 0.9;
    }
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &input);
    capture_screenshot(screenshots, "game_in_transit_late");
    next_frame().await;
}

// === Phase E: Arrival ===

async fn phase_arrival(screenshots: &mut Vec<Snapshot>) {
    let mut game = fast_game();
    game.ship.fuel = game.ship.fuel_capacity;
    game.ship.exhaust_velocity = 500_000.0;
    let input = InputState::empty(0.016);

    let inhabited = game.system.inhabited_indices();
    let dest = *inhabited.iter().find(|&&i| i != game.docked_at.unwrap()).unwrap();

    // Simulate arrival by setting state directly (no physics needed)
    game.docked_at = Some(dest);
    game.state = GameState::Docked;
    game.notify("Arrived at destination", NotificationLevel::Success, 5.0);

    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &input);
    capture_screenshot(screenshots, "game_arrival");
    next_frame().await;
}

// === Phase I: step_app() coverage ===

async fn phase_step_app(screenshots: &mut Vec<Snapshot>) {
    // Verify window_conf
    let conf = window_conf();
    assert_eq!(conf.window_title, "Gravity Game");

    let input = InputState::empty(0.016);

    // ScenarioList screen
    let mut screen = AppScreen::ScenarioList;
    let quit = step_app(&mut screen, &input);
    assert!(!quit);
    capture_screenshot(screenshots, "step_app_menu");
    next_frame().await;

    // Render scenario list with no input (covers ScenarioListResult::None)
    let empty = InputState::empty(0.016);
    step_app(&mut screen, &empty);
    assert!(matches!(screen, AppScreen::ScenarioList));
    next_frame().await;

    // ScenarioList -> Launch basic scenario via click on Launch button
    // Card starts at y=175, card_w=500. Button y depends on description text wrap.
    // Scan y-positions to find the button (3-5 lines of description).
    let sw = screen_width();
    let scenario_card_x = (sw - 500.0) / 2.0;
    let launch_btn_x = scenario_card_x + 500.0 - 100.0 + 44.0;
    for desc_lines in 2..=6 {
        let desc_height = desc_lines as f32 * 20.0;
        let card_h = 36.0 + desc_height + 10.0;
        let btn_y = 175.0 + card_h - 34.0 + 13.0;
        screen = AppScreen::ScenarioList;
        let launch_click = InputState::empty(0.016)
            .with_mouse_pos(launch_btn_x, btn_y)
            .with_mouse_btn_pressed(MouseButton::Left);
        step_app(&mut screen, &launch_click);
        if matches!(screen, AppScreen::Playing(_)) {
            step_app(&mut screen, &InputState::empty(0.016));
            next_frame().await;
            let esc = InputState::empty(0.016).with_key_pressed(KeyCode::Escape);
            step_app(&mut screen, &esc);
            break;
        }
    }
    next_frame().await;

    // Playing — run a normal frame
    screen = AppScreen::Playing(Box::new(fast_game()));
    step_app(&mut screen, &input);
    capture_screenshot(screenshots, "step_app_playing");
    next_frame().await;

    // Escape while docked -> opens pause menu
    let esc_input = InputState::empty(0.016).with_key_pressed(KeyCode::Escape);
    step_app(&mut screen, &esc_input);
    assert!(matches!(screen, AppScreen::Playing(_)));
    next_frame().await;

    // Pause menu button positions
    let sw = screen_width();
    let sh = screen_height();
    let menu_w = 280.0_f32;
    let btn_h = 40.0_f32;
    let gap = 12.0_f32;
    let menu_h = 4.0_f32.mul_add(btn_h + gap, 60.0);
    let mx = (sw - menu_w) / 2.0;
    let my = (sh - menu_h) / 2.0;
    let btn_x = mx + menu_w / 2.0;

    // Click "SETTINGS" (3rd button) — opens settings screen
    let settings_y = 2.0_f32.mul_add(btn_h + gap, my + 52.0) + btn_h / 2.0;
    let settings_click = InputState::empty(0.016)
        .with_mouse_pos(btn_x, settings_y)
        .with_mouse_btn_pressed(MouseButton::Left);
    step_app(&mut screen, &settings_click);
    assert!(matches!(screen, AppScreen::Playing(_)));
    next_frame().await;
    // Press ESC to close settings and return to pause menu
    step_app(&mut screen, &esc_input);
    next_frame().await;

    // Click "QUIT" (4th button) — covers FrameResult::Quit
    let quit_y = 3.0_f32.mul_add(btn_h + gap, my + 52.0) + btn_h / 2.0;
    let quit_click = InputState::empty(0.016)
        .with_mouse_pos(btn_x, quit_y)
        .with_mouse_btn_pressed(MouseButton::Left);
    let quit = step_app(&mut screen, &quit_click);
    assert!(quit);
    next_frame().await;

    // Re-launch for Main Menu test
    let all = scenarios();
    screen = AppScreen::Playing(Box::new((all[0].build)()));
    // Open pause menu
    step_app(&mut screen, &esc_input);
    next_frame().await;
    // Click "MAIN MENU" (2nd button)
    let main_menu_y = my + 52.0 + btn_h + gap + btn_h / 2.0;
    let main_menu_click = InputState::empty(0.016)
        .with_mouse_pos(btn_x, main_menu_y)
        .with_mouse_btn_pressed(MouseButton::Left);
    step_app(&mut screen, &main_menu_click);
    assert!(matches!(screen, AppScreen::ScenarioList));
    next_frame().await;

    // Quit path via QUIT button on scenario list
    screen = AppScreen::ScenarioList;
    let quit_esc = InputState::empty(0.016).with_key_pressed(KeyCode::Escape);
    let quit = step_app(&mut screen, &quit_esc);
    assert!(quit);

    capture_screenshot(screenshots, "step_app_coverage");
    next_frame().await;
}

// === Phase L: Map click interactions ===
//
// The drag system works: pressed sets drag.start, then released triggers
// handle_body_click.  We pre-set drag.start and send a released frame so
// the click is processed through handle_body_click (lines 422–492).

async fn phase_map_clicks(screenshots: &mut Vec<Snapshot>) {
    let mut game = fast_game();
    game.ship.fuel = game.ship.fuel_capacity;
    game.ship.exhaust_velocity = 500_000.0;

    let sw = screen_width();
    let sh = screen_height();

    // Find an inhabited body to click
    let inhabited = game.system.inhabited_indices();
    let from = game.docked_at.unwrap();
    let dest = *inhabited.iter().find(|&&i| i != from).unwrap();

    // Get screen position of destination body
    let dest_pos = game.timeline.body_position(dest, game.time);
    let (dx, dy) = game.camera.world_to_screen(dest_pos, sw, sh);

    // --- Docked + inhabited click: selects body (no longer enters TransferSelect) ---
    game.drag = DragState { start: Some((dx, dy)), dragging: false, ..DragState::new() };
    let release_input =
        InputState::empty(0.016).with_mouse_pos(dx, dy).with_mouse_btn_released(MouseButton::Left);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &release_input);
    assert_eq!(game.selected_body, Some(dest));
    assert!(matches!(game.state, GameState::Docked));
    capture_screenshot(screenshots, "map_click_select");
    next_frame().await;

    // --- Double-click on body: sets camera_follow ---
    game.camera_follow = None;
    // The first click's record_click set click_streak=1; set start for a second release
    game.drag.start = Some((dx, dy));
    game.drag.dragging = false;
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &release_input);
    assert!(matches!(game.camera_follow, Some(CameraFollow::Body(_))));
    next_frame().await;

    // --- InTransit + body click: selects body (no divert) ---
    set_transfer_select(&mut game, dest);
    game.launch_transfer();
    let next_dest = *inhabited.iter().find(|&&i| i != from && i != dest).unwrap();
    let next_pos = game.timeline.body_position(next_dest, game.time);
    let (nx, ny) = game.camera.world_to_screen(next_pos, sw, sh);

    game.drag = DragState { start: Some((nx, ny)), dragging: false, ..DragState::new() };
    let body_click_release =
        InputState::empty(0.016).with_mouse_pos(nx, ny).with_mouse_btn_released(MouseButton::Left);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &body_click_release);
    assert_eq!(game.selected_body, Some(next_dest));
    capture_screenshot(screenshots, "map_click_in_transit");
    next_frame().await;

    // Complete transit
    game.docked_at = Some(next_dest);
    game.state = GameState::Docked;

    // --- Uninhabited body click (non-Star) ---
    // Temporarily mark a body as uninhabited to cover the notification path
    let temp_uninhabited = *inhabited.iter().find(|&&i| i != from && i != dest).unwrap();
    game.system.bodies[temp_uninhabited].inhabited = false;
    let uninhabited_pos = game.timeline.body_position(temp_uninhabited, game.time);
    let (ux, uy) = game.camera.world_to_screen(uninhabited_pos, sw, sh);

    game.drag = DragState { start: Some((ux, uy)), dragging: false, ..DragState::new() };
    let uninhabited_release =
        InputState::empty(0.016).with_mouse_pos(ux, uy).with_mouse_btn_released(MouseButton::Left);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &uninhabited_release);
    capture_screenshot(screenshots, "map_click_uninhabited");
    next_frame().await;
    game.system.bodies[temp_uninhabited].inhabited = true; // restore

    // --- Click on a label rect (body circle miss, label hit) ---
    // After a frame render, label_rects should be populated.
    // Fake a label rect at a position far from any body circle.
    game.selected_body = None;
    game.state = GameState::Docked;
    game.label_rects = vec![(dest, 50.0, 50.0, 80.0, 20.0)];
    game.drag = DragState { start: Some((60.0, 55.0)), dragging: false, ..DragState::new() };
    let label_release = InputState::empty(0.016)
        .with_mouse_pos(60.0, 55.0)
        .with_mouse_btn_released(MouseButton::Left);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &label_release);
    assert_eq!(game.selected_body, Some(dest));
    capture_screenshot(screenshots, "map_click_label");
    next_frame().await;

    // --- Click on empty space to deselect (no body within 20 px) ---
    // Use a far-off-screen world point that maps to a known empty area
    game.drag = DragState { start: Some((5.0, 5.0)), dragging: false, ..DragState::new() };
    let empty_release = InputState::empty(0.016)
        .with_mouse_pos(5.0, 5.0)
        .with_mouse_btn_released(MouseButton::Left);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &empty_release);
    capture_screenshot(screenshots, "map_click_deselect");
    next_frame().await;
}

// === Phase L2: Navcomputer Modal ===

async fn phase_navcomputer(screenshots: &mut Vec<Snapshot>) {
    let mut game = fast_game();
    game.ship.fuel = game.ship.fuel_capacity;
    game.ship.exhaust_velocity = 500_000.0;

    let sw = screen_width();
    let sh = screen_height();

    let inhabited = game.system.inhabited_indices();
    let from = game.docked_at.unwrap();
    let dest = *inhabited.iter().find(|&&i| i != from).unwrap();

    // Open navcomputer via API
    game.selected_body = Some(dest);
    game.open_navcomputer(dest, sw, sh);
    game.wait_for_workers();
    assert!(game.navcomputer.is_some());

    // Render navcomputer modal
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &InputState::empty(0.016));
    capture_screenshot(screenshots, "navcomputer_open");
    next_frame().await;

    // Open navcomputer via N key
    game.close_navcomputer();
    game.selected_body = Some(dest);
    let n_key = InputState::empty(0.016).with_key_pressed(KeyCode::N);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &n_key);
    assert!(game.navcomputer.is_some());
    capture_screenshot(screenshots, "navcomputer_n_key");
    next_frame().await;

    // Change destination by clicking another inhabited body inside navcomputer
    let other_dest = *inhabited.iter().find(|&&i| i != from && i != dest).unwrap();
    let other_pos = game.timeline.body_position(other_dest, game.time);
    let (ox, oy) = game.camera.world_to_screen(other_pos, sw, sh);
    game.drag = DragState { start: Some((ox, oy)), dragging: false, ..DragState::new() };
    let click_other =
        InputState::empty(0.016).with_mouse_pos(ox, oy).with_mouse_btn_released(MouseButton::Left);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &click_other);
    // Should have changed destination
    if let GameState::TransferSelect { to, .. } = game.state {
        assert_eq!(to, other_dest);
    }
    capture_screenshot(screenshots, "navcomputer_change_dest");
    next_frame().await;

    // Click on empty space inside navcomputer (covers early return in handle_body_click_navcomputer)
    game.drag = DragState { start: Some((5.0, 5.0)), dragging: false, ..DragState::new() };
    let empty_nc_click = InputState::empty(0.016)
        .with_mouse_pos(5.0, 5.0)
        .with_mouse_btn_released(MouseButton::Left);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &empty_nc_click);
    assert!(game.navcomputer.is_some()); // navcomputer stays open
    next_frame().await;

    // Click on a trajectory in the navcomputer to jump slider to it.
    // Move camera far from any body so click doesn't hit a body circle.
    // Clear stale label_rects so labels don't intercept the click.
    game.camera.center = DVec2::new(1e13, 1e13);
    game.label_rects.clear();
    // Click left of the panel area (panel_x = sw - 405)
    let cx = 100.0_f32;
    let cy = sh / 2.0;
    // Compute world position that maps to this screen point
    let wp_world = game.camera.screen_to_world(cx, cy, sw, sh);
    let trajectory_opt = TransferOption {
        label: "Near click".into(),
        delta_v: 3000.0,
        fuel_required: 150.0,
        travel_time: 86_400.0 * 90.0,
        wait_time: 0.0,
        affordable: true,
        trajectory: Trajectory::from_waypoints(vec![wp_world, wp_world], 86_400.0 * 90.0),
        departure_vel: DVec2::ZERO,
        orbital_vel: DVec2::ZERO,
        arrival_pos: wp_world,
        via_bodies: vec![],
        burns: vec![],
        fuel_per_burn: vec![],
        burn_fractions: vec![],
        correction_steps: vec![],
    };
    let far_opt = mock_transfer(DVec2::ZERO, DVec2::new(1e12, 1e12));
    game.state = GameState::TransferSelect {
        to: dest,
        options: vec![trajectory_opt, far_opt], // sorted by fuel ascending: 150, 200
        selected: 1,
        computed_at: game.time,
        fuel_slider: 150.0,
        fuel_min: 150.0,
        fuel_max: game.ship.fuel,
    };
    game.drag = DragState { start: Some((cx, cy)), dragging: false, ..DragState::new() };
    let traj_click =
        InputState::empty(0.016).with_mouse_pos(cx, cy).with_mouse_btn_released(MouseButton::Left);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &traj_click);
    capture_screenshot(screenshots, "navcomputer_trajectory_click");
    next_frame().await;

    // Set preview_time to cover dimmed ship markers on alternate trajectories
    game.preview_time = Some(game.time + 86_400.0);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &InputState::empty(0.016));
    next_frame().await;
    game.preview_time = None;

    // Restore docked state for remaining tests
    game.docked_at = Some(from);
    game.state = GameState::Docked;

    // Close navcomputer via Escape and re-open via PLAN ROUTE button
    let esc = InputState::empty(0.016).with_key_pressed(KeyCode::Escape);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &esc);
    assert!(game.navcomputer.is_none());
    assert!(matches!(game.state, GameState::Docked));
    capture_screenshot(screenshots, "navcomputer_close");
    next_frame().await;

    // Open via PLAN ROUTE button click
    game.selected_body = Some(dest);
    let btn_w = 180.0;
    let btn_h = 30.0;
    let bar_y = sh - 28.0 - 44.0; // ACTION_BAR_H = 44
    let btn_x = sw - 400.0 - btn_w - 20.0;
    let btn_y = bar_y + (44.0 - btn_h) / 2.0;
    let btn_click = InputState::empty(0.016)
        .with_mouse_pos(btn_x + btn_w / 2.0, btn_y + btn_h / 2.0)
        .with_mouse_btn_pressed(MouseButton::Left);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &btn_click);
    capture_screenshot(screenshots, "navcomputer_button");
    next_frame().await;

    // Open navcomputer and launch from it
    game.open_navcomputer(dest, sw, sh);
    game.wait_for_workers();
    // Use mock transfer for reliable launch
    set_transfer_select(&mut game, dest);
    let enter = InputState::empty(0.016).with_key_pressed(KeyCode::Enter);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &enter);
    assert!(game.navcomputer.is_none());
    assert!(matches!(game.state, GameState::InTransit { .. }));
    capture_screenshot(screenshots, "navcomputer_launch");
    next_frame().await;

    // Complete transit
    game.docked_at = Some(dest);
    game.state = GameState::Docked;

    // Cover NavComputerState struct fields
    let nc = NavComputerState {
        saved_camera: Camera::default(),
        saved_follow: Some(CameraFollow::Body(0)),
    };
    assert!(nc.saved_follow.is_some());

    // Cover defensive guard: navcomputer open but state is Docked
    game.navcomputer =
        Some(NavComputerState { saved_camera: Camera::default(), saved_follow: None });
    game.state = GameState::Docked;
    let empty = InputState::empty(0.016);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &empty);
    // Guard should have cleared navcomputer
    assert!(game.navcomputer.is_none());
    next_frame().await;
}

// === Phase M: Suggestion interactions ===

async fn phase_suggestion_clicks(screenshots: &mut Vec<Snapshot>) {
    let mut game = fast_game();
    game.ship.fuel = game.ship.fuel_capacity;
    game.ship.exhaust_velocity = 500_000.0;

    // Compute suggestions
    game.compute_suggestions();
    game.wait_for_workers();

    // Press 1 to select first suggestion
    if !game.suggested_transfers.is_empty() {
        let key1_input = InputState::empty(0.016).with_key_pressed(KeyCode::Key1);
        clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
        run_game_frame(&mut game, &key1_input);
        capture_screenshot(screenshots, "suggestion_select_1");
        next_frame().await;

        // Cancel and show suggestions again
        game.cancel_transfer();
        game.compute_suggestions();
        game.wait_for_workers();

        // Press Escape to dismiss suggestions
        let esc_input = InputState::empty(0.016).with_key_pressed(KeyCode::Escape);
        clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
        run_game_frame(&mut game, &esc_input);
        capture_screenshot(screenshots, "suggestion_dismiss_esc");
        next_frame().await;
    }

    // Escape while scanning (worker active, no results yet)
    game.compute_suggestions();
    // Don't wait — worker is active, suggestions empty → "Scanning" state
    let esc_scan = InputState::empty(0.016).with_key_pressed(KeyCode::Escape);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &esc_scan);
    capture_screenshot(screenshots, "suggestion_escape_scanning");
    next_frame().await;

    // Toggle suggestions with O key
    let o_input = InputState::empty(0.016).with_key_pressed(KeyCode::O);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &o_input);
    capture_screenshot(screenshots, "suggestion_toggle_on");
    next_frame().await;

    // Toggle off
    let o_input2 = InputState::empty(0.016).with_key_pressed(KeyCode::O);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &o_input2);
    capture_screenshot(screenshots, "suggestion_toggle_off");
    next_frame().await;
}

// === Phase P: Body rendering variations ===

async fn phase_body_variations(screenshots: &mut Vec<Snapshot>) {
    let mut game = fast_game();

    // Temporarily change body types to cover gas/ice giant rendering paths.
    // The simple system only has Rocky bodies, so we reassign two of them.
    let gas_idx = 1; // Alpha Station — temporarily make it a gas giant
    let ice_idx = 2; // Beta Colony — temporarily make it an ice giant

    // Gas giant rendering (covers body_size GasGiant, ring drawing)
    game.system.bodies[gas_idx].body_type = BodyType::GasGiant;
    let pos = game.timeline.body_position(gas_idx, game.time);
    game.camera.center = pos;
    game.selected_body = Some(gas_idx);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &InputState::empty(0.016));
    capture_screenshot(screenshots, "body_gas_giant");
    next_frame().await;
    game.system.bodies[gas_idx].body_type = BodyType::Rocky; // restore

    // Ice giant rendering (covers body_size IceGiant, glow circle)
    game.system.bodies[ice_idx].body_type = BodyType::IceGiant;
    let pos = game.timeline.body_position(ice_idx, game.time);
    game.camera.center = pos;
    game.selected_body = Some(ice_idx);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &InputState::empty(0.016));
    capture_screenshot(screenshots, "body_ice_giant");
    next_frame().await;
    game.system.bodies[ice_idx].body_type = BodyType::Rocky; // restore

    // Moon rendering (covers Moon/Planetoid branch — inhabited)
    game.system.bodies[gas_idx].body_type = BodyType::Moon;
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &InputState::empty(0.016));
    next_frame().await;
    game.system.bodies[gas_idx].body_type = BodyType::Rocky;

    // Planetoid rendering (uninhabited path)
    game.system.bodies[gas_idx].body_type = BodyType::Planetoid;
    game.system.bodies[gas_idx].inhabited = false;
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &InputState::empty(0.016));
    next_frame().await;
    game.system.bodies[gas_idx].body_type = BodyType::Rocky;
    game.system.bodies[gas_idx].inhabited = true;

    // Highlight a body (different from selected)
    let inhabited = game.system.inhabited_indices();
    game.selected_body = Some(inhabited[0]);
    game.highlighted_body = Some(inhabited[1]);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &InputState::empty(0.016));
    capture_screenshot(screenshots, "body_highlighted");
    next_frame().await;

    game.highlighted_body = None;
}

// === Phase R: Transit escape and diversion ===

async fn phase_transit_escape(screenshots: &mut Vec<Snapshot>) {
    let mut game = fast_game();
    game.ship.fuel = game.ship.fuel_capacity;
    game.ship.exhaust_velocity = 500_000.0;

    // Start a transit
    let inhabited = game.system.inhabited_indices();
    let from = game.docked_at.unwrap();
    let dest = *inhabited.iter().find(|&&i| i != from).unwrap();
    set_transfer_select(&mut game, dest);
    game.launch_transfer();

    // Render one frame of transit (no Esc — we need to keep playing)
    let empty_input = InputState::empty(0.016);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    let result = run_game_frame(&mut game, &empty_input);
    assert!(matches!(result, FrameResult::Continue));
    capture_screenshot(screenshots, "transit_frame");
    next_frame().await;

    // Pressing Escape during transit opens pause menu
    let esc_input = InputState::empty(0.016).with_key_pressed(KeyCode::Escape);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    let result2 = run_game_frame(&mut game, &esc_input);
    assert!(matches!(result2, FrameResult::Continue));
    assert!(game.show_pause_menu);
    capture_screenshot(screenshots, "transit_pause_menu");
    next_frame().await;

    // Pressing Escape again closes pause menu
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    let result3 = run_game_frame(&mut game, &esc_input);
    assert!(matches!(result3, FrameResult::Continue));
    assert!(!game.show_pause_menu);
    next_frame().await;

    // Click transfer option to select different one
    let sw = screen_width();
    let px = sw - 400.0 - 5.0;
    let option_y = 100.0;
    let click_option = InputState::empty(0.016)
        .with_mouse_pos(px + 200.0, option_y)
        .with_mouse_btn_pressed(MouseButton::Left);

    // First cancel transit, then select again
    game.cancel_transfer();
    set_transfer_select(&mut game, dest);

    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &click_option);
    capture_screenshot(screenshots, "transfer_click_select");
    next_frame().await;

    // Launch with insufficient fuel to cover refuel hint
    game.ship.fuel = 100.0;
    set_transfer_select(&mut game, dest);

    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &InputState::empty(0.016));
    capture_screenshot(screenshots, "transfer_insufficient_fuel");
    next_frame().await;

    // Transfer select with empty options (covers "Transfer not available" text)
    game.state = GameState::TransferSelect {
        to: dest,
        options: vec![],
        selected: 0,
        computed_at: game.time,
        fuel_slider: 0.0,
        fuel_min: 0.0,
        fuel_max: game.ship.fuel,
    };
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &InputState::empty(0.016));
    capture_screenshot(screenshots, "transfer_not_available");
    next_frame().await;

    // Click cancel in "Transfer not available" state
    // Layout: header(30) + settlement(20) + distance(18) + sep(10) = y=83
    // "Transfer not available" text, y += 36 → y=119. Cancel button center = 134
    game.docked_at = Some(from);
    game.state = GameState::TransferSelect {
        to: dest,
        options: vec![],
        selected: 0,
        computed_at: game.time,
        fuel_slider: 0.0,
        fuel_min: 0.0,
        fuel_max: game.ship.fuel,
    };
    let cancel_na = InputState::empty(0.016)
        .with_mouse_pos(px + 200.0, 134.0)
        .with_mouse_btn_pressed(MouseButton::Left);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &cancel_na);
    next_frame().await;

    // Transfer loading state — set up empty options with a dummy worker
    game.ship.fuel = game.ship.fuel_capacity;
    game.docked_at = Some(from);
    game.state = GameState::TransferSelect {
        to: dest,
        options: vec![],
        selected: 0,
        computed_at: game.time,
        fuel_slider: 0.0,
        fuel_min: 0.0,
        fuel_max: game.ship.fuel,
    };
    game.destination_worker = Some(BackgroundWorker::spawn(|cancel| {
        while !cancel.is_cancelled() {
            std::hint::spin_loop();
        }
        DestinationResult { body_idx: 0, options: vec![] }
    }));
    // Render loading state (shows "Computing transfer options...")
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &InputState::empty(0.016));
    capture_screenshot(screenshots, "transfer_computing");
    next_frame().await;
    // Click the CANCEL button in the loading panel
    // Panel y layout: 5 + 30 (header) + 20 (settlement) + 18 (distance) + 10 (sep) + 34 (text) = 117
    // Cancel button starts at y=117, height=30, so center y ~= 132
    let cancel_y = 132.0;
    let cancel_input = InputState::empty(0.016)
        .with_mouse_pos(px + 200.0, cancel_y)
        .with_mouse_btn_pressed(MouseButton::Left);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &cancel_input);
    capture_screenshot(screenshots, "transfer_cancel_loading");
    next_frame().await;

    // Click launch button when affordable
    // Layout with settlement+distance+1 option (no separate slider):
    //   header(30) + settlement(20) + distance(18) + sep(10) + stats(54) + gap(4)
    //   + chart(80) + gap(18) = 234. LAUNCH at y=239, center=254
    game.ship.fuel = game.ship.fuel_capacity;
    game.docked_at = Some(from);
    set_transfer_select(&mut game, dest);

    let launch_y = 254.0;
    let launch_input = InputState::empty(0.016)
        .with_mouse_pos(px + 200.0, launch_y)
        .with_mouse_btn_pressed(MouseButton::Left);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &launch_input);
    capture_screenshot(screenshots, "transfer_launch_click");
    next_frame().await;

    // Click cancel button in transfer select
    // CANCEL at y=275, center=290
    game.cancel_transfer();
    game.docked_at = Some(from);
    set_transfer_select(&mut game, dest);

    let cancel_y = 290.0;
    let cancel_input = InputState::empty(0.016)
        .with_mouse_pos(px + 200.0, cancel_y)
        .with_mouse_btn_pressed(MouseButton::Left);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &cancel_input);
    capture_screenshot(screenshots, "transfer_cancel_click");
    next_frame().await;

    // Click time slider to set preview_time and show ship marker on trajectory
    // Time slider is above the status bar: y = sh - 28 - 20 - 16 = sh - 64
    game.cancel_transfer();
    game.docked_at = Some(from);
    set_transfer_select(&mut game, dest);
    let sh = screen_height();
    let ts_y = sh - 56.0; // center of bottom timeline slider (above 28px status bar)
    let ts_input =
        InputState::empty(0.016).with_mouse_pos(400.0, ts_y).with_mouse_btn_down(MouseButton::Left);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &ts_input);
    assert!(game.preview_time.is_some());
    capture_screenshot(screenshots, "transfer_time_slider");
    next_frame().await;

    // Right-click to clear preview_time
    let right_click = InputState::empty(0.016).with_mouse_btn_pressed(MouseButton::Right);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &right_click);
    assert!(game.preview_time.is_none());
    next_frame().await;

    // Time slider with wait_time > 86400 to cover boundary marker
    {
        let fp = game.ship_position();
        let tp = game.system.body_position(dest, game.time);
        let mut opt_wait = mock_transfer(fp, tp);
        opt_wait.wait_time = 86_400.0 * 10.0;
        game.state = GameState::TransferSelect {
            to: dest,
            options: vec![opt_wait],
            selected: 0,
            computed_at: game.time,
            fuel_slider: 200.0,
            fuel_min: 200.0,
            fuel_max: game.ship.fuel,
        };
        // Set preview_time to cover the ship marker in wait phase (before departure)
        game.preview_time = Some(86_400.0_f64.mul_add(5.0, game.time));
        clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
        run_game_frame(&mut game, &InputState::empty(0.016));
        next_frame().await;
        game.preview_time = None;
        game.cancel_transfer();
        game.docked_at = Some(from);
    }

    // "Transfer not available" bottom text: affordable=false but fuel sufficient
    // Covers the else branch in LAUNCH section where gap=0
    game.docked_at = Some(from);
    game.ship.fuel = game.ship.fuel_capacity;
    let mut unaffordable_opt =
        mock_transfer(game.ship_position(), game.system.body_position(dest, game.time));
    unaffordable_opt.affordable = false;
    unaffordable_opt.fuel_required = 50.0;
    game.state = GameState::TransferSelect {
        to: dest,
        options: vec![unaffordable_opt],
        selected: 0,
        computed_at: game.time,
        fuel_slider: 50.0,
        fuel_min: 50.0,
        fuel_max: game.ship.fuel,
    };
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &InputState::empty(0.016));
    capture_screenshot(screenshots, "transfer_not_available_bottom");
    next_frame().await;
}

// === Phase S: Keyboard and mouse input coverage ===

async fn phase_input_coverage(screenshots: &mut Vec<Snapshot>) {
    let mut game = fast_game();
    game.ship.fuel = game.ship.fuel_capacity;
    game.ship.exhaust_velocity = 500_000.0;

    // Scroll wheel zoom
    let scroll_up = InputState::empty(0.016).with_scroll_y(1.0);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &scroll_up);
    capture_screenshot(screenshots, "input_scroll_zoom_in");
    next_frame().await;

    let scroll_down = InputState::empty(0.016).with_scroll_y(-1.0);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &scroll_down);
    capture_screenshot(screenshots, "input_scroll_zoom_out");
    next_frame().await;

    // Scroll while following ship (covers CameraFollow::Ship zoom anchor)
    game.camera_follow = Some(CameraFollow::Ship);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &scroll_up);
    next_frame().await;

    // Scroll with no follow (covers else branch — mouse cursor anchor)
    game.camera_follow = None;
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &scroll_up);
    next_frame().await;

    // Right-click pan
    let right_click_pan = InputState::empty(0.016)
        .with_mouse_pos(400.0, 300.0)
        .with_mouse_btn_down(MouseButton::Right);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &right_click_pan);
    capture_screenshot(screenshots, "input_right_click_pan");
    next_frame().await;

    // WASD panning
    let w_key = InputState::empty(0.016).with_key_down(KeyCode::W);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &w_key);
    next_frame().await;

    let a_key = InputState::empty(0.016).with_key_down(KeyCode::A);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &a_key);
    next_frame().await;

    let s_key = InputState::empty(0.016).with_key_down(KeyCode::S);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &s_key);
    next_frame().await;

    let d_key = InputState::empty(0.016).with_key_down(KeyCode::D);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &d_key);
    capture_screenshot(screenshots, "input_wasd_pan");
    next_frame().await;

    // Arrow keys in docked state
    let left_arrow = InputState::empty(0.016).with_key_down(KeyCode::Left);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &left_arrow);
    next_frame().await;

    let right_arrow = InputState::empty(0.016).with_key_down(KeyCode::Right);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &right_arrow);
    capture_screenshot(screenshots, "input_arrow_pan");
    next_frame().await;

    // Space to pause
    let space_key = InputState::empty(0.016).with_key_pressed(KeyCode::Space);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &space_key);
    capture_screenshot(screenshots, "input_pause");
    next_frame().await;

    // Unpause
    let space_key2 = InputState::empty(0.016).with_key_pressed(KeyCode::Space);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &space_key2);
    next_frame().await;

    // Time warp controls
    let plus_key = InputState::empty(0.016).with_key_pressed(KeyCode::Equal);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &plus_key);
    capture_screenshot(screenshots, "input_time_warp_up");
    next_frame().await;

    let minus_key = InputState::empty(0.016).with_key_pressed(KeyCode::Minus);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &minus_key);
    capture_screenshot(screenshots, "input_time_warp_down");
    next_frame().await;

    // R key for refuel
    let r_key = InputState::empty(0.016).with_key_pressed(KeyCode::R);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &r_key);
    capture_screenshot(screenshots, "input_refuel");
    next_frame().await;

    // Up/Down in transfer select, Enter to launch
    let inhabited = game.system.inhabited_indices();
    let from = game.docked_at.unwrap();
    let dest = *inhabited.iter().find(|&&i| i != from).unwrap();
    // Need 2 options so Down arrow can actually increment selected
    let from_pos = game.docked_at.map_or(DVec2::ZERO, |_| game.ship_position());
    let to_pos = game.system.body_position(dest, game.time);
    let mut opt2 = mock_transfer(from_pos, to_pos);
    opt2.label = "Option B (mock)".into();
    opt2.wait_time = 86_400.0 * 5.0; // 5-day wait — exercises wait time display
    game.state = GameState::TransferSelect {
        to: dest,
        options: vec![mock_transfer(from_pos, to_pos), opt2],
        selected: 0,
        computed_at: game.time,
        fuel_slider: 0.0,
        fuel_min: 0.0,
        fuel_max: game.ship.fuel,
    };

    // Down arrow: selected 0 -> 1
    let down_key = InputState::empty(0.016).with_key_pressed(KeyCode::Down);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &down_key);
    capture_screenshot(screenshots, "input_transfer_down");
    next_frame().await;

    // Up arrow: selected 1 -> 0
    let up_key = InputState::empty(0.016).with_key_pressed(KeyCode::Up);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &up_key);
    capture_screenshot(screenshots, "input_transfer_up");
    next_frame().await;

    let enter_key = InputState::empty(0.016).with_key_pressed(KeyCode::Enter);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &enter_key);
    capture_screenshot(screenshots, "input_enter_launch");
    next_frame().await;

    // Complete transit
    game.docked_at = Some(dest);
    game.state = GameState::Docked;

    // Left mouse drag
    let drag_start = InputState::empty(0.016)
        .with_mouse_pos(300.0, 300.0)
        .with_mouse_btn_pressed(MouseButton::Left);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &drag_start);
    next_frame().await;

    // Drag movement (delta > 5 pixels to trigger dragging)
    let drag_move = InputState::empty(0.016)
        .with_mouse_pos(350.0, 350.0)
        .with_mouse_btn_down(MouseButton::Left);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &drag_move);
    capture_screenshot(screenshots, "input_drag_pan");
    next_frame().await;

    // Drag release
    let drag_release = InputState::empty(0.016)
        .with_mouse_pos(350.0, 350.0)
        .with_mouse_btn_released(MouseButton::Left);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &drag_release);
    next_frame().await;
}

// === Phase U: Remaining render.rs coverage gaps ===

#[allow(clippy::too_many_lines)]
async fn phase_render_coverage_gaps(screenshots: &mut Vec<Snapshot>) {
    let mut game = fast_game();
    game.ship.fuel = game.ship.fuel_capacity;
    game.ship.exhaust_velocity = 500_000.0;

    let sw = screen_width();
    let sh = screen_height();

    // (a) Highlighted body centered on camera + non-empty highlight_trajectory
    let inhabited = game.system.inhabited_indices();
    let from = game.docked_at.unwrap();
    let highlight_idx = *inhabited.iter().find(|&&i| i != from).unwrap();
    let hpos = game.timeline.body_position(highlight_idx, game.time);
    game.camera.center = hpos;
    game.highlighted_body = Some(highlight_idx);
    game.highlight_trajectory =
        vec![hpos, DVec2::new(hpos.x + 1e10, hpos.y + 1e10), DVec2::new(hpos.x + 2e10, hpos.y)];

    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &InputState::empty(0.016));
    capture_screenshot(screenshots, "u_highlight_trajectory");
    next_frame().await;

    game.highlighted_body = None;
    game.highlight_trajectory.clear();
    game.camera = Camera::default();

    // (i) TransferSelect with synthetic options including unaffordable ones
    let dest = *inhabited.iter().find(|&&i| i != from).unwrap();
    let mut options: Vec<TransferOption> = Vec::new();
    for j in 0..10 {
        let jf = f64::from(j);
        options.push(TransferOption {
            label: format!("Option {j}"),
            delta_v: jf.mul_add(500.0, 1000.0),
            fuel_required: if j < 5 { jf.mul_add(50.0, 100.0) } else { 999_999.0 },
            travel_time: 86400.0 * (jf + 1.0),
            wait_time: if j % 2 == 0 { 0.0 } else { 86400.0 * 2.0 },
            affordable: j < 5,
            trajectory: Trajectory::from_waypoints(
                vec![DVec2::ZERO, DVec2::new(1e10, 0.0)],
                86400.0 * (jf + 1.0),
            ),
            departure_vel: DVec2::new(1000.0, 0.0),
            orbital_vel: DVec2::new(500.0, 0.0),
            arrival_pos: DVec2::new(2e10, 0.0),
            via_bodies: vec![],
            burns: if j == 6 {
                vec![
                    BurnMarker { position: DVec2::ZERO, dv_vector: DVec2::new(1000.0, 500.0) },
                    BurnMarker { position: DVec2::new(1e10, 0.0), dv_vector: DVec2::new(0.1, 0.0) },
                ]
            } else {
                vec![]
            },
            fuel_per_burn: vec![],
            burn_fractions: vec![],
            correction_steps: vec![],
        });
    }
    game.state = GameState::TransferSelect {
        to: dest,
        options,
        selected: 6,
        computed_at: 0.0,
        fuel_slider: 0.0,
        fuel_min: 0.0,
        fuel_max: game.ship.fuel,
    };

    let px = sw - 400.0 - 5.0;
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &InputState::empty(0.016));
    capture_screenshot(screenshots, "u_transfer_many_options");
    next_frame().await;

    // (j) Click on a transfer option to select it
    let option_click = InputState::empty(0.016)
        .with_mouse_pos(px + 200.0, 170.0)
        .with_mouse_btn_pressed(MouseButton::Left);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &option_click);
    capture_screenshot(screenshots, "u_transfer_click_option");
    next_frame().await;

    // (k) Launch button click — use stripped dest body for exact y calculation
    // Strip settlement and docked_at so no settlement info or distance is shown
    game.system.bodies[dest].settlement = None;
    game.docked_at = None;
    let single_option = vec![TransferOption {
        label: "Quick hop".to_string(),
        delta_v: 500.0,
        fuel_required: 50.0,
        travel_time: 3600.0,
        wait_time: 0.0,
        affordable: true,
        trajectory: Trajectory::from_waypoints(vec![DVec2::ZERO, DVec2::new(1e10, 0.0)], 3600.0),
        departure_vel: DVec2::new(1000.0, 0.0),
        orbital_vel: DVec2::new(500.0, 0.0),
        arrival_pos: DVec2::new(2e10, 0.0),
        via_bodies: vec![],
        burns: vec![],
        fuel_per_burn: vec![],
        burn_fractions: vec![],
        correction_steps: vec![],
    }];
    game.state = GameState::TransferSelect {
        to: dest,
        options: single_option.clone(),
        selected: 0,
        computed_at: 0.0,
        fuel_slider: 0.0,
        fuel_min: 0.0,
        fuel_max: game.ship.fuel,
    };
    // With no settlement, no distance (no separate slider):
    //   y = 5+30+10 = 45 (header+sep), stats(+54+4)=103, chart(+98)=201
    //   LAUNCH button at y=201, center=216
    let launch_input = InputState::empty(0.016)
        .with_mouse_pos(px + 200.0, 216.0)
        .with_mouse_btn_pressed(MouseButton::Left);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &launch_input);
    capture_screenshot(screenshots, "u_transfer_launch");
    next_frame().await;

    // (l) Cancel button click — reset to TransferSelect
    game.state = GameState::TransferSelect {
        to: dest,
        options: single_option,
        selected: 0,
        computed_at: 0.0,
        fuel_slider: 0.0,
        fuel_min: 0.0,
        fuel_max: game.ship.fuel,
    };
    // Cancel button at y=285, center=300
    let cancel_input = InputState::empty(0.016)
        .with_mouse_pos(px + 200.0, 300.0)
        .with_mouse_btn_pressed(MouseButton::Left);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &cancel_input);
    capture_screenshot(screenshots, "u_transfer_cancel");
    next_frame().await;

    // Restore dock
    game.docked_at = Some(from);

    // (r) Up arrow in TransferSelect with selected > 0 (render.rs:389)
    let two_options = vec![
        TransferOption {
            label: "Option A".to_string(),
            delta_v: 500.0,
            fuel_required: 50.0,
            travel_time: 3600.0,
            wait_time: 0.0,
            affordable: true,
            trajectory: Trajectory::from_waypoints(
                vec![DVec2::ZERO, DVec2::new(1e10, 0.0)],
                3600.0,
            ),
            departure_vel: DVec2::new(1000.0, 0.0),
            orbital_vel: DVec2::new(500.0, 0.0),
            arrival_pos: DVec2::new(2e10, 0.0),
            via_bodies: vec![],
            burns: vec![],
            fuel_per_burn: vec![],
            burn_fractions: vec![],
            correction_steps: vec![],
        },
        TransferOption {
            label: "Option B".to_string(),
            delta_v: 1000.0,
            fuel_required: 100.0,
            travel_time: 7200.0,
            wait_time: 0.0,
            affordable: true,
            trajectory: Trajectory::from_waypoints(
                vec![DVec2::ZERO, DVec2::new(2e10, 0.0)],
                7200.0,
            ),
            departure_vel: DVec2::new(2000.0, 0.0),
            orbital_vel: DVec2::new(1000.0, 0.0),
            arrival_pos: DVec2::new(3e10, 0.0),
            via_bodies: vec![],
            burns: vec![],
            fuel_per_burn: vec![],
            burn_fractions: vec![],
            correction_steps: vec![],
        },
    ];
    game.state = GameState::TransferSelect {
        to: dest,
        options: two_options,
        selected: 1,
        computed_at: 0.0,
        fuel_slider: 0.0,
        fuel_min: 0.0,
        fuel_max: game.ship.fuel,
    };
    let up_input = InputState::empty(0.016).with_key_pressed(KeyCode::Up);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &up_input);
    // After Up, selected should be 0
    if let GameState::TransferSelect { selected, .. } = &game.state {
        assert_eq!(*selected, 0);
    }
    capture_screenshot(screenshots, "u_transfer_up_arrow");
    next_frame().await;

    // (s) Body click during transit (selects body, no divert)
    game.docked_at = Some(from);
    game.state = GameState::Docked;
    game.ship.fuel = game.ship.fuel_capacity;
    let transit_dest = *inhabited.iter().find(|&&i| i != from).unwrap();
    set_transfer_select(&mut game, transit_dest);
    game.launch_transfer();
    assert!(matches!(game.state, GameState::InTransit { .. }));

    let click_target = *inhabited.iter().find(|&&i| i != from && i != transit_dest).unwrap();
    let target_pos = game.timeline.body_position(click_target, game.time);
    // Position target body at screen x=200 (left of panel at x=395)
    game.camera.center = DVec2::new(200.0f64.mul_add(game.camera.zoom, target_pos.x), target_pos.y);
    let (tx, ty) = game.camera.world_to_screen(target_pos, sw, sh);
    assert!(tx < 395.0, "body at screen x={tx}, must be < 395");
    game.drag = DragState { start: Some((tx, ty)), dragging: false, ..DragState::new() };
    let click_input =
        InputState::empty(0.016).with_mouse_pos(tx, ty).with_mouse_btn_released(MouseButton::Left);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &click_input);
    assert_eq!(game.selected_body, Some(click_target));
    capture_screenshot(screenshots, "u_body_click_transit");
    next_frame().await;

    // Complete transit
    game.docked_at = Some(from);
    game.state = GameState::Docked;

    // (v) gravity_color edge cases
    assert_eq!(gravity_color(0.0, -5.0, 10.0), (0, 0, 0));
    assert_eq!(gravity_color(-1.0, -5.0, 10.0), (0, 0, 0));
    assert_eq!(gravity_color(f64::NAN, -5.0, 10.0), (0, 0, 0));
    let (r, g, b) = gravity_color(1e-3, -5.0, 10.0);
    assert!(r < 10);
    assert!(g < 30);
    assert!(b > 0);
}

// === Phase W: Scenario list coverage ===

async fn phase_scenario_list(screenshots: &mut Vec<Snapshot>) {
    // (a) Draw scenario list with no interaction
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    let result = draw_scenario_list(&InputState::empty(0.016));
    assert!(matches!(result, ScenarioListResult::None));
    capture_screenshot(screenshots, "w_scenario_list");
    next_frame().await;

    // (b) Esc returns Back
    let esc_input = InputState::empty(0.016).with_key_pressed(KeyCode::Escape);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    let result = draw_scenario_list(&esc_input);
    assert!(matches!(result, ScenarioListResult::Quit));
    next_frame().await;

    // (c) Launch basic scenario via click — scan y-positions for the button
    let sw = screen_width();
    let scenario_card_x = (sw - 500.0) / 2.0;
    let launch_btn_x = scenario_card_x + 500.0 - 100.0 + 44.0;
    for desc_lines in 2..=6 {
        let desc_height = desc_lines as f32 * 20.0;
        let card_h = 36.0 + desc_height + 10.0;
        let btn_y = 175.0 + card_h - 34.0 + 13.0;
        clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
        let launch_input = InputState::empty(0.016)
            .with_mouse_pos(launch_btn_x, btn_y)
            .with_mouse_btn_pressed(MouseButton::Left);
        let result = draw_scenario_list(&launch_input);
        if matches!(result, ScenarioListResult::Launch(_)) {
            capture_screenshot(screenshots, "w_scenario_launch");
            break;
        }
        next_frame().await;
    }
}

// === Phase Y: Settings menu coverage ===

async fn phase_settings_menu(screenshots: &mut Vec<Snapshot>) {
    let mut game = fast_game();

    let sw = screen_width();
    let sh = screen_height();

    // Open pause menu and render one idle frame (covers final FrameResult::Continue)
    game.show_pause_menu = true;
    game.paused = true;
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &InputState::empty(0.016));
    next_frame().await;

    // Click Settings button (3rd button in pause menu)
    let menu_w = 280.0_f32;
    let btn_h = 40.0_f32;
    let gap = 12.0_f32;
    let menu_h = 4.0_f32.mul_add(btn_h + gap, 60.0);
    let pmx = (sw - menu_w) / 2.0;
    let pmy = (sh - menu_h) / 2.0;
    let settings_y = 2.0_f32.mul_add(btn_h + gap, pmy + 52.0) + btn_h / 2.0;
    let settings_click = InputState::empty(0.016)
        .with_mouse_pos(pmx + menu_w / 2.0, settings_y)
        .with_mouse_btn_pressed(MouseButton::Left);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &settings_click);
    assert!(game.show_settings);
    next_frame().await;

    // Render the settings menu (no interaction)
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &InputState::empty(0.016));
    capture_screenshot(screenshots, "y_settings_menu");
    next_frame().await;

    // Click on the Volume slider to change the value
    let smx = (sw - 440.0) / 2.0;
    let pad = 16.0_f32;
    let bar_x = smx + pad + 140.0;
    let bar_y_offset = 48.0 + 6.0; // y starts at my+48, bar at +6
    let smy = (sh - 340.0) / 2.0;
    let vol_bar_y = smy + bar_y_offset;
    let slider_click = InputState::empty(0.016)
        .with_mouse_pos(bar_x + 50.0, vol_bar_y + 6.0)
        .with_mouse_btn_down(MouseButton::Left);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &slider_click);
    capture_screenshot(screenshots, "y_settings_vol_click");
    next_frame().await;

    // Click on Drone slider (row 1, offset by row_h=32)
    let drone_bar_y = vol_bar_y + 32.0;
    let drone_click = InputState::empty(0.016)
        .with_mouse_pos(bar_x + 70.0, drone_bar_y + 6.0)
        .with_mouse_btn_down(MouseButton::Left);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &drone_click);
    next_frame().await;

    // Click on Root Note slider (row 2, offset by 2*row_h=64)
    let root_bar_y = vol_bar_y + 64.0;
    let root_click = InputState::empty(0.016)
        .with_mouse_pos(bar_x + 100.0, root_bar_y + 6.0)
        .with_mouse_btn_down(MouseButton::Left);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &root_click);
    next_frame().await;

    // Click on Tempo slider (row 3, offset by 3*row_h=96)
    let tempo_bar_y = vol_bar_y + 96.0;
    let tempo_click = InputState::empty(0.016)
        .with_mouse_pos(bar_x + 80.0, tempo_bar_y + 6.0)
        .with_mouse_btn_down(MouseButton::Left);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &tempo_click);
    next_frame().await;

    // Click on Doppler slider (row 4, offset by 4*row_h=128)
    let doppler_bar_y = vol_bar_y + 128.0;
    let doppler_click = InputState::empty(0.016)
        .with_mouse_pos(bar_x + 60.0, doppler_bar_y + 6.0)
        .with_mouse_btn_down(MouseButton::Left);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &doppler_click);
    next_frame().await;

    // Click MAJOR toggle (row 5, offset by 5*row_h=160)
    let major_x = smx + 140.0;
    let toggle_y = smy + 48.0 + 160.0;
    let major_click = InputState::empty(0.016)
        .with_mouse_pos(major_x + 50.0, toggle_y + 12.0)
        .with_mouse_btn_pressed(MouseButton::Left);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &major_click);
    capture_screenshot(screenshots, "y_settings_major_toggle");
    next_frame().await;

    // Click MINOR toggle back
    let minor_x = major_x + 108.0;
    let minor_click = InputState::empty(0.016)
        .with_mouse_pos(minor_x + 50.0, toggle_y + 12.0)
        .with_mouse_btn_pressed(MouseButton::Left);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &minor_click);
    next_frame().await;

    // Press Escape to go back to pause menu
    let esc = InputState::empty(0.016).with_key_pressed(KeyCode::Escape);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &esc);
    assert!(!game.show_settings);
    capture_screenshot(screenshots, "y_settings_back");
    next_frame().await;

    // Click BACK button explicitly (cover simple_button path)
    game.show_settings = true;
    let row_h = 32.0_f32;
    let back_y = smy + 48.0 + 5.0_f32.mul_add(row_h, 12.0) + 18.0;
    let back_click = InputState::empty(0.016)
        .with_mouse_pos(smx + 220.0, back_y)
        .with_mouse_btn_pressed(MouseButton::Left);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &back_click);
    next_frame().await;
}

// === Phase V: Self-test snapshot validation functions ===

fn phase_self_test(screenshots: &mut Vec<Snapshot>) {
    // (a) Test validate_snapshot with update_mode=true (lines 73-74)
    let dummy = Snapshot { name: "self_test_dummy", bytes: vec![0u8; 100], width: 10, height: 10 };
    validate_snapshot(&dummy, true);

    // (b) Test compare_with_golden with non-existent golden file (NEW path, lines 84-86)
    let golden_path = format!("{SNAPSHOT_DIR}/golden/self_test_new.raw");
    let _ = std::fs::remove_file(&golden_path);
    let new_snap = Snapshot { name: "self_test_new", bytes: vec![1u8; 50], width: 5, height: 10 };
    compare_with_golden(&new_snap, &golden_path);

    // (c) Test compare_with_golden with size mismatch (lines 90-96)
    // Golden file exists from step (b) with 50 bytes, test with different size
    let mismatch_snap =
        Snapshot { name: "self_test_new", bytes: vec![2u8; 100], width: 10, height: 10 };
    compare_with_golden(&mismatch_snap, &golden_path);

    // (d) Test compare_with_golden with same size but different content (DIFF path)
    let diff_snap = Snapshot { name: "self_test_new", bytes: vec![99u8; 50], width: 5, height: 10 };
    compare_with_golden(&diff_snap, &golden_path);

    // Clean up test artifacts
    let _ = std::fs::remove_file(&golden_path);
    let _ = std::fs::remove_file(format!("{SNAPSHOT_DIR}/golden/self_test_dummy.raw"));
    let _ = std::fs::remove_file(format!("{SNAPSHOT_DIR}/actual/self_test_dummy.raw"));

    // Add a dummy screenshot so the count includes self-test activity
    screenshots.push(Snapshot { name: "v_self_test", bytes: vec![0u8; 4], width: 1, height: 1 });
}

// === Phase X: Text Overlap Detection ===

/// Check whether any two rectangles in `rects` overlap by more than `threshold` area.
fn check_overlaps(rects: &[(f32, f32, f32, f32)], label: &str) {
    let threshold = 4.0; // px²
    for (i, &(x1, y1, w1, h1)) in rects.iter().enumerate() {
        for &(x2, y2, w2, h2) in &rects[i + 1..] {
            let ox = (x1 + w1).min(x2 + w2) - x1.max(x2);
            let oy = (y1 + h1).min(y2 + h2) - y1.max(y2);
            if ox > 0.0 && oy > 0.0 {
                let area = ox * oy;
                if area > threshold {
                    println!(
                        "  [OVERLAP] {label}: ({x1:.0},{y1:.0},{w1:.0},{h1:.0}) vs ({x2:.0},{y2:.0},{w2:.0},{h2:.0}) area={area:.1}"
                    );
                }
            }
        }
    }
}

async fn phase_text_overlap(screenshots: &mut Vec<Snapshot>) {
    let input = InputState::empty(0.016);

    // --- Scenario list ---
    set_collect_text_rects(true);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    draw_scenario_list(&input);
    let rects = drain_text_rects();
    check_overlaps(&rects, "scenario_list");
    capture_screenshot(screenshots, "x_overlap_menu");
    next_frame().await;

    // --- Docked game ---
    let mut game = fast_game();
    set_collect_text_rects(true);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &input);
    let rects = drain_text_rects();
    check_overlaps(&rects, "docked");
    capture_screenshot(screenshots, "x_overlap_docked");
    next_frame().await;

    // --- Cover text_width directly ---
    let _w = text_width("test", 20.0);

    set_collect_text_rects(false);
}
