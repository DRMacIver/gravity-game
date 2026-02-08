use macroquad::prelude::*;

use crate::economy::{best_sell_elsewhere, ALL_RESOURCES};
use crate::game::{Game, GameState, UiPanel};
use crate::input_state::InputState;
use crate::orbit::AU;
use crate::scenario::{get_scenarios, victory_description, CampaignState, Scenario, TIERS};
use crate::ship::{ModuleType, UpgradeType, ALL_MODULE_TYPES, ALL_UPGRADES};
use crate::tech::{Tech, ALL_TECHS};
use crate::tutorial::{intro_page_text, TutorialPhase, TutorialState, INTRO_PAGES};
use crate::world::BodyType;

const BG: Color = Color::new(0.02, 0.02, 0.05, 1.0);
const TEXT: Color = Color::new(0.1, 0.95, 0.5, 1.0);
const DIM_TEXT: Color = Color::new(0.05, 0.65, 0.35, 1.0);
const BRIGHT: Color = Color::new(0.2, 1.0, 0.65, 1.0);
const WARNING: Color = Color::new(1.0, 0.8, 0.0, 1.0);
const DANGER: Color = Color::new(1.0, 0.2, 0.2, 1.0);
const PANEL_BG: Color = Color::new(0.0, 0.05, 0.1, 0.92);
const BORDER: Color = Color::new(0.0, 0.6, 0.3, 0.8);
const ORBIT_DIM: Color = Color::new(0.15, 0.15, 0.25, 0.4);
const TRAJECTORY: Color = Color::new(1.0, 0.9, 0.2, 0.7);
const SHIP_COLOR: Color = Color::new(0.0, 1.0, 1.0, 1.0);

const PANEL_W: f32 = 400.0;
const FONT_SIZE: f32 = 20.0;
const LINE_H: f32 = 26.0;

const MENU_BTN_W: f32 = 260.0;
const MENU_BTN_H: f32 = 44.0;

/// Result of a main menu frame.
pub enum MenuChoice {
    /// Start a new game.
    NewGame,
    /// Continue from save.
    Continue,
    /// Start tutorial.
    Tutorial,
    /// Open scenario browser.
    Scenarios,
    /// Quit the game.
    Quit,
    /// No selection this frame.
    None,
}

/// Result of processing a single game frame.
pub enum FrameResult {
    /// Keep running.
    Continue,
    /// Save and return to main menu.
    SaveAndMenu,
}

/// Draw the main menu screen and return the user's choice.
#[allow(clippy::useless_let_if_seq)]
pub fn draw_main_menu(has_save: bool, input: &InputState) -> MenuChoice {
    let sw = screen_width();
    let sh = screen_height();
    let cx = sw / 2.0;
    let cy = sh / 2.0;

    // Title
    draw_text("GRAVITY", cx - 120.0, cy - 100.0, 60.0, BRIGHT);
    draw_text("A Space Trading Game", cx - 120.0, cy - 65.0, 20.0, DIM_TEXT);

    // Version
    draw_text(&format!("v{}", crate::VERSION), sw - 80.0, sh - 10.0, 16.0, DIM_TEXT);

    let btn_x = cx - MENU_BTN_W / 2.0;
    let mut btn_y = cy - 20.0;

    let mut choice = MenuChoice::None;

    if menu_button(btn_x, btn_y, MENU_BTN_W, MENU_BTN_H, "NEW GAME", true, input) {
        choice = MenuChoice::NewGame;
    }
    btn_y += MENU_BTN_H + 12.0;

    if menu_button(btn_x, btn_y, MENU_BTN_W, MENU_BTN_H, "CONTINUE", has_save, input) {
        choice = MenuChoice::Continue;
    }
    btn_y += MENU_BTN_H + 12.0;

    if menu_button(btn_x, btn_y, MENU_BTN_W, MENU_BTN_H, "TUTORIAL", true, input) {
        choice = MenuChoice::Tutorial;
    }
    btn_y += MENU_BTN_H + 12.0;

    if menu_button(btn_x, btn_y, MENU_BTN_W, MENU_BTN_H, "SCENARIOS", true, input) {
        choice = MenuChoice::Scenarios;
    }
    btn_y += MENU_BTN_H + 12.0;

    if menu_button(btn_x, btn_y, MENU_BTN_W, MENU_BTN_H, "QUIT", true, input) {
        choice = MenuChoice::Quit;
    }

    choice
}

/// Draw a menu button and return whether it was clicked.
pub fn menu_button(
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    label: &str,
    enabled: bool,
    input: &InputState,
) -> bool {
    let (mx, my) = input.mouse_position();
    let hovered = enabled && mx >= x && mx <= x + w && my >= y && my <= y + h;
    let bg = if !enabled {
        Color::new(0.02, 0.04, 0.03, 0.7)
    } else if hovered {
        Color::new(0.0, 0.2, 0.1, 0.9)
    } else {
        Color::new(0.0, 0.08, 0.05, 0.9)
    };
    let text_color = if enabled { TEXT } else { Color::new(0.05, 0.3, 0.15, 1.0) };
    let border_color = if enabled { BORDER } else { Color::new(0.0, 0.2, 0.1, 0.5) };

    draw_rectangle(x, y, w, h, bg);
    draw_rectangle_lines(x, y, w, h, 1.5, border_color);
    let text_w = label.len() as f32 * 12.0;
    draw_text(label, x + (w - text_w) / 2.0, y + h / 2.0 + 8.0, 24.0, text_color);

    hovered && input.is_mouse_button_pressed(MouseButton::Left)
}

/// Result from the scenario browser screen.
pub enum ScenarioBrowserResult {
    /// Player selected a scenario to play.
    Selected(Scenario),
    /// Go back to main menu.
    Back,
    /// No action this frame.
    None,
}

/// Draw the scenario browser screen with tier-based scenario list.
pub fn draw_scenario_browser(
    campaign: &CampaignState,
    scroll_offset: &mut f32,
    input: &InputState,
) -> ScenarioBrowserResult {
    let sw = screen_width();
    let sh = screen_height();

    clear_background(BG);

    // Title
    draw_text("SCENARIOS", sw / 2.0 - 80.0, 50.0, 40.0, BRIGHT);
    draw_text(
        &format!("{} completed", campaign.total_completed()),
        sw / 2.0 - 60.0,
        75.0,
        18.0,
        DIM_TEXT,
    );

    // Back button
    if menu_button(20.0, 20.0, 100.0, 36.0, "BACK", true, input) {
        return ScenarioBrowserResult::Back;
    }

    // Scroll handling
    let wheel_y = input.mouse_wheel_y();
    *scroll_offset = wheel_y.mul_add(-40.0, *scroll_offset).max(0.0_f32);

    let scenarios = get_scenarios();
    let max_tier = campaign.highest_unlocked_tier();

    let content_x = 40.0;
    let content_w = sw - 80.0;
    let mut y = 110.0 - *scroll_offset;

    for (tier_idx, &(start, end, tier_name)) in TIERS.iter().enumerate() {
        let locked = tier_idx > max_tier;
        let completion = campaign.tier_completion(tier_idx);

        // Tier header
        if y > -40.0 && y < sh {
            let tier_color = if locked { DIM_TEXT } else { BRIGHT };
            draw_text(
                &format!("Tier {}: {} ({:.0}%)", tier_idx + 1, tier_name, completion * 100.0),
                content_x,
                y,
                24.0,
                tier_color,
            );
            if locked {
                draw_text(
                    "  [Complete 60% of previous tier to unlock]",
                    content_x + 350.0,
                    y,
                    16.0,
                    DIM_TEXT,
                );
            }
        }
        y += 32.0;

        if locked {
            y += 20.0;
            continue;
        }

        // Scenarios in this tier
        for scen in scenarios.iter().filter(|s| s.id >= start && s.id <= end) {
            if y > -60.0 && y < sh {
                let completed = campaign.is_completed(scen.id);
                let status_color = if completed { TEXT } else { BRIGHT };
                let status = if completed { "[DONE] " } else { "" };

                // Scenario card
                let card_h = 52.0;
                draw_rectangle(content_x, y - 16.0, content_w, card_h, PANEL_BG);
                draw_rectangle_lines(content_x, y - 16.0, content_w, card_h, 1.0, BORDER);

                draw_text(
                    &format!("#{}: {}{}", scen.id, status, scen.title),
                    content_x + 10.0,
                    y + 4.0,
                    20.0,
                    status_color,
                );
                draw_text(
                    &format!(
                        "{} | {} | Goal: {}",
                        scen.play_time.label(),
                        scen.starting.ship_class.name(),
                        victory_description(&scen.victory)
                    ),
                    content_x + 10.0,
                    y + 24.0,
                    16.0,
                    DIM_TEXT,
                );

                // Play button
                if !completed {
                    let btn_x = content_x + content_w - 90.0;
                    let btn_y = y - 10.0;
                    if menu_button(btn_x, btn_y, 80.0, 32.0, "PLAY", true, input) {
                        return ScenarioBrowserResult::Selected(scen.clone());
                    }
                }
            }
            y += 58.0;
        }
        y += 10.0;
    }

    // Clamp scroll
    let max_scroll = (y + *scroll_offset - sh + 50.0).max(0.0);
    *scroll_offset = scroll_offset.min(max_scroll);

    ScenarioBrowserResult::None
}

/// Process one tutorial frame.  Returns `true` if the tutorial should exit.
pub fn run_tutorial_frame(game: &mut Game, tut: &mut TutorialState, input: &InputState) -> bool {
    if tut.is_intro() {
        clear_background(BG);
        draw_tutorial_intro(tut);
        if input.is_key_pressed(KeyCode::Enter) {
            tut.advance_intro();
        }
    } else {
        handle_input(game, input);
        // O key for suggestions while docked
        if input.is_key_pressed(KeyCode::O) && matches!(game.state, GameState::Docked) {
            if game.show_suggestions {
                game.show_suggestions = false;
            } else {
                game.compute_suggestions();
            }
        }
        handle_suggestions_input(game, input);

        game.update(f64::from(input.frame_time()));

        // Camera follows ship during transit
        if matches!(game.state, GameState::InTransit { .. }) {
            game.camera.center = game.ship_position();
        }

        clear_background(BG);
        draw_system_map(game);
        draw_suggestions_trajectories(game);
        draw_ship(game);
        draw_ui(game, input);
        draw_suggestions_panel(game);
        draw_route_panel(game, input);
        draw_notifications(game);
        draw_hud(game);
        draw_tutorial_overlay(tut);

        // Check advancement
        if tut.check_advance(game) {
            tut.advance_with_credits(game.ship.credits);
        }
        tut.step_timer += f64::from(input.frame_time());

        // Enter skips to next step (when not in transfer)
        if input.is_key_pressed(KeyCode::Enter)
            && !matches!(game.state, GameState::TransferSelect { .. })
        {
            tut.advance_with_credits(game.ship.credits);
        }
    }
    // Double-Esc exits tutorial
    let esc_pressed = input.is_key_pressed(KeyCode::Escape);
    tut.handle_escape(esc_pressed, f64::from(input.frame_time()))
}

/// Process one game frame. Returns whether to save-and-menu.
pub fn run_game_frame(game: &mut Game, input: &InputState) -> FrameResult {
    handle_input(game, input);

    // O key for suggestions while docked
    if input.is_key_pressed(KeyCode::O) && matches!(game.state, GameState::Docked) {
        if game.show_suggestions {
            game.show_suggestions = false;
        } else {
            game.compute_suggestions();
        }
    }
    handle_suggestions_input(game, input);

    // Escape while docked and not showing suggestions → save and return to menu
    if input.is_key_pressed(KeyCode::Escape)
        && matches!(game.state, GameState::Docked)
        && !game.show_suggestions
    {
        return FrameResult::SaveAndMenu;
    }

    game.update(f64::from(input.frame_time()));

    // Camera follows ship during transit
    if matches!(game.state, GameState::InTransit { .. }) {
        game.camera.center = game.ship_position();
    }

    clear_background(BG);
    draw_system_map(game);
    draw_suggestions_trajectories(game);
    draw_ship(game);
    draw_ui(game, input);
    draw_suggestions_panel(game);
    draw_route_panel(game, input);
    draw_notifications(game);
    draw_arrival_summary(game);
    draw_hud(game);

    FrameResult::Continue
}

fn draw_tutorial_overlay(tut: &TutorialState) {
    let sw = screen_width();
    draw_rectangle(0.0, 0.0, sw, 45.0, Color::new(0.0, 0.05, 0.1, 0.85));
    draw_line(0.0, 45.0, sw, 45.0, 1.0, BORDER);

    let step_text = format!("Step {}/{}", tut.step_number(), tut.total_steps());
    draw_text(&step_text, 10.0, 18.0, 18.0, DIM_TEXT);

    if tut.is_esc_pending() {
        draw_text("Press Esc again to exit", sw - 260.0, 18.0, 16.0, WARNING);
    } else {
        draw_text("[Enter] Next  [Esc] Exit", sw - 260.0, 18.0, 16.0, DIM_TEXT);
    }

    if let Some(hint) = tut.hint_text() {
        let text = format!("{}  ({})", tut.instruction_text(), hint);
        draw_text(&text, 10.0, 38.0, 20.0, BRIGHT);
    } else {
        draw_text(tut.instruction_text(), 10.0, 38.0, 20.0, BRIGHT);
    }
}

fn draw_tutorial_intro(tut: &TutorialState) {
    let sw = screen_width();
    let sh = screen_height();
    let page = match tut.phase {
        TutorialPhase::Intro(p) => p,
        TutorialPhase::Playing => return,
    };
    let text = intro_page_text(page);

    // Dark overlay
    draw_rectangle(0.0, 0.0, sw, sh, Color::new(0.0, 0.02, 0.04, 0.95));

    // Draw each line centered
    let mut y = sh / 2.0 - 80.0;
    for line in text.lines() {
        let is_title = y < sh / 2.0 - 60.0;
        let size = if is_title { 48.0 } else { 22.0 };
        let color = if is_title { BRIGHT } else { TEXT };
        let text_w = line.len() as f32 * size * 0.45;
        draw_text(line, (sw - text_w) / 2.0, y, size, color);
        y += if is_title { 50.0 } else { 30.0 };
    }

    // Page indicator
    let indicator = format!("Page {}/{}", page + 1, INTRO_PAGES);
    draw_text(&indicator, sw / 2.0 - 30.0, sh - 60.0, 18.0, DIM_TEXT);
    draw_text("[Enter] Continue  [Esc] Exit", sw / 2.0 - 120.0, sh - 35.0, 18.0, DIM_TEXT);
}

fn handle_suggestions_input(game: &mut Game, input: &InputState) {
    if !game.show_suggestions || game.suggested_transfers.is_empty() {
        return;
    }

    // Number keys 1-9 to select a suggestion
    let keys = [
        KeyCode::Key1,
        KeyCode::Key2,
        KeyCode::Key3,
        KeyCode::Key4,
        KeyCode::Key5,
        KeyCode::Key6,
        KeyCode::Key7,
        KeyCode::Key8,
        KeyCode::Key9,
    ];
    for (i, &key) in keys.iter().enumerate() {
        if input.is_key_pressed(key) && i < game.suggested_transfers.len() {
            let body_idx = game.suggested_transfers[i].body_idx;
            game.show_suggestions = false;
            game.suggested_transfers.clear();
            game.select_destination(body_idx);
            return;
        }
    }

    // Escape hides suggestions
    if input.is_key_pressed(KeyCode::Escape) {
        game.show_suggestions = false;
        game.suggested_transfers.clear();
    }
}

fn draw_suggestions_panel(game: &Game) {
    if !game.show_suggestions || game.suggested_transfers.is_empty() {
        return;
    }

    let sw = screen_width();
    let px = sw - PANEL_W - 5.0;
    let mut y = 5.0;
    let count = game.suggested_transfers.len();
    let panel_h = (count as f32).mul_add(55.0, 65.0);
    draw_panel_bg(px, y, PANEL_W, panel_h, "SUGGESTED TRANSFERS [O]");
    y += 30.0;

    for (i, sug) in game.suggested_transfers.iter().enumerate() {
        let name = &game.system.bodies[sug.body_idx].name;
        let time_str = Game::format_time(sug.option.travel_time);
        let fuel = sug.option.fuel_required;

        draw_text(&format!("[{}] {name}", i + 1), px + 8.0, y + 18.0, 18.0, BRIGHT);
        draw_text(
            &format!("  Time: {time_str}  Fuel: {fuel:.0} kg"),
            px + 8.0,
            y + 36.0,
            16.0,
            DIM_TEXT,
        );
        y += 55.0;
    }

    draw_text("[Esc] Close  [1-9] Select", px + 8.0, y + 10.0, 16.0, DIM_TEXT);
}

fn draw_route_panel(game: &mut Game, input: &InputState) {
    let Some(route) = &game.planned_route else {
        return;
    };
    if route.hops.is_empty() {
        return;
    }

    // Draw below the suggestions panel or at the bottom-left area
    let mut y = 5.0;
    let hop_count = route.hops.len();
    let panel_h = (hop_count as f32).mul_add(30.0, 110.0);
    let panel_w = 300.0;
    draw_panel_bg(5.0, y, panel_w, panel_h, "ROUTE PLAN");
    y += 30.0;

    // Clone data to avoid borrow issues
    let hops_data: Vec<(usize, f64, f64)> =
        route.hops.iter().map(|h| (h.body_idx, h.transfer.travel_time, h.fuel_cost)).collect();
    let total_time = route.total_time;
    let total_credit_cost = route.total_credit_cost;

    // Also show cheapest if different
    let show_alt = game.cheapest_route.as_ref().is_some_and(|c| {
        c.hops.len() != hop_count || (c.total_fuel_cost - route.total_fuel_cost).abs() > 1.0
    });

    for (i, &(body_idx, travel_time, fuel_cost)) in hops_data.iter().enumerate() {
        let name = &game.system.bodies[body_idx].name;
        let time_str = Game::format_time(travel_time);
        draw_text(
            &format!("{}. {name} ({time_str}, {fuel_cost:.0}kg)", i + 1),
            13.0,
            y + 16.0,
            16.0,
            TEXT,
        );
        y += 30.0;
    }

    let total_str = Game::format_time(total_time);
    draw_text(
        &format!("Total: {total_str}, {total_credit_cost:.0} cr"),
        13.0,
        y + 16.0,
        16.0,
        BRIGHT,
    );
    y += 26.0;

    if show_alt && simple_button(13.0, y, 130.0, 24.0, "Use cheapest", input) {
        game.planned_route = game.cheapest_route.clone();
    }

    y += 30.0;
    if simple_button(13.0, y, 130.0, 24.0, "Clear route", input) {
        game.planned_route = None;
        game.fastest_route = None;
        game.cheapest_route = None;
    }
}

fn draw_suggestions_trajectories(game: &Game) {
    if !game.show_suggestions || game.suggested_transfers.is_empty() {
        return;
    }
    for sug in &game.suggested_transfers {
        let color = Color::new(0.2, 0.8, 1.0, 0.3);
        draw_trajectory(&sug.option.waypoints, game, color);
    }
}

fn handle_input(game: &mut Game, input: &InputState) {
    let sw = screen_width();
    let sh = screen_height();
    let (mx, my) = input.mouse_position();

    // Compute pixel delta from previous frame
    let pixel_delta = game.prev_mouse_pos.map_or((0.0, 0.0), |(px, py)| (mx - px, my - py));

    // Zoom with scroll wheel
    let scroll = input.mouse_wheel_y();
    if scroll != 0.0 {
        let factor = if scroll > 0.0 { 0.9 } else { 1.0 / 0.9 };
        game.camera.target_zoom *= factor;
        game.camera.target_zoom =
            game.camera.target_zoom.clamp(AU * 0.0001 / 600.0, AU * 100.0 / 600.0);
    }

    // Pan with right mouse button or WASD
    if input.is_mouse_button_down(MouseButton::Right) {
        game.camera.center.x -= f64::from(pixel_delta.0) * game.camera.zoom;
        game.camera.center.y += f64::from(pixel_delta.1) * game.camera.zoom;
    }

    let pan_speed = game.camera.zoom * 400.0;
    let dt = f64::from(input.frame_time());
    let in_transfer_select = matches!(game.state, GameState::TransferSelect { .. });
    if input.is_key_down(KeyCode::W) || (!in_transfer_select && input.is_key_down(KeyCode::Up)) {
        game.camera.center.y += pan_speed * dt;
    }
    if input.is_key_down(KeyCode::S) || (!in_transfer_select && input.is_key_down(KeyCode::Down)) {
        game.camera.center.y -= pan_speed * dt;
    }
    if input.is_key_down(KeyCode::A) || input.is_key_down(KeyCode::Left) {
        game.camera.center.x -= pan_speed * dt;
    }
    if input.is_key_down(KeyCode::D) || input.is_key_down(KeyCode::Right) {
        game.camera.center.x += pan_speed * dt;
    }

    // Time controls
    if input.is_key_pressed(KeyCode::Space) {
        game.paused = !game.paused;
    }
    if input.is_key_pressed(KeyCode::Equal) || input.is_key_pressed(KeyCode::KpAdd) {
        game.time_warp = (game.time_warp * 2.0).min(10_000_000.0);
    }
    if input.is_key_pressed(KeyCode::Minus) || input.is_key_pressed(KeyCode::KpSubtract) {
        game.time_warp = (game.time_warp / 2.0).max(1.0);
    }

    // Escape to cancel transfer select (not docked — docked escape is handled in run_game_frame)
    if input.is_key_pressed(KeyCode::Escape) {
        game.cancel_transfer();
    }

    // C key toggles price comparison in market panel
    if input.is_key_pressed(KeyCode::C) && matches!(game.state, GameState::Docked) {
        game.compare_mode = !game.compare_mode;
    }

    // Tab cycle panels
    if input.is_key_pressed(KeyCode::Tab) && matches!(game.state, GameState::Docked) {
        game.compare_mode = false;
        game.ui_panel = match &game.ui_panel {
            Some(UiPanel::Market) => Some(UiPanel::Events),
            Some(UiPanel::Events) => Some(UiPanel::Upgrades),
            Some(UiPanel::Upgrades) => Some(UiPanel::Missions),
            Some(UiPanel::Missions) => Some(UiPanel::Contracts),
            Some(UiPanel::Contracts) => Some(UiPanel::Crew),
            Some(UiPanel::Crew) => Some(UiPanel::Reputation),
            Some(UiPanel::Reputation) => Some(UiPanel::Tech),
            Some(UiPanel::Tech) => Some(UiPanel::Ships),
            Some(UiPanel::Ships) => Some(UiPanel::Modules),
            Some(UiPanel::Modules) => Some(UiPanel::News),
            Some(UiPanel::News) => Some(UiPanel::Stats),
            Some(UiPanel::Stats) | None => Some(UiPanel::Market),
        };
    }

    // Up/Down to change transfer selection
    if let GameState::TransferSelect { ref options, ref mut selected, .. } = game.state {
        if input.is_key_pressed(KeyCode::Up) && *selected > 0 {
            *selected -= 1;
        }
        if input.is_key_pressed(KeyCode::Down) && *selected + 1 < options.len() {
            *selected += 1;
        }
    }

    // Enter to launch
    if input.is_key_pressed(KeyCode::Enter) {
        game.launch_transfer();
    }

    // R to refuel
    if input.is_key_pressed(KeyCode::R) && matches!(game.state, GameState::Docked) {
        game.refuel();
    }

    // Left mouse button drag-to-pan / click
    if input.is_mouse_button_pressed(MouseButton::Left) {
        game.drag.start = Some((mx, my));
        game.drag.dragging = false;
    }
    if input.is_mouse_button_down(MouseButton::Left) {
        if let Some((sx, sy)) = game.drag.start {
            if !game.drag.dragging && (mx - sx).hypot(my - sy) > 5.0 {
                game.drag.dragging = true;
            }
            if game.drag.dragging {
                game.camera.center.x -= f64::from(pixel_delta.0) * game.camera.zoom;
                game.camera.center.y += f64::from(pixel_delta.1) * game.camera.zoom;
            }
        }
    }
    if input.is_mouse_button_released(MouseButton::Left) {
        if !game.drag.dragging {
            if let Some((sx, sy)) = game.drag.start {
                // Treat as click — only if not on the panel
                if sx < sw - PANEL_W - 10.0 {
                    handle_body_click(game, sx, sy, sw, sh);
                }
            }
        }
        game.drag.start = None;
        game.drag.dragging = false;
    }

    // Trade amount adjustment (only when suggestions not showing)
    if !game.show_suggestions {
        if input.is_key_pressed(KeyCode::Key1) {
            game.trade_amount = 10.0;
        }
        if input.is_key_pressed(KeyCode::Key2) {
            game.trade_amount = 50.0;
        }
        if input.is_key_pressed(KeyCode::Key3) {
            game.trade_amount = 100.0;
        }
        if input.is_key_pressed(KeyCode::Key4) {
            game.trade_amount = 500.0;
        }
    }

    // Store current mouse position for next frame's delta
    game.prev_mouse_pos = Some((mx, my));
}

fn handle_body_click(game: &mut Game, mx: f32, my: f32, sw: f32, sh: f32) {
    let click_world = game.camera.screen_to_world(mx, my, sw, sh);
    let mut closest_idx = None;
    let mut closest_dist = f64::MAX;

    for (i, _body) in game.system.bodies.iter().enumerate() {
        let pos = game.system.body_position(i, game.time);
        let (bx, by) = game.camera.world_to_screen(pos, sw, sh);
        let screen_dist = (mx - bx).hypot(my - by);
        let world_dist = click_world.distance(pos);

        if screen_dist < 20.0 && world_dist < closest_dist {
            closest_dist = world_dist;
            closest_idx = Some(i);
        }
    }

    if let Some(idx) = closest_idx {
        game.selected_body = Some(idx);
        let body = &game.system.bodies[idx];
        if matches!(game.state, GameState::Docked) && body.inhabited {
            game.select_destination(idx);
        } else if !body.inhabited && body.body_type != BodyType::Star {
            let name = body.name.clone();
            game.notify(format!("{name} — uninhabited"), crate::game::NotificationLevel::Info, 3.0);
        }
    } else {
        game.selected_body = None;
        game.cancel_transfer();
    }
}

fn draw_system_map(game: &Game) {
    let sw = screen_width();
    let sh = screen_height();
    let time = game.time;

    // Determine transit origin/destination indices for orbit highlighting
    let (transit_from, transit_dest) = match &game.state {
        GameState::TransferSelect { to, .. } => (game.docked_at, Some(*to)),
        GameState::InTransit { from, to, .. } => (Some(*from), Some(*to)),
        GameState::Docked => (None, None),
    };

    // Draw orbits
    for (i, body) in game.system.bodies.iter().enumerate() {
        if let (Some(orbit), Some(parent_idx)) = (&body.orbit, body.parent) {
            let parent_pos = game.system.body_position(parent_idx, time);
            let (px, py) = game.camera.world_to_screen(parent_pos, sw, sh);

            // Only draw if orbit is visible on screen
            let orbit_radius_px = (orbit.semi_major_axis / game.camera.zoom) as f32;
            if orbit_radius_px > 3.0 && orbit_radius_px < sw * 2.0 {
                let is_highlighted_dest = game.highlighted_body == Some(i);
                let highlighted = game.selected_body == Some(i)
                    || game.docked_at == Some(i)
                    || transit_dest == Some(i)
                    || transit_from == Some(i)
                    || is_highlighted_dest;
                let color = if is_highlighted_dest {
                    WARNING
                } else if highlighted {
                    BRIGHT
                } else {
                    ORBIT_DIM
                };
                draw_orbit_ellipse(
                    px,
                    py,
                    orbit.semi_major_axis,
                    orbit.eccentricity,
                    orbit.argument_of_periapsis,
                    game.camera.zoom,
                    color,
                );
            }
        }
    }

    // Draw bodies
    for (i, body) in game.system.bodies.iter().enumerate() {
        let pos = game.system.body_position(i, time);
        let (bx, by) = game.camera.world_to_screen(pos, sw, sh);

        // Cull off-screen
        if bx < -50.0 || bx > sw + 50.0 || by < -50.0 || by > sh + 50.0 {
            continue;
        }

        let min_size = match body.body_type {
            BodyType::Star => 8.0,
            BodyType::GasGiant | BodyType::IceGiant => 5.0,
            BodyType::Rocky => 4.0,
            BodyType::Moon | BodyType::Planetoid => {
                if body.inhabited {
                    3.0
                } else {
                    1.5
                }
            }
        };
        let world_size = (body.radius / game.camera.zoom) as f32;
        let size = world_size.max(min_size);

        let [r, g, b] = body.body_type.color();
        let color = Color::new(r, g, b, 1.0);

        // Highlight selection
        let is_selected = game.selected_body == Some(i);
        let is_docked = game.docked_at == Some(i);
        let is_transit_dest = matches!(&game.state,
            GameState::TransferSelect { to, .. } | GameState::InTransit { to, .. }
            if *to == i
        );
        let is_highlighted_dest = game.highlighted_body == Some(i);

        if is_highlighted_dest {
            draw_circle_lines(bx, by, size + 6.0, 2.0, WARNING);
        }
        if is_selected || is_docked || is_transit_dest {
            draw_circle_lines(bx, by, size + 4.0, 1.5, BRIGHT);
        }

        if body.body_type == BodyType::Star {
            // Glow effect for star
            draw_circle(bx, by, size * 1.5, Color::new(1.0, 0.9, 0.3, 0.15));
            draw_circle(bx, by, size * 1.2, Color::new(1.0, 0.9, 0.3, 0.3));
        }

        draw_circle(bx, by, size, color);

        // Inhabited marker
        if body.inhabited {
            draw_circle(bx + size + 2.0, by - size - 2.0, 2.0, BRIGHT);
        }

        // Labels for larger or important bodies
        let show_label = size > 4.0 || is_selected || is_docked || body.inhabited;
        if show_label {
            let label_color = if is_docked {
                BRIGHT
            } else if is_selected {
                TEXT
            } else {
                DIM_TEXT
            };
            draw_text(&body.name, bx + size + 5.0, by + 4.0, 18.0, label_color);
        }
    }

    // Draw transfer trajectory
    match &game.state {
        GameState::TransferSelect { options, selected, .. } => {
            if *selected < options.len() {
                draw_trajectory(&options[*selected].waypoints, game, TRAJECTORY);
            }
        }
        GameState::InTransit { ref transfer, .. } => {
            draw_trajectory(&transfer.waypoints, game, TRAJECTORY);
        }
        GameState::Docked => {}
    }

    // Draw highlight trajectory (event/mission destination preview)
    if !game.highlight_trajectory.is_empty() {
        draw_trajectory(&game.highlight_trajectory, game, WARNING);
    }

    // Draw planned route hops
    if let Some(route) = &game.planned_route {
        let route_color = Color::new(1.0, 0.8, 0.0, 0.4);
        for hop in &route.hops {
            draw_trajectory(&hop.transfer.waypoints, game, route_color);
            // Draw marker at intermediate stop
            let stop_pos = game.system.body_position(hop.body_idx, game.time);
            let (sx, sy) = game.camera.world_to_screen(stop_pos, sw, sh);
            draw_circle_lines(sx, sy, 8.0, 1.5, WARNING);
        }
    }
}

fn draw_orbit_ellipse(
    cx: f32,
    cy: f32,
    semi_major: f64,
    eccentricity: f64,
    arg_peri: f64,
    zoom: f64,
    color: Color,
) {
    let segments = 64;
    let a_px = (semi_major / zoom) as f32;
    let b = semi_major * eccentricity.mul_add(-eccentricity, 1.0).sqrt();
    let b_px = (b / zoom) as f32;
    let c = semi_major * eccentricity;
    let c_px = (c / zoom) as f32;

    let cos_w = arg_peri.cos() as f32;
    let sin_w = arg_peri.sin() as f32;

    // Center of ellipse is offset from focus by c
    let focus_offset_x = -c_px * cos_w;
    let focus_offset_y = c_px * sin_w;

    let ecx = cx + focus_offset_x;
    let ecy = cy + focus_offset_y;

    for i in 0..segments {
        let t0 = (i as f32 / segments as f32) * 2.0 * std::f32::consts::PI;
        let t1 = ((i + 1) as f32 / segments as f32) * 2.0 * std::f32::consts::PI;

        let x0 = a_px * t0.cos();
        let y0 = b_px * t0.sin();
        let rx0 = x0 * cos_w - y0 * sin_w;
        let ry0 = -(x0 * sin_w + y0 * cos_w);

        let x1 = a_px * t1.cos();
        let y1 = b_px * t1.sin();
        let rx1 = x1 * cos_w - y1 * sin_w;
        let ry1 = -(x1 * sin_w + y1 * cos_w);

        draw_line(ecx + rx0, ecy + ry0, ecx + rx1, ecy + ry1, 2.0, color);

        // Draw direction arrow every 16 segments (4 arrows per orbit)
        if i % 16 == 8 {
            let dx = rx1 - rx0;
            let dy = ry1 - ry0;
            let mid_x = (rx0 + rx1).mul_add(0.5, ecx);
            let mid_y = (ry0 + ry1).mul_add(0.5, ecy);
            draw_arrowhead(mid_x, mid_y, dx, dy, 8.0, color);
        }
    }
}

fn draw_trajectory(waypoints: &[glam::DVec2], game: &Game, color: Color) {
    let sw = screen_width();
    let sh = screen_height();
    let count = waypoints.len();
    for (idx, pair) in waypoints.windows(2).enumerate() {
        let (x0, y0) = game.camera.world_to_screen(pair[0], sw, sh);
        let (x1, y1) = game.camera.world_to_screen(pair[1], sw, sh);
        draw_line(x0, y0, x1, y1, 2.0, color);

        // Draw direction arrows at ~25%, 50%, 75% of the path
        if count > 3 {
            let frac = (idx + 1) as f32 / count as f32;
            if (frac - 0.25).abs() < 0.5 / count as f32
                || (frac - 0.5).abs() < 0.5 / count as f32
                || (frac - 0.75).abs() < 0.5 / count as f32
            {
                let dx = x1 - x0;
                let dy = y1 - y0;
                let mid_x = (x0 + x1) * 0.5;
                let mid_y = (y0 + y1) * 0.5;
                draw_arrowhead(mid_x, mid_y, dx, dy, 8.0, color);
            }
        }
    }
}

fn draw_arrowhead(x: f32, y: f32, dx: f32, dy: f32, size: f32, color: Color) {
    let len = dx.hypot(dy);
    if len < 0.001 {
        return;
    }
    let (nx, ny) = (dx / len, dy / len);
    let (px, py) = (-ny * size * 0.5, nx * size * 0.5);
    let tip_x = nx.mul_add(size, x);
    let tip_y = ny.mul_add(size, y);
    draw_triangle(
        Vec2::new(tip_x, tip_y),
        Vec2::new(x + px, y + py),
        Vec2::new(x - px, y - py),
        color,
    );
}

fn draw_ship(game: &Game) {
    let sw = screen_width();
    let sh = screen_height();
    let pos = game.ship_position();
    let (sx, sy) = game.camera.world_to_screen(pos, sw, sh);
    let in_transit = matches!(game.state, GameState::InTransit { .. });

    let s = if in_transit { 10.0 } else { 6.0 };
    let thickness = if in_transit { 2.0 } else { 1.5 };
    draw_line(sx, sy - s, sx + s, sy, thickness, SHIP_COLOR);
    draw_line(sx + s, sy, sx, sy + s, thickness, SHIP_COLOR);
    draw_line(sx, sy + s, sx - s, sy, thickness, SHIP_COLOR);
    draw_line(sx - s, sy, sx, sy - s, thickness, SHIP_COLOR);

    if in_transit {
        // Pulsing engine glow
        let pulse = (game.time * 4.0).sin().mul_add(0.15, 0.45) as f32;
        draw_circle(sx, sy, 5.0, Color::new(0.0, 0.8, 1.0, pulse));
        draw_circle(sx, sy, 12.0, Color::new(0.0, 0.8, 1.0, pulse * 0.3));
        draw_text("IN TRANSIT", sx + s + 6.0, sy - s, 16.0, SHIP_COLOR);
    }
}

fn draw_ui(game: &mut Game, input: &InputState) {
    let sw = screen_width();
    let sh = screen_height();
    let px = sw - PANEL_W - 5.0;

    match &game.state {
        GameState::Docked => {
            draw_docked_ui(game, px, sh, input);
        }
        GameState::TransferSelect { .. } => {
            draw_transfer_select_ui(game, px, sh, input);
        }
        GameState::InTransit { .. } => {
            draw_transit_ui(game, px, sh);
        }
    }
}

fn draw_panel_bg(x: f32, y: f32, w: f32, h: f32, title: &str) {
    draw_rectangle(x, y, w, h, PANEL_BG);
    draw_rectangle_lines(x, y, w, h, 1.5, BORDER);
    draw_text(title, x + 8.0, y + 22.0, 24.0, BRIGHT);
}

fn simple_button(x: f32, y: f32, w: f32, h: f32, label: &str, input: &InputState) -> bool {
    let (mx, my) = input.mouse_position();
    let hovered = mx >= x && mx <= x + w && my >= y && my <= y + h;
    let bg =
        if hovered { Color::new(0.0, 0.2, 0.1, 0.9) } else { Color::new(0.0, 0.08, 0.05, 0.9) };
    draw_rectangle(x, y, w, h, bg);
    draw_rectangle_lines(x, y, w, h, 1.0, BORDER);
    draw_text(label, x + 4.0, y + h - 6.0, 18.0, TEXT);
    hovered && input.is_mouse_button_pressed(MouseButton::Left)
}

fn draw_docked_ui(game: &mut Game, px: f32, sh: f32, input: &InputState) {
    let Some(body_idx) = game.docked_at else {
        return;
    };
    let body = &game.system.bodies[body_idx];

    // Location header with settlement info
    let mut y = 5.0;
    let header_h = if body.settlement.is_some() { 110.0 } else { 60.0 };
    draw_panel_bg(px, y, PANEL_W, header_h, &format!("DOCKED: {}", body.name));
    y += 32.0;
    if let Some(settlement) = body.settlement {
        draw_text(&format!("Type: {}", settlement.name()), px + 8.0, y + LINE_H, FONT_SIZE, TEXT);
        y += LINE_H;
        let produces: Vec<&str> = settlement.produces().iter().map(|r| r.name()).collect();
        let consumes: Vec<&str> = settlement.consumes().iter().map(|r| r.name()).collect();
        if !produces.is_empty() {
            draw_text(
                &format!("Produces: {}", produces.join(", ")),
                px + 8.0,
                y + LINE_H,
                16.0,
                BRIGHT,
            );
        }
        y += LINE_H * 0.8;
        if !consumes.is_empty() {
            draw_text(
                &format!("Needs: {}", consumes.join(", ")),
                px + 8.0,
                y + LINE_H,
                16.0,
                WARNING,
            );
        }
    }
    y = header_h + 10.0;

    // Tab buttons — three rows
    let tabs_row1 = ["Market", "Events", "Upgrades", "Missions"];
    let tabs_row2 = ["Contracts", "Crew", "Rep", "Stats"];
    let tabs_row3 = ["Tech", "Ships", "Modules", "News"];

    let panel_map_row1 = [UiPanel::Market, UiPanel::Events, UiPanel::Upgrades, UiPanel::Missions];
    let panel_map_row2 = [UiPanel::Contracts, UiPanel::Crew, UiPanel::Reputation, UiPanel::Stats];
    let panel_map_row3 = [UiPanel::Tech, UiPanel::Ships, UiPanel::Modules, UiPanel::News];

    for (row_tabs, row_panels, row_y) in [
        (&tabs_row1[..], &panel_map_row1[..], y),
        (&tabs_row2[..], &panel_map_row2[..], y + 26.0),
        (&tabs_row3[..], &panel_map_row3[..], y + 52.0),
    ] {
        let tw = PANEL_W / row_tabs.len() as f32;
        for (i, &tab) in row_tabs.iter().enumerate() {
            let tx = tw.mul_add(i as f32, px);
            let active = game.ui_panel.as_ref().is_some_and(|p| {
                std::mem::discriminant(p) == std::mem::discriminant(&row_panels[i])
            });
            let bg = if active {
                Color::new(0.0, 0.15, 0.08, 0.9)
            } else {
                Color::new(0.0, 0.05, 0.03, 0.9)
            };
            draw_rectangle(tx, row_y, tw, 24.0, bg);
            draw_rectangle_lines(tx, row_y, tw, 24.0, 1.0, BORDER);
            let tc = if active { BRIGHT } else { DIM_TEXT };
            draw_text(tab, tx + 4.0, row_y + 17.0, 14.0, tc);
            if input.is_mouse_button_pressed(MouseButton::Left) {
                let (mx, my) = input.mouse_position();
                if mx >= tx && mx <= tx + tw && my >= row_y && my <= row_y + 24.0 {
                    game.compare_mode = false;
                    game.ui_panel = Some(row_panels[i].clone());
                }
            }
        }
    }
    y += 82.0;

    match &game.ui_panel {
        Some(UiPanel::Market) => draw_market_panel(game, px, y, sh, input),
        Some(UiPanel::Events) => draw_events_panel(game, px, y, sh, input),
        Some(UiPanel::Upgrades) => draw_upgrades_panel(game, px, y, sh, input),
        Some(UiPanel::Missions) => draw_missions_panel(game, px, y, sh, input),
        Some(UiPanel::Stats) => draw_stats_panel(game, px, y),
        Some(UiPanel::Crew) => draw_crew_panel(game, px, y, sh, input),
        Some(UiPanel::Contracts) => draw_contracts_panel(game, px, y, sh, input),
        Some(UiPanel::Reputation) => draw_reputation_panel(game, px, y, input),
        Some(UiPanel::Tech) => draw_tech_panel(game, px, y, sh, input),
        Some(UiPanel::Ships) => draw_ships_panel(game, px, y, sh, input),
        Some(UiPanel::Modules) => draw_modules_panel(game, px, y, sh, input),
        Some(UiPanel::News) => draw_news_panel(game, px, y, sh),
        None => {}
    }
}

fn draw_market_panel(game: &mut Game, px: f32, mut y: f32, sh: f32, input: &InputState) {
    let Some(body_idx) = game.docked_at else {
        return;
    };

    let panel_h = sh - y - 5.0;
    let header = if game.compare_mode { "STATION PRICES [C]" } else { "MARKET [C] Compare" };
    draw_panel_bg(px, y, PANEL_W, panel_h, header);
    y += 25.0;

    if game.compare_mode {
        draw_price_comparison(game, px, y, sh);
        return;
    }

    // Trade + refuel + cargo on one compact line
    let fuel_pct = game.ship.fuel / game.ship.fuel_capacity * 100.0;
    let remaining = game.ship.cargo_space_remaining();
    let capacity = game.ship.cargo_capacity;
    let space_pct = remaining / capacity;
    let space_color = if space_pct < 0.05 {
        DANGER
    } else if space_pct < 0.2 {
        WARNING
    } else {
        DIM_TEXT
    };
    draw_text(
        &format!(
            "Fuel:{fuel_pct:.0}%  Space:{remaining:.0}/{capacity:.0}kg  Qty:{}",
            game.trade_amount
        ),
        px + 8.0,
        y + 16.0,
        15.0,
        space_color,
    );
    // Refuel button (compact)
    if simple_button(px + PANEL_W - 70.0, y - 2.0, 62.0, 20.0, "REFUEL", input) {
        game.refuel();
    }
    y += 22.0;

    // Column headers
    draw_text("Resource", px + 8.0, y + 15.0, 15.0, DIM_TEXT);
    draw_text("Buy", px + 105.0, y + 15.0, 15.0, DIM_TEXT);
    draw_text("Sell", px + 152.0, y + 15.0, 15.0, DIM_TEXT);
    draw_text("Profit", px + 195.0, y + 15.0, 15.0, DIM_TEXT);
    draw_text("Have", px + 248.0, y + 15.0, 15.0, DIM_TEXT);
    y += 20.0;

    // Clone market data to avoid borrow issues
    let market_entries = game.system.bodies[body_idx].market.as_ref().map(|m| m.entries.clone());

    // Get settlement type for color-coding produces/consumes
    let settlement = game.system.bodies[body_idx].settlement;

    if let Some(entries) = market_entries {
        for entry in &entries {
            if y > sh - 30.0 {
                break;
            }
            let have = game.ship.cargo_amount(entry.resource);
            let name = entry.resource.name();
            let short_name = if name.len() > 10 { &name[..10] } else { name };

            // Color resource name by produces (green) / consumes (yellow)
            let name_color = settlement.map_or(TEXT, |s| {
                if s.produces().contains(&entry.resource) {
                    BRIGHT
                } else if s.consumes().contains(&entry.resource) {
                    WARNING
                } else {
                    TEXT
                }
            });

            let row_h = 20.0_f32;
            let fs = 15.0_f32;
            draw_text(short_name, px + 8.0, y + 15.0, fs, name_color);
            // Buy price with trend indicator
            let trend = game.price_trend(body_idx, entry.resource);
            let trend_str = trend.map_or(String::new(), |t| {
                if t > 0.1 {
                    "^".to_string()
                } else if t < -0.1 {
                    "v".to_string()
                } else {
                    String::new()
                }
            });
            let trend_color = if trend_str == "^" { DANGER } else { BRIGHT };
            draw_text(
                &format!("{:.0}{trend_str}", entry.buy_price()),
                px + 105.0,
                y + 15.0,
                fs,
                TEXT,
            );
            if !trend_str.is_empty() {
                let x_off = format!("{:.0}", entry.buy_price()).len() as f32 * 8.0;
                draw_text(&trend_str, px + 105.0 + x_off, y + 15.0, fs, trend_color);
            }
            draw_text(&format!("{:.0}", entry.sell_price()), px + 152.0, y + 15.0, fs, TEXT);

            // Profit column: best sell price elsewhere minus buy price here
            let profit_text = best_sell_elsewhere(entry.resource, body_idx, &game.system)
                .map(|(_, best_sell)| {
                    let margin = best_sell - entry.buy_price();
                    format!("{margin:+.0}")
                })
                .unwrap_or_default();
            let profit_color = if profit_text.starts_with('+') {
                BRIGHT
            } else if profit_text.starts_with('-') {
                DANGER
            } else {
                DIM_TEXT
            };
            draw_text(&profit_text, px + 195.0, y + 15.0, fs, profit_color);
            draw_text(&format!("{have:.0}"), px + 248.0, y + 15.0, fs, TEXT);

            // B = buy trade_amount, + = buy max, S = sell trade_amount, - = sell all
            let btn_x = px + 290.0;
            if simple_button(btn_x, y, 18.0, row_h, "B", input) {
                game.buy_resource(entry.resource);
            }
            if simple_button(btn_x + 20.0, y, 18.0, row_h, "+", input) {
                game.buy_max_resource(entry.resource);
            }
            if simple_button(btn_x + 40.0, y, 18.0, row_h, "S", input) {
                game.sell_resource(entry.resource);
            }
            if simple_button(btn_x + 60.0, y, 18.0, row_h, "-", input) {
                game.sell_all_resource(entry.resource);
            }
            y += row_h;
        }
    }

    // Processing section (Refinery, Factory, TechHub, BioLab, ResearchStation)
    let recipes = game.available_recipes();
    if !recipes.is_empty() && y < sh - 60.0 {
        y += 4.0;
        let proc_color = Color::new(0.4, 0.8, 1.0, 1.0);
        draw_text("PROCESSING", px + 8.0, y + 15.0, 15.0, proc_color);
        draw_text("Ratio", px + 170.0, y + 15.0, 13.0, DIM_TEXT);
        draw_text("Fee", px + 215.0, y + 15.0, 13.0, DIM_TEXT);
        draw_text("Have", px + 260.0, y + 15.0, 13.0, DIM_TEXT);
        y += 20.0;

        for (idx, recipe) in recipes.iter().enumerate() {
            if y > sh - 30.0 {
                break;
            }
            let have = game.ship.cargo_amount(recipe.input);
            let label = format!("{} > {}", recipe.input.name(), recipe.output.name());
            let short_label = if label.len() > 18 { &label[..18] } else { &label };
            draw_text(short_label, px + 8.0, y + 15.0, 15.0, proc_color);
            draw_text(
                &format!("{:.0}:{:.0}", recipe.input_ratio, 1.0),
                px + 170.0,
                y + 15.0,
                15.0,
                TEXT,
            );
            draw_text(&format!("{:.0}", recipe.cost_per_kg), px + 215.0, y + 15.0, 15.0, TEXT);
            draw_text(&format!("{have:.0}"), px + 260.0, y + 15.0, 15.0, TEXT);

            if simple_button(px + 310.0, y, 80.0, 20.0, "Process", input) {
                game.process_resource(idx);
            }
            y += 22.0;
        }
    }

    // Black market section (only at TradeStation / Colony)
    if game.current_black_market.is_some() && y < sh - 60.0 {
        y += 4.0;
        let bm_color = Color::new(1.0, 0.3, 0.3, 1.0);
        draw_text("BLACK MARKET", px + 8.0, y + 15.0, 15.0, bm_color);
        draw_text("Buy", px + 130.0, y + 15.0, 13.0, DIM_TEXT);
        draw_text("Sell", px + 175.0, y + 15.0, 13.0, DIM_TEXT);
        draw_text("Stock", px + 215.0, y + 15.0, 13.0, DIM_TEXT);
        draw_text("Have", px + 260.0, y + 15.0, 13.0, DIM_TEXT);
        y += 20.0;

        let bm_entries: Vec<_> =
            game.current_black_market.as_ref().map_or_else(Vec::new, |bm| bm.entries.clone());

        for entry in &bm_entries {
            if y > sh - 30.0 {
                break;
            }
            let have = game.contraband.amount(entry.contraband);
            let name = entry.contraband.name();
            let short_name = if name.len() > 12 { &name[..12] } else { name };

            draw_text(short_name, px + 8.0, y + 15.0, 15.0, bm_color);
            draw_text(&format!("{:.0}", entry.buy_price), px + 130.0, y + 15.0, 15.0, TEXT);
            draw_text(&format!("{:.0}", entry.sell_price), px + 175.0, y + 15.0, 15.0, TEXT);
            draw_text(&format!("{:.0}", entry.stock), px + 215.0, y + 15.0, 15.0, TEXT);
            draw_text(&format!("{have:.0}"), px + 260.0, y + 15.0, 15.0, TEXT);

            let btn_x = px + 300.0;
            if simple_button(btn_x, y, 18.0, 20.0, "B", input) {
                game.buy_contraband(entry.contraband);
            }
            if simple_button(btn_x + 20.0, y, 18.0, 20.0, "S", input) {
                game.sell_contraband(entry.contraband);
            }
            y += 20.0;
        }

        // Show contraband warning
        if !game.contraband.is_empty() {
            let total = game.contraband.total_weight();
            draw_text(
                &format!("Carrying {total:.0}kg contraband"),
                px + 8.0,
                y + 15.0,
                13.0,
                WARNING,
            );
        }
    }
}

fn draw_price_comparison(game: &Game, px: f32, mut y: f32, sh: f32) {
    let current = game.docked_at.unwrap_or(usize::MAX);
    let current_market = game.docked_at.and_then(|i| game.system.bodies[i].market.as_ref());

    // Pick the top 3 most profitable destinations (by total sell-buy margin)
    let mut candidates: Vec<(usize, f64)> = Vec::new();
    for (idx, body) in game.system.bodies.iter().enumerate() {
        if idx == current || !body.inhabited {
            continue;
        }
        let Some(market) = &body.market else { continue };
        let mut total_profit = 0.0_f64;
        if let Some(here_market) = current_market {
            for resource in ALL_RESOURCES {
                let buy_here = here_market.buy_price(*resource).unwrap_or(0.0);
                let sell_there = market.sell_price(*resource).unwrap_or(0.0);
                total_profit += (sell_there - buy_here).max(0.0);
            }
        }
        candidates.push((idx, total_profit));
    }
    candidates.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    let stations: Vec<usize> = candidates.iter().take(3).map(|(idx, _)| *idx).collect();

    if stations.is_empty() {
        draw_text("No other stations to compare.", px + 8.0, y + LINE_H, 17.0, DIM_TEXT);
        return;
    }

    // Column headers: Resource | Here | Station1 | Station2 | Station3
    draw_text("Resource", px + 8.0, y + 18.0, 15.0, DIM_TEXT);
    draw_text("Here", px + 90.0, y + 18.0, 15.0, DIM_TEXT);
    for (i, &idx) in stations.iter().enumerate() {
        let name = &game.system.bodies[idx].name;
        let short = if name.len() > 7 { &name[..7] } else { name };
        let col_x = (i as f32).mul_add(75.0, 140.0);
        draw_text(short, px + col_x, y + 18.0, 15.0, DIM_TEXT);
    }
    y += 24.0;

    for resource in ALL_RESOURCES {
        if y > sh - 30.0 {
            break;
        }
        let name = resource.name();
        let short_name = if name.len() > 10 { &name[..10] } else { name };
        draw_text(short_name, px + 8.0, y + 18.0, 15.0, TEXT);

        // Current station buy price (what you'd pay here)
        let here_buy = current_market.and_then(|m| m.buy_price(*resource)).unwrap_or(0.0);
        draw_text(&format!("{here_buy:.1}"), px + 90.0, y + 18.0, 15.0, TEXT);

        // Destination sell prices
        for (i, &idx) in stations.iter().enumerate() {
            let col_x = (i as f32).mul_add(75.0, 140.0);
            let sell = game.system.bodies[idx]
                .market
                .as_ref()
                .and_then(|m| m.sell_price(*resource))
                .unwrap_or(0.0);
            let color = if sell > here_buy + 0.1 { BRIGHT } else { TEXT };
            draw_text(&format!("{sell:.1}"), px + col_x, y + 18.0, 15.0, color);
        }
        y += LINE_H;
    }
}

fn draw_events_panel(game: &mut Game, px: f32, mut y: f32, sh: f32, input: &InputState) {
    let panel_h = sh - y - 5.0;
    draw_panel_bg(px, y, PANEL_W, panel_h, "EVENTS");
    y += 25.0;

    if game.available_events.is_empty() {
        draw_text("No events available", px + 8.0, y + LINE_H, FONT_SIZE, DIM_TEXT);
        return;
    }

    // Clone to avoid borrow issues
    let events: Vec<(String, Option<usize>)> = game
        .available_events
        .iter()
        .map(|e| (e.description.clone(), e.event_type.destination_body()))
        .collect();

    let mut to_accept = None;
    let mut to_highlight = None;
    for (i, (desc, dest_body)) in events.iter().enumerate() {
        if y > sh - 40.0 {
            break;
        }
        let event_start_y = y;
        // Word wrap the description
        let lines = wrap_text(desc, PANEL_W - 60.0, 17.0);
        for line in &lines {
            draw_text(line, px + 8.0, y + 18.0, 17.0, TEXT);
            y += LINE_H * 0.8;
        }
        // Show destination tag
        if let Some(body_idx) = dest_body {
            let dest_name = &game.system.bodies[*body_idx].name;
            draw_text(&format!("-> {dest_name}"), px + 8.0, y + 18.0, 15.0, BRIGHT);
            y += LINE_H * 0.8;
        }
        if simple_button(px + PANEL_W - 65.0, LINE_H.mul_add(-0.5, y), 55.0, 24.0, "Accept", input)
        {
            to_accept = Some(i);
        }
        // Click on event text area to highlight destination
        if input.is_mouse_button_pressed(MouseButton::Left) {
            let (mx, my) = input.mouse_position();
            if mx >= px + 8.0 && mx <= px + PANEL_W - 70.0 && my >= event_start_y && my <= y {
                to_highlight = Some(i);
            }
        }
        y += LINE_H;
        draw_line(px + 8.0, y, px + PANEL_W - 8.0, y, 0.5, DIM_TEXT);
        y += 5.0;
    }

    if let Some(idx) = to_accept {
        game.accept_event(idx);
    } else if let Some(idx) = to_highlight {
        game.highlight_event_destination(idx);
    } else {
        // Auto-highlight first event with a destination
        for (i, (_, dest)) in events.iter().enumerate() {
            if dest.is_some() {
                game.highlight_event_destination(i);
                break;
            }
        }
    }
}

fn draw_upgrades_panel(game: &mut Game, px: f32, mut y: f32, sh: f32, input: &InputState) {
    let panel_h = sh - y - 5.0;
    draw_panel_bg(px, y, PANEL_W, panel_h, "UPGRADES");
    y += 25.0;

    for &upgrade in ALL_UPGRADES {
        if y > sh - 40.0 {
            break;
        }
        let level = match upgrade {
            UpgradeType::Engine => game.ship.engine_level,
            UpgradeType::FuelTank => game.ship.fuel_tank_level,
            UpgradeType::CargoHold => game.ship.cargo_level,
            UpgradeType::Navigation => game.ship.nav_level,
        };

        draw_text(&format!("{} (Lv {})", upgrade.name(), level), px + 8.0, y + 18.0, 18.0, TEXT);
        y += LINE_H;
        draw_text(&format!("  {}", upgrade.description(level)), px + 8.0, y + 18.0, 17.0, DIM_TEXT);
        y += LINE_H;

        if let Some(cost) = game.ship.upgrade_cost(upgrade) {
            let can_afford = game.ship.credits >= cost;
            let label = format!("Upgrade: {cost:.0} cr");
            let color = if can_afford { TEXT } else { DANGER };
            draw_text(&label, px + 8.0, y + 18.0, 17.0, color);
            if can_afford && simple_button(px + PANEL_W - 80.0, y, 70.0, 24.0, "BUY", input) {
                game.apply_upgrade(upgrade);
            }
        } else {
            draw_text("  MAX LEVEL", px + 8.0, y + 18.0, 17.0, WARNING);
        }
        y += LINE_H + 5.0;
    }
}

fn draw_missions_panel(game: &mut Game, px: f32, mut y: f32, sh: f32, input: &InputState) {
    let panel_h = sh - y - 5.0;
    draw_panel_bg(px, y, PANEL_W, panel_h, "ACTIVE MISSIONS");
    y += 25.0;

    if game.active_missions.is_empty() {
        draw_text("No active missions", px + 8.0, y + LINE_H, FONT_SIZE, DIM_TEXT);
        return;
    }

    // Clone descriptions to avoid borrow issues
    let descriptions: Vec<String> =
        game.active_missions.iter().map(|m| m.description.clone()).collect();

    let mut to_highlight = None;
    for (i, desc) in descriptions.iter().enumerate() {
        if y > sh - 40.0 {
            break;
        }
        let mission_start_y = y;
        let lines = wrap_text(desc, PANEL_W - 20.0, 17.0);
        for line in &lines {
            draw_text(line, px + 8.0, y + 18.0, 17.0, TEXT);
            y += LINE_H * 0.8;
        }
        // Click on mission text to highlight destination
        if input.is_mouse_button_pressed(MouseButton::Left) {
            let (mx, my) = input.mouse_position();
            if mx >= px + 8.0 && mx <= px + PANEL_W - 8.0 && my >= mission_start_y && my <= y {
                to_highlight = Some(i);
            }
        }
        y += LINE_H;
    }

    if let Some(idx) = to_highlight {
        game.highlight_mission_destination(idx);
    } else {
        // Auto-highlight first mission with a destination
        for i in 0..game.active_missions.len() {
            if game.active_missions[i].event_type.destination_body().is_some() {
                game.highlight_mission_destination(i);
                break;
            }
        }
    }
}

fn draw_stats_panel(game: &Game, px: f32, mut y: f32) {
    let sh = screen_height();
    let panel_h = sh - y - 5.0;
    draw_panel_bg(px, y, PANEL_W, panel_h, "STATISTICS & GOALS");
    y += 25.0;

    let stats = &game.stats;

    // Player age section
    let bio = game.player_age.bio_age_years();
    let chrono = game.player_age.chrono_age_years();
    let age_color = if game.player_age.is_retired() { WARNING } else { TEXT };
    draw_text(
        &format!("Age: {bio:.1} yrs (chrono: {chrono:.1})"),
        px + 8.0,
        y + LINE_H,
        16.0,
        age_color,
    );
    y += LINE_H;
    if game.player_age.is_retired() {
        draw_text("RETIRED — consider ending your career", px + 8.0, y + LINE_H, 14.0, WARNING);
        y += LINE_H;
    }
    y += 4.0;

    // Stats section
    let lines = [
        format!("Play time: {}", Game::format_time(stats.play_time)),
        format!("Bodies visited: {}", stats.bodies_visited.len()),
        format!("Trades completed: {}", stats.trades_completed),
        format!("Missions completed: {}", stats.missions_completed),
        format!("Credits earned: {:.0}", stats.credits_earned),
        format!("Fuel consumed: {:.0} kg", stats.fuel_consumed),
    ];
    for line in &lines {
        draw_text(line, px + 8.0, y + LINE_H, 16.0, TEXT);
        y += LINE_H;
    }

    y += LINE_H;
    draw_text("TRADE EMPIRE GOALS", px + 8.0, y + LINE_H, 18.0, BRIGHT);
    y += LINE_H + 4.0;

    let goals = game.goals_progress();
    let labels =
        ["Visit 50 stations", "Earn 2,000,000 cr", "Complete 20 missions", "Fully upgrade ship"];
    for (i, &(current, target)) in goals.iter().enumerate() {
        let done = current >= target;
        let color = if done { BRIGHT } else { DIM_TEXT };
        let mark = if done { "[x]" } else { "[ ]" };
        let text = format!("{mark} {}: {current}/{target}", labels[i]);
        draw_text(&text, px + 8.0, y + LINE_H, 16.0, color);
        y += LINE_H;
    }

    if game.goals_met() {
        y += LINE_H;
        draw_text(
            "TRADE EMPIRE ACHIEVED!",
            px + 8.0,
            y + LINE_H,
            20.0,
            Color::new(1.0, 0.85, 0.0, 1.0),
        );
    }
}

fn draw_crew_panel(game: &mut Game, px: f32, mut y: f32, sh: f32, input: &InputState) {
    let panel_h = sh - y - 5.0;
    draw_panel_bg(px, y, PANEL_W, panel_h, "CREW");
    y += 25.0;

    let max_crew = crate::crew::Crew::max_crew(game.ship.ship_class);
    let current = game.crew.members.len() as u32;
    draw_text(
        &format!("Crew: {current}/{max_crew} | Wages/trip: {:.0} cr", game.crew.total_wages()),
        px + 8.0,
        y + LINE_H,
        16.0,
        TEXT,
    );
    y += LINE_H + 4.0;

    // List current crew
    let mut dismiss_idx = None;
    for (i, member) in game.crew.members.iter().enumerate() {
        let color = TEXT;
        draw_text(
            &format!(
                "{} - {} L{} ({:.0} cr/trip)",
                member.name,
                member.role.name(),
                member.skill,
                member.wage
            ),
            px + 8.0,
            y + LINE_H,
            16.0,
            color,
        );
        if simple_button(px + PANEL_W - 70.0, y + 4.0, 60.0, 22.0, "Fire", input) {
            dismiss_idx = Some(i);
        }
        y += LINE_H + 2.0;
    }
    if let Some(idx) = dismiss_idx {
        game.dismiss_crew(idx);
    }

    // Crew bonuses
    y += 8.0;
    draw_text("BONUSES:", px + 8.0, y + LINE_H, 16.0, BRIGHT);
    y += LINE_H;
    let fuel = (1.0 - game.crew.fuel_multiplier()) * 100.0;
    let mass = (1.0 - game.crew.mass_multiplier()) * 100.0;
    let trade = (1.0 - game.crew.trade_multiplier()) * 100.0;
    let aging = (1.0 - game.crew.aging_factor()) * 100.0;
    if fuel > 0.01 {
        draw_text(&format!("Fuel: -{fuel:.0}%"), px + 8.0, y + LINE_H, 16.0, TEXT);
        y += LINE_H;
    }
    if mass > 0.01 {
        draw_text(&format!("Mass: -{mass:.0}%"), px + 8.0, y + LINE_H, 16.0, TEXT);
        y += LINE_H;
    }
    if trade > 0.01 {
        draw_text(&format!("Trade: +{trade:.0}%"), px + 8.0, y + LINE_H, 16.0, TEXT);
        y += LINE_H;
    }
    if aging > 0.01 {
        draw_text(&format!("Aging: -{aging:.0}%"), px + 8.0, y + LINE_H, 16.0, TEXT);
        y += LINE_H;
    }

    // Hire section
    y += LINE_H;
    draw_text("AVAILABLE RECRUITS", px + 8.0, y + LINE_H, 16.0, BRIGHT);
    y += LINE_H + 4.0;

    let max_crew = crate::crew::Crew::max_crew(game.ship.ship_class);
    let at_capacity = game.crew.members.len() as u32 >= max_crew;

    if at_capacity {
        draw_text("Crew at maximum", px + 8.0, y + LINE_H, 16.0, DIM_TEXT);
    } else if game.available_crew.is_empty() {
        draw_text("No recruits available", px + 8.0, y + LINE_H, 16.0, DIM_TEXT);
    } else {
        let mut hire_idx = None;
        for (i, member) in game.available_crew.iter().enumerate() {
            draw_text(
                &format!(
                    "{} - {} L{} | {:.0} cr",
                    member.name,
                    member.role.name(),
                    member.skill,
                    member.hire_cost()
                ),
                px + 8.0,
                y + LINE_H,
                15.0,
                TEXT,
            );
            if simple_button(px + PANEL_W - 70.0, y + 4.0, 60.0, 22.0, "Hire", input) {
                hire_idx = Some(i);
            }
            y += LINE_H + 2.0;
        }
        if let Some(idx) = hire_idx {
            let member = game.available_crew.remove(idx);
            game.hire_crew(member);
        }
    }
}

fn draw_contracts_panel(game: &mut Game, px: f32, mut y: f32, sh: f32, input: &InputState) {
    let panel_h = sh - y - 5.0;
    draw_panel_bg(px, y, PANEL_W, panel_h, "CONTRACTS");
    y += 25.0;

    if game.contract_board.contracts.is_empty() {
        draw_text("No contracts available", px + 8.0, y + LINE_H, 16.0, DIM_TEXT);
        return;
    }

    let mut accept_idx = None;
    for (i, contract) in game.contract_board.contracts.iter().enumerate() {
        let reward = contract.contract_type.reward();
        let dest = contract.contract_type.destination();
        let dest_name = &game.system.bodies[dest].name;

        draw_text(
            &format!(
                "[{}] {}",
                contract.contract_type.label(),
                contract.contract_type.resource().name()
            ),
            px + 8.0,
            y + LINE_H,
            16.0,
            BRIGHT,
        );
        y += LINE_H;
        draw_text(
            &format!(
                "  {:.0} kg to {} | +{reward:.0} cr",
                contract.contract_type.amount_kg(),
                dest_name
            ),
            px + 8.0,
            y + LINE_H,
            15.0,
            TEXT,
        );
        if let Some(deadline) = contract.contract_type.deadline() {
            let days_left = (deadline - game.time) / 86_400.0;
            let color = if days_left < 10.0 { WARNING } else { DIM_TEXT };
            draw_text(
                &format!("  Deadline: {days_left:.0} days"),
                px + 8.0,
                y + LINE_H + 14.0,
                14.0,
                color,
            );
        }
        if contract.min_reputation > 0.0 {
            draw_text(
                &format!("  Rep required: {:.0}", contract.min_reputation),
                px + 200.0,
                y + LINE_H + 14.0,
                14.0,
                DIM_TEXT,
            );
        }
        if simple_button(px + PANEL_W - 80.0, y, 70.0, 22.0, "Accept", input) {
            accept_idx = Some(i);
        }
        y += LINE_H + 8.0;
    }
    if let Some(idx) = accept_idx {
        game.accept_contract(idx);
    }
}

fn draw_reputation_panel(game: &mut Game, px: f32, mut y: f32, input: &InputState) {
    let sh = screen_height();
    let panel_h = sh - y - 5.0;
    draw_panel_bg(px, y, PANEL_W, panel_h, "FACTION REPUTATION");
    y += 25.0;

    for &faction in crate::faction::ALL_FACTIONS {
        let rep = game.reputation.get(faction);
        let tier = crate::faction::FactionReputation::tier(rep);
        let price_mult = game.reputation.price_multiplier(faction);
        let price_pct = (1.0 - price_mult) * 100.0;

        let color = if rep >= 10.0 {
            TEXT
        } else if rep > -10.0 {
            DIM_TEXT
        } else {
            WARNING
        };

        let price_suffix = if price_pct > 0.01 {
            format!(" | {price_pct:+.1}%")
        } else if price_pct < -0.01 {
            format!(" | {:.1}%", -price_pct)
        } else {
            String::new()
        };
        draw_text(
            &format!("{}: {rep:+.0} ({tier}){price_suffix}", faction.name()),
            px + 8.0,
            y + LINE_H,
            15.0,
            color,
        );
        y += LINE_H + 2.0;
    }

    // Anomaly section
    y += LINE_H;
    draw_text("ANOMALIES", px + 8.0, y + LINE_H, 18.0, BRIGHT);
    y += LINE_H + 4.0;
    let total = game.anomalies.anomalies.len();
    let explored = game.anomalies.total_explored;
    let unexplored = game.anomalies.unexplored_count();
    draw_text(
        &format!("Discovered: {total} | Explored: {explored} | Pending: {unexplored}"),
        px + 8.0,
        y + LINE_H,
        15.0,
        TEXT,
    );
    y += LINE_H;
    let mut explore_idx = None;
    for (i, anomaly) in game.anomalies.anomalies.iter().enumerate() {
        if anomaly.explored {
            continue;
        }
        let body_name = &game.system.bodies[anomaly.body_idx].name;
        draw_text(
            &format!("  {} near {}", anomaly.anomaly_type.name(), body_name),
            px + 8.0,
            y + LINE_H,
            15.0,
            WARNING,
        );
        let can_explore = game.docked_at == Some(anomaly.body_idx);
        if can_explore {
            if simple_button(px + PANEL_W - 80.0, y + 4.0, 70.0, 22.0, "Explore", input) {
                explore_idx = Some(i);
            }
        } else {
            draw_text("(travel there)", px + PANEL_W - 100.0, y + LINE_H, 13.0, DIM_TEXT);
        }
        y += LINE_H;
    }
    if let Some(idx) = explore_idx {
        game.explore_anomaly(idx);
    }

    // Buy Insurance section
    y += LINE_H;
    draw_text("BUY INSURANCE", px + 8.0, y + LINE_H, 18.0, BRIGHT);
    y += LINE_H + 4.0;
    let has_cargo = game.insurance.has_cargo_insurance(game.time);
    let has_hull = game.insurance.has_hull_insurance(game.time);
    let cargo_premium = crate::insurance::InsurancePolicy::calculate_premium(
        crate::insurance::InsuranceType::Cargo,
        game.ship.cargo_value(),
    );
    let hull_premium = crate::insurance::InsurancePolicy::calculate_premium(
        crate::insurance::InsuranceType::Hull,
        game.ship.ship_value(),
    );
    let mut buy_cargo = false;
    let mut buy_hull = false;
    if has_cargo {
        draw_text("Cargo Insurance: Active", px + 8.0, y + LINE_H, 15.0, TEXT);
    } else {
        draw_text(
            &format!("Cargo Insurance: {cargo_premium:.0} cr"),
            px + 8.0,
            y + LINE_H,
            15.0,
            TEXT,
        );
        if simple_button(px + PANEL_W - 70.0, y + 4.0, 60.0, 22.0, "Buy", input) {
            buy_cargo = true;
        }
    }
    y += LINE_H + 2.0;
    if has_hull {
        draw_text("Hull Insurance: Active", px + 8.0, y + LINE_H, 15.0, TEXT);
    } else {
        draw_text(
            &format!("Hull Insurance: {hull_premium:.0} cr"),
            px + 8.0,
            y + LINE_H,
            15.0,
            TEXT,
        );
        if simple_button(px + PANEL_W - 70.0, y + 4.0, 60.0, 22.0, "Buy", input) {
            buy_hull = true;
        }
    }
    y += LINE_H + 2.0;
    if buy_cargo {
        game.buy_insurance(crate::insurance::InsuranceType::Cargo);
    }
    if buy_hull {
        game.buy_insurance(crate::insurance::InsuranceType::Hull);
    }

    // Active policies section
    y += LINE_H;
    draw_text("INSURANCE", px + 8.0, y + LINE_H, 18.0, BRIGHT);
    y += LINE_H + 4.0;
    if game.insurance.policies.is_empty() {
        draw_text("No active policies", px + 8.0, y + LINE_H, 15.0, DIM_TEXT);
    } else {
        for policy in &game.insurance.policies {
            let days_left = (policy.expires_at - game.time) / 86_400.0;
            draw_text(
                &format!(
                    "{}: {days_left:.0}d left ({:.0} cr)",
                    policy.insurance_type.name(),
                    policy.premium
                ),
                px + 8.0,
                y + LINE_H,
                15.0,
                TEXT,
            );
            y += LINE_H;
        }
    }
}

fn draw_tech_panel(game: &mut Game, px: f32, mut y: f32, sh: f32, input: &InputState) {
    let panel_h = sh - y - 5.0;
    draw_panel_bg(px, y, PANEL_W, panel_h, "TECH TREE");
    y += 25.0;

    let settlement = game.docked_at.and_then(|idx| game.system.bodies[idx].settlement);
    let mut research_action: Option<Tech> = None;

    for &tech in ALL_TECHS {
        if y > sh - 40.0 {
            break;
        }
        let researched = game.tech.has(tech);
        let can_research = !researched && game.tech.can_research(tech);
        let at_lab = settlement.is_some_and(|s| crate::tech::TechState::can_research_at(tech, s));

        let name_color = if researched { DIM_TEXT } else { TEXT };
        let mark = if researched { "[x]" } else { "[ ]" };
        draw_text(&format!("{mark} {}", tech.name()), px + 8.0, y + 16.0, 16.0, name_color);
        y += 20.0;
        draw_text(&format!("  {}", tech.description()), px + 8.0, y + 14.0, 14.0, DIM_TEXT);
        y += 18.0;

        if !researched {
            let cost = tech.research_cost();
            let can_afford = game.ship.credits >= cost;
            if can_research && at_lab && can_afford {
                if simple_button(
                    px + PANEL_W - 100.0,
                    y - 2.0,
                    90.0,
                    22.0,
                    &format!("{cost:.0} cr"),
                    input,
                ) {
                    research_action = Some(tech);
                }
            } else if can_research && !at_lab {
                draw_text(
                    &format!("  {cost:.0} cr (wrong station)"),
                    px + 8.0,
                    y + 14.0,
                    14.0,
                    WARNING,
                );
            } else if can_research {
                draw_text(&format!("  {cost:.0} cr"), px + 8.0, y + 14.0, 14.0, DANGER);
            } else {
                draw_text("  Prerequisites needed", px + 8.0, y + 14.0, 14.0, DIM_TEXT);
            }
            y += 20.0;
        }
        y += 4.0;
    }

    if let Some(tech) = research_action {
        game.research_tech(tech);
    }
}

fn draw_ships_panel(game: &mut Game, px: f32, mut y: f32, sh: f32, input: &InputState) {
    let panel_h = sh - y - 5.0;
    draw_panel_bg(px, y, PANEL_W, panel_h, "SHIP MARKET");
    y += 25.0;

    // Current ship info
    draw_text(
        &format!("Current: {} ({})", game.ship.name, game.ship.ship_class.name()),
        px + 8.0,
        y + LINE_H,
        16.0,
        TEXT,
    );
    y += LINE_H;
    draw_text(
        &format!("Trade-in value: {:.0} cr", game.ship.resale_value()),
        px + 8.0,
        y + LINE_H,
        15.0,
        DIM_TEXT,
    );
    y += LINE_H + 8.0;

    let available = game.available_ships();
    if available.is_empty() {
        draw_text("No ships for sale here", px + 8.0, y + LINE_H, 16.0, DIM_TEXT);
        return;
    }

    let mut buy_action: Option<crate::ship::ShipClass> = None;
    let resale = game.ship.resale_value();

    for &class in &available {
        if y > sh - 50.0 {
            break;
        }
        let price = class.base_price();
        let net = price - resale;
        let can_afford = game.ship.credits >= net;
        let is_current = class == game.ship.ship_class;

        let name_color = if is_current { DIM_TEXT } else { TEXT };
        draw_text(
            &format!("{} — {}", class.name(), class.description()),
            px + 8.0,
            y + LINE_H,
            15.0,
            name_color,
        );
        y += LINE_H;

        if is_current {
            draw_text("  (current ship)", px + 8.0, y + 14.0, 14.0, DIM_TEXT);
        } else {
            let cost_color = if can_afford { TEXT } else { DANGER };
            draw_text(&format!("  Net cost: {net:.0} cr"), px + 8.0, y + 14.0, 14.0, cost_color);
            if can_afford && simple_button(px + PANEL_W - 70.0, y - 2.0, 60.0, 22.0, "Buy", input) {
                buy_action = Some(class);
            }
        }
        y += LINE_H + 4.0;
    }

    if let Some(class) = buy_action {
        game.buy_ship(class);
    }
}

fn draw_modules_panel(game: &mut Game, px: f32, mut y: f32, sh: f32, input: &InputState) {
    let panel_h = sh - y - 5.0;
    draw_panel_bg(px, y, PANEL_W, panel_h, "SHIP MODULES");
    y += 25.0;

    let free = game.ship.free_module_slots();
    let total = game.ship.ship_class.module_slots();
    draw_text(
        &format!("Module slots: {}/{total} used", total - free),
        px + 8.0,
        y + LINE_H,
        16.0,
        TEXT,
    );
    y += LINE_H + 8.0;

    let mut install_action: Option<(ModuleType, u32)> = None;

    for &mt in ALL_MODULE_TYPES {
        if y > sh - 50.0 {
            break;
        }
        let current_level = game.ship.module_level(mt);
        let tech_unlocked = game.tech.module_unlocked(mt);

        let name_color = if tech_unlocked { TEXT } else { DIM_TEXT };
        draw_text(
            &format!("{} (Lv {})", mt.name(), current_level),
            px + 8.0,
            y + LINE_H,
            16.0,
            name_color,
        );
        y += LINE_H;

        if current_level > 0 {
            draw_text(
                &format!("  {}", mt.description(current_level)),
                px + 8.0,
                y + 14.0,
                14.0,
                DIM_TEXT,
            );
            y += 18.0;
        }

        if tech_unlocked {
            let next_level = current_level + 1;
            if next_level <= mt.max_level() {
                let cost = mt.cost(next_level);
                let can_afford = game.ship.credits >= cost;
                let has_slot = current_level > 0 || free > 0;
                let label = if current_level == 0 { "Install" } else { "Upgrade" };

                if can_afford && has_slot {
                    if simple_button(
                        px + PANEL_W - 100.0,
                        y - 2.0,
                        90.0,
                        22.0,
                        &format!("{label} {cost:.0}"),
                        input,
                    ) {
                        install_action = Some((mt, next_level));
                    }
                } else if !has_slot {
                    draw_text(
                        &format!("  {cost:.0} cr (no slots)"),
                        px + 8.0,
                        y + 14.0,
                        14.0,
                        WARNING,
                    );
                } else {
                    draw_text(&format!("  {cost:.0} cr"), px + 8.0, y + 14.0, 14.0, DANGER);
                }
                y += 22.0;
            } else {
                draw_text("  MAX LEVEL", px + 8.0, y + 14.0, 14.0, WARNING);
                y += 18.0;
            }
        } else {
            draw_text("  Tech not researched", px + 8.0, y + 14.0, 14.0, DIM_TEXT);
            y += 20.0;
        }
        y += 4.0;
    }

    if let Some((mt, level)) = install_action {
        let cost = mt.cost(level);
        if game.ship.credits >= cost && game.ship.install_module(mt, level) {
            game.ship.credits -= cost;
            game.notify(
                format!("Installed {} Lv {level}", mt.name()),
                crate::game::NotificationLevel::Success,
                3.0,
            );
            game.stats.upgrades_purchased = game.stats.upgrades_purchased.saturating_add(1);
        }
    }
}

fn draw_news_panel(game: &Game, px: f32, mut y: f32, sh: f32) {
    let panel_h = sh - y - 5.0;
    draw_panel_bg(px, y, PANEL_W, panel_h, "NEWS");
    y += 25.0;

    if game.news_feed.is_empty() {
        draw_text("No news broadcasts received", px + 8.0, y + LINE_H, 16.0, DIM_TEXT);
        return;
    }

    for item in game.news_feed.iter().rev().take(10) {
        if y > sh - 50.0 {
            break;
        }
        draw_text(&item.headline, px + 8.0, y + LINE_H, 16.0, BRIGHT);
        y += LINE_H;
        let lines = wrap_text(&item.body, PANEL_W - 20.0, 14.0);
        for line in &lines {
            if y > sh - 30.0 {
                break;
            }
            draw_text(line, px + 8.0, y + 14.0, 14.0, DIM_TEXT);
            y += 16.0;
        }
        y += 8.0;
    }
}

fn draw_transfer_select_ui(game: &mut Game, px: f32, sh: f32, input: &InputState) {
    // We need to extract the data we need before mutably borrowing game
    let (to, selected, options_data) = match &game.state {
        GameState::TransferSelect { to, options, selected, .. } => {
            let data: Vec<(String, f64, f64, f64, f64, bool)> = options
                .iter()
                .map(|o| {
                    (
                        o.label.clone(),
                        o.delta_v,
                        o.travel_time,
                        o.wait_time,
                        o.fuel_required,
                        o.affordable,
                    )
                })
                .collect();
            (*to, *selected, data)
        }
        _ => return,
    };

    let dest_name = game.system.bodies[to].name.clone();

    let mut y = 5.0;
    let panel_h = sh.min(400.0);
    draw_panel_bg(px, y, PANEL_W, panel_h, &format!("TRANSFER TO: {dest_name}"));
    y += 30.0;

    for (i, (label, dv, travel_time, wait_time, fuel_req, affordable)) in
        options_data.iter().enumerate()
    {
        if y > 5.0 + panel_h - 30.0 {
            break;
        }
        let is_selected = i == selected;
        let color = if !affordable {
            DANGER
        } else if is_selected {
            BRIGHT
        } else {
            TEXT
        };

        let marker = if is_selected { ">" } else { " " };
        let wait_str = if *wait_time > 86_400.0 {
            format!("  wait: {}", Game::format_time(*wait_time))
        } else {
            String::new()
        };
        draw_text(&format!("{marker} {label}{wait_str}"), px + 8.0, y + 18.0, 18.0, color);
        draw_text(
            &format!(
                "  dv: {}  time: {}",
                Game::format_delta_v(*dv),
                Game::format_time(*travel_time),
            ),
            px + 8.0,
            y + 36.0,
            16.0,
            if *affordable { DIM_TEXT } else { DANGER },
        );
        let fuel_color = if *affordable { BRIGHT } else { DANGER };
        let fuel_cost_cr = fuel_req * 0.5;
        draw_text(
            &format!("  Fuel: {fuel_req:.0} / {:.0} kg ({fuel_cost_cr:.0} cr)", game.ship.fuel),
            px + 8.0,
            y + 52.0,
            16.0,
            fuel_color,
        );

        // Click to select
        if input.is_mouse_button_pressed(MouseButton::Left) {
            let (mx, my) = input.mouse_position();
            if mx >= px && mx <= px + PANEL_W && my >= y && my <= y + 60.0 {
                if let GameState::TransferSelect { ref mut selected, .. } = game.state {
                    *selected = i;
                }
            }
        }

        y += 64.0;
    }

    // Launch button
    y += 5.0;
    let can_launch =
        options_data.get(selected).is_some_and(|(_, _, _, _, _, affordable)| *affordable);
    if can_launch {
        if simple_button(px + 8.0, y, PANEL_W - 16.0, 30.0, "LAUNCH [Enter]", input) {
            game.launch_transfer();
        }
    } else {
        // Show how much more fuel is needed
        let fuel_needed =
            options_data.get(selected).map_or(0.0, |(_, _, _, _, fuel_req, _)| *fuel_req);
        let gap = fuel_needed - game.ship.fuel;
        let refuel_cost = gap * 0.5;
        draw_text(
            &format!("Need {gap:.0} more kg fuel ({refuel_cost:.0} cr to refuel)"),
            px + 8.0,
            y + 20.0,
            FONT_SIZE,
            DANGER,
        );
    }

    y += 36.0;
    if simple_button(px + 8.0, y, PANEL_W - 16.0, 30.0, "CANCEL [Esc]", input) {
        game.cancel_transfer();
    }
}

fn draw_transit_ui(game: &Game, px: f32, _sh: f32) {
    let (to, elapsed, total_time) = match &game.state {
        GameState::InTransit { to, ref transfer, elapsed, .. } => {
            (*to, *elapsed, transfer.travel_time)
        }
        _ => return,
    };

    let dest_name = game.system.bodies[to].name.clone();
    let progress = (elapsed / total_time).clamp(0.0, 1.0);
    let remaining = total_time - elapsed;

    let mut y = 5.0;
    draw_panel_bg(px, y, PANEL_W, 190.0, &format!("EN ROUTE: {dest_name}"));
    y += 34.0;

    // Progress bar
    draw_rectangle(px + 8.0, y, PANEL_W - 16.0, 18.0, Color::new(0.0, 0.1, 0.05, 1.0));
    draw_rectangle(px + 8.0, y, (PANEL_W - 16.0) * progress as f32, 18.0, BRIGHT);
    draw_text(
        &format!("{:.0}%", progress * 100.0),
        px + PANEL_W / 2.0 - 15.0,
        y + 15.0,
        17.0,
        if progress > 0.4 { BG } else { TEXT },
    );
    y += 26.0;

    draw_text(
        &format!("ETA: {}", Game::format_time(remaining)),
        px + 8.0,
        y + 14.0,
        FONT_SIZE,
        TEXT,
    );
    y += LINE_H;

    draw_text(
        &format!("Time warp: {:.0}x  [+/-]", game.time_warp),
        px + 8.0,
        y + 14.0,
        FONT_SIZE,
        TEXT,
    );
    y += LINE_H;

    draw_text(
        &format!("Fuel: {:.0}/{:.0} kg", game.ship.fuel, game.ship.fuel_capacity),
        px + 8.0,
        y + 14.0,
        FONT_SIZE,
        TEXT,
    );
}

fn draw_notifications(game: &Game) {
    use crate::game::NotificationLevel;
    let mut y = screen_height() - 56.0;
    for n in game.notifications.iter().rev().take(3) {
        let alpha = n.remaining.clamp(0.0, 1.0) as f32;
        let color = match n.level {
            NotificationLevel::Info => Color::new(0.7, 0.7, 0.7, alpha),
            NotificationLevel::Success => Color::new(0.1, 1.0, 0.55, alpha),
            NotificationLevel::Warning => Color::new(1.0, 0.85, 0.0, alpha),
            NotificationLevel::Error => Color::new(1.0, 0.3, 0.3, alpha),
        };
        draw_text(&n.message, 10.0, y, 24.0, color);
        y -= 30.0;
    }
}

fn draw_hud(game: &Game) {
    let sw = screen_width();

    // Top-left: game time
    draw_text(&format!("Time: {}", Game::format_time(game.time)), 10.0, 24.0, 20.0, DIM_TEXT);
    if game.paused {
        draw_text("PAUSED", 10.0, 48.0, 20.0, WARNING);
    } else {
        draw_text(&format!("Warp: {:.0}x", game.time_warp), 10.0, 48.0, 20.0, DIM_TEXT);
    }

    // Bottom status bar
    let bar_y = screen_height() - 28.0;
    draw_rectangle(0.0, bar_y, sw, 28.0, Color::new(0.0, 0.03, 0.06, 0.9));
    draw_line(0.0, bar_y, sw, bar_y, 1.0, BORDER);

    let credits = game.ship.credits;
    let fuel_pct = game.ship.fuel / game.ship.fuel_capacity * 100.0;
    let cargo_used = game.ship.cargo_mass();
    let cargo_cap = game.ship.cargo_capacity;

    let status = format!(
        "Credits: {credits:.0}  |  Fuel: {fuel_pct:.0}%  |  Cargo: {cargo_used:.0}/{cargo_cap:.0} kg  |  Ship: {}",
        game.ship.name
    );
    draw_text(&status, 10.0, bar_y + 20.0, 18.0, TEXT);

    // Fuel gauge bar
    let gauge_x = sw - PANEL_W - 120.0;
    let gauge_w = 100.0;
    let gauge_h = 8.0;
    let gauge_y = bar_y + 10.0;
    let fuel_frac = (game.ship.fuel / game.ship.fuel_capacity) as f32;
    let fuel_color = if fuel_frac > 0.3 { BRIGHT } else { WARNING };
    draw_rectangle(gauge_x, gauge_y, gauge_w, gauge_h, Color::new(0.15, 0.15, 0.15, 0.8));
    draw_rectangle(gauge_x, gauge_y, gauge_w * fuel_frac, gauge_h, fuel_color);
    draw_text("FUEL", gauge_x - 40.0, gauge_y + 8.0, 14.0, DIM_TEXT);

    // Controls help (top right, above panel)
    let help_x = sw - PANEL_W - 250.0;
    draw_text("[Space] Pause  [+/-] Time warp", help_x, 24.0, 16.0, DIM_TEXT);
    draw_text("[WASD] Pan  [Scroll] Zoom  [Tab] Panels", help_x, 42.0, 16.0, DIM_TEXT);
    draw_text("[R] Refuel  [O] Options  [1-4] Trade  [Esc] Menu", help_x, 60.0, 16.0, DIM_TEXT);
}

fn draw_arrival_summary(game: &Game) {
    if game.arrival_timer <= 0.0 {
        return;
    }
    let Some(body_idx) = game.docked_at else { return };
    let body = &game.system.bodies[body_idx];
    let alpha = game.arrival_timer.clamp(0.0, 1.0) as f32;

    let cx = screen_width() / 2.0;
    let cy = screen_height() / 2.0 - 40.0;
    let bw = 320.0;
    let bh = 100.0;
    draw_rectangle(cx - bw / 2.0, cy - bh / 2.0, bw, bh, Color::new(0.0, 0.05, 0.1, 0.9 * alpha));
    draw_rectangle_lines(
        cx - bw / 2.0,
        cy - bh / 2.0,
        bw,
        bh,
        1.0,
        Color::new(0.2, 0.5, 0.8, alpha),
    );

    draw_text(
        &body.name,
        cx - bw / 2.0 + 12.0,
        cy - bh / 2.0 + 24.0,
        24.0,
        Color::new(1.0, 1.0, 1.0, alpha),
    );

    if let Some(settlement) = &body.settlement {
        draw_text(
            &format!("{settlement:?}"),
            cx - bw / 2.0 + 12.0,
            cy - bh / 2.0 + 48.0,
            18.0,
            Color::new(0.7, 0.7, 0.7, alpha),
        );
    }

    let events_count = game.available_events.len();
    if events_count > 0 {
        draw_text(
            &format!("{events_count} events available"),
            cx - bw / 2.0 + 12.0,
            cy - bh / 2.0 + 72.0,
            16.0,
            Color::new(0.5, 0.8, 0.5, alpha),
        );
    }
}

fn wrap_text(text: &str, max_width: f32, font_size: f32) -> Vec<String> {
    let char_width = font_size * 0.55;
    let max_chars = (max_width / char_width) as usize;
    if max_chars == 0 {
        return vec![text.to_string()];
    }
    let mut lines = Vec::new();
    let mut remaining = text;
    while !remaining.is_empty() {
        if remaining.len() <= max_chars {
            lines.push(remaining.to_string());
            break;
        }
        let split = remaining[..max_chars].rfind(' ').unwrap_or(max_chars);
        lines.push(remaining[..split].to_string());
        remaining = remaining[split..].trim_start();
    }
    lines
}
