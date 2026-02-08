//! Screenshot integration test for the tutorial flow and full render coverage.
//!
//! Runs under `xvfb-run` to get a real GL context, drives through
//! the tutorial with synthetic inputs, exercises all render.rs code paths,
//! and captures screenshots at key checkpoints for snapshot comparison.

use gravity_game::test_harness::{
    draw_main_menu, draw_scenario_browser, menu_button, run_game_frame, run_tutorial_frame,
    Anomaly, AnomalyType, BlackMarket, BlackMarketEntry, BodyType, CampaignState, Contraband,
    Contract, ContractType, CrewMember, CrewRole, Event, EventType, Faction, FrameResult, Game,
    GameState, InputState, InsurancePolicy, InsuranceType, MenuChoice, Mission, ModuleType,
    NewsItem, PlayerAge, Resource, Route, RouteHop, ScenarioBrowserResult, SettlementType,
    TechState, TransferOption, TutorialState, TutorialStep, UiPanel,
};
use macroquad::prelude::*;
use std::path::Path;

const SNAPSHOT_DIR: &str = "tests/snapshots";

/// A captured screenshot with raw pixel data.
struct Snapshot {
    name: &'static str,
    bytes: Vec<u8>,
    width: u32,
    height: u32,
}

#[macroquad::main("Screenshot Test")]
async fn main() {
    let update_mode = std::env::var("SNAPSHOT_UPDATE").is_ok_and(|v| v == "1");

    // Initial frame to fully initialise the GL context.
    next_frame().await;

    // Cover InputState::capture() — runs under xvfb with real GL context
    let _captured = InputState::capture();

    let mut screenshots: Vec<Snapshot> = Vec::new();

    // =========================================================
    // PHASE A: Main Menu coverage
    // =========================================================
    phase_main_menu(&mut screenshots).await;

    // =========================================================
    // PHASE B: Tutorial flow (new narrative flow)
    // =========================================================
    phase_tutorial(&mut screenshots).await;

    // =========================================================
    // PHASE C: Normal game — all panels, states, input paths
    // =========================================================
    Box::pin(phase_normal_game(&mut screenshots)).await;

    // =========================================================
    // PHASE D: Scenario browser
    // =========================================================
    phase_scenario_browser(&mut screenshots).await;

    // =========================================================
    // Verify screenshots
    // =========================================================
    verify_screenshots(&screenshots, update_mode);

    // =========================================================
    // Generate HTML report
    // =========================================================
    generate_html_report(&screenshots);
}

// === Phase A: Main Menu ===

async fn phase_main_menu(screenshots: &mut Vec<Snapshot>) {
    // No-save path
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    let input = InputState::empty(0.016);
    let choice = draw_main_menu(false, &input);
    assert!(matches!(choice, MenuChoice::None));
    capture_screenshot(screenshots, "menu_no_save");
    next_frame().await;

    // Has-save path
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    let choice = draw_main_menu(true, &input);
    assert!(matches!(choice, MenuChoice::None));
    capture_screenshot(screenshots, "menu_has_save");
    next_frame().await;

    // Menu button coverage: disabled, enabled non-hovered, hovered, clicked
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    // Disabled button
    let result = menu_button(100.0, 100.0, 260.0, 44.0, "DISABLED", false, &input);
    assert!(!result);
    // Enabled, not hovered (mouse at 0,0)
    let result = menu_button(100.0, 200.0, 260.0, 44.0, "ENABLED", true, &input);
    assert!(!result);
    // Hovered (mouse inside button area)
    let hover_input = InputState::empty(0.016).with_mouse_pos(200.0, 320.0);
    let result = menu_button(100.0, 300.0, 260.0, 44.0, "HOVERED", true, &hover_input);
    assert!(!result);
    // Clicked
    let click_input = InputState::empty(0.016)
        .with_mouse_pos(200.0, 420.0)
        .with_mouse_btn_pressed(MouseButton::Left);
    let result = menu_button(100.0, 400.0, 260.0, 44.0, "CLICKED", true, &click_input);
    assert!(result);
    capture_screenshot(screenshots, "menu_buttons");
    next_frame().await;

    // Click on NEW GAME button
    let sw = screen_width();
    let sh = screen_height();
    let cx = sw / 2.0;
    let cy = sh / 2.0;
    let btn_x = cx - 130.0; // MENU_BTN_W/2
    let btn_y = cy - 20.0;
    let click_input = InputState::empty(0.016)
        .with_mouse_pos(btn_x + 130.0, btn_y + 22.0)
        .with_mouse_btn_pressed(MouseButton::Left);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    let choice = draw_main_menu(false, &click_input);
    assert!(matches!(choice, MenuChoice::NewGame));
    next_frame().await;

    // Click on TUTORIAL button (3rd button)
    let tut_y = 2.0f32.mul_add(44.0 + 12.0, btn_y);
    let click_input = InputState::empty(0.016)
        .with_mouse_pos(btn_x + 130.0, tut_y + 22.0)
        .with_mouse_btn_pressed(MouseButton::Left);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    let choice = draw_main_menu(true, &click_input);
    assert!(matches!(choice, MenuChoice::Tutorial));
    next_frame().await;

    // Click on CONTINUE button (2nd button, with save)
    let cont_y = btn_y + 44.0 + 12.0;
    let click_input = InputState::empty(0.016)
        .with_mouse_pos(btn_x + 130.0, cont_y + 22.0)
        .with_mouse_btn_pressed(MouseButton::Left);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    let choice = draw_main_menu(true, &click_input);
    assert!(matches!(choice, MenuChoice::Continue));
    next_frame().await;

    // Click on SCENARIOS button (4th button)
    let scen_y = 3.0f32.mul_add(44.0 + 12.0, btn_y);
    let click_input = InputState::empty(0.016)
        .with_mouse_pos(btn_x + 130.0, scen_y + 22.0)
        .with_mouse_btn_pressed(MouseButton::Left);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    let choice = draw_main_menu(true, &click_input);
    assert!(matches!(choice, MenuChoice::Scenarios));
    next_frame().await;

    // Click on QUIT button (5th button)
    let quit_y = 4.0f32.mul_add(44.0 + 12.0, btn_y);
    let click_input = InputState::empty(0.016)
        .with_mouse_pos(btn_x + 130.0, quit_y + 22.0)
        .with_mouse_btn_pressed(MouseButton::Left);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    let choice = draw_main_menu(true, &click_input);
    assert!(matches!(choice, MenuChoice::Quit));
    next_frame().await;
}

// === Phase B: Tutorial flow ===

async fn phase_tutorial(screenshots: &mut Vec<Snapshot>) {
    let mut game = Game::new_tutorial();
    let mut tut = TutorialState::new(game.camera.center);

    // Helper: render one frame and optionally capture a screenshot.
    macro_rules! frame {
        ($input:expr) => {{
            run_tutorial_frame(&mut game, &mut tut, &$input);
        }};
        ($input:expr, capture $name:expr) => {{
            run_tutorial_frame(&mut game, &mut tut, &$input);
            capture_screenshot(screenshots, $name);
            next_frame().await;
        }};
    }

    // === Intro pages (4 pages) ===
    for page in 0..4u8 {
        let name = match page {
            0 => "intro_page_0",
            1 => "intro_page_1",
            2 => "intro_page_2",
            _ => "intro_page_3",
        };
        frame!(InputState::empty(0.016), capture name);
        frame!(InputState::empty(0.016).with_key_pressed(KeyCode::Enter));
        next_frame().await;
    }

    // === Welcome step (wait for timer > 2s) ===
    for _ in 0..24 {
        frame!(InputState::empty(0.1));
        next_frame().await;
    }
    frame!(InputState::empty(0.1), capture "step_welcome");

    // === ViewMarket step (default panel is Market, wait for timer > 1s) ===
    // The tutorial game starts with Market panel open by default
    game.ui_panel = Some(UiPanel::Market);
    for _ in 0..14 {
        frame!(InputState::empty(0.1));
        next_frame().await;
    }
    frame!(InputState::empty(0.1), capture "step_view_market");

    // ViewMarket should have auto-advanced (panel open + timer > 1s)
    for _ in 0..5 {
        frame!(InputState::empty(0.1));
        next_frame().await;
        if tut.step == TutorialStep::BuyGoods {
            break;
        }
    }
    assert_eq!(tut.step, TutorialStep::BuyGoods, "ViewMarket should auto-advance");

    // === BuyGoods step (buy some Water) ===
    game.buy_resource(Resource::Water);
    for _ in 0..4 {
        frame!(InputState::empty(0.016));
        next_frame().await;
    }
    frame!(InputState::empty(0.016), capture "step_buy_goods");
    for _ in 0..5 {
        frame!(InputState::empty(0.1));
        next_frame().await;
        if tut.step == TutorialStep::MapNavigation {
            break;
        }
    }
    assert_eq!(tut.step, TutorialStep::MapNavigation, "BuyGoods should auto-advance");

    // === MapNavigation step (pan with W key) ===
    for _ in 0..19 {
        frame!(InputState::empty(0.1).with_key_down(KeyCode::W));
        next_frame().await;
    }
    frame!(InputState::empty(0.1).with_key_down(KeyCode::W), capture "step_map_nav");
    for _ in 0..5 {
        frame!(InputState::empty(0.1).with_key_down(KeyCode::W));
        next_frame().await;
        if tut.step == TutorialStep::SelectDestination {
            break;
        }
    }
    assert_eq!(tut.step, TutorialStep::SelectDestination, "MapNavigation should auto-advance");

    // === SelectDestination step (press O for suggestions) ===
    frame!(InputState::empty(0.016).with_key_pressed(KeyCode::O));
    next_frame().await;
    for _ in 0..2 {
        frame!(InputState::empty(0.016));
        next_frame().await;
    }
    frame!(InputState::empty(0.016), capture "step_select_dest");

    // === Toggle suggestions off with O key (covers show_suggestions = false) ===
    frame!(InputState::empty(0.016).with_key_pressed(KeyCode::O));
    next_frame().await;
    // Turn them back on for the next step
    frame!(InputState::empty(0.016).with_key_pressed(KeyCode::O));
    next_frame().await;

    // === LaunchTransfer step (select suggestion 1, then Enter) ===
    frame!(InputState::empty(0.016).with_key_pressed(KeyCode::Key1));
    next_frame().await;

    frame!(
        InputState::empty(0.016).with_key_pressed(KeyCode::Enter),
        capture "step_transfer_select"
    );

    // === InTransit step (press Equal to increase warp, wait for arrival) ===
    frame!(
        InputState::empty(0.016).with_key_pressed(KeyCode::Equal),
        capture "step_in_transit"
    );

    // Small dt frames while InTransit to exercise camera follow (line 148).
    for _ in 0..5 {
        if !matches!(game.state, GameState::InTransit { .. }) {
            break;
        }
        frame!(InputState::empty(0.001));
        next_frame().await;
    }

    // === Wait for arrival — default warp is already high (~375K) ===
    for _ in 0..600 {
        frame!(InputState::empty(10.0));
        next_frame().await;
        if matches!(game.state, GameState::Docked) {
            break;
        }
    }
    assert!(matches!(game.state, GameState::Docked), "Should have arrived and be docked");

    // === SellGoods step (sell Water for profit) ===
    game.sell_resource(Resource::Water);
    for _ in 0..4 {
        frame!(InputState::empty(0.016));
        next_frame().await;
    }
    frame!(InputState::empty(0.016), capture "step_sell_goods");

    // === CheckEvents step (open Events tab, wait for timer > 1s) ===
    // SellGoods auto-advances immediately (credits increased from sell)
    for _ in 0..10 {
        frame!(InputState::empty(0.1));
        next_frame().await;
        if tut.step == TutorialStep::CheckEvents {
            break;
        }
    }
    assert_eq!(tut.step, TutorialStep::CheckEvents);
    game.ui_panel = Some(UiPanel::Events);
    for _ in 0..14 {
        frame!(InputState::empty(0.1));
        next_frame().await;
    }
    frame!(InputState::empty(0.1), capture "step_check_events");

    // === AcceptMission step (accept an event — guaranteed by generate_tutorial_events) ===
    for _ in 0..5 {
        frame!(InputState::empty(0.1));
        next_frame().await;
        if tut.step == TutorialStep::AcceptMission {
            break;
        }
    }
    assert_eq!(tut.step, TutorialStep::AcceptMission);
    assert!(!game.available_events.is_empty(), "Tutorial should guarantee mission events");
    game.accept_event(0);
    for _ in 0..4 {
        frame!(InputState::empty(0.016));
        next_frame().await;
    }
    frame!(InputState::empty(0.016), capture "step_accept_mission");

    // === Refuel step (press R to top up fuel) ===
    for _ in 0..5 {
        frame!(InputState::empty(0.1));
        next_frame().await;
        if tut.step == TutorialStep::Refuel {
            break;
        }
    }
    assert_eq!(tut.step, TutorialStep::Refuel);
    game.refuel();
    for _ in 0..4 {
        frame!(InputState::empty(0.016));
        next_frame().await;
    }
    frame!(InputState::empty(0.016), capture "step_refuel");

    // === ViewUpgrades step (open Upgrades tab, wait for timer > 1s) ===
    for _ in 0..5 {
        frame!(InputState::empty(0.1));
        next_frame().await;
        if tut.step == TutorialStep::ViewUpgrades {
            break;
        }
    }
    assert_eq!(tut.step, TutorialStep::ViewUpgrades);
    game.ui_panel = Some(UiPanel::Upgrades);
    for _ in 0..14 {
        frame!(InputState::empty(0.1));
        next_frame().await;
    }
    frame!(InputState::empty(0.1), capture "step_view_upgrades");

    // === UseSuggestions step (press O for suggestions) ===
    for _ in 0..5 {
        frame!(InputState::empty(0.1));
        next_frame().await;
        if tut.step == TutorialStep::UseSuggestions {
            break;
        }
    }
    assert_eq!(tut.step, TutorialStep::UseSuggestions);
    // Tutorial-mode O key to toggle suggestions (covers lines 136-139)
    frame!(InputState::empty(0.016).with_key_pressed(KeyCode::O));
    next_frame().await;
    for _ in 0..4 {
        frame!(InputState::empty(0.016));
        next_frame().await;
    }
    frame!(InputState::empty(0.016), capture "step_use_suggestions");
    // Toggle off and back on (covers both branches)
    frame!(InputState::empty(0.016).with_key_pressed(KeyCode::O));
    next_frame().await;

    // === CompleteMission step (complete the mission) ===
    for _ in 0..5 {
        frame!(InputState::empty(0.1));
        next_frame().await;
        if tut.step == TutorialStep::CompleteMission {
            break;
        }
    }
    assert_eq!(tut.step, TutorialStep::CompleteMission);
    // Complete mission by clearing active_missions (simulates delivery)
    game.active_missions.clear();
    for _ in 0..10 {
        frame!(InputState::empty(0.1));
        next_frame().await;
    }
    frame!(InputState::empty(0.016), capture "step_complete_mission");

    // === BuyEngineUpgrade step (upgrade engine to level 2) ===
    for _ in 0..5 {
        frame!(InputState::empty(0.1));
        next_frame().await;
        if tut.step == TutorialStep::BuyEngineUpgrade {
            break;
        }
    }
    assert_eq!(tut.step, TutorialStep::BuyEngineUpgrade);
    game.ship.engine_level = 2;
    game.ship.exhaust_velocity = 80_000.0;
    for _ in 0..5 {
        frame!(InputState::empty(0.1));
        next_frame().await;
    }
    frame!(InputState::empty(0.016), capture "step_buy_engine_upgrade");

    // === ReachOuterSystem step (dock at Gamma Hub, body 3) ===
    for _ in 0..5 {
        frame!(InputState::empty(0.1));
        next_frame().await;
        if tut.step == TutorialStep::ReachOuterSystem {
            break;
        }
    }
    assert_eq!(tut.step, TutorialStep::ReachOuterSystem);
    game.docked_at = Some(3); // Gamma Hub at 3.0 AU
    for _ in 0..5 {
        frame!(InputState::empty(0.1));
        next_frame().await;
    }
    frame!(InputState::empty(0.016), capture "step_reach_outer_system");

    // === Explore step (wait for timer > 3s) ===
    for _ in 0..5 {
        frame!(InputState::empty(0.1));
        next_frame().await;
        if tut.step == TutorialStep::Explore {
            break;
        }
    }
    assert_eq!(tut.step, TutorialStep::Explore);
    for _ in 0..35 {
        frame!(InputState::empty(0.1));
        next_frame().await;
    }
    frame!(InputState::empty(0.1), capture "step_explore");

    // === Tutorial-mode Enter to skip step (covers lines 170-172) ===
    frame!(InputState::empty(0.016).with_key_pressed(KeyCode::Enter));
    next_frame().await;

    // === Complete ===
    for _ in 0..5 {
        frame!(InputState::empty(0.1));
        next_frame().await;
        if tut.step == TutorialStep::Complete {
            break;
        }
    }
    assert_eq!(tut.step, TutorialStep::Complete);
    for _ in 0..2 {
        frame!(InputState::empty(0.016));
        next_frame().await;
    }
    frame!(InputState::empty(0.016), capture "step_complete");

    // === Double-Esc test ===
    // First Esc — should show pending state
    frame!(InputState::empty(0.016).with_key_pressed(KeyCode::Escape));
    next_frame().await;
    assert!(tut.is_esc_pending());
    frame!(InputState::empty(0.016), capture "step_esc_pending");

    // Let timer expire (>3s)
    for _ in 0..40 {
        frame!(InputState::empty(0.1));
        next_frame().await;
    }
    assert!(!tut.is_esc_pending());
}

// === Phase C: Normal game — comprehensive render coverage ===

#[allow(clippy::too_many_lines)]
async fn phase_normal_game(screenshots: &mut Vec<Snapshot>) {
    let mut game = Game::new_tutorial();
    let input = InputState::empty(0.016);
    let sw = screen_width();
    let px = sw - 400.0 - 5.0;

    // --- Docked with Market panel (default) ---
    game.ui_panel = Some(UiPanel::Market);
    run_game_frame(&mut game, &input);
    capture_screenshot(screenshots, "game_market");
    next_frame().await;

    // --- Market panel with black market (station has black market + player has contraband) ---
    // Trim regular market to 3 entries so the black market section fits on screen
    let saved_market = game.docked_at.and_then(|idx| game.system.bodies[idx].market.clone());
    if let Some(idx) = game.docked_at {
        if let Some(ref mut market) = game.system.bodies[idx].market {
            market.entries.truncate(3);
        }
    }
    game.current_black_market = Some(BlackMarket {
        entries: vec![
            BlackMarketEntry {
                contraband: Contraband::Weapons,
                buy_price: 600.0,
                sell_price: 400.0,
                stock: 50.0,
            },
            BlackMarketEntry {
                contraband: Contraband::Stimulants,
                buy_price: 350.0,
                sell_price: 250.0,
                stock: 80.0,
            },
            BlackMarketEntry {
                contraband: Contraband::CounterfeitGoods,
                buy_price: 220.0,
                sell_price: 150.0,
                stock: 30.0,
            },
        ],
    });
    game.contraband.add(Contraband::Weapons, 10.0);
    game.contraband.add(Contraband::Stimulants, 5.0);
    game.ship.credits = 100_000.0;
    game.ui_panel = Some(UiPanel::Market);
    run_game_frame(&mut game, &input);
    capture_screenshot(screenshots, "game_black_market");
    next_frame().await;
    // Click Buy button on first BM entry (with 3 market entries)
    // y = 202(tabs) + 25(header) + 22(compact) + 20(cols) + 3*20(entries)
    //   + 4(gap) + 20(BM header+cols) = 353
    let bm_entry_y = 353.0_f32;
    let bm_buy_click = InputState::empty(0.016)
        .with_mouse_pos(px + 310.0, bm_entry_y + 12.0)
        .with_mouse_btn_pressed(MouseButton::Left);
    game.ui_panel = Some(UiPanel::Market);
    run_game_frame(&mut game, &bm_buy_click);
    next_frame().await;
    // Click Sell button on first BM entry
    let bm_sell_click = InputState::empty(0.016)
        .with_mouse_pos(px + 332.0, bm_entry_y + 12.0)
        .with_mouse_btn_pressed(MouseButton::Left);
    game.ui_panel = Some(UiPanel::Market);
    run_game_frame(&mut game, &bm_sell_click);
    next_frame().await;
    // Restore market and clear black market state for remaining tests
    if let Some(idx) = game.docked_at {
        game.system.bodies[idx].market = saved_market;
    }
    game.current_black_market = None;
    game.contraband = gravity_game::test_harness::ContrabandInventory::new();

    // --- Market panel with processing (dock at Refinery station) ---
    // Save current state and switch to a Refinery for processing UI
    let saved_settlement = game.docked_at.and_then(|idx| game.system.bodies[idx].settlement);
    let saved_market_for_proc =
        game.docked_at.and_then(|idx| game.system.bodies[idx].market.clone());
    if let Some(idx) = game.docked_at {
        game.system.bodies[idx].settlement = Some(SettlementType::Refinery);
        // Trim market to 3 entries so processing section fits on screen
        if let Some(ref mut market) = game.system.bodies[idx].market {
            market.entries.truncate(3);
        }
    }
    // Give player input resources and credits for processing
    game.ship.add_cargo(Resource::IronOre, 200.0);
    game.ship.add_cargo(Resource::Carbon, 100.0);
    game.ship.credits = 50_000.0;
    game.ui_panel = Some(UiPanel::Market);
    run_game_frame(&mut game, &input);
    capture_screenshot(screenshots, "game_processing");
    next_frame().await;

    // Click Process button on first recipe (IronOre > Metals at Refinery)
    // y = 202(tabs) + 25(header) + 22(compact) + 20(cols) + 3*20(entries)
    //   + 4(gap) + 20(PROCESSING header+cols) = 353
    let proc_entry_y = 353.0_f32;
    let proc_click = InputState::empty(0.016)
        .with_mouse_pos(px + 355.0, proc_entry_y + 12.0)
        .with_mouse_btn_pressed(MouseButton::Left);
    game.ui_panel = Some(UiPanel::Market);
    run_game_frame(&mut game, &proc_click);
    next_frame().await;

    // Restore settlement and market
    if let Some(idx) = game.docked_at {
        game.system.bodies[idx].settlement = saved_settlement;
        game.system.bodies[idx].market = saved_market_for_proc;
    }

    // --- Price comparison mode (C key toggle) ---
    // Now shows all inhabited stations, not just visited ones
    game.compare_mode = true;
    game.ui_panel = Some(UiPanel::Market);
    run_game_frame(&mut game, &input);
    capture_screenshot(screenshots, "game_compare_mode");
    next_frame().await;
    game.compare_mode = false;

    // --- Compare mode with no other inhabited stations (empty path) ---
    // Temporarily mark other bodies as uninhabited to trigger empty message
    let saved_inhabited: Vec<(usize, bool)> =
        game.system.bodies.iter().enumerate().map(|(i, b)| (i, b.inhabited)).collect();
    for (i, body) in game.system.bodies.iter_mut().enumerate() {
        if Some(i) != game.docked_at {
            body.inhabited = false;
        }
    }
    game.compare_mode = true;
    game.ui_panel = Some(UiPanel::Market);
    run_game_frame(&mut game, &input);
    next_frame().await;
    game.compare_mode = false;
    for (i, inhabited) in &saved_inhabited {
        game.system.bodies[*i].inhabited = *inhabited;
    }

    // --- Layout coordinates for inhabited body panels ---
    // header_h=110 for inhabited bodies, tabs at y=120, 3 rows of tabs (+82) → y=202
    // draw_market_panel(y=202): +25 panel header → 227
    let tabs_end_y = 110.0 + 10.0 + 82.0; // 202.0 (3 rows of tabs)
                                          // Compact line (fuel+space+qty+REFUEL): y=210, REFUEL at (px+330, 208, 62, 20)
    let refuel_btn_y = tabs_end_y + 25.0 - 2.0; // 208.0 (REFUEL button at y-2)
                                                // After compact(+22) + column headers(+20) → first resource at 252
    let first_resource_y = tabs_end_y + 25.0 + 22.0 + 20.0; // 252.0

    // --- Click REFUEL button (at px+330..px+392, refuel_btn_y..refuel_btn_y+20) ---
    let refuel_click = InputState::empty(0.016)
        .with_mouse_pos(px + 360.0, refuel_btn_y + 10.0)
        .with_mouse_btn_pressed(MouseButton::Left);
    game.ui_panel = Some(UiPanel::Market);
    run_game_frame(&mut game, &refuel_click);
    next_frame().await;

    // --- Click B (buy) button for first resource ---
    // B button at px + 290, y = first_resource_y, w=18, h=20
    let buy_click = InputState::empty(0.016)
        .with_mouse_pos(px + 300.0, first_resource_y + 12.0)
        .with_mouse_btn_pressed(MouseButton::Left);
    game.ship.credits = 100_000.0;
    game.ui_panel = Some(UiPanel::Market);
    run_game_frame(&mut game, &buy_click);
    next_frame().await;

    // --- Click + (buy max) button for first resource ---
    let buy_max_click = InputState::empty(0.016)
        .with_mouse_pos(px + 322.0, first_resource_y + 12.0)
        .with_mouse_btn_pressed(MouseButton::Left);
    game.ui_panel = Some(UiPanel::Market);
    run_game_frame(&mut game, &buy_max_click);
    next_frame().await;

    // --- Click S (sell) button for first resource ---
    let sell_click = InputState::empty(0.016)
        .with_mouse_pos(px + 344.0, first_resource_y + 12.0)
        .with_mouse_btn_pressed(MouseButton::Left);
    game.ui_panel = Some(UiPanel::Market);
    run_game_frame(&mut game, &sell_click);
    next_frame().await;

    // --- Click - (sell all) button for first resource ---
    let sell_all_click = InputState::empty(0.016)
        .with_mouse_pos(px + 366.0, first_resource_y + 12.0)
        .with_mouse_btn_pressed(MouseButton::Left);
    game.ui_panel = Some(UiPanel::Market);
    run_game_frame(&mut game, &sell_all_click);
    next_frame().await;

    // --- Tab clicks to switch panels (3 rows of 4 tabs each) ---
    // Row 1 tabs at y = header_h + 10 = 120, Row 2 at y+26=146, Row 3 at y+52=172
    let tab_w: f32 = 400.0 / 4.0;
    // Row 1: Market, Events, Upgrades, Missions
    for tab_idx in 0..4 {
        let tab_x = tab_w.mul_add(tab_idx as f32, px);
        let tab_click = InputState::empty(0.016)
            .with_mouse_pos(tab_x + tab_w / 2.0, 120.0 + 14.0)
            .with_mouse_btn_pressed(MouseButton::Left);
        run_game_frame(&mut game, &tab_click);
        next_frame().await;
    }
    // Row 2: Contracts, Crew, Rep, Stats
    for tab_idx in 0..4 {
        let tab_x = tab_w.mul_add(tab_idx as f32, px);
        let tab_click = InputState::empty(0.016)
            .with_mouse_pos(tab_x + tab_w / 2.0, 146.0 + 14.0)
            .with_mouse_btn_pressed(MouseButton::Left);
        run_game_frame(&mut game, &tab_click);
        next_frame().await;
    }
    // Row 3: Tech, Ships, Modules, News
    for tab_idx in 0..4 {
        let tab_x = tab_w.mul_add(tab_idx as f32, px);
        let tab_click = InputState::empty(0.016)
            .with_mouse_pos(tab_x + tab_w / 2.0, 172.0 + 14.0)
            .with_mouse_btn_pressed(MouseButton::Left);
        run_game_frame(&mut game, &tab_click);
        next_frame().await;
    }

    // --- Tab to Events panel ---
    game.ui_panel = Some(UiPanel::Events);
    // Ensure we have events to display
    if game.available_events.is_empty() {
        game.available_events.push(Event {
            description: "A very long event description that should trigger word wrapping in the events panel because it has many words in it and needs to span multiple lines for display".to_string(),
            event_type: EventType::Passenger {
                destination: 2,
                reward: 1000.0,
            },
        });
    }
    run_game_frame(&mut game, &input);
    capture_screenshot(screenshots, "game_events");
    next_frame().await;

    // --- Click ACCEPT button on event (covers lines 1016-1017, 1032) ---
    // Events panel: y starts at 123 (90+33), header 25, first event text at ~148
    // Accept button: x = px + 335, y ~= event_text_end - LINE_H/2, w = 55, h = 24
    // For a short event, text is ~1 line (LINE_H * 0.8 = 20.8), so accept is at ~148 + 20.8 - 13 = ~156
    // But we need events to test this. Let's add a short event first.
    game.available_events = vec![Event {
        description: "Take a passenger to Alpha Colony".to_string(),
        event_type: EventType::Passenger { destination: 2, reward: 500.0 },
    }];
    game.ui_panel = Some(UiPanel::Events);
    // First render to see the layout
    run_game_frame(&mut game, &input);
    next_frame().await;
    // Now click accept — text line 20.8, dest tag 20.8, accept at y + LINE_H*-0.5
    let accept_y = 148.0 + 20.8 + 20.8 - 13.0;
    let accept_click = InputState::empty(0.016)
        .with_mouse_pos(px + 360.0, accept_y + 12.0)
        .with_mouse_btn_pressed(MouseButton::Left);
    // Re-add the event since accept will consume it
    game.available_events = vec![Event {
        description: "Take a passenger to Alpha Colony".to_string(),
        event_type: EventType::Passenger { destination: 2, reward: 500.0 },
    }];
    game.ui_panel = Some(UiPanel::Events);
    run_game_frame(&mut game, &accept_click);
    next_frame().await;

    // --- Click event text to highlight destination (covers lines 1023, 1034) ---
    game.available_events = vec![Event {
        description: "Deliver goods to Beta Station".to_string(),
        event_type: EventType::Delivery {
            destination: 3,
            resource: Resource::Water,
            amount_kg: 50.0,
            reward: 1000.0,
        },
    }];
    game.ui_panel = Some(UiPanel::Events);
    // Click on the event text area (not the accept button)
    let event_text_click = InputState::empty(0.016)
        .with_mouse_pos(px + 100.0, 155.0)
        .with_mouse_btn_pressed(MouseButton::Left);
    run_game_frame(&mut game, &event_text_click);
    next_frame().await;

    // --- Events panel empty case ---
    let saved_events = std::mem::take(&mut game.available_events);
    game.ui_panel = Some(UiPanel::Events);
    run_game_frame(&mut game, &input);
    next_frame().await;
    game.available_events = saved_events;

    // --- Tab to Upgrades panel ---
    game.ui_panel = Some(UiPanel::Upgrades);
    game.ship.credits = 50_000.0;
    run_game_frame(&mut game, &input);
    capture_screenshot(screenshots, "game_upgrades");
    next_frame().await;

    // --- Click BUY button for an upgrade (covers line 1065) ---
    // Upgrades: start at y = 123 (90+33) + 25 (header) = 148
    // Each upgrade: name (26) + desc (26) + cost/buy (26) + 5 = 83 pixels
    // First upgrade BUY button: y = 148 + 26 + 26 = 200, x = px + 320, w = 70, h = 24
    let upgrade_buy_y = 148.0 + 26.0 + 26.0;
    let upgrade_click = InputState::empty(0.016)
        .with_mouse_pos(px + 355.0, upgrade_buy_y + 12.0)
        .with_mouse_btn_pressed(MouseButton::Left);
    game.ship.credits = 50_000.0;
    game.ui_panel = Some(UiPanel::Upgrades);
    run_game_frame(&mut game, &upgrade_click);
    next_frame().await;

    // --- Max level upgrade coverage ---
    game.ship.engine_level = 10;
    game.ui_panel = Some(UiPanel::Upgrades);
    run_game_frame(&mut game, &input);
    next_frame().await;
    game.ship.engine_level = 1;

    // --- Tab to Missions panel ---
    game.ui_panel = Some(UiPanel::Missions);
    if game.active_missions.is_empty() {
        game.active_missions.push(Mission {
            description:
                "Deliver Water to Beta Colony for a big reward — this is a long mission description"
                    .to_string(),
            event_type: EventType::Delivery {
                destination: 2,
                resource: Resource::Water,
                amount_kg: 50.0,
                reward: 2000.0,
            },
            accepted_time: 0.0,
        });
    }
    run_game_frame(&mut game, &input);
    capture_screenshot(screenshots, "game_missions");
    next_frame().await;

    // --- Click on mission text to highlight destination (covers lines 1101-1103, 1110) ---
    let mission_text_click = InputState::empty(0.016)
        .with_mouse_pos(px + 100.0, 160.0)
        .with_mouse_btn_pressed(MouseButton::Left);
    game.ui_panel = Some(UiPanel::Missions);
    run_game_frame(&mut game, &mission_text_click);
    next_frame().await;

    // --- Missions panel empty ---
    let saved_missions = std::mem::take(&mut game.active_missions);
    game.ui_panel = Some(UiPanel::Missions);
    run_game_frame(&mut game, &input);
    next_frame().await;
    game.active_missions = saved_missions;

    // --- Crew panel (populated with crew members for branch coverage) ---
    game.crew.members.push(CrewMember {
        name: "Kai Voss".to_string(),
        role: CrewRole::Pilot,
        skill: 3,
        wage: 1500.0,
    });
    game.crew.members.push(CrewMember {
        name: "Suri Chen".to_string(),
        role: CrewRole::Engineer,
        skill: 2,
        wage: 800.0,
    });
    game.crew.members.push(CrewMember {
        name: "Mira Patel".to_string(),
        role: CrewRole::Trader,
        skill: 4,
        wage: 2400.0,
    });
    // Add a Medic to exercise the aging bonus display (render.rs:1603-1604)
    game.crew.members.push(CrewMember {
        name: "Doc Rivera".to_string(),
        role: CrewRole::Medic,
        skill: 2,
        wage: 900.0,
    });
    game.ui_panel = Some(UiPanel::Crew);
    run_game_frame(&mut game, &input);
    capture_screenshot(screenshots, "game_crew");
    next_frame().await;

    // --- Click Fire button on first crew member (covers render.rs:1574-1575, 1579-1580) ---
    // Crew panel y: header_h(110) + 10 + 82 = 202, +25 panel header = 227
    // Crew count line: +LINE_H(26)+4 = 257. First Fire button: (px+330, 261, 60, 22)
    let fire_click = InputState::empty(0.016)
        .with_mouse_pos(px + 360.0, 272.0)
        .with_mouse_btn_pressed(MouseButton::Left);
    game.ui_panel = Some(UiPanel::Crew);
    run_game_frame(&mut game, &fire_click);
    next_frame().await;

    // --- Crew hire: use a larger ship class to allow hiring ---
    // Shuttle max_crew=1, Freighter max_crew=3. Switch to Freighter.
    game.ship.ship_class = gravity_game::test_harness::ShipClass::Freighter;
    game.crew.members.clear(); // 0 crew, max 3 → not at capacity
    game.available_crew = vec![CrewMember {
        name: "New Pilot".to_string(),
        role: CrewRole::Pilot,
        skill: 2,
        wage: 500.0,
    }];
    game.ui_panel = Some(UiPanel::Crew);
    // draw_crew_panel(y=202): +25 header = 227
    // Crew count(26+4) = 257
    // 0 members → skip member list
    // Bonuses: +8 = 265, "BONUSES:" +26 = 291
    // No crew → fuel=0%, mass=0%, trade=0%, aging=0% → skip all 4
    // Hire section: +26 = 317, "AVAILABLE RECRUITS" +26+4 = 347
    // First recruit: Hire btn at (px+330, 347+4=351, 60, 22)
    run_game_frame(&mut game, &input);
    next_frame().await;
    let hire_btn_y = 351.0_f32;
    let hire_click = InputState::empty(0.016)
        .with_mouse_pos(px + 360.0, hire_btn_y + 11.0)
        .with_mouse_btn_pressed(MouseButton::Left);
    // Re-set recruits since previous render shouldn't have consumed them
    game.available_crew = vec![CrewMember {
        name: "New Pilot".to_string(),
        role: CrewRole::Pilot,
        skill: 2,
        wage: 500.0,
    }];
    game.ui_panel = Some(UiPanel::Crew);
    run_game_frame(&mut game, &hire_click);
    next_frame().await;

    // --- Crew hire: empty recruits (covers "No recruits available" text) ---
    game.available_crew.clear();
    game.crew.members.clear(); // still not at capacity with Freighter
    game.ui_panel = Some(UiPanel::Crew);
    run_game_frame(&mut game, &input);
    next_frame().await;
    // Restore ship class
    game.ship.ship_class = gravity_game::test_harness::ShipClass::Shuttle;

    // --- Contracts panel (populated with contracts for branch coverage) ---
    game.contract_board.contracts = vec![
        Contract {
            contract_type: ContractType::Hauling {
                destination: 2,
                resource: Resource::Water,
                amount_kg: 150.0,
                reward: 3000.0,
            },
            description: "Hauling: deliver 150 kg Water to Beta Colony".to_string(),
            min_reputation: 0.0,
            posted_at: 0.0,
        },
        Contract {
            contract_type: ContractType::Express {
                destination: 3,
                resource: Resource::Data,
                amount_kg: 30.0,
                reward: 5000.0,
                deadline: 30.0f64.mul_add(86_400.0, game.time),
            },
            description: "Express: rush 30 kg Data to Gamma Hub".to_string(),
            min_reputation: 10.0,
            posted_at: 0.0,
        },
        Contract {
            contract_type: ContractType::BulkSupply {
                destination: 2,
                resource: Resource::Metals,
                amount_kg: 500.0,
                reward: 8000.0,
            },
            description: "Bulk Supply: deliver 500 kg Metals to Beta Colony".to_string(),
            min_reputation: 25.0,
            posted_at: 0.0,
        },
    ];
    game.ui_panel = Some(UiPanel::Contracts);
    run_game_frame(&mut game, &input);
    capture_screenshot(screenshots, "game_contracts");
    next_frame().await;

    // --- Click Accept button on first contract (covers render.rs:1667-1668, 1672-1673) ---
    // Contracts panel y: 202, +25 header = 227. First type label: y += LINE_H → 253
    // Accept button: simple_button(px + PANEL_W - 80, y, 70, 22) = (px+320, 253, 70, 22)
    // Re-add contracts since they may have been consumed
    game.contract_board.contracts = vec![Contract {
        contract_type: ContractType::Hauling {
            destination: 2,
            resource: Resource::Water,
            amount_kg: 150.0,
            reward: 3000.0,
        },
        description: "Hauling: deliver 150 kg Water to Beta Colony".to_string(),
        min_reputation: 0.0,
        posted_at: 0.0,
    }];
    game.ui_panel = Some(UiPanel::Contracts);
    let accept_contract_click = InputState::empty(0.016)
        .with_mouse_pos(px + 355.0, 264.0)
        .with_mouse_btn_pressed(MouseButton::Left);
    run_game_frame(&mut game, &accept_contract_click);
    next_frame().await;

    // --- Reputation panel (populated with faction rep, anomalies, insurance) ---
    game.reputation.modify(Faction::MinersGuild, 45.0);
    game.reputation.modify(Faction::IndustrialUnion, -25.0);
    game.reputation.modify(Faction::TechConsortium, 80.0);
    game.reputation.modify(Faction::MerchantAlliance, 5.0);
    game.anomalies.anomalies = vec![
        Anomaly { anomaly_type: AnomalyType::DerelictShip, body_idx: 2, explored: false },
        Anomaly { anomaly_type: AnomalyType::TechCache, body_idx: 3, explored: true },
        Anomaly { anomaly_type: AnomalyType::SignalSource, body_idx: 1, explored: false },
    ];
    game.anomalies.total_explored = 1;
    game.insurance.policies = vec![
        InsurancePolicy {
            insurance_type: InsuranceType::Cargo,
            premium: 500.0,
            expires_at: 60.0f64.mul_add(86_400.0, game.time),
        },
        InsurancePolicy {
            insurance_type: InsuranceType::Hull,
            premium: 1500.0,
            expires_at: 30.0f64.mul_add(86_400.0, game.time),
        },
    ];
    game.ui_panel = Some(UiPanel::Reputation);
    run_game_frame(&mut game, &input);
    capture_screenshot(screenshots, "game_reputation");
    next_frame().await;

    // --- Anomaly explore: dock at anomaly body and click Explore button ---
    // Compact reputation panel: y=202+25=227, 4 factions*(26+2)=112 → y=339
    // Anomaly section: +26gap=365, "ANOMALIES"+26+4=395, stats+26=421
    // First unexplored anomaly: Explore btn at 421+4=425
    let saved_docked_for_anomaly = game.docked_at;
    game.docked_at = Some(2); // anomaly at body_idx: 2
    game.anomalies.anomalies =
        vec![Anomaly { anomaly_type: AnomalyType::DerelictShip, body_idx: 2, explored: false }];
    game.anomalies.total_explored = 0;
    game.insurance.policies.clear();
    game.ui_panel = Some(UiPanel::Reputation);
    run_game_frame(&mut game, &input);
    next_frame().await;
    let explore_btn_y = 425.0_f32;
    let explore_click = InputState::empty(0.016)
        .with_mouse_pos(px + 355.0, explore_btn_y + 11.0)
        .with_mouse_btn_pressed(MouseButton::Left);
    // Re-set anomaly since render may not have consumed it yet
    game.anomalies.anomalies =
        vec![Anomaly { anomaly_type: AnomalyType::DerelictShip, body_idx: 2, explored: false }];
    game.anomalies.total_explored = 0;
    game.ui_panel = Some(UiPanel::Reputation);
    run_game_frame(&mut game, &explore_click);
    next_frame().await;
    game.docked_at = saved_docked_for_anomaly;

    // --- Insurance buy: click Buy Cargo and Buy Hull buttons ---
    // Compact reputation panel: y=227, 4 factions*(26+2)=112 → y=339
    // +26gap=365, "ANOMALIES"+26+4=395, stats+26=421
    // No anomaly entries. +26gap=447, "BUY INSURANCE"+26+4=477
    // Cargo btn at 477+4=481, Hull btn at 477+28+4=509
    game.anomalies.anomalies.clear();
    game.insurance.policies.clear();
    game.ship.credits = 100_000.0;
    game.ui_panel = Some(UiPanel::Reputation);
    run_game_frame(&mut game, &input);
    next_frame().await;
    let buy_cargo_btn_y = 481.0_f32;
    let buy_cargo_click = InputState::empty(0.016)
        .with_mouse_pos(px + 360.0, buy_cargo_btn_y + 5.0)
        .with_mouse_btn_pressed(MouseButton::Left);
    game.insurance.policies.clear();
    game.ui_panel = Some(UiPanel::Reputation);
    run_game_frame(&mut game, &buy_cargo_click);
    next_frame().await;
    // Hull button — now fits on screen with compact reputation layout
    let buy_hull_btn_y = 509.0_f32;
    let buy_hull_click = InputState::empty(0.016)
        .with_mouse_pos(px + 360.0, buy_hull_btn_y + 5.0)
        .with_mouse_btn_pressed(MouseButton::Left);
    game.insurance.policies.clear();
    game.ui_panel = Some(UiPanel::Reputation);
    run_game_frame(&mut game, &buy_hull_click);
    next_frame().await;

    // --- ui_panel = None coverage ---
    game.ui_panel = None;
    run_game_frame(&mut game, &input);
    next_frame().await;

    // --- Paused state → draw_hud paused branch ---
    game.paused = true;
    game.ui_panel = Some(UiPanel::Market);
    run_game_frame(&mut game, &input);
    capture_screenshot(screenshots, "game_paused");
    next_frame().await;
    game.paused = false;

    // --- Suggestions panel + trajectories ---
    game.compute_suggestions();
    assert!(game.show_suggestions);
    run_game_frame(&mut game, &input);
    capture_screenshot(screenshots, "game_suggestions");
    next_frame().await;

    // --- Show suggestions via O key in run_game_frame (covers line 180) ---
    game.show_suggestions = false;
    let o_on = InputState::empty(0.016).with_key_pressed(KeyCode::O);
    run_game_frame(&mut game, &o_on);
    next_frame().await;

    // --- Hide suggestions with O key (covers line 178 in run_game_frame path) ---
    let o_off = InputState::empty(0.016).with_key_pressed(KeyCode::O);
    run_game_frame(&mut game, &o_off);
    next_frame().await;

    // --- Hide suggestions with Escape ---
    game.compute_suggestions();
    let esc_input = InputState::empty(0.016).with_key_pressed(KeyCode::Escape);
    run_game_frame(&mut game, &esc_input);
    next_frame().await;

    // --- TransferSelect state ---
    // Reduce nav_level to get 3 options that fit on screen
    game.ship.nav_level = 1;
    let inhabited = game.system.inhabited_indices();
    let dest = *inhabited.iter().find(|&&i| Some(i) != game.docked_at).unwrap();
    game.select_destination(dest);
    assert!(matches!(game.state, GameState::TransferSelect { .. }));
    run_game_frame(&mut game, &input);
    capture_screenshot(screenshots, "game_transfer_select");
    next_frame().await;

    // --- Click to select an option in TransferSelect ---
    let click_input = InputState::empty(0.016)
        .with_mouse_pos(px + 200.0, 100.0)
        .with_mouse_btn_pressed(MouseButton::Left);
    run_game_frame(&mut game, &click_input);
    next_frame().await;

    // --- Click LAUNCH button (covers line 1187) ---
    // With nav_level=1 → 3 options. Launch button: y = 35 + 3*64 + 5 = 232
    game.ship.fuel = game.ship.fuel_capacity; // ensure affordable
    game.select_destination(dest);
    let launch_y = 3.0f32.mul_add(64.0, 35.0) + 5.0;
    let launch_click = InputState::empty(0.016)
        .with_mouse_pos(px + 200.0, launch_y + 15.0)
        .with_mouse_btn_pressed(MouseButton::Left);
    run_game_frame(&mut game, &launch_click);
    next_frame().await;

    // If launched, wait for arrival
    if matches!(game.state, GameState::InTransit { .. }) {
        run_game_frame(&mut game, &input);
        capture_screenshot(screenshots, "game_in_transit_early");
        next_frame().await;

        for _ in 0..600 {
            let fast_input = InputState::empty(10.0);
            run_game_frame(&mut game, &fast_input);
            next_frame().await;
            if matches!(game.state, GameState::Docked) {
                break;
            }
        }
    }

    // If we didn't launch via mouse click, try Enter key
    if !matches!(game.state, GameState::InTransit { .. } | GameState::Docked) {
        game.ship.fuel = game.ship.fuel_capacity;
        game.select_destination(dest);
        let launch_input = InputState::empty(0.016).with_key_pressed(KeyCode::Enter);
        run_game_frame(&mut game, &launch_input);
        if matches!(game.state, GameState::InTransit { .. }) {
            run_game_frame(&mut game, &input);
            capture_screenshot(screenshots, "game_in_transit_early");
            next_frame().await;
            for _ in 0..600 {
                let fast_input = InputState::empty(10.0);
                run_game_frame(&mut game, &fast_input);
                next_frame().await;
                if matches!(game.state, GameState::Docked) {
                    break;
                }
            }
        }
    }

    // --- Click CANCEL button in TransferSelect (covers line 1195) ---
    // After transit, docked_at may have changed, so pick a new destination
    let cancel_dest = *inhabited.iter().find(|&&i| Some(i) != game.docked_at).unwrap();
    game.state = GameState::Docked;
    game.select_destination(cancel_dest);
    // Cancel button: y = launch_y + 36
    let cancel_y = launch_y + 36.0;
    let cancel_click = InputState::empty(0.016)
        .with_mouse_pos(px + 200.0, cancel_y + 15.0)
        .with_mouse_btn_pressed(MouseButton::Left);
    run_game_frame(&mut game, &cancel_click);
    next_frame().await;

    // --- Body click on inhabited body (covers lines 538-539, 544-547) ---
    // Position camera so the docked body appears at screen (200, 300), which is
    // to the left of the panel (panel starts at sw - 405). handle_body_click
    // only fires for clicks where sx < sw - PANEL_W - 10.
    game.state = GameState::Docked;
    game.paused = true; // Pause so body doesn't move between frames
    let docked_idx = game.docked_at.unwrap_or(1);
    let docked_pos = game.system.body_position(docked_idx, game.time);
    let click_x = 200.0_f32;
    let click_y = 300.0_f32;
    // Position camera so body renders at (click_x, click_y):
    // click_x = (body.x - center.x) / zoom + sw/2  =>  center.x = body.x + (sw/2 - click_x) * zoom
    // click_y = -(body.y - center.y) / zoom + sh/2  =>  center.y = body.y + (sh/2 - click_y) * zoom
    let sh = screen_height();
    game.camera.zoom = 1e10;
    game.camera.target_zoom = 1e10;
    game.camera.center.x = docked_pos.x + f64::from(sw / 2.0 - click_x) * game.camera.zoom;
    game.camera.center.y = docked_pos.y + f64::from(sh / 2.0 - click_y) * game.camera.zoom;
    // Clear drag and do press+release directly (no intervening render frame to avoid zoom drift)
    let body_click = InputState::empty(0.016)
        .with_mouse_pos(click_x, click_y)
        .with_mouse_btn_pressed(MouseButton::Left);
    run_game_frame(&mut game, &body_click);
    next_frame().await;
    let body_release = InputState::empty(0.016)
        .with_mouse_pos(click_x, click_y)
        .with_mouse_btn_released(MouseButton::Left);
    run_game_frame(&mut game, &body_release);
    next_frame().await;
    game.paused = false;

    // --- Select non-docked body for TEXT label color (covers line 666) ---
    // Find an inhabited body that isn't the docked body
    let non_docked = inhabited.iter().find(|&&i| Some(i) != game.docked_at).copied().unwrap();
    game.selected_body = Some(non_docked);
    run_game_frame(&mut game, &input);
    next_frame().await;

    // --- Body rendering with full system (GasGiant/IceGiant/Moon/uninhabited) ---
    // Tutorial system only has Star + 3 Rocky inhabited bodies. Use full game.
    {
        let mut full_game = Game::new(42);
        full_game.state = GameState::Docked;
        full_game.docked_at = Some(full_game.system.first_inhabited().unwrap_or(1));
        full_game.paused = true; // Pause so body positions don't change between frames
        full_game.ui_panel = None; // Don't show panel to avoid interfering

        // Click on uninhabited non-star body (covers lines 548-551)
        let uninhabited_idx = full_game
            .system
            .bodies
            .iter()
            .position(|b| !b.inhabited && b.body_type != BodyType::Star)
            .unwrap();
        let uninhabited_pos = full_game.system.body_position(uninhabited_idx, full_game.time);
        let sh = screen_height();
        // Position so body appears at (200, 300) — left of panel.
        // Set target_zoom = zoom to prevent camera interpolation from moving the body.
        full_game.camera.zoom = 1e8;
        full_game.camera.target_zoom = 1e8;
        full_game.camera.center.x =
            uninhabited_pos.x + f64::from(sw / 2.0 - 200.0) * full_game.camera.zoom;
        full_game.camera.center.y =
            uninhabited_pos.y + f64::from(sh / 2.0 - 300.0) * full_game.camera.zoom;
        // Clear any previous drag state and do the press+release sequence
        full_game.drag.start = None;
        full_game.drag.dragging = false;
        let uninh_click = InputState::empty(0.016)
            .with_mouse_pos(200.0, 300.0)
            .with_mouse_btn_pressed(MouseButton::Left);
        run_game_frame(&mut full_game, &uninh_click);
        next_frame().await;
        let uninh_release = InputState::empty(0.016)
            .with_mouse_pos(200.0, 300.0)
            .with_mouse_btn_released(MouseButton::Left);
        run_game_frame(&mut full_game, &uninh_release);
        next_frame().await;

        // Zoom out to see all body types (covers lines 615-621)
        full_game.camera.center = glam::DVec2::ZERO;
        full_game.camera.zoom = 5e12;
        run_game_frame(&mut full_game, &input);
        next_frame().await;
    }

    // --- draw_docked_ui early return when docked_at = None (covers line 920 for market) ---
    let saved_docked = game.docked_at;
    game.docked_at = None;
    game.state = GameState::Docked;
    game.ui_panel = Some(UiPanel::Market);
    run_game_frame(&mut game, &input);
    next_frame().await;
    game.docked_at = saved_docked;
    game.state = GameState::Docked;

    // --- Route panel coverage ---
    // Create synthetic routes to guarantee "Use cheapest" and "Clear route" buttons appear
    let dummy_transfer = TransferOption {
        label: "Economy".to_string(),
        delta_v: 1000.0,
        travel_time: 86400.0,
        wait_time: 0.0,
        fuel_required: 100.0,
        affordable: true,
        waypoints: vec![glam::DVec2::ZERO, glam::DVec2::new(1e11, 0.0)],
        departure_vel: DVec2::ZERO,
        orbital_vel: DVec2::ZERO,
        arrival_pos: DVec2::ZERO,
    };
    let make_route = |fuel_cost: f64| Route {
        hops: vec![RouteHop {
            body_idx: 2,
            departure_time: 0.0,
            arrival_time: 86400.0,
            transfer: dummy_transfer.clone(),
            fuel_cost,
            refuel_cost: 0.0,
        }],
        total_time: 86400.0,
        total_fuel_cost: fuel_cost,
        total_credit_cost: 0.0,
    };
    // Set planned = fastest, cheapest = different fuel cost → show_alt = true
    game.planned_route = Some(make_route(200.0));
    game.fastest_route = Some(make_route(200.0));
    game.cheapest_route = Some(make_route(100.0)); // different → "Use cheapest" appears
    run_game_frame(&mut game, &input);
    capture_screenshot(screenshots, "game_route_panel");
    next_frame().await;

    // --- Click "Use cheapest" button (covers line 382) ---
    // Route panel: y=5, header 30, 1 hop * 30, total 26, button at ~91
    let cheapest_btn_y = 5.0 + 30.0 + 30.0 + 26.0;
    let cheapest_click = InputState::empty(0.016)
        .with_mouse_pos(78.0, cheapest_btn_y + 12.0)
        .with_mouse_btn_pressed(MouseButton::Left);
    // Re-set routes since the button might have consumed them
    game.planned_route = Some(make_route(200.0));
    game.fastest_route = Some(make_route(200.0));
    game.cheapest_route = Some(make_route(100.0));
    run_game_frame(&mut game, &cheapest_click);
    next_frame().await;

    // --- Click "Clear route" button (covers lines 387-389) ---
    // Clear button is 30 below "Use cheapest" button
    let clear_y = cheapest_btn_y + 30.0;
    let clear_click = InputState::empty(0.016)
        .with_mouse_pos(78.0, clear_y + 12.0)
        .with_mouse_btn_pressed(MouseButton::Left);
    game.planned_route = Some(make_route(200.0));
    game.fastest_route = Some(make_route(200.0));
    game.cheapest_route = Some(make_route(100.0));
    run_game_frame(&mut game, &clear_click);
    next_frame().await;

    // --- Empty route hops coverage (covers line 336: return when hops empty) ---
    game.planned_route =
        Some(Route { hops: vec![], total_time: 0.0, total_fuel_cost: 0.0, total_credit_cost: 0.0 });
    run_game_frame(&mut game, &input);
    next_frame().await;
    game.planned_route = None;

    // --- Escape while docked → SaveAndMenu ---
    game.show_suggestions = false;
    game.state = GameState::Docked;
    let esc_input = InputState::empty(0.016).with_key_pressed(KeyCode::Escape);
    let result = run_game_frame(&mut game, &esc_input);
    assert!(matches!(result, FrameResult::SaveAndMenu));
    next_frame().await;

    // --- Highlight event destination ---
    game.ui_panel = Some(UiPanel::Events);
    if game.available_events.is_empty() {
        game.available_events.push(Event {
            description: "Go somewhere".to_string(),
            event_type: EventType::Passenger { destination: 2, reward: 1000.0 },
        });
    }
    game.highlight_event_destination(0);
    run_game_frame(&mut game, &input);
    capture_screenshot(screenshots, "game_highlight");
    next_frame().await;
    game.clear_highlight();

    // --- Highlight mission destination ---
    game.ui_panel = Some(UiPanel::Missions);
    if game.active_missions.is_empty() {
        game.active_missions.push(Mission {
            description: "Deliver stuff".to_string(),
            event_type: EventType::Passenger { destination: 2, reward: 500.0 },
            accepted_time: 0.0,
        });
    }
    game.highlight_mission_destination(0);
    run_game_frame(&mut game, &input);
    next_frame().await;
    game.clear_highlight();

    // --- Input handling: scroll zoom in/out ---
    let scroll_up = InputState::empty(0.016).with_scroll_y(1.0);
    run_game_frame(&mut game, &scroll_up);
    next_frame().await;
    let scroll_down = InputState::empty(0.016).with_scroll_y(-1.0);
    run_game_frame(&mut game, &scroll_down);
    next_frame().await;

    // --- Right mouse drag → panning ---
    let right_drag = InputState::empty(0.016)
        .with_mouse_pos(400.0, 300.0)
        .with_mouse_btn_down(MouseButton::Right);
    run_game_frame(&mut game, &right_drag);
    next_frame().await;

    // --- Left mouse: press → move → release (drag sequence) ---
    let left_press = InputState::empty(0.016)
        .with_mouse_pos(200.0, 200.0)
        .with_mouse_btn_pressed(MouseButton::Left);
    run_game_frame(&mut game, &left_press);
    next_frame().await;
    let left_drag = InputState::empty(0.016)
        .with_mouse_pos(250.0, 250.0)
        .with_mouse_btn_down(MouseButton::Left);
    run_game_frame(&mut game, &left_drag);
    next_frame().await;
    let left_release = InputState::empty(0.016)
        .with_mouse_pos(250.0, 250.0)
        .with_mouse_btn_released(MouseButton::Left);
    run_game_frame(&mut game, &left_release);
    next_frame().await;

    // --- Left click (no drag) on map area → body click ---
    let click_press = InputState::empty(0.016)
        .with_mouse_pos(100.0, 100.0)
        .with_mouse_btn_pressed(MouseButton::Left);
    run_game_frame(&mut game, &click_press);
    next_frame().await;
    let click_release = InputState::empty(0.016)
        .with_mouse_pos(100.0, 100.0)
        .with_mouse_btn_released(MouseButton::Left);
    run_game_frame(&mut game, &click_release);
    next_frame().await;

    // --- WASD panning ---
    for key in [KeyCode::W, KeyCode::A, KeyCode::S, KeyCode::D] {
        let pan_input = InputState::empty(0.016).with_key_down(key);
        run_game_frame(&mut game, &pan_input);
        next_frame().await;
    }

    // --- Arrow key panning ---
    for key in [KeyCode::Up, KeyCode::Down, KeyCode::Left, KeyCode::Right] {
        let pan_input = InputState::empty(0.016).with_key_down(key);
        run_game_frame(&mut game, &pan_input);
        next_frame().await;
    }

    // --- Time warp increase/decrease ---
    let warp_up = InputState::empty(0.016).with_key_pressed(KeyCode::Equal);
    run_game_frame(&mut game, &warp_up);
    next_frame().await;
    let warp_down = InputState::empty(0.016).with_key_pressed(KeyCode::Minus);
    run_game_frame(&mut game, &warp_down);
    next_frame().await;
    let warp_kp_up = InputState::empty(0.016).with_key_pressed(KeyCode::KpAdd);
    run_game_frame(&mut game, &warp_kp_up);
    next_frame().await;
    let warp_kp_down = InputState::empty(0.016).with_key_pressed(KeyCode::KpSubtract);
    run_game_frame(&mut game, &warp_kp_down);
    next_frame().await;

    // --- Space to pause/unpause ---
    let space_input = InputState::empty(0.016).with_key_pressed(KeyCode::Space);
    run_game_frame(&mut game, &space_input);
    next_frame().await;
    run_game_frame(&mut game, &space_input);
    next_frame().await;

    // --- C key toggle compare mode ---
    game.ui_panel = Some(UiPanel::Market);
    let c_on = InputState::empty(0.016).with_key_pressed(KeyCode::C);
    run_game_frame(&mut game, &c_on);
    assert!(game.compare_mode);
    next_frame().await;
    let c_off = InputState::empty(0.016).with_key_pressed(KeyCode::C);
    run_game_frame(&mut game, &c_off);
    assert!(!game.compare_mode);
    next_frame().await;

    // --- Tab cycle through all 12 panels (resets compare_mode) ---
    game.compare_mode = true;
    for _ in 0..12 {
        let tab_input = InputState::empty(0.016).with_key_pressed(KeyCode::Tab);
        run_game_frame(&mut game, &tab_input);
        next_frame().await;
    }
    assert!(!game.compare_mode);

    // --- R to refuel ---
    let r_input = InputState::empty(0.016).with_key_pressed(KeyCode::R);
    run_game_frame(&mut game, &r_input);
    next_frame().await;

    // --- Number keys 1-4 for trade amounts ---
    for key in [KeyCode::Key1, KeyCode::Key2, KeyCode::Key3, KeyCode::Key4] {
        let num_input = InputState::empty(0.016).with_key_pressed(key);
        run_game_frame(&mut game, &num_input);
        next_frame().await;
    }

    // --- Notifications coverage ---
    game.notify("Test notification 1", gravity_game::test_harness::NotificationLevel::Info, 3.0);
    game.notify("Test notification 2", gravity_game::test_harness::NotificationLevel::Warning, 2.0);
    game.notify("Test notification 3", gravity_game::test_harness::NotificationLevel::Error, 1.0);
    run_game_frame(&mut game, &input);
    next_frame().await;

    // --- Selected body + uninhabited body click coverage ---
    game.selected_body = Some(0); // Star
    run_game_frame(&mut game, &input);
    next_frame().await;
    game.selected_body = None;

    // --- Unaffordable upgrade display ---
    game.ship.credits = 0.0;
    game.ui_panel = Some(UiPanel::Upgrades);
    run_game_frame(&mut game, &input);
    next_frame().await;
    game.ship.credits = 15_000.0;

    // --- TransferSelect with unaffordable option ---
    game.ship.fuel = 1.0;
    let dest2 = *inhabited.iter().find(|&&i| Some(i) != game.docked_at).unwrap();
    game.select_destination(dest2);
    if matches!(game.state, GameState::TransferSelect { .. }) {
        run_game_frame(&mut game, &input);
        capture_screenshot(screenshots, "game_transfer_unaffordable");
        next_frame().await;
        game.cancel_transfer();
    }
    game.ship.fuel = game.ship.fuel_capacity;

    // --- Cancel transfer with Escape ---
    game.select_destination(dest2);
    if matches!(game.state, GameState::TransferSelect { .. }) {
        let esc_cancel = InputState::empty(0.016).with_key_pressed(KeyCode::Escape);
        run_game_frame(&mut game, &esc_cancel);
        next_frame().await;
    }

    // --- Up/Down arrow keys in TransferSelect (covers lines 481, 484) ---
    game.ship.fuel = game.ship.fuel_capacity;
    game.select_destination(dest2);
    if matches!(game.state, GameState::TransferSelect { .. }) {
        // Down to move selection down
        let down_input = InputState::empty(0.016).with_key_pressed(KeyCode::Down);
        run_game_frame(&mut game, &down_input);
        next_frame().await;
        // Up to move selection back up
        let up_input = InputState::empty(0.016).with_key_pressed(KeyCode::Up);
        run_game_frame(&mut game, &up_input);
        next_frame().await;
        // Cancel to return to docked
        game.cancel_transfer();
    }

    // --- Cargo space warning colors (covers lines 1008, 1010) ---
    // Fill cargo to trigger DANGER color (< 5% remaining)
    let orig_cargo = game.ship.cargo.clone();
    let capacity = game.ship.cargo_capacity;
    game.ship.cargo.clear();
    game.ship.add_cargo(Resource::Water, capacity * 0.97); // only 3% free → DANGER
    game.ui_panel = Some(UiPanel::Market);
    run_game_frame(&mut game, &input);
    next_frame().await;
    // WARNING color (< 20% remaining)
    game.ship.cargo.clear();
    game.ship.add_cargo(Resource::Water, capacity * 0.85); // 15% free → WARNING
    game.ui_panel = Some(UiPanel::Market);
    run_game_frame(&mut game, &input);
    next_frame().await;
    game.ship.cargo = orig_cargo;

    // --- Price trend coverage (covers lines 1062, 1064, 1078-1079) ---
    // Set last_prices so price_trend returns non-zero values
    if let Some(body_idx) = game.docked_at {
        if let Some(market) = &game.system.bodies[body_idx].market {
            for entry in &market.entries {
                // Set a lower "last seen" price → current looks higher → "^" trend
                game.last_prices.insert((body_idx, entry.resource), entry.buy_price() * 0.5);
            }
        }
    }
    game.ui_panel = Some(UiPanel::Market);
    run_game_frame(&mut game, &input);
    next_frame().await;
    // Also test "v" trend: set last_prices higher than current
    if let Some(body_idx) = game.docked_at {
        if let Some(market) = &game.system.bodies[body_idx].market {
            for entry in &market.entries {
                game.last_prices.insert((body_idx, entry.resource), entry.buy_price() * 2.0);
            }
        }
    }
    game.ui_panel = Some(UiPanel::Market);
    run_game_frame(&mut game, &input);
    next_frame().await;
    // Clear trends
    game.last_prices.clear();

    // --- Suggestion number key → select_destination (covers lines 294-297) ---
    game.compute_suggestions();
    if !game.suggested_transfers.is_empty() {
        let key1_input = InputState::empty(0.016).with_key_pressed(KeyCode::Key1);
        run_game_frame(&mut game, &key1_input);
        next_frame().await;
        // Should have selected destination — cancel if in TransferSelect
        if matches!(game.state, GameState::TransferSelect { .. }) {
            game.cancel_transfer();
        }
    }

    // --- Event accept button at correct y (covers lines 1145-1146, 1161) ---
    // Events panel: tabs_end_y(153) + panel header(25) = 178, event text starts at 178
    // Wrapped text ~1 line (20.8), dest tag (20.8), accept at text_end - LINE_H/2
    let event_accept_y = tabs_end_y + 25.0 + 20.8 + 20.8 - 13.0;
    game.available_events = vec![Event {
        description: "Quick passenger job".to_string(),
        event_type: EventType::Passenger { destination: 2, reward: 500.0 },
    }];
    game.ui_panel = Some(UiPanel::Events);
    // Accept button: x = px + PANEL_W - 65 = px + 335, w=55, h=24
    let event_accept_click = InputState::empty(0.016)
        .with_mouse_pos(px + 360.0, event_accept_y + 12.0)
        .with_mouse_btn_pressed(MouseButton::Left);
    run_game_frame(&mut game, &event_accept_click);
    next_frame().await;

    // --- Event text click to highlight (covers lines 1152, 1163) ---
    game.available_events = vec![Event {
        description: "Deliver goods nearby".to_string(),
        event_type: EventType::Delivery {
            destination: 3,
            resource: Resource::Water,
            amount_kg: 50.0,
            reward: 1000.0,
        },
    }];
    game.ui_panel = Some(UiPanel::Events);
    let event_text_y = tabs_end_y + 25.0; // 178
    let event_highlight_click = InputState::empty(0.016)
        .with_mouse_pos(px + 100.0, event_text_y + 10.0)
        .with_mouse_btn_pressed(MouseButton::Left);
    run_game_frame(&mut game, &event_highlight_click);
    next_frame().await;
    game.clear_highlight();

    // --- Upgrade BUY button at correct y (covers line 1194) ---
    // Upgrades: tabs_end_y(153) + panel header(25) = 178
    // First upgrade: name(+26=204) + desc(+26=230) → cost/buy line at 230
    // Button: x = px + PANEL_W - 80 = px + 320, w=70, h=24
    game.ship.credits = 50_000.0;
    game.ship.engine_level = 1;
    game.ui_panel = Some(UiPanel::Upgrades);
    let upgrade_buy_y = tabs_end_y + 25.0 + 26.0 + 26.0; // 230
    let upgrade_buy_click = InputState::empty(0.016)
        .with_mouse_pos(px + 355.0, upgrade_buy_y + 12.0)
        .with_mouse_btn_pressed(MouseButton::Left);
    run_game_frame(&mut game, &upgrade_buy_click);
    next_frame().await;

    // --- Mission text click to highlight (covers lines 1232, 1239) ---
    game.active_missions = vec![Mission {
        description: "Deliver cargo".to_string(),
        event_type: EventType::Passenger { destination: 2, reward: 500.0 },
        accepted_time: 0.0,
    }];
    game.ui_panel = Some(UiPanel::Missions);
    let mission_text_y = tabs_end_y + 25.0; // 178
    let mission_highlight_click = InputState::empty(0.016)
        .with_mouse_pos(px + 100.0, mission_text_y + 10.0)
        .with_mouse_btn_pressed(MouseButton::Left);
    run_game_frame(&mut game, &mission_highlight_click);
    next_frame().await;
    game.clear_highlight();

    // --- Enter to launch transfer (covers line 490) ---
    game.ship.fuel = game.ship.fuel_capacity;
    game.state = GameState::Docked;
    let launch_dest = *inhabited.iter().find(|&&i| Some(i) != game.docked_at).unwrap();
    game.select_destination(launch_dest);
    if matches!(game.state, GameState::TransferSelect { .. }) {
        let enter_input = InputState::empty(0.016).with_key_pressed(KeyCode::Enter);
        run_game_frame(&mut game, &enter_input);
        next_frame().await;
        // Wait for arrival if launched
        for _ in 0..600 {
            if matches!(game.state, GameState::Docked) {
                break;
            }
            run_game_frame(&mut game, &InputState::empty(10.0));
            next_frame().await;
        }
    }

    // --- Tech panel (covers draw_tech_panel) ---
    // Tutorial starts with all techs unlocked — reset to fresh state for testing
    let saved_tech_for_panel = game.tech.clone();
    game.tech = TechState::new();
    let saved_settlement_for_tech =
        game.docked_at.and_then(|idx| game.system.bodies[idx].settlement);
    if let Some(idx) = game.docked_at {
        game.system.bodies[idx].settlement = Some(SettlementType::TechHub);
    }
    game.ship.credits = 100_000.0;
    game.ui_panel = Some(UiPanel::Tech);
    run_game_frame(&mut game, &input);
    capture_screenshot(screenshots, "game_tech");
    next_frame().await;

    // --- Click Research button for AdvancedPropulsion (2nd tech, researchable at TechHub) ---
    // Tech panel y: header(+25)=227.
    // BasicTrading (researched): name(+20)+desc(+18)+gap(+4) = 42 → y=269
    // AdvancedPropulsion (unresearched): name(+20)+desc(+18) → button at y-2=305
    let tech_research_y = tabs_end_y + 25.0 + 42.0 + 20.0 + 18.0 - 2.0;
    let tech_click = InputState::empty(0.016)
        .with_mouse_pos(px + 355.0, tech_research_y + 11.0)
        .with_mouse_btn_pressed(MouseButton::Left);
    game.ui_panel = Some(UiPanel::Tech);
    run_game_frame(&mut game, &tech_click);
    next_frame().await;

    // Restore settlement for wrong-station test
    if let Some(idx) = game.docked_at {
        game.system.bodies[idx].settlement = saved_settlement_for_tech;
    }

    // --- Tech panel at wrong station (covers "wrong station" text) ---
    // Reset tech since AdvancedPropulsion was just researched
    game.tech = TechState::new();
    game.ui_panel = Some(UiPanel::Tech);
    run_game_frame(&mut game, &input);
    next_frame().await;

    // --- Tech panel with can't afford (covers cost in DANGER color) ---
    game.ship.credits = 0.0;
    if let Some(idx) = game.docked_at {
        game.system.bodies[idx].settlement = Some(SettlementType::TechHub);
    }
    game.ui_panel = Some(UiPanel::Tech);
    run_game_frame(&mut game, &input);
    next_frame().await;

    // --- Tech panel with prerequisites not met (covers "Prerequisites needed") ---
    // LifeSupport requires StructuralEngineering which is not researched
    // It appears after BasicTrading, AdvancedPropulsion, StructuralEngineering, AstrodynamicsComputing
    // All unresearched techs whose prereqs are NOT met will show "Prerequisites needed"
    // The panel already shows this for techs like LifeSupport since BasicTrading is the only prereq
    // Just rendering above already covers it (AdvancedPropulsion can_research but not at_lab)

    // Restore
    game.ship.credits = 100_000.0;
    if let Some(idx) = game.docked_at {
        game.system.bodies[idx].settlement = saved_settlement_for_tech;
    }
    game.tech = saved_tech_for_panel;

    // --- Ships panel (covers draw_ships_panel) ---
    // Set station to TradeStation which sells ships
    let saved_settlement_for_ships =
        game.docked_at.and_then(|idx| game.system.bodies[idx].settlement);
    if let Some(idx) = game.docked_at {
        game.system.bodies[idx].settlement = Some(SettlementType::TradeStation);
    }
    game.ship.credits = 500_000.0;
    game.ui_panel = Some(UiPanel::Ships);
    run_game_frame(&mut game, &input);
    capture_screenshot(screenshots, "game_ships");
    next_frame().await;

    // --- Click Buy button on first available ship ---
    // Ships panel y: tabs_end_y(202) + 25(header) = 227
    // "Current: Shuttle" +26=253, "Trade-in" +26+8=287
    // Shuttle (current): name+26=313, "(current ship)"+26+4=343
    // Freighter: name+26=369, Buy button at 369-2=367
    let ship_buy_y = tabs_end_y + 25.0 + 26.0 + 34.0 + 56.0 + 26.0 - 2.0;
    let ship_buy_click = InputState::empty(0.016)
        .with_mouse_pos(px + 355.0, ship_buy_y + 11.0)
        .with_mouse_btn_pressed(MouseButton::Left);
    game.ui_panel = Some(UiPanel::Ships);
    run_game_frame(&mut game, &ship_buy_click);
    next_frame().await;

    // Restore
    if let Some(idx) = game.docked_at {
        game.system.bodies[idx].settlement = saved_settlement_for_ships;
    }

    // --- Ships panel at wrong station (covers "no ships" message) ---
    game.ui_panel = Some(UiPanel::Ships);
    run_game_frame(&mut game, &input);
    next_frame().await;

    // --- Modules panel (covers draw_modules_panel) ---
    // Need tech unlocked for modules. AdvancedPropulsion was researched above.
    game.ui_panel = Some(UiPanel::Modules);
    game.ship.credits = 100_000.0;
    run_game_frame(&mut game, &input);
    capture_screenshot(screenshots, "game_modules");
    next_frame().await;

    // --- Click Install button on first module ---
    // Modules panel y: tabs_end_y(202) + 25(header) = 227
    // "Slots" line: y+=26+8=261 (LINE_H + 8.0 gap)
    // PassengerBerth (Lv 0): name y+=26=287, Install button at y-2=285
    let module_install_y = tabs_end_y + 25.0 + 34.0 + 26.0 - 2.0;
    let module_click = InputState::empty(0.016)
        .with_mouse_pos(px + 355.0, module_install_y + 11.0)
        .with_mouse_btn_pressed(MouseButton::Left);
    game.ui_panel = Some(UiPanel::Modules);
    run_game_frame(&mut game, &module_click);
    next_frame().await;

    // --- Modules panel: no slots (covers "no slots" text) ---
    // Fill all module slots so next install shows "no slots"
    let saved_modules = game.ship.modules.clone();
    game.ship.modules.clear();
    // Fill all slots on current ship (may be Freighter with 3 after buy test)
    let num_slots = game.ship.ship_class.module_slots();
    let fill_types = [
        ModuleType::PassengerBerth,
        ModuleType::Cryopod,
        ModuleType::MiningRig,
        ModuleType::Radar,
        ModuleType::Radio,
    ];
    for i in 0..num_slots as usize {
        game.ship.install_module(fill_types[i % fill_types.len()], 1);
    }
    game.ship.credits = 100_000.0;
    game.ui_panel = Some(UiPanel::Modules);
    run_game_frame(&mut game, &input);
    next_frame().await;

    // --- Modules panel: can't afford (covers cost in DANGER) ---
    game.ship.modules.clear();
    game.ship.credits = 0.0;
    game.ui_panel = Some(UiPanel::Modules);
    run_game_frame(&mut game, &input);
    next_frame().await;
    game.ship.credits = 100_000.0;

    // --- Modules panel: MAX LEVEL (covers "MAX LEVEL" text) ---
    // Install PassengerBerth at max level (3)
    game.ship.modules.clear();
    game.ship.install_module(ModuleType::PassengerBerth, 3);
    game.ui_panel = Some(UiPanel::Modules);
    run_game_frame(&mut game, &input);
    next_frame().await;
    game.ship.modules = saved_modules;

    // --- Modules panel with no tech (covers "Tech not researched" text) ---
    // Reset all tech except BasicTrading
    let saved_tech = game.tech.clone();
    game.tech = TechState::new();
    game.ui_panel = Some(UiPanel::Modules);
    run_game_frame(&mut game, &input);
    next_frame().await;
    game.tech = saved_tech;

    // --- News panel (covers draw_news_panel) ---
    game.news_feed = vec![
        NewsItem {
            headline: "Gold Rush on Alpha Colony!".to_string(),
            body: "Miners report record rare metals yields at Alpha Colony mining operations, sending prices tumbling across the sector.".to_string(),
            timestamp: game.time,
            effect: None,
        },
        NewsItem {
            headline: "Trade Route Disrupted".to_string(),
            body: "An asteroid collision has blocked the Beta-Gamma corridor.".to_string(),
            timestamp: game.time - 86400.0,
            effect: None,
        },
    ];
    game.ui_panel = Some(UiPanel::News);
    run_game_frame(&mut game, &input);
    capture_screenshot(screenshots, "game_news");
    next_frame().await;

    // --- News panel empty (covers "No news" message) ---
    game.news_feed.clear();
    game.ui_panel = Some(UiPanel::News);
    run_game_frame(&mut game, &input);
    next_frame().await;

    // --- Stats panel with retirement (covers "RETIRED" text) ---
    game.player_age = PlayerAge {
        start_age: 25.0,
        bio_seconds: 40.0 * 365.25 * 86400.0,
        chrono_seconds: 45.0 * 365.25 * 86400.0,
    };
    game.ui_panel = Some(UiPanel::Stats);
    run_game_frame(&mut game, &input);
    next_frame().await;
    game.player_age = PlayerAge::default();

    // --- Stats panel with goals met (covers lines 1282-1288) ---
    game.stats.bodies_visited = (0..60).collect();
    game.stats.credits_earned = 2_000_000.0;
    game.stats.missions_completed = 25;
    game.ship.engine_level = 10;
    game.ship.fuel_tank_level = 10;
    game.ship.cargo_level = 10;
    game.ship.nav_level = 10;
    game.ui_panel = Some(UiPanel::Stats);
    run_game_frame(&mut game, &input);
    capture_screenshot(screenshots, "game_stats_complete");
    next_frame().await;
}

// === Phase D: Scenario browser ===

async fn phase_scenario_browser(screenshots: &mut Vec<Snapshot>) {
    let input = InputState::empty(0.016);

    // --- Empty campaign (no completions) ---
    let campaign = CampaignState::new();
    let mut scroll = 0.0_f32;
    let result = draw_scenario_browser(&campaign, &mut scroll, &input);
    assert!(matches!(result, ScenarioBrowserResult::None));
    capture_screenshot(screenshots, "scenario_browser_empty");
    next_frame().await;

    // --- Scroll empty campaign to make locked tier visible (covers render.rs:193-199) ---
    // Tier 0 has 10 scenarios at 58px each starting at y=142, so tier 1 (locked) starts
    // at ~y=732. Scroll down 200px to bring it into the viewport.
    scroll = 200.0;
    let result = draw_scenario_browser(&campaign, &mut scroll, &input);
    assert!(matches!(result, ScenarioBrowserResult::None));
    next_frame().await;

    // --- Campaign with some completions (unlocks tier 2) ---
    let mut campaign = CampaignState::new();
    for id in 1..=7 {
        campaign.complete_scenario(id);
    }
    scroll = 0.0;
    let result = draw_scenario_browser(&campaign, &mut scroll, &input);
    assert!(matches!(result, ScenarioBrowserResult::None));
    capture_screenshot(screenshots, "scenario_browser_progress");
    next_frame().await;

    // --- Scroll down to see more scenarios ---
    let scroll_input = InputState::empty(0.016).with_scroll_y(-3.0);
    let result = draw_scenario_browser(&campaign, &mut scroll, &scroll_input);
    assert!(matches!(result, ScenarioBrowserResult::None));
    next_frame().await;

    // --- Click BACK button (covers render.rs:164-165) ---
    // menu_button(20.0, 20.0, 100.0, 36.0, "BACK", true, input)
    let back_click = InputState::empty(0.016)
        .with_mouse_pos(70.0, 38.0)
        .with_mouse_btn_pressed(MouseButton::Left);
    scroll = 0.0;
    let result = draw_scenario_browser(&campaign, &mut scroll, &back_click);
    assert!(matches!(result, ScenarioBrowserResult::Back));
    next_frame().await;

    // --- Click PLAY button on an unlocked, uncompleted scenario (covers render.rs:246-247) ---
    // Empty campaign: tier 1 unlocked, no scenarios completed.
    // y starts at 110, tier header +32 → 142. First scenario card: PLAY btn at
    // (content_x + content_w - 90, y - 10, 80, 32) where content_x=40, content_w=sw-80
    let empty_campaign = CampaignState::new();
    scroll = 0.0;
    let sw = screen_width();
    let play_btn_x = 40.0 + (sw - 80.0) - 90.0; // content_x + content_w - 90
    let play_btn_y = 142.0 - 10.0; // y=142, btn_y = y - 10 = 132
    let play_click = InputState::empty(0.016)
        .with_mouse_pos(play_btn_x + 40.0, play_btn_y + 16.0)
        .with_mouse_btn_pressed(MouseButton::Left);
    let result = draw_scenario_browser(&empty_campaign, &mut scroll, &play_click);
    assert!(matches!(result, ScenarioBrowserResult::Selected(_)));
    next_frame().await;
}

fn capture_screenshot(screenshots: &mut Vec<Snapshot>, name: &'static str) {
    let image = get_screen_data();
    let width = image.width() as u32;
    let height = image.height() as u32;
    screenshots.push(Snapshot { name, bytes: image.bytes, width, height });
}

fn verify_screenshots(screenshots: &[Snapshot], update_mode: bool) {
    let mut failures = Vec::new();
    let golden_dir = Path::new(SNAPSHOT_DIR).join("golden");
    let actual_dir = Path::new(SNAPSHOT_DIR).join("actual");

    for Snapshot { name, bytes, width, height } in screenshots {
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

/// Encode raw RGBA pixels as a PNG and return the bytes.
fn encode_png(rgba: &[u8], width: u32, height: u32) -> Vec<u8> {
    let mut buf = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut buf, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().expect("png header");
        // macroquad returns rows top-to-bottom already
        writer.write_image_data(rgba).expect("png data");
    }
    buf
}

/// Base64-encode bytes (no padding needed for data URIs, but we include it).
fn base64_encode(data: &[u8]) -> String {
    const CHARS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b0 = chunk[0];
        let b1 = if chunk.len() > 1 { chunk[1] } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] } else { 0 };
        let n = u32::from(b0) << 16 | u32::from(b1) << 8 | u32::from(b2);
        out.push(CHARS[(n >> 18 & 0x3F) as usize] as char);
        out.push(CHARS[(n >> 12 & 0x3F) as usize] as char);
        if chunk.len() > 1 {
            out.push(CHARS[(n >> 6 & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(CHARS[(n & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

/// Return a narrative description for each named screenshot.
fn snapshot_description(name: &str) -> &'static str {
    match name {
        // Phase A: Main Menu
        "menu_no_save" => {
            "Main menu without a save file. Only New Game, Tutorial, and Quit are available."
        }
        "menu_has_save" => {
            "Main menu with an existing save. Continue and Scenarios buttons appear."
        }
        "menu_buttons" => {
            "Menu button states: disabled (grey), enabled, hovered (highlight), and clicked."
        }

        // Phase B: Tutorial
        "intro_page_0" => "Tutorial intro page 1: Welcome to the solar system.",
        "intro_page_1" => "Tutorial intro page 2: Explains orbital mechanics basics.",
        "intro_page_2" => "Tutorial intro page 3: Trading and economy overview.",
        "intro_page_3" => "Tutorial intro page 4: Controls summary before gameplay starts.",
        "step_welcome" => "Welcome step: The player sees the star system map for the first time.",
        "step_view_market" => {
            "View Market step: Market panel is open showing local buy/sell prices."
        }
        "step_buy_goods" => {
            "Buy Goods step: Player has purchased Water to sell at another station."
        }
        "step_map_nav" => "Map Navigation step: Player is panning the map with WASD keys.",
        "step_select_dest" => {
            "Select Destination step: Suggestion overlay shows profitable routes."
        }
        "step_transfer_select" => {
            "Transfer Select step: Orbital transfer options (Economy/Standard/Fast) displayed."
        }
        "step_in_transit" => "In Transit step: Ship is traveling along the Hohmann transfer orbit.",
        "step_sell_goods" => "Sell Goods step: Player sells Water at destination for profit.",
        "step_check_events" => {
            "Check Events step: Events panel shows available missions and opportunities."
        }
        "step_accept_mission" => {
            "Accept Mission step: Player accepts a mission from the events list."
        }
        "step_refuel" => "Refuel step: Player tops up fuel before the next journey.",
        "step_view_upgrades" => {
            "View Upgrades step: Upgrades panel shows engine, fuel, cargo, and nav options."
        }
        "step_use_suggestions" => {
            "Use Suggestions step: Route suggestions overlay with numbered destinations."
        }
        "step_complete_mission" => {
            "Complete Mission step: Mission has been delivered successfully."
        }
        "step_buy_engine_upgrade" => {
            "Buy Engine Upgrade step: Engine upgraded to level 2 for longer range."
        }
        "step_reach_outer_system" => {
            "Reach Outer System step: Player docks at distant Gamma Hub station."
        }
        "step_explore" => {
            "Explore step: Free exploration begins \u{2014} the tutorial is almost complete."
        }
        "step_complete" => {
            "Tutorial Complete: Congratulations screen with summary of learned mechanics."
        }
        "step_esc_pending" => {
            "Escape pending: First Esc press \u{2014} press again within 3s to exit tutorial."
        }

        // Phase C: Normal Game
        "game_market" => {
            "Market panel: Full trade interface with buy/sell buttons and resource prices."
        }
        "game_black_market" => {
            "Black Market: Contraband trading section below regular market entries."
        }
        "game_processing" => {
            "Resource Processing: Refinery station showing available processing recipes."
        }
        "game_compare_mode" => {
            "Price Comparison: Multi-station price matrix for informed trading decisions."
        }
        "game_events" => "Events panel: Available missions with descriptions and accept buttons.",
        "game_upgrades" => "Upgrades panel: Ship upgrade options with costs and current levels.",
        "game_missions" => {
            "Missions panel: Active missions with destinations and time/reward info."
        }
        "game_crew" => {
            "Crew panel: Hired crew members with roles, skills, wages, and fire buttons."
        }
        "game_contracts" => {
            "Contracts panel: Station contracts for hauling, express delivery, and bulk supply."
        }
        "game_reputation" => {
            "Reputation panel: Faction standings, anomaly discoveries, and insurance policies."
        }
        "game_paused" => "Paused state: Game paused with PAUSED indicator in the HUD.",
        "game_suggestions" => {
            "Suggestions overlay: Profitable route suggestions numbered 1\u{2013}9."
        }
        "game_transfer_select" => {
            "Transfer Select: Choose between Economy, Standard, and Fast transfer orbits."
        }
        "game_in_transit_early" => {
            "In Transit: Ship traveling between stations with progress indicator."
        }
        "game_route_panel" => "Route Panel: Planned multi-hop route with fuel costs and timing.",
        "game_highlight" => {
            "Event Highlight: Destination body highlighted on the map from events panel."
        }
        "game_stats_complete" => {
            "Stats panel: All goals completed \u{2014} exploration, earnings, missions, upgrades."
        }
        "game_transfer_unaffordable" => {
            "Unaffordable Transfer: Transfer options shown in red when fuel is insufficient."
        }

        // Phase D: Scenario Browser
        "scenario_browser_empty" => {
            "Scenario Browser: Fresh campaign with tier 1 scenarios unlocked."
        }
        "scenario_browser_progress" => {
            "Scenario Browser: Campaign progress with 7 scenarios completed, tier 2 unlocked."
        }

        _ => "Screenshot captured during integration testing.",
    }
}

/// Map screenshots to phases for the report table of contents.
fn snapshot_phase(name: &str) -> &'static str {
    if name.starts_with("menu_") {
        "Main Menu"
    } else if name.starts_with("intro_") || name.starts_with("step_") {
        "Tutorial"
    } else if name.starts_with("game_") {
        "Normal Game"
    } else if name.starts_with("scenario_") {
        "Scenario Browser"
    } else {
        "Other"
    }
}

fn generate_html_report(screenshots: &[Snapshot]) {
    use std::fmt::Write;

    let report_dir = Path::new(SNAPSHOT_DIR).join("report");
    let _ = std::fs::create_dir_all(&report_dir);

    // --- Generate individual HTML pages ---
    for (i, snap) in screenshots.iter().enumerate() {
        let png_bytes = encode_png(&snap.bytes, snap.width, snap.height);
        let b64 = base64_encode(&png_bytes);
        let desc = snapshot_description(snap.name);
        let phase = snapshot_phase(snap.name);

        let prev = if i > 0 {
            format!(
                "<a href=\"{}.html\">&larr; {}</a>",
                screenshots[i - 1].name,
                screenshots[i - 1].name
            )
        } else {
            String::new()
        };
        let next = if i + 1 < screenshots.len() {
            format!(
                "<a href=\"{}.html\">{} &rarr;</a>",
                screenshots[i + 1].name,
                screenshots[i + 1].name
            )
        } else {
            String::new()
        };

        let mut page = String::with_capacity(b64.len() + 2048);
        let _ = write!(
            page,
            "<!DOCTYPE html><html><head><meta charset=\"utf-8\">\
             <title>{name}</title>\
             <style>\
             body{{background:#0a0a0f;color:#d0d0d0;font-family:monospace;margin:0;padding:20px}}\
             h1{{color:#66ccff;margin-bottom:4px}}\
             .phase{{color:#888;font-size:0.9em}}\
             .desc{{color:#aaddaa;font-size:1.1em;margin:12px 0;max-width:800px}}\
             img{{border:1px solid #333;margin:12px 0;image-rendering:pixelated}}\
             .nav{{display:flex;justify-content:space-between;max-width:800px;margin-top:16px}}\
             a{{color:#66aaff;text-decoration:none}} a:hover{{text-decoration:underline}}\
             .meta{{color:#666;font-size:0.8em}}\
             </style></head><body>\
             <p><a href=\"index.html\">Index</a></p>\
             <p class=\"phase\">{phase}</p>\
             <h1>{name}</h1>\
             <p class=\"desc\">{desc}</p>\
             <img src=\"data:image/png;base64,{b64}\" width=\"{w}\" height=\"{h}\" alt=\"{name}\">\
             <p class=\"meta\">{w}&times;{h} &middot; {kb:.0} KB</p>\
             <div class=\"nav\">{prev} {next}</div>\
             </body></html>",
            name = snap.name,
            phase = phase,
            desc = desc,
            b64 = b64,
            w = snap.width,
            h = snap.height,
            kb = snap.bytes.len() as f64 / 1024.0,
            prev = prev,
            next = next,
        );

        let page_path = report_dir.join(format!("{}.html", snap.name));
        let _ = std::fs::write(&page_path, page);
    }

    // --- Generate index page ---
    let mut index = String::from(
        "<!DOCTYPE html><html><head><meta charset=\"utf-8\">\
         <title>Screenshot Test Report</title>\
         <style>\
         body{background:#0a0a0f;color:#d0d0d0;font-family:monospace;margin:0;padding:20px}\
         h1{color:#66ccff} h2{color:#aaddaa;margin-top:24px}\
         table{border-collapse:collapse;margin:8px 0}\
         td,th{padding:4px 12px;text-align:left;border-bottom:1px solid #222}\
         th{color:#888} a{color:#66aaff;text-decoration:none}\
         a:hover{text-decoration:underline}\
         .count{color:#888;font-size:0.9em}\
         </style></head><body>\
         <h1>Screenshot Test Report</h1>\n\
         <p class=\"count\">",
    );
    let _ = writeln!(index, "{} screenshots captured</p>", screenshots.len());

    let mut current_phase = "";
    for snap in screenshots {
        let phase = snapshot_phase(snap.name);
        if phase != current_phase {
            if !current_phase.is_empty() {
                index.push_str("</table>\n");
            }
            let _ = writeln!(
                index,
                "<h2>{phase}</h2>\n<table><tr><th>Name</th><th>Description</th><th>Size</th></tr>"
            );
            current_phase = phase;
        }
        let desc = snapshot_description(snap.name);
        let _ = writeln!(
            index,
            "<tr><td><a href=\"{name}.html\">{name}</a></td><td>{desc}</td><td>{w}&times;{h}</td></tr>",
            name = snap.name,
            desc = desc,
            w = snap.width,
            h = snap.height,
        );
    }
    if !current_phase.is_empty() {
        index.push_str("</table>\n");
    }
    index.push_str("</body></html>");

    let index_path = report_dir.join("index.html");
    let _ = std::fs::write(&index_path, index);
    println!("HTML report: {} ({} pages)", index_path.display(), screenshots.len() + 1);
}
