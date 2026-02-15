//! Screenshot integration test for full render coverage.
//!
//! Runs under `xvfb-run` to get a real GL context, drives through
//! the game with synthetic inputs, exercises all render.rs code paths,
//! and captures screenshots at key checkpoints for snapshot comparison.

use glam::DVec2;
use gravity_game::test_harness::{
    drain_text_rects, draw_arrowhead, draw_main_menu, draw_new_game_config, gravity_color,
    init_font, menu_button, run_game_frame, set_collect_text_rects, step_app, text_width,
    window_conf, wrap_text, AppScreen, BackgroundWorker, BodyType, BurnMarker, Camera,
    CameraFollow, DestinationResult, DragState, FrameResult, Game, GameConfig, GameState,
    InputState, MenuChoice, Modal, NewGameConfigResult, NewGameSettings, NotificationLevel, Route,
    SolarSystem, Trajectory, TransferOption,
};
use macroquad::prelude::*;
use std::path::Path;

const SNAPSHOT_DIR: &str = "tests/snapshots";

/// Create a fast small-system game for screenshot testing.
/// Uses tutorial geometry (4 bodies) — no gas giants means slingshot
/// computation returns instantly while still exercising all render paths.
fn fast_game() -> Game {
    let system = SolarSystem::generate_tutorial();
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
    }
}

/// Put a game into `TransferSelect` state without running physics.
fn set_transfer_select(game: &mut Game, to: usize) {
    let from_pos = game.docked_at.map_or(DVec2::ZERO, |_| game.ship_position());
    let to_pos = game.system.body_position(to, game.time);
    game.state = GameState::TransferSelect {
        to,
        options: vec![mock_transfer(from_pos, to_pos)],
        selected: 0,
        computed_at: game.time,
    };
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
    // PHASE A: Main Menu coverage
    // =========================================================
    phase_main_menu(&mut screenshots).await;

    // =========================================================
    // PHASE B: New Game Config screen
    // =========================================================
    phase_new_game_config(&mut screenshots).await;

    // =========================================================
    // PHASE C: Basic gameplay (docked, ship stats)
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
    // PHASE G: Ship stats panel (Ship modal shows ship info)
    // =========================================================
    phase_upgrades(&mut screenshots).await;

    // =========================================================
    // PHASE H: Route planning
    // =========================================================
    phase_route_planning(&mut screenshots).await;

    // =========================================================
    // PHASE I: step_app() and window_conf() coverage
    // =========================================================
    Box::pin(phase_step_app(&mut screenshots)).await;

    // =========================================================
    // PHASE K: NEW - Modal interactions (open, dismiss)
    // =========================================================
    phase_modal_interactions(&mut screenshots).await;

    // =========================================================
    // PHASE L: NEW - Map click interactions (select bodies, divert)
    // =========================================================
    phase_map_clicks(&mut screenshots).await;

    // =========================================================
    // PHASE M: NEW - Suggestion interactions (click, dismiss)
    // =========================================================
    phase_suggestion_clicks(&mut screenshots).await;

    // =========================================================
    // PHASE N: NEW - Route switching and clearing
    // =========================================================
    phase_route_interactions(&mut screenshots).await;

    // =========================================================
    // PHASE P: NEW - Body rendering variations (gas/ice giants, highlighted)
    // =========================================================
    phase_body_variations(&mut screenshots).await;

    // =========================================================
    // PHASE R: NEW - Transit escape and diversion
    // =========================================================
    phase_transit_escape(&mut screenshots).await;

    // =========================================================
    // PHASE S: NEW - Keyboard and mouse input coverage
    // =========================================================
    phase_input_coverage(&mut screenshots).await;

    // =========================================================
    // PHASE T: NEW - Player age states (retired, dead)
    // =========================================================
    phase_player_age(&mut screenshots).await;

    // =========================================================
    // PHASE U: NEW - Remaining render.rs coverage gaps
    // =========================================================
    phase_render_coverage_gaps(&mut screenshots).await;

    // =========================================================
    // PHASE W: Scenario list coverage
    // =========================================================
    phase_scenario_list(&mut screenshots).await;

    // =========================================================
    // PHASE V: Self-test snapshot validation functions
    // =========================================================
    phase_self_test(&mut screenshots);

    // =========================================================
    // PHASE X: Text overlap detection
    // =========================================================
    phase_text_overlap(&mut screenshots).await;

    // =========================================================
    // PHASE Y: Slingshot flyby visual verification
    // =========================================================
    phase_slingshot_flyby(&mut screenshots).await;

    // =========================================================
    // Verify screenshots and generate report
    // =========================================================
    verify_screenshots(&screenshots, args.update_mode);
    generate_html_report(&screenshots);
}

// === Phase A: Main Menu ===

async fn phase_main_menu(screenshots: &mut Vec<Snapshot>) {
    let input = InputState::empty(0.016);

    // Main menu
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    let choice = draw_main_menu(&input);
    assert!(matches!(choice, MenuChoice::None));
    capture_screenshot(screenshots, "menu_main");
    next_frame().await;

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

    // Click on NEW GAME button (1st button)
    let sw = screen_width();
    let sh = screen_height();
    let cx = sw / 2.0;
    let cy = sh / 2.0;
    let btn_x = cx - 130.0;
    let btn_y = cy - 20.0;
    let click_input = InputState::empty(0.016)
        .with_mouse_pos(btn_x + 130.0, btn_y + 22.0)
        .with_mouse_btn_pressed(MouseButton::Left);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    let choice = draw_main_menu(&click_input);
    assert!(matches!(choice, MenuChoice::NewGame));
    next_frame().await;

    // Click on SCENARIOS button (2nd button)
    let scenarios_y = btn_y + 46.0 + 12.0;
    let click_input = InputState::empty(0.016)
        .with_mouse_pos(btn_x + 130.0, scenarios_y + 22.0)
        .with_mouse_btn_pressed(MouseButton::Left);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    let choice = draw_main_menu(&click_input);
    assert!(matches!(choice, MenuChoice::Scenarios));
    next_frame().await;

    // Click on QUIT button (3rd button)
    let quit_y = 2.0_f32.mul_add(46.0 + 12.0, btn_y);
    let click_input = InputState::empty(0.016)
        .with_mouse_pos(btn_x + 130.0, quit_y + 22.0)
        .with_mouse_btn_pressed(MouseButton::Left);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    let choice = draw_main_menu(&click_input);
    assert!(matches!(choice, MenuChoice::Quit));
    next_frame().await;
}

// === Phase B: New Game Config ===

async fn phase_new_game_config(screenshots: &mut Vec<Snapshot>) {
    let mut settings = NewGameSettings::default();
    let empty = InputState::empty(0.016);

    // Default config screen
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    let result = draw_new_game_config(&mut settings, &empty);
    assert!(matches!(result, NewGameConfigResult::None));
    capture_screenshot(screenshots, "new_game_config");
    next_frame().await;

    // Click BACK button (20..120 x 20..56)
    let back_click = InputState::empty(0.016)
        .with_mouse_pos(50.0, 40.0)
        .with_mouse_btn_pressed(MouseButton::Left);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    let result = draw_new_game_config(&mut settings, &back_click);
    assert!(matches!(result, NewGameConfigResult::Back));
    next_frame().await;

    // Click START GAME button with a seed (button is at bottom of screen)
    settings.seed_text = "42".to_string();
    let sw = screen_width();
    let sh = screen_height();
    let cx = sw / 2.0;
    let start_y = sh - 60.0;
    let click_input = InputState::empty(0.016)
        .with_mouse_pos(cx, start_y + 22.0)
        .with_mouse_btn_pressed(MouseButton::Left);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    let result = draw_new_game_config(&mut settings, &click_input);
    let NewGameConfigResult::Start(ref config) = result else { unreachable!() };
    assert_eq!(config.seed, 42);
    next_frame().await;

    // Click START with empty seed_text to trigger SystemTime::now fallback
    settings.seed_text = String::new();
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    let result = draw_new_game_config(&mut settings, &click_input);
    assert!(matches!(result, NewGameConfigResult::Start(_)));
    next_frame().await;

    // --- Exercise all config fields via direct state manipulation ---
    // Reset settings for field coverage tests
    let mut settings = NewGameSettings::default();

    // Test apply_config_field for every field via focus+enter pattern.
    // Field IDs: 0=seed, 1=system_scale, 2=inhabited_density, 3=outer_extent,
    // 4-5=inner min/max, 6-7=asteroid min/max, 8-9=gas min/max,
    // 10-11=ice min/max, 12-13=outer min/max, 14=fuel_frac,
    // 15=engine_lvl, 16=fuel_lvl
    let enter = InputState::empty(0.016).with_key_pressed(KeyCode::Enter);

    // Cover each field: set focused_field + edit_buffer, then render with Enter
    let field_values: &[(usize, &str)] = &[
        (0, "12345"), // seed
        (1, "2.0"),   // system_scale
        (2, "1.5"),   // inhabited_density
        (3, "80"),    // outer_extent
        (4, "3"),     // inner_min
        (5, "6"),     // inner_max
        (6, "20"),    // asteroid_min
        (7, "60"),    // asteroid_max
        (8, "1"),     // gas_min
        (9, "4"),     // gas_max
        (10, "2"),    // ice_min
        (11, "5"),    // ice_max
        (12, "10"),   // outer_min
        (13, "30"),   // outer_max
        (14, "0.50"), // fuel_frac
        (15, "3"),    // engine_lvl
        (16, "2"),    // fuel_lvl
    ];

    for &(field_id, value) in field_values {
        settings.focused_field = Some(field_id);
        settings.edit_buffer = value.to_string();
        clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
        draw_new_game_config(&mut settings, &enter);
        next_frame().await;
    }

    // Verify values were applied
    assert_eq!(settings.seed_text, "12345");
    assert!((settings.config.world.system_scale - 2.0).abs() < 0.01);
    assert!((settings.config.world.inhabited_density - 1.5).abs() < 0.01);
    assert!((settings.config.world.outer_extent_au - 80.0).abs() < 0.01);
    assert_eq!(settings.config.world.inner_planets, (3, 6));
    assert_eq!(settings.config.world.gas_giants, (1, 4));
    assert_eq!(settings.config.world.ice_giants, (2, 5));
    assert_eq!(settings.config.ship.engine_level, 3);
    capture_screenshot(screenshots, "config_fields_applied");
    next_frame().await;

    // Test typing characters into a focused field (seed allows all ascii_graphic)
    settings.focused_field = Some(0); // FIELD_SEED
    settings.edit_buffer = "abc".to_string();
    let type_input = InputState::empty(0.016).with_typed_chars(vec!['X', 'Y']);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    draw_new_game_config(&mut settings, &type_input);
    assert_eq!(settings.edit_buffer, "abcXY");
    next_frame().await;

    // Test typing digits into a numeric field
    settings.focused_field = Some(1); // FIELD_SYSTEM_SCALE
    settings.edit_buffer = "1".to_string();
    let digit_input = InputState::empty(0.016).with_typed_chars(vec!['.', '5']);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    draw_new_game_config(&mut settings, &digit_input);
    assert_eq!(settings.edit_buffer, "1.5");
    next_frame().await;

    // Test backspace
    settings.focused_field = Some(1);
    settings.edit_buffer = "1.5".to_string();
    let bs_input = InputState::empty(0.016).with_key_pressed(KeyCode::Backspace);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    draw_new_game_config(&mut settings, &bs_input);
    assert_eq!(settings.edit_buffer, "1.");
    next_frame().await;

    // Test typing into range row field (min_field)
    settings.focused_field = Some(4); // FIELD_INNER_MIN
    settings.edit_buffer = String::new();
    let digit_input = InputState::empty(0.016).with_typed_chars(vec!['2']);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    draw_new_game_config(&mut settings, &digit_input);
    assert_eq!(settings.edit_buffer, "2");
    next_frame().await;

    // Commit range field with Enter
    let enter = InputState::empty(0.016).with_key_pressed(KeyCode::Enter);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    draw_new_game_config(&mut settings, &enter);
    assert!(settings.focused_field.is_none());
    next_frame().await;

    // Test range row backspace
    settings.focused_field = Some(5); // FIELD_INNER_MAX
    settings.edit_buffer = "10".to_string();
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    draw_new_game_config(&mut settings, &bs_input);
    assert_eq!(settings.edit_buffer, "1");
    next_frame().await;

    // Test clicking a text field to focus it (config_row click)
    settings.focused_field = None;
    settings.edit_buffer.clear();
    // The seed field is at lx + 220, y ~ 128. lx = sw/2 - 270.
    let field_x = sw / 2.0 - 270.0 + 220.0 + 10.0;
    let field_y = 128.0 + 10.0;
    let click_field = InputState::empty(0.016)
        .with_mouse_pos(field_x, field_y)
        .with_mouse_btn_pressed(MouseButton::Left);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    draw_new_game_config(&mut settings, &click_field);
    // Should have focused on seed field (field 0)
    assert!(settings.focused_field.is_some());
    next_frame().await;

    // Test unfocus on click outside field region
    settings.focused_field = Some(1);
    settings.edit_buffer = "2.0".to_string();
    let outside_click = InputState::empty(0.016)
        .with_mouse_pos(10.0, 200.0) // far left, outside field region
        .with_mouse_btn_pressed(MouseButton::Left);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    draw_new_game_config(&mut settings, &outside_click);
    assert!(settings.focused_field.is_none());
    assert!((settings.config.world.system_scale - 2.0).abs() < 0.01);
    next_frame().await;

    // Test clicking a range row field to focus it
    settings.focused_field = None;
    // Inner planets range row: lx + 220, y depends on scroll
    // With scroll 0: seed section: y=100+28=128 (seed row), +36=164
    // System section: y=164+28=192 (system_scale), +32=224 (inhabited_density), +32=256 (outer_extent), +40=296
    // Planets section: y=296+28=324 (inner_planets row)
    // Range fields at field_x = lx+220, first field 55px, gap, second at field_x+71
    let range_field_x = sw / 2.0 - 270.0 + 220.0 + 80.0; // inside max field
    let range_field_y = 324.0 + 10.0;
    let click_range = InputState::empty(0.016)
        .with_mouse_pos(range_field_x, range_field_y)
        .with_mouse_btn_pressed(MouseButton::Left);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    draw_new_game_config(&mut settings, &click_range);
    // Might have focused on inner_max
    capture_screenshot(screenshots, "config_range_click");
    next_frame().await;

    // Test slider clicks for all 6 slider-enabled fields.
    // Slider x: lx + 220 + 120 + 10 = lx + 350, middle at lx + 350 + 70 = lx + 420
    // lx = sw/2 - 270, so slider_mid_x = sw/2 - 270 + 420 = sw/2 + 150
    let slider_mid_x = sw / 2.0 + 150.0;

    // Row y positions at scroll_offset=0:
    // system_scale=192, inhabited_density=224, outer_extent=256
    // fuel_fraction=520 (after SHIP heading at y=492)
    // Slider bar_y = row_y + 6, bar_h = 12, click at row_y + 12
    let slider_rows: &[(f32, f32)] = &[
        (192.0, 0.0),   // system_scale, scroll=0
        (224.0, 0.0),   // inhabited_density, scroll=0
        (256.0, 0.0),   // outer_extent, scroll=0
        (520.0, 240.0), // fuel_fraction, scroll=240 → effective y=292
    ];

    for &(base_y, scroll) in slider_rows {
        settings.focused_field = None;
        settings.scroll_offset = scroll;
        let effective_y = base_y - scroll + 12.0;
        let slider_click = InputState::empty(0.016)
            .with_mouse_pos(slider_mid_x, effective_y)
            .with_mouse_btn_pressed(MouseButton::Left);
        clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
        draw_new_game_config(&mut settings, &slider_click);
        next_frame().await;
    }
    capture_screenshot(screenshots, "config_sliders_clicked");
    next_frame().await;

    // Test scrolling with mouse wheel
    settings.scroll_offset = 0.0;
    let scroll_down = InputState::empty(0.016).with_scroll_y(-3.0);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    draw_new_game_config(&mut settings, &scroll_down);
    assert!(settings.scroll_offset > 0.0);
    next_frame().await;

    // Test scrolling with Up/Down keys
    let up_key = InputState::empty(0.016).with_key_down(KeyCode::Up);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    draw_new_game_config(&mut settings, &up_key);
    next_frame().await;

    let down_key = InputState::empty(0.016).with_key_down(KeyCode::Down);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    draw_new_game_config(&mut settings, &down_key);
    capture_screenshot(screenshots, "config_scrolled");
    next_frame().await;

    // Test Start with focused field (commits field before starting)
    settings.focused_field = Some(14); // FIELD_FUEL_FRAC
    settings.edit_buffer = "0.75".to_string();
    settings.seed_text = "42".to_string();
    let start_click = InputState::empty(0.016)
        .with_mouse_pos(cx, start_y + 22.0)
        .with_mouse_btn_pressed(MouseButton::Left);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    let result = draw_new_game_config(&mut settings, &start_click);
    if let NewGameConfigResult::Start(ref config) = result {
        assert!((config.ship.fuel_fraction - 0.75).abs() < 0.01);
    }
    next_frame().await;

    // Test switching focus from config_row field to another config_row field
    // This exercises the "commit previous" path in draw_config_row (lines ~1517-1518)
    settings = NewGameSettings::default();
    settings.focused_field = Some(1); // system_scale
    settings.edit_buffer = "3.0".to_string();
    settings.scroll_offset = 0.0;
    // Click on seed text field: at lx+220, y=128, w=120, h=24
    // lx = sw/2 - 270, so field at sw/2 - 50
    let seed_field_x = sw / 2.0 - 50.0 + 10.0; // inside the field
    let seed_field_y = 128.0 + 10.0;
    let switch_click = InputState::empty(0.016)
        .with_mouse_pos(seed_field_x, seed_field_y)
        .with_mouse_btn_pressed(MouseButton::Left);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    draw_new_game_config(&mut settings, &switch_click);
    // Previous field (system_scale) should have been committed
    assert!((settings.config.world.system_scale - 3.0).abs() < 0.01);
    // New field (seed) should be focused
    assert_eq!(settings.focused_field, Some(0));
    next_frame().await;

    // Test switching focus from config_row to a range_row field
    // This exercises the "commit previous" path in draw_range_row (lines ~1614-1615)
    settings.focused_field = Some(1); // system_scale (config_row field)
    settings.edit_buffer = "2.5".to_string();
    settings.scroll_offset = 0.0;
    // Click on inner_planets min field (range row): at lx+220, y=324, w=55, h=24
    let range_min_x = sw / 2.0 - 50.0 + 10.0;
    let range_min_y = 324.0 + 10.0;
    let range_switch_click = InputState::empty(0.016)
        .with_mouse_pos(range_min_x, range_min_y)
        .with_mouse_btn_pressed(MouseButton::Left);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    draw_new_game_config(&mut settings, &range_switch_click);
    // Previous field (system_scale) should have been committed
    assert!((settings.config.world.system_scale - 2.5).abs() < 0.01);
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

    // Open Ship modal
    game.active_modal = Some(Modal::Ship);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &input);
    capture_screenshot(screenshots, "game_ship_stats");
    next_frame().await;

    // Open Stats modal
    game.active_modal = Some(Modal::Stats);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &input);
    capture_screenshot(screenshots, "game_stats");
    next_frame().await;
    game.active_modal = None;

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

    // Launch transfer with a wait time to cover WAITING UI
    if let GameState::TransferSelect { ref mut options, .. } = game.state {
        options[0].wait_time = 10_000.0;
    }
    game.launch_transfer();
    assert!(matches!(game.state, GameState::InTransit { .. }));
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &input);
    capture_screenshot(screenshots, "game_in_transit_early");
    next_frame().await;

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

// === Phase G: Ship Stats (Ship modal) ===

async fn phase_upgrades(screenshots: &mut Vec<Snapshot>) {
    let mut game = fast_game();
    let input = InputState::empty(0.016);

    // Open Ship modal which shows ship stats
    game.active_modal = Some(Modal::Ship);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &input);
    capture_screenshot(screenshots, "game_ship_modal");
    next_frame().await;

    // Also render Stats modal for broader coverage
    game.active_modal = Some(Modal::Stats);
    // Set some stats so the display has data
    game.stats.fuel_consumed = 500.0;
    game.stats.play_time = 3600.0;
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &input);
    capture_screenshot(screenshots, "game_stats_complete");
    next_frame().await;

    game.active_modal = None;
}

// === Phase H: Route Planning ===

async fn phase_route_planning(screenshots: &mut Vec<Snapshot>) {
    let mut game = fast_game();
    game.ship.fuel = game.ship.fuel_capacity;
    game.ship.exhaust_velocity = 500_000.0;
    let input = InputState::empty(0.016);

    // Plan a route to a distant body
    let inhabited = game.system.inhabited_indices();
    let from = game.docked_at.unwrap();
    let dest = *inhabited.iter().rev().find(|&&i| i != from).unwrap_or(&inhabited[1]);
    game.plan_route(dest);

    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &input);
    capture_screenshot(screenshots, "game_route_panel");
    next_frame().await;

    // Always highlight a body (route is always Some after plan_route on seed 42)
    game.highlighted_body = Some(dest);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &input);
    capture_screenshot(screenshots, "game_highlight");
    next_frame().await;
    game.clear_highlight();

    game.planned_route = None;
    game.fastest_route = None;
    game.cheapest_route = None;
}

// === Phase I: step_app() coverage ===

async fn phase_step_app(screenshots: &mut Vec<Snapshot>) {
    // Verify window_conf
    let conf = window_conf();
    assert_eq!(conf.window_title, "Gravity Game");

    let input = InputState::empty(0.016);

    // MainMenu screen
    let mut screen = AppScreen::MainMenu;
    let quit = step_app(&mut screen, &input);
    assert!(!quit);
    capture_screenshot(screenshots, "step_app_menu");
    next_frame().await;

    // Compute button positions
    let sw = screen_width();
    let sh = screen_height();
    let cx = sw / 2.0;
    let cy = sh / 2.0;
    let btn_x = cx - 130.0;
    let btn_y = cy - 20.0;

    // MainMenu -> NewGameConfig via NEW GAME click
    let new_game_click = InputState::empty(0.016)
        .with_mouse_pos(btn_x + 130.0, btn_y + 22.0)
        .with_mouse_btn_pressed(MouseButton::Left);
    step_app(&mut screen, &new_game_click);
    assert!(matches!(screen, AppScreen::NewGameConfig(_)));
    next_frame().await;

    // NewGameConfig -> Back to MainMenu
    let back_input = InputState::empty(0.016)
        .with_mouse_pos(50.0, 40.0)
        .with_mouse_btn_pressed(MouseButton::Left);
    step_app(&mut screen, &back_input);
    assert!(matches!(screen, AppScreen::MainMenu));
    next_frame().await;

    // NewGameConfig -> Start Game
    step_app(&mut screen, &new_game_click);
    if let AppScreen::NewGameConfig(ref mut settings) = screen {
        settings.seed_text = "42".to_string();
    }
    let start_y = sh - 60.0;
    let start_click = InputState::empty(0.016)
        .with_mouse_pos(cx, start_y + 22.0)
        .with_mouse_btn_pressed(MouseButton::Left);
    step_app(&mut screen, &start_click);
    assert!(matches!(screen, AppScreen::Playing(_)));
    next_frame().await;

    // Playing — run a normal frame
    step_app(&mut screen, &input);
    capture_screenshot(screenshots, "step_app_playing");
    next_frame().await;

    // Escape while docked -> BackToMenu
    let esc_input = InputState::empty(0.016).with_key_pressed(KeyCode::Escape);
    step_app(&mut screen, &esc_input);
    assert!(matches!(screen, AppScreen::MainMenu));
    next_frame().await;

    // Scenarios button click
    screen = AppScreen::MainMenu;
    let scenarios_y = btn_y + 46.0 + 12.0;
    let scenarios_click = InputState::empty(0.016)
        .with_mouse_pos(btn_x + 130.0, scenarios_y + 22.0)
        .with_mouse_btn_pressed(MouseButton::Left);
    step_app(&mut screen, &scenarios_click);
    assert!(matches!(screen, AppScreen::ScenarioList));
    next_frame().await;

    // Render scenario list with no input (covers ScenarioListResult::None)
    let empty = InputState::empty(0.016);
    step_app(&mut screen, &empty);
    assert!(matches!(screen, AppScreen::ScenarioList));
    next_frame().await;

    // ScenarioList -> Back to MainMenu via Esc
    let esc_input = InputState::empty(0.016).with_key_pressed(KeyCode::Escape);
    step_app(&mut screen, &esc_input);
    assert!(matches!(screen, AppScreen::MainMenu));
    next_frame().await;

    // Quit path (now 2 buttons down from NEW GAME: NEW GAME + SCENARIOS + QUIT)
    screen = AppScreen::MainMenu;
    let quit_y = 2.0_f32.mul_add(46.0 + 12.0, btn_y);
    let quit_click = InputState::empty(0.016)
        .with_mouse_pos(btn_x + 130.0, quit_y + 22.0)
        .with_mouse_btn_pressed(MouseButton::Left);
    let quit = step_app(&mut screen, &quit_click);
    assert!(quit);

    capture_screenshot(screenshots, "step_app_coverage");
    next_frame().await;

    // Cover NewGameConfigResult::None through step_app
    screen = AppScreen::NewGameConfig(Box::default());
    step_app(&mut screen, &input);
    assert!(matches!(screen, AppScreen::NewGameConfig(_)));
    next_frame().await;
}

// === Phase K: Modal interactions ===

async fn phase_modal_interactions(screenshots: &mut Vec<Snapshot>) {
    let mut game = fast_game();
    game.ship.fuel = game.ship.fuel_capacity * 0.5;

    // Open Ship modal
    game.active_modal = Some(Modal::Ship);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &InputState::empty(0.016));
    capture_screenshot(screenshots, "modal_ship");
    next_frame().await;

    // R key to refuel while modal is open (cover render.rs:403)
    game.active_modal = Some(Modal::Ship);
    let r_input = InputState::empty(0.016).with_key_pressed(KeyCode::R);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &r_input);
    next_frame().await;

    // Click inside modal area while modal is open (cover suppress_clicks render.rs:1035-1040)
    game.active_modal = Some(Modal::Ship);
    let sw = screen_width();
    let sh = screen_height();
    let inside_input = InputState::empty(0.016)
        .with_mouse_pos(sw / 2.0, sh / 2.0)
        .with_mouse_btn_pressed(MouseButton::Left);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &inside_input);
    next_frame().await;

    // Click outside modal to dismiss (click at top-left corner)
    let outside_input = InputState::empty(0.016)
        .with_mouse_pos(10.0, 10.0)
        .with_mouse_btn_pressed(MouseButton::Left);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &outside_input);
    capture_screenshot(screenshots, "modal_dismiss_click");
    next_frame().await;

    game.active_modal = None;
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

    // --- Docked + inhabited click: pre-set drag.start, send released ---
    game.drag = DragState { start: Some((dx, dy)), dragging: false, ..DragState::new() };
    let release_input =
        InputState::empty(0.016).with_mouse_pos(dx, dy).with_mouse_btn_released(MouseButton::Left);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &release_input);
    capture_screenshot(screenshots, "map_click_select");
    next_frame().await;

    // --- Double-click on body: sets camera_follow ---
    // Cancel transfer select so the panel doesn't block the click
    game.cancel_transfer();
    game.camera_follow = None;
    // The first click's record_click set click_streak=1; set start for a second release
    game.drag.start = Some((dx, dy));
    game.drag.dragging = false;
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &release_input);
    assert!(matches!(game.camera_follow, Some(CameraFollow::Body(_))));
    next_frame().await;

    // --- InTransit + inhabited click: divert ---
    set_transfer_select(&mut game, dest);
    game.launch_transfer();
    let next_dest = *inhabited.iter().find(|&&i| i != from && i != dest).unwrap();
    let next_pos = game.timeline.body_position(next_dest, game.time);
    let (nx, ny) = game.camera.world_to_screen(next_pos, sw, sh);

    game.drag = DragState { start: Some((nx, ny)), dragging: false, ..DragState::new() };
    let divert_release =
        InputState::empty(0.016).with_mouse_pos(nx, ny).with_mouse_btn_released(MouseButton::Left);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &divert_release);
    capture_screenshot(screenshots, "map_click_divert");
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
    game.label_rects = vec![(dest, 50.0, 50.0, 80.0, 20.0)];
    game.drag = DragState { start: Some((60.0, 55.0)), dragging: false, ..DragState::new() };
    let label_release = InputState::empty(0.016)
        .with_mouse_pos(60.0, 55.0)
        .with_mouse_btn_released(MouseButton::Left);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &label_release);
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

// === Phase N: Route interactions ===

async fn phase_route_interactions(screenshots: &mut Vec<Snapshot>) {
    let mut game = fast_game();
    game.ship.fuel = game.ship.fuel_capacity;
    game.ship.exhaust_velocity = 500_000.0;

    // Plan a route
    let inhabited = game.system.inhabited_indices();
    let from = game.docked_at.unwrap();
    let dest = *inhabited.iter().rev().find(|&&i| i != from).unwrap_or(&inhabited[1]);
    game.plan_route(dest);

    // Compute button y positions dynamically based on route hop count
    if let Some(ref route) = game.planned_route {
        let hop_count = route.hops.len();
        // y starts at 5.0 + 30.0 (panel header), then hops * 30.0, then total line +26
        let cheapest_btn_y = (hop_count as f32).mul_add(30.0, 5.0 + 30.0) + 26.0;

        // Ensure show_alt is true: make cheapest_route differ from planned
        let mut alt = route.clone();
        alt.total_fuel_cost += 100.0;
        game.cheapest_route = Some(alt);

        let cheapest_input = InputState::empty(0.016)
            .with_mouse_pos(13.0 + 65.0, cheapest_btn_y + 12.0)
            .with_mouse_btn_pressed(MouseButton::Left);
        clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
        run_game_frame(&mut game, &cheapest_input);
        capture_screenshot(screenshots, "route_switch_cheapest");
        next_frame().await;

        // Re-plan route so we have one to clear
        game.plan_route(dest);
        let clear_btn_y = cheapest_btn_y + 30.0;
        let clear_input = InputState::empty(0.016)
            .with_mouse_pos(13.0 + 65.0, clear_btn_y + 12.0)
            .with_mouse_btn_pressed(MouseButton::Left);
        clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
        run_game_frame(&mut game, &clear_input);
        capture_screenshot(screenshots, "route_clear");
        next_frame().await;
    }
}

// === Phase P: Body rendering variations ===

async fn phase_body_variations(screenshots: &mut Vec<Snapshot>) {
    let mut game = fast_game();

    // Temporarily change body types to cover gas/ice giant rendering paths.
    // The tutorial system only has Rocky bodies, so we reassign two of them.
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

    // Pressing Escape during transit now returns to menu (fixed behavior)
    let esc_input = InputState::empty(0.016).with_key_pressed(KeyCode::Escape);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    let result2 = run_game_frame(&mut game, &esc_input);
    assert!(matches!(result2, FrameResult::BackToMenu));
    capture_screenshot(screenshots, "transit_escape_exits");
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
    };
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &InputState::empty(0.016));
    capture_screenshot(screenshots, "transfer_not_available");
    next_frame().await;

    // Transfer loading state — set up empty options with a dummy worker
    game.ship.fuel = game.ship.fuel_capacity;
    game.docked_at = Some(from);
    game.state = GameState::TransferSelect {
        to: dest,
        options: vec![],
        selected: 0,
        computed_at: game.time,
    };
    game.destination_worker = Some(BackgroundWorker::spawn(|cancel| {
        while !cancel.is_cancelled() {
            std::hint::spin_loop();
        }
        DestinationResult {
            body_idx: 0,
            options: vec![],
            planned_route: None,
            fastest_route: None,
            cheapest_route: None,
        }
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
    game.ship.fuel = game.ship.fuel_capacity;
    set_transfer_select(&mut game, dest);

    let launch_y = 400.0;
    let launch_input = InputState::empty(0.016)
        .with_mouse_pos(px + 200.0, launch_y)
        .with_mouse_btn_pressed(MouseButton::Left);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &launch_input);
    capture_screenshot(screenshots, "transfer_launch_click");
    next_frame().await;

    // Click cancel button in transfer select
    game.cancel_transfer();
    set_transfer_select(&mut game, dest);

    let cancel_y = 430.0;
    let cancel_input = InputState::empty(0.016)
        .with_mouse_pos(px + 200.0, cancel_y)
        .with_mouse_btn_pressed(MouseButton::Left);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &cancel_input);
    capture_screenshot(screenshots, "transfer_cancel_click");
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
    game.state = GameState::TransferSelect {
        to: dest,
        options: vec![mock_transfer(from_pos, to_pos), opt2],
        selected: 0,
        computed_at: game.time,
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

// === Phase T: Player age states ===

async fn phase_player_age(screenshots: &mut Vec<Snapshot>) {
    let mut game = fast_game();

    // Set player to retired state (65 years old)
    game.player_age.bio_seconds = (65.0 - game.player_age.start_age) * 365.25 * 24.0 * 3600.0;
    game.active_modal = Some(Modal::Stats);

    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &InputState::empty(0.016));
    capture_screenshot(screenshots, "player_retired");
    next_frame().await;

    // Set player to dead state (86 years old — is_dead() requires bio_age >= 85)
    game.player_age.bio_seconds = (86.0 - game.player_age.start_age) * 365.25 * 24.0 * 3600.0;

    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &InputState::empty(0.016));
    capture_screenshot(screenshots, "player_dead");
    next_frame().await;

    game.active_modal = None;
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

    // (b) Action bar button click (Ship button)
    game.active_modal = None;
    let bar_y = sh - 28.0 - 44.0;
    let btn_y = bar_y + (44.0 - 30.0) / 2.0;
    let ship_btn_x = 240.0; // center of Ship button
    let ship_btn_cy = btn_y + 15.0; // center of button height
    let action_click = InputState::empty(0.016)
        .with_mouse_pos(ship_btn_x, ship_btn_cy)
        .with_mouse_btn_pressed(MouseButton::Left);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &action_click);
    capture_screenshot(screenshots, "u_action_bar_click");
    next_frame().await;

    // (c) Action bar hover on Stats button (no click)
    game.active_modal = None;
    let stats_btn_x = 324.0; // center of Stats button
    let hover_input = InputState::empty(0.016).with_mouse_pos(stats_btn_x, ship_btn_cy);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &hover_input);
    capture_screenshot(screenshots, "u_action_bar_hover");
    next_frame().await;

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
        });
    }
    game.state = GameState::TransferSelect { to: dest, options, selected: 6, computed_at: 0.0 };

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
    }];
    game.state = GameState::TransferSelect {
        to: dest,
        options: single_option.clone(),
        selected: 0,
        computed_at: 0.0,
    };
    // With no settlement, no distance: y = 5 + 30 + 10 = 45 (after separator)
    // 1 option: y += 64 = 109. Launch: y += 5 = 114. Button center at y=129
    let launch_input = InputState::empty(0.016)
        .with_mouse_pos(px + 200.0, 129.0)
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
    };
    // Cancel button: y = 114 + 36 = 150. Button center at y=165
    let cancel_input = InputState::empty(0.016)
        .with_mouse_pos(px + 200.0, 165.0)
        .with_mouse_btn_pressed(MouseButton::Left);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &cancel_input);
    capture_screenshot(screenshots, "u_transfer_cancel");
    next_frame().await;

    // Restore dock
    game.docked_at = Some(from);
    game.active_modal = None;

    // (o) Escape to close modal
    game.active_modal = Some(Modal::Ship);
    let esc_input = InputState::empty(0.016).with_key_pressed(KeyCode::Escape);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &esc_input);
    assert!(game.active_modal.is_none());
    capture_screenshot(screenshots, "u_esc_close_modal");
    next_frame().await;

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
        },
    ];
    game.state =
        GameState::TransferSelect { to: dest, options: two_options, selected: 1, computed_at: 0.0 };
    let up_input = InputState::empty(0.016).with_key_pressed(KeyCode::Up);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &up_input);
    // After Up, selected should be 0
    if let GameState::TransferSelect { selected, .. } = &game.state {
        assert_eq!(*selected, 0);
    }
    capture_screenshot(screenshots, "u_transfer_up_arrow");
    next_frame().await;

    // (s) Divert transit via body click (render.rs:483)
    game.docked_at = Some(from);
    game.state = GameState::Docked;
    game.ship.fuel = game.ship.fuel_capacity;
    let divert_dest = *inhabited.iter().find(|&&i| i != from).unwrap();
    set_transfer_select(&mut game, divert_dest);
    game.launch_transfer();
    assert!(matches!(game.state, GameState::InTransit { .. }));

    let divert_target = *inhabited.iter().find(|&&i| i != from && i != divert_dest).unwrap();
    let target_pos = game.timeline.body_position(divert_target, game.time);
    // Position target body at screen x=200 (left of panel at x=395)
    game.camera.center = DVec2::new(200.0f64.mul_add(game.camera.zoom, target_pos.x), target_pos.y);
    let (tx, ty) = game.camera.world_to_screen(target_pos, sw, sh);
    assert!(tx < 395.0, "body at screen x={tx}, must be < 395");
    game.drag = DragState { start: Some((tx, ty)), dragging: false, ..DragState::new() };
    let divert_input =
        InputState::empty(0.016).with_mouse_pos(tx, ty).with_mouse_btn_released(MouseButton::Left);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &divert_input);
    capture_screenshot(screenshots, "u_divert_click");
    next_frame().await;

    // Complete transit
    game.docked_at = Some(from);
    game.state = GameState::Docked;

    // (u) Draw route panel with 0 hops (render.rs:217 early return)
    game.planned_route = Some(Route::from_remaining(vec![]));
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &InputState::empty(0.016));
    capture_screenshot(screenshots, "u_empty_route");
    next_frame().await;
    game.planned_route = None;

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
    use gravity_game::test_harness::{draw_scenario_list, ScenarioListResult};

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
    assert!(matches!(result, ScenarioListResult::Back));
    next_frame().await;

    // (c) Launch a scenario via step_app
    let mut screen = AppScreen::ScenarioList;
    // The Launch button position depends on card height (dynamic from text wrap)
    let sw = screen_width();
    let card_w = 500.0_f32.min(sw - 40.0);
    let card_x = (sw - card_w) / 2.0;
    let scenarios = gravity_game::test_harness::scenarios();
    let desc_lines = wrap_text(scenarios[0].description, card_w - 120.0, 18.0);
    let desc_height = desc_lines.len() as f32 * (18.0 + 2.0);
    let card_h = 36.0 + desc_height + 10.0;
    let launch_x = card_x + card_w - 56.0;
    let launch_y = 130.0 + card_h - 21.0; // y=130 + card_h - 34 + 13(center)
    let launch_click = InputState::empty(0.016)
        .with_mouse_pos(launch_x, launch_y)
        .with_mouse_btn_pressed(MouseButton::Left);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    step_app(&mut screen, &launch_click);
    assert!(matches!(screen, AppScreen::Playing(_)));
    capture_screenshot(screenshots, "w_scenario_launched");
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

    // --- Main menu ---
    set_collect_text_rects(true);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    draw_main_menu(&input);
    let rects = drain_text_rects();
    check_overlaps(&rects, "main_menu");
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

    // --- New game config ---
    let mut settings = NewGameSettings::default();
    set_collect_text_rects(true);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    draw_new_game_config(&mut settings, &input);
    let rects = drain_text_rects();
    check_overlaps(&rects, "new_game_config");
    capture_screenshot(screenshots, "x_overlap_config");
    next_frame().await;

    // --- Cover text_width directly ---
    let _w = text_width("test", 20.0);

    set_collect_text_rects(false);
}

// === Phase Y: Slingshot flyby visual verification ===

async fn phase_slingshot_flyby(screenshots: &mut Vec<Snapshot>) {
    use gravity_game::test_harness::{
        build_slingshot_scenario, plan_route, EphemerisCache, PlannerConfig,
    };

    let input = InputState::empty(0.016);
    let mut game = build_slingshot_scenario();

    let from_idx = game.docked_at.unwrap(); // 1 (Kepler Station)
    let to_idx = 3; // Frontier Post
    let via_idx = 2; // Jove (GasGiant)

    // Default planner with full horizon (needed for slingshot options)
    let config = PlannerConfig::default().for_transfer(&game.system, from_idx, to_idx);
    // Minimal cache — plan_route computes its own lazy ephemeris in Phase 5
    let cache =
        EphemerisCache::precompute_gravity_only(&game.system, game.time, game.time + 1.0, 1.0);
    let all_options =
        plan_route(&game.system, &game.ship, from_idx, to_idx, game.time, &cache, &config);
    let options: Vec<_> = all_options.into_iter().filter(|o| !o.via_bodies.is_empty()).collect();
    assert!(!options.is_empty());

    let option = &options[0];
    let travel_time = option.travel_time;
    let depart_time = game.time + option.wait_time;

    // Find closest approach by sweeping uniformly in TIME.
    // position_at(frac) correctly handles non-uniform waypoint density
    // from stitched multi-leg trajectories.
    // Use the timeline for body positions (consistent with rendering).
    let n_samples: usize = 500;

    let mut closest_dist = f64::INFINITY;
    let mut closest_frac = 0.0_f64;

    for i in 0..n_samples {
        let frac = i as f64 / (n_samples - 1) as f64;
        let ship_pos = option.trajectory.position_at(frac);
        let t = frac.mul_add(travel_time, depart_time);
        let jove_pos = game.timeline.body_position(via_idx, t);
        let dist = ship_pos.distance(jove_pos);
        if dist < closest_dist {
            closest_dist = dist;
            closest_frac = frac;
        }
    }

    // Set up InTransit and advance to the closest approach
    game.state = GameState::TransferSelect {
        to: to_idx,
        options: options.clone(),
        selected: 0,
        computed_at: game.time,
    };
    game.launch_transfer();
    assert!(matches!(game.state, GameState::InTransit { .. }));

    // Set elapsed to the flyby time — ship_position() uses position_at(elapsed/travel_time)
    let flyby_elapsed = closest_frac * travel_time;
    if let GameState::InTransit { ref mut elapsed, .. } = game.state {
        *elapsed = flyby_elapsed;
    }

    // Set game time to the flyby time — timeline gives correct body positions
    game.time = depart_time + flyby_elapsed;

    // Get positions for framing and assertion
    let ship_pos = game.ship_position();
    let jove_pos = game.timeline.body_position(via_idx, game.time);
    let flyby_dist = ship_pos.distance(jove_pos);
    let soi = game.system.approx_star_distance(via_idx)
        * (game.system.bodies[via_idx].mass / game.system.bodies[0].mass).powf(0.4);

    // The ship must be within 5x SOI of Jove at closest approach.
    // REBOUND test particle integration produces slightly wider flybys than Velocity Verlet.
    println!("flyby: dist={flyby_dist:.3e} m, soi={soi:.3e} m, ratio={:.2}", flyby_dist / soi);
    assert!(flyby_dist < soi * 5.0);

    // Center camera on the midpoint between ship and Jove, zoom to show both
    let midpoint = (ship_pos + jove_pos) * 0.5;
    let view_radius = flyby_dist.max(soi) * 3.0;
    game.camera.center = midpoint;
    // zoom = world_units_per_pixel; we want ~400px to show view_radius
    game.camera.zoom = view_radius / 400.0;
    game.camera.target_zoom = game.camera.zoom;

    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(&mut game, &input);
    capture_screenshot(screenshots, "slingshot_flyby_closest_approach");
    next_frame().await;

    // Also verify that at the flyby, the rendered ship and Jove are both
    // visible and close on screen
    let sw = screen_width();
    let sh = screen_height();
    let ship_screen = game.camera.world_to_screen(ship_pos, sw, sh);
    let jove_screen = game.camera.world_to_screen(jove_pos, sw, sh);
    let screen_dist = (ship_screen.0 - jove_screen.0).hypot(ship_screen.1 - jove_screen.1);
    println!("flyby screen_dist={screen_dist:.1}px");
    assert!(screen_dist < 300.0);
}
