use macroquad::prelude::*;

use crate::economy::{best_sell_elsewhere, ALL_RESOURCES};
use crate::game::{Game, GameState, Modal, NewGameSettings};
use crate::input_state::InputState;
use crate::orbit::AU;
use crate::scenario::{
    get_scenarios, victory_description, CampaignState, SandboxConfig, Scenario, StartingConditions,
    SystemSize, TIERS,
};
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
const OVERLAY_BG: Color = Color::new(0.0, 0.0, 0.0, 0.6);
const MODAL_BG: Color = Color::new(0.01, 0.04, 0.08, 0.96);
const ORBIT_DIM: Color = Color::new(0.15, 0.15, 0.25, 0.4);
const TRAJECTORY: Color = Color::new(1.0, 0.9, 0.2, 0.7);
const SHIP_COLOR: Color = Color::new(0.0, 1.0, 1.0, 1.0);

const PANEL_W: f32 = 400.0;
const FONT_TITLE: f32 = 60.0;
const FONT_SCREEN_TITLE: f32 = 42.0;
const FONT_INTRO_TITLE: f32 = 50.0;
const FONT_MENU_BTN: f32 = 30.0;
const FONT_MODAL_TITLE: f32 = 28.0;
const FONT_HEADING: f32 = 24.0;
const FONT_INTRO_BODY: f32 = 24.0;
const FONT_SUBHEAD: f32 = 22.0;
const FONT_BODY: f32 = 20.0;
const FONT_DATA: f32 = 19.0;
const FONT_SMALL: f32 = 18.0;
const FONT_TINY: f32 = 17.0;
const LINE_H: f32 = 32.0;
const MODAL_W: f32 = 720.0;
const MODAL_H: f32 = 540.0;
const ACTION_BAR_H: f32 = 44.0;

const MENU_BTN_W: f32 = 260.0;
const MENU_BTN_H: f32 = 46.0;

/// Result of a main menu frame.
pub enum MenuChoice {
    /// Open new game configuration screen.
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

/// Result from the new game config screen.
pub enum NewGameConfigResult {
    /// Start the game with these settings.
    Start(SandboxConfig),
    /// Go back to main menu.
    Back,
    /// No action this frame.
    None,
}

/// Result of processing a single game frame.
pub enum FrameResult {
    /// Keep running.
    Continue,
    /// Save and return to main menu.
    SaveAndMenu,
}

fn bold_text(text: &str, x: f32, y: f32, font_size: f32, color: Color) {
    draw_text(text, x, y, font_size, color);
    draw_text(text, x + 0.75, y, font_size, color);
}

/// Draw the main menu screen and return the user's choice.
#[allow(clippy::useless_let_if_seq)]
pub fn draw_main_menu(has_save: bool, input: &InputState) -> MenuChoice {
    let sw = screen_width();
    let sh = screen_height();
    let cx = sw / 2.0;
    let cy = sh / 2.0;

    // Title
    bold_text("GRAVITY", cx - 120.0, cy - 100.0, FONT_TITLE, BRIGHT);
    bold_text("A Space Trading Game", cx - 130.0, cy - 65.0, FONT_HEADING, DIM_TEXT);

    // Version
    bold_text(&format!("v{}", crate::VERSION), sw - 80.0, sh - 10.0, FONT_BODY, DIM_TEXT);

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
    bold_text(label, x + (w - text_w) / 2.0, y + h / 2.0 + 8.0, FONT_MENU_BTN, text_color);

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
    bold_text("SCENARIOS", sw / 2.0 - 80.0, 50.0, FONT_SCREEN_TITLE, BRIGHT);
    bold_text(
        &format!("{} completed", campaign.total_completed()),
        sw / 2.0 - 60.0,
        75.0,
        FONT_INTRO_BODY,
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
            bold_text(
                &format!("Tier {}: {} ({:.0}%)", tier_idx + 1, tier_name, completion * 100.0),
                content_x,
                y,
                FONT_MENU_BTN,
                tier_color,
            );
            if locked {
                bold_text(
                    "  [Complete 60% of previous tier to unlock]",
                    content_x + 350.0,
                    y,
                    FONT_BODY,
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

                bold_text(
                    &format!("#{}: {}{}", scen.id, status, scen.title),
                    content_x + 10.0,
                    y + 4.0,
                    FONT_HEADING,
                    status_color,
                );
                bold_text(
                    &format!(
                        "{} | {} | Goal: {}",
                        scen.play_time.label(),
                        scen.starting.ship_class.name(),
                        victory_description(&scen.victory)
                    ),
                    content_x + 10.0,
                    y + 24.0,
                    FONT_BODY,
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
    let had_modal = game.active_modal.is_some();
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
        let next_clicked = draw_tutorial_overlay(tut, input);

        // Check advancement
        if tut.check_advance(game) {
            tut.advance_with_credits(game.ship.credits);
        }
        tut.step_timer += f64::from(input.frame_time());

        // N key or NEXT button skips to next step
        if next_clicked || input.is_key_pressed(KeyCode::N) {
            tut.advance_with_credits(game.ship.credits);
        }
    }
    // Double-Esc exits tutorial (but not if Escape was consumed by closing a modal)
    let esc_pressed = input.is_key_pressed(KeyCode::Escape) && !had_modal;
    tut.handle_escape(esc_pressed, f64::from(input.frame_time()))
}

/// Process one game frame. Returns whether to save-and-menu.
pub fn run_game_frame(game: &mut Game, input: &InputState) -> FrameResult {
    let had_modal = game.active_modal.is_some();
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

    // Escape while docked, no modal, and not showing suggestions → save and return to menu
    // Skip if a modal was just closed this frame (Escape consumed by modal close)
    if input.is_key_pressed(KeyCode::Escape)
        && matches!(game.state, GameState::Docked)
        && !game.show_suggestions
        && !had_modal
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

const TUTORIAL_PANEL_X: f32 = 10.0;
const TUTORIAL_PANEL_Y: f32 = 60.0;
const TUTORIAL_PANEL_W: f32 = 300.0;

/// Draw the tutorial panel on the left side. Returns true if the NEXT button was clicked.
fn draw_tutorial_overlay(tut: &TutorialState, input: &InputState) -> bool {
    let px = TUTORIAL_PANEL_X;
    let py = TUTORIAL_PANEL_Y;
    let pw = TUTORIAL_PANEL_W;

    let step_text = format!("Step {}/{}", tut.step_number(), tut.total_steps());
    let instruction = tut.instruction_text();
    let hint = tut.hint_text();

    // Wrap instruction and hint text
    let instr_lines = wrap_text(instruction, pw - 20.0, 18.0);
    let hint_lines = hint.map(|h| wrap_text(h, pw - 20.0, 15.0));

    // Calculate panel height
    let mut ph = 30.0; // step header
    ph += (instr_lines.len() as f32) * 22.0; // instruction lines
    if let Some(ref hl) = hint_lines {
        ph += (hl.len() as f32).mul_add(18.0, 4.0); // hint lines
    }
    ph += 36.0; // button + padding

    // Draw panel background
    draw_rectangle(px, py, pw, ph, PANEL_BG);
    draw_rectangle_lines(px, py, pw, ph, 1.5, BORDER);

    // Step counter
    let mut y = py + 20.0;
    bold_text(&step_text, px + 8.0, y, FONT_BODY, DIM_TEXT);
    if tut.is_esc_pending() {
        bold_text("Press Esc again to exit", px + 120.0, y, FONT_SMALL, WARNING);
    } else {
        bold_text("[Esc] Exit", px + pw - 80.0, y, FONT_SMALL, DIM_TEXT);
    }
    y += 10.0;

    // Instruction text
    for line in &instr_lines {
        y += 22.0;
        bold_text(line, px + 8.0, y, FONT_DATA, BRIGHT);
    }

    // Hint text
    if let Some(ref hl) = hint_lines {
        y += 4.0;
        for line in hl {
            y += 18.0;
            bold_text(line, px + 8.0, y, FONT_DATA, DIM_TEXT);
        }
    }

    // NEXT button
    y += 8.0;
    simple_button(px + 8.0, y, pw - 16.0, 24.0, "NEXT [N]", input)
}

fn draw_tutorial_intro(tut: &TutorialState) {
    let sw = screen_width();
    let sh = screen_height();
    let page = match tut.phase {
        TutorialPhase::Intro(p) => p,
        TutorialPhase::Playing => unreachable!("draw_tutorial_intro called during Playing"),
    };
    let text = intro_page_text(page);

    // Dark overlay
    draw_rectangle(0.0, 0.0, sw, sh, Color::new(0.0, 0.02, 0.04, 0.95));

    // Draw each line centered
    let mut y = sh / 2.0 - 80.0;
    for line in text.lines() {
        let is_title = y < sh / 2.0 - 60.0;
        let size = if is_title { FONT_INTRO_TITLE } else { FONT_INTRO_BODY };
        let color = if is_title { BRIGHT } else { TEXT };
        let text_w = line.len() as f32 * size * 0.45;
        bold_text(line, (sw - text_w) / 2.0, y, size, color);
        y += if is_title { 50.0 } else { 30.0 };
    }

    // Page indicator
    let indicator = format!("Page {}/{}", page + 1, INTRO_PAGES);
    bold_text(&indicator, sw / 2.0 - 30.0, sh - 60.0, FONT_INTRO_BODY, DIM_TEXT);
    bold_text(
        "[Enter] Continue  [Esc] Exit",
        sw / 2.0 - 130.0,
        sh - 35.0,
        FONT_INTRO_BODY,
        DIM_TEXT,
    );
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

        bold_text(&format!("[{}] {name}", i + 1), px + 8.0, y + 18.0, FONT_INTRO_BODY, BRIGHT);
        bold_text(
            &format!("  Time: {time_str}  Fuel: {fuel:.0} kg"),
            px + 8.0,
            y + 36.0,
            FONT_BODY,
            DIM_TEXT,
        );
        y += 55.0;
    }

    bold_text("[Esc] Close  [1-9] Select", px + 8.0, y + 10.0, FONT_BODY, DIM_TEXT);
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
        bold_text(
            &format!("{}. {name} ({time_str}, {fuel_cost:.0}kg)", i + 1),
            13.0,
            y + 16.0,
            FONT_BODY,
            TEXT,
        );
        y += 30.0;
    }

    let total_str = Game::format_time(total_time);
    bold_text(
        &format!("Total: {total_str}, {total_credit_cost:.0} cr"),
        13.0,
        y + 16.0,
        FONT_BODY,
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

    // Modal handling: Escape closes modal, click outside closes modal
    if game.active_modal.is_some() {
        if input.is_key_pressed(KeyCode::Escape) {
            game.pending_trades.clear();
            game.active_modal = None;
        }
        // Click outside modal bounds closes it
        if input.is_mouse_button_pressed(MouseButton::Left) {
            let mw = modal_width();
            let mh = modal_height();
            let mx0 = (sw - mw) / 2.0;
            let my0 = (sh - mh) / 2.0;
            if mx < mx0 || mx > mx0 + mw || my < my0 || my > my0 + mh {
                game.pending_trades.clear();
                game.active_modal = None;
            }
        }
        // Keyboard shortcuts that work even with modal open
        if matches!(game.state, GameState::Docked) {
            if input.is_key_pressed(KeyCode::C) {
                game.compare_mode = !game.compare_mode;
            }
            if input.is_key_pressed(KeyCode::R) {
                game.refuel();
            }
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
        game.prev_mouse_pos = Some((mx, my));
        return;
    }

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
                // Don't process clicks on the action bar
                let bar_y = sh - 28.0 - ACTION_BAR_H;
                let click_on_bar = sy >= bar_y && matches!(game.state, GameState::Docked);
                // Don't process clicks on the right-side panel during transfer/transit
                let panel_x = sw - PANEL_W - 5.0;
                let click_on_panel = sx >= panel_x && !matches!(game.state, GameState::Docked);
                if !click_on_bar && !click_on_panel {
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
        } else if matches!(game.state, GameState::InTransit { .. }) && body.inhabited {
            game.divert_transit(idx);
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
            bold_text(&body.name, bx + size + 5.0, by + 4.0, FONT_INTRO_BODY, label_color);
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

#[allow(missing_docs)]
pub fn draw_arrowhead(x: f32, y: f32, dx: f32, dy: f32, size: f32, color: Color) {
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
        bold_text("IN TRANSIT", sx + s + 6.0, sy - s, FONT_BODY, SHIP_COLOR);
    }
}

fn modal_width() -> f32 {
    screen_width().clamp(400.0, MODAL_W)
}

fn modal_height() -> f32 {
    screen_height().clamp(300.0, MODAL_H)
}

/// Draw semi-transparent overlay and a centered modal frame.
/// Returns the (x, y) of the content area top-left corner.
fn draw_modal_frame(title: &str) -> (f32, f32, f32, f32) {
    let sw = screen_width();
    let sh = screen_height();
    let mw = modal_width();
    let mh = modal_height();
    let mx = (sw - mw) / 2.0;
    let my = (sh - mh) / 2.0;

    // Semi-transparent overlay
    draw_rectangle(0.0, 0.0, sw, sh, OVERLAY_BG);

    // Modal panel
    draw_rectangle(mx, my, mw, mh, MODAL_BG);
    draw_rectangle_lines(mx, my, mw, mh, 2.0, BORDER);

    // Title bar
    draw_rectangle(mx, my, mw, 32.0, Color::new(0.0, 0.08, 0.04, 0.95));
    draw_line(mx, my + 32.0, mx + mw, my + 32.0, 1.0, BORDER);
    bold_text(title, mx + 10.0, my + 23.0, FONT_MODAL_TITLE, BRIGHT);

    // Close indicator
    bold_text("[Esc]", mx + mw - 55.0, my + 22.0, FONT_BODY, DIM_TEXT);

    (mx, my + 38.0, mw, mh - 38.0)
}

fn draw_ui(game: &mut Game, input: &InputState) {
    let sw = screen_width();
    let sh = screen_height();

    match &game.state {
        GameState::Docked => {
            draw_action_bar(game, input);
        }
        GameState::TransferSelect { .. } => {
            let px = sw - PANEL_W - 5.0;
            draw_transfer_select_ui(game, px, sh, input);
        }
        GameState::InTransit { .. } => {
            let px = sw - PANEL_W - 5.0;
            draw_transit_ui(game, px, sh, input);
        }
    }

    // Draw modal on top of everything
    if let Some(modal) = game.active_modal.clone() {
        draw_modal(game, &modal, input);
    }
}

/// Draw the docked action bar at the bottom of the screen (above status bar).
fn draw_action_bar(game: &mut Game, input: &InputState) {
    let sw = screen_width();
    let bar_y = screen_height() - 28.0 - ACTION_BAR_H;

    draw_rectangle(0.0, bar_y, sw, ACTION_BAR_H, Color::new(0.0, 0.04, 0.08, 0.92));
    draw_line(0.0, bar_y, sw, bar_y, 1.0, BORDER);

    // Docked location info
    if let Some(body_idx) = game.docked_at {
        let name = &game.system.bodies[body_idx].name;
        bold_text(&format!("Docked: {name}"), 10.0, bar_y + 16.0, FONT_BODY, TEXT);
        if let Some(settlement) = game.system.bodies[body_idx].settlement {
            bold_text(
                &format!("({})", settlement.name()),
                10.0,
                bar_y + 34.0,
                FONT_SMALL,
                DIM_TEXT,
            );
        }
    }

    // Modal buttons
    let buttons = [
        ("Market", Modal::Market),
        ("Missions", Modal::Missions),
        ("Ship", Modal::Ship),
        ("Crew", Modal::Crew),
        ("Contracts", Modal::Contracts),
        ("Tech", Modal::Tech),
        ("News", Modal::News),
        ("Stats", Modal::Stats),
    ];

    let btn_w = 80.0_f32;
    let btn_h = 30.0_f32;
    let start_x = 200.0_f32;
    let btn_y = bar_y + (ACTION_BAR_H - btn_h) / 2.0;

    // When a modal is open and the click is inside the modal area, suppress
    // action bar button clicks to prevent overlap with modal content buttons.
    let suppress_clicks =
        game.active_modal.is_some() && input.is_mouse_button_pressed(MouseButton::Left) && {
            let (cmx, cmy) = input.mouse_position();
            let mw = modal_width();
            let mh = modal_height();
            let mx0 = (sw - mw) / 2.0;
            let my0 = (screen_height() - mh) / 2.0;
            cmx >= mx0 && cmx <= mx0 + mw && cmy >= my0 && cmy <= my0 + mh
        };

    for (i, (label, modal)) in buttons.iter().enumerate() {
        let bx = (i as f32).mul_add(btn_w + 4.0, start_x);
        let is_active = game.active_modal.as_ref() == Some(modal);
        let btn_clicked = action_bar_button(bx, btn_y, btn_w, btn_h, label, is_active, input);
        if btn_clicked && !suppress_clicks && !is_active {
            game.pending_trades.clear();
            game.active_modal = Some(modal.clone());
        }
    }
}

fn action_bar_button(
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    label: &str,
    active: bool,
    input: &InputState,
) -> bool {
    let (mx, my) = input.mouse_position();
    let hovered = mx >= x && mx <= x + w && my >= y && my <= y + h;
    let bg = if active {
        Color::new(0.0, 0.2, 0.1, 0.95)
    } else if hovered {
        Color::new(0.0, 0.12, 0.06, 0.9)
    } else {
        Color::new(0.0, 0.06, 0.03, 0.85)
    };
    let border = if active { BRIGHT } else { BORDER };
    draw_rectangle(x, y, w, h, bg);
    draw_rectangle_lines(x, y, w, h, 1.0, border);
    let tc = if active { BRIGHT } else { TEXT };
    let text_w = label.len() as f32 * 9.0;
    bold_text(label, x + (w - text_w) / 2.0, y + h - 8.0, FONT_BODY, tc);
    hovered && input.is_mouse_button_pressed(MouseButton::Left)
}

/// Dispatch modal drawing to the correct panel function.
fn draw_modal(game: &mut Game, modal: &Modal, input: &InputState) {
    match modal {
        Modal::Market => draw_market_modal(game, input),
        Modal::Missions => draw_missions_modal(game, input),
        Modal::Ship => draw_ship_modal(game, input),
        Modal::Crew => draw_crew_modal(game, input),
        Modal::Contracts => draw_contracts_modal(game, input),
        Modal::Tech => draw_tech_modal(game, input),
        Modal::News => draw_news_modal(game),
        Modal::Stats => draw_stats_modal(game, input),
        Modal::ScenarioBriefing => draw_scenario_briefing_modal(game, input),
        Modal::NewGameConfig => {} // handled separately in lib.rs
    }
}

fn draw_panel_bg(x: f32, y: f32, w: f32, h: f32, title: &str) {
    draw_rectangle(x, y, w, h, PANEL_BG);
    draw_rectangle_lines(x, y, w, h, 1.5, BORDER);
    bold_text(title, x + 8.0, y + 22.0, FONT_MENU_BTN, BRIGHT);
}

fn simple_button(x: f32, y: f32, w: f32, h: f32, label: &str, input: &InputState) -> bool {
    let (mx, my) = input.mouse_position();
    let hovered = mx >= x && mx <= x + w && my >= y && my <= y + h;
    let bg =
        if hovered { Color::new(0.0, 0.2, 0.1, 0.9) } else { Color::new(0.0, 0.08, 0.05, 0.9) };
    draw_rectangle(x, y, w, h, bg);
    draw_rectangle_lines(x, y, w, h, 1.0, BORDER);
    bold_text(label, x + 4.0, y + h - 6.0, FONT_INTRO_BODY, TEXT);
    hovered && input.is_mouse_button_pressed(MouseButton::Left)
}

// Old sidebar draw_docked_ui removed — replaced by action bar + modal system.

fn draw_market_modal(game: &mut Game, input: &InputState) {
    let Some(body_idx) = game.docked_at else {
        return;
    };
    let (mx, mut y, mw, mh) = draw_modal_frame("MARKET");
    let bottom = y + mh;

    // Top bar: fuel, cargo, refuel, compare toggle, qty selector
    let fuel_pct = game.ship.fuel / game.ship.fuel_capacity * 100.0;
    let remaining = game.ship.cargo_space_remaining();
    let capacity = game.ship.cargo_capacity;
    bold_text(
        &format!(
            "Fuel:{fuel_pct:.0}%  Space:{remaining:.0}/{capacity:.0}kg  Qty:{}",
            game.trade_amount
        ),
        mx + 8.0,
        y + 14.0,
        FONT_DATA,
        DIM_TEXT,
    );
    if simple_button(mx + mw - 150.0, y - 4.0, 60.0, 20.0, "REFUEL", input) {
        game.refuel();
    }
    if simple_button(mx + mw - 80.0, y - 4.0, 70.0, 20.0, "Compare", input) {
        game.compare_mode = !game.compare_mode;
    }
    y += 20.0;

    if game.compare_mode {
        draw_price_comparison_modal(game, mx, y, bottom);
        return;
    }

    // Column headers
    bold_text("Resource", mx + 8.0, y + 14.0, FONT_SMALL, DIM_TEXT);
    bold_text("Buy", mx + 140.0, y + 14.0, FONT_SMALL, DIM_TEXT);
    bold_text("Sell", mx + 195.0, y + 14.0, FONT_SMALL, DIM_TEXT);
    bold_text("Profit", mx + 250.0, y + 14.0, FONT_SMALL, DIM_TEXT);
    bold_text("Have", mx + 310.0, y + 14.0, FONT_SMALL, DIM_TEXT);
    y += 18.0;

    let market_entries = game.system.bodies[body_idx].market.as_ref().map(|m| m.entries.clone());
    let settlement = game.system.bodies[body_idx].settlement;

    // Reserve space for staging area at the bottom
    let staging_h = if game.pending_trades.is_empty() { 0.0 } else { 100.0 };
    let resource_bottom = bottom - staging_h - 20.0;

    if let Some(entries) = market_entries {
        for entry in &entries {
            if y > resource_bottom {
                unreachable!("14 market entries overflow");
            }
            let have = game.ship.cargo_amount(entry.resource);
            let name = entry.resource.name();
            let short_name = if name.len() > 14 { &name[..14] } else { name };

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
            let fs = FONT_DATA;
            bold_text(short_name, mx + 8.0, y + 14.0, fs, name_color);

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
            bold_text(
                &format!("{:.0}{trend_str}", entry.buy_price()),
                mx + 140.0,
                y + 14.0,
                fs,
                TEXT,
            );
            if !trend_str.is_empty() {
                let x_off = format!("{:.0}", entry.buy_price()).len() as f32 * 8.0;
                bold_text(&trend_str, mx + 140.0 + x_off, y + 14.0, fs, trend_color);
            }
            bold_text(&format!("{:.0}", entry.sell_price()), mx + 195.0, y + 14.0, fs, TEXT);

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
            bold_text(&profit_text, mx + 250.0, y + 14.0, fs, profit_color);
            bold_text(&format!("{have:.0}"), mx + 310.0, y + 14.0, fs, TEXT);

            // Stage buy/sell buttons
            let btn_x = mx + 360.0;
            if simple_button(btn_x, y - 2.0, 22.0, row_h, "B", input) {
                game.stage_buy(entry.resource, game.trade_amount);
            }
            if simple_button(btn_x + 24.0, y - 2.0, 22.0, row_h, "+", input) {
                game.stage_buy_max(entry.resource);
            }
            if simple_button(btn_x + 48.0, y - 2.0, 22.0, row_h, "S", input) {
                game.stage_sell(entry.resource, game.trade_amount);
            }
            if simple_button(btn_x + 72.0, y - 2.0, 22.0, row_h, "-", input) {
                game.stage_sell_all(entry.resource);
            }
            y += row_h;
        }
    }

    // Processing section
    let recipes = game.available_recipes();
    if !recipes.is_empty() && y < resource_bottom - 40.0 {
        y += 6.0;
        let proc_color = Color::new(0.4, 0.8, 1.0, 1.0);
        bold_text("PROCESSING", mx + 8.0, y + 14.0, FONT_DATA, proc_color);
        y += 18.0;
        for (idx, recipe) in recipes.iter().enumerate() {
            if y > resource_bottom - 20.0 {
                unreachable!("recipes overflow");
            }
            let have = game.ship.cargo_amount(recipe.input);
            let label = format!(
                "{} > {} ({:.0}:{:.0}, {:.0}cr)",
                recipe.input.name(),
                recipe.output.name(),
                recipe.input_ratio,
                1.0,
                recipe.cost_per_kg
            );
            bold_text(&label, mx + 8.0, y + 14.0, FONT_SMALL, proc_color);
            bold_text(&format!("have:{have:.0}"), mx + 400.0, y + 14.0, FONT_SMALL, TEXT);
            if simple_button(mx + 500.0, y - 2.0, 70.0, 20.0, "Process", input) {
                game.process_resource(idx);
            }
            y += 20.0;
        }
    }

    // Black market section
    if game.current_black_market.is_some() && y < resource_bottom - 40.0 {
        y += 6.0;
        let bm_color = Color::new(1.0, 0.3, 0.3, 1.0);
        bold_text("BLACK MARKET", mx + 8.0, y + 14.0, FONT_DATA, bm_color);
        y += 18.0;
        let bm_entries: Vec<_> =
            game.current_black_market.as_ref().map_or_else(Vec::new, |bm| bm.entries.clone());
        for entry in &bm_entries {
            if y > resource_bottom - 20.0 {
                break;
            }
            let have = game.contraband.amount(entry.contraband);
            let name = entry.contraband.name();
            bold_text(name, mx + 8.0, y + 14.0, FONT_SMALL, bm_color);
            bold_text(
                &format!(
                    "B:{:.0} S:{:.0} Stock:{:.0} Have:{have:.0}",
                    entry.buy_price, entry.sell_price, entry.stock
                ),
                mx + 130.0,
                y + 14.0,
                15.0,
                TEXT,
            );
            let btn_x = mx + 450.0;
            if simple_button(btn_x, y - 2.0, 22.0, 20.0, "B", input) {
                game.buy_contraband(entry.contraband);
            }
            if simple_button(btn_x + 24.0, y - 2.0, 22.0, 20.0, "S", input) {
                game.sell_contraband(entry.contraband);
            }
            y += 20.0;
        }
        if !game.contraband.is_empty() {
            bold_text(
                &format!("Carrying {:.0}kg contraband", game.contraband.total_weight()),
                mx + 8.0,
                y + 14.0,
                FONT_TINY,
                WARNING,
            );
        }
    }

    // Transaction staging area
    if !game.pending_trades.is_empty() {
        let stage_y = bottom - staging_h;
        draw_line(mx, stage_y, mx + mw, stage_y, 1.0, BORDER);
        bold_text("STAGED TRADES", mx + 8.0, stage_y + 16.0, FONT_DATA, BRIGHT);
        let total_cost = game.pending_total_cost();
        let cargo_delta = game.pending_cargo_delta();
        let cost_color = if total_cost > 0.0 { DANGER } else { BRIGHT };
        bold_text(
            &format!(
                "Cost: {total_cost:+.0} cr  Cargo: +{cargo_delta:.0} kg  ({} items)",
                game.pending_trades.len()
            ),
            mx + 140.0,
            stage_y + 16.0,
            15.0,
            cost_color,
        );

        let mut sy = stage_y + 22.0;
        for trade in &game.pending_trades {
            if sy > bottom - 30.0 {
                break;
            }
            let action = if trade.is_buy { "BUY" } else { "SELL" };
            let color = if trade.is_buy { WARNING } else { BRIGHT };
            bold_text(
                &format!(
                    "{action} {:.0}kg {} @ {:.0}",
                    trade.amount_kg,
                    trade.resource.name(),
                    trade.unit_price
                ),
                mx + 8.0,
                sy + 14.0,
                15.0,
                color,
            );
            sy += 16.0;
        }

        // Confirm / Clear buttons
        if simple_button(mx + mw - 170.0, bottom - 28.0, 80.0, 24.0, "CONFIRM", input) {
            game.confirm_pending_trades();
        }
        if simple_button(mx + mw - 80.0, bottom - 28.0, 70.0, 24.0, "CLEAR", input) {
            game.pending_trades.clear();
        }
    }
}

fn draw_price_comparison_modal(game: &Game, mx: f32, mut y: f32, bottom: f32) {
    let current = game.docked_at.unwrap_or(usize::MAX);
    let current_market = game.docked_at.and_then(|i| game.system.bodies[i].market.as_ref());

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
    let stations: Vec<usize> = candidates.iter().take(4).map(|(idx, _)| *idx).collect();

    if stations.is_empty() {
        bold_text("No other stations to compare.", mx + 8.0, y + LINE_H, FONT_SUBHEAD, DIM_TEXT);
        return;
    }

    bold_text("Resource", mx + 8.0, y + 16.0, FONT_SMALL, DIM_TEXT);
    bold_text("Here", mx + 120.0, y + 16.0, FONT_SMALL, DIM_TEXT);
    for (i, &idx) in stations.iter().enumerate() {
        let name = &game.system.bodies[idx].name;
        let short = if name.len() > 9 { &name[..9] } else { name };
        let col_x = (i as f32).mul_add(100.0, 190.0);
        bold_text(short, mx + col_x, y + 16.0, FONT_SMALL, DIM_TEXT);
    }
    y += 22.0;

    for resource in ALL_RESOURCES {
        if y > bottom - 20.0 {
            unreachable!("14 resources overflow");
        }
        let name = resource.name();
        let short_name = if name.len() > 14 { &name[..14] } else { name };
        bold_text(short_name, mx + 8.0, y + 16.0, FONT_SMALL, TEXT);
        let here_buy = current_market.and_then(|m| m.buy_price(*resource)).unwrap_or(0.0);
        bold_text(&format!("{here_buy:.1}"), mx + 120.0, y + 16.0, FONT_SMALL, TEXT);
        for (i, &idx) in stations.iter().enumerate() {
            let col_x = (i as f32).mul_add(100.0, 190.0);
            let sell = game.system.bodies[idx]
                .market
                .as_ref()
                .and_then(|m| m.sell_price(*resource))
                .unwrap_or(0.0);
            let color = if sell > here_buy + 0.1 { BRIGHT } else { TEXT };
            bold_text(&format!("{sell:.1}"), mx + col_x, y + 16.0, FONT_SMALL, color);
        }
        y += LINE_H;
    }
}

// Old draw_price_comparison removed — replaced by draw_price_comparison_modal above.

fn draw_missions_modal(game: &mut Game, input: &InputState) {
    let (mx, mut y, mw, mh) = draw_modal_frame("MISSIONS");
    let bottom = y + mh;

    // Section 1: AVAILABLE (events that can be accepted)
    bold_text("AVAILABLE", mx + 8.0, y + 16.0, FONT_SUBHEAD, BRIGHT);
    y += 22.0;

    if game.available_events.is_empty() {
        bold_text("No missions available at this station", mx + 8.0, y + 16.0, FONT_DATA, DIM_TEXT);
        y += 22.0;
    } else {
        let events: Vec<(String, Option<usize>)> = game
            .available_events
            .iter()
            .map(|e| (e.description.clone(), e.event_type.destination_body()))
            .collect();

        let mut to_accept = None;
        let mut to_highlight = None;
        for (i, (desc, dest_body)) in events.iter().enumerate() {
            if y > bottom - 160.0 {
                break;
            }
            let event_start_y = y;
            let lines = wrap_text(desc, mw - 80.0, 15.0);
            for line in &lines {
                bold_text(line, mx + 8.0, y + 16.0, FONT_DATA, TEXT);
                y += 18.0;
            }
            if let Some(body_idx) = dest_body {
                let dest_name = &game.system.bodies[*body_idx].name;
                bold_text(&format!("-> {dest_name}"), mx + 8.0, y + 16.0, FONT_SMALL, WARNING);
                y += 18.0;
            }
            if simple_button(mx + mw - 75.0, event_start_y, 60.0, 22.0, "Accept", input) {
                to_accept = Some(i);
            }
            if input.is_mouse_button_pressed(MouseButton::Left) {
                let (cmx, cmy) = input.mouse_position();
                if cmx >= mx + 8.0 && cmx <= mx + mw - 80.0 && cmy >= event_start_y && cmy <= y {
                    to_highlight = Some(i);
                }
            }
            draw_line(mx + 8.0, y + 2.0, mx + mw - 8.0, y + 2.0, 0.5, DIM_TEXT);
            y += 6.0;
        }
        if let Some(idx) = to_accept {
            game.accept_event(idx);
        } else if let Some(idx) = to_highlight {
            game.highlight_event_destination(idx);
        }
    }

    // Divider
    y += 8.0;
    draw_line(mx, y, mx + mw, y, 1.5, BORDER);
    y += 6.0;

    // Section 2: ACTIVE (accepted missions)
    bold_text("ACTIVE MISSIONS", mx + 8.0, y + 16.0, FONT_SUBHEAD, BRIGHT);
    y += 22.0;

    if game.active_missions.is_empty() {
        bold_text("No active missions", mx + 8.0, y + 16.0, FONT_DATA, DIM_TEXT);
    } else {
        let descriptions: Vec<(String, Option<usize>)> = game
            .active_missions
            .iter()
            .map(|m| (m.description.clone(), m.event_type.destination_body()))
            .collect();

        let mut to_highlight_m = None;
        for (i, (desc, dest)) in descriptions.iter().enumerate() {
            if y > bottom - 30.0 {
                break;
            }
            let start_y = y;
            let lines = wrap_text(desc, mw - 20.0, 15.0);
            for line in &lines {
                bold_text(line, mx + 8.0, y + 16.0, FONT_DATA, TEXT);
                y += 18.0;
            }
            if let Some(body_idx) = dest {
                let dest_name = &game.system.bodies[*body_idx].name;
                bold_text(&format!("-> {dest_name}"), mx + 8.0, y + 16.0, FONT_SMALL, WARNING);
                y += 18.0;
            }
            if input.is_mouse_button_pressed(MouseButton::Left) {
                let (cmx, cmy) = input.mouse_position();
                if cmx >= mx + 8.0 && cmx <= mx + mw - 8.0 && cmy >= start_y && cmy <= y {
                    to_highlight_m = Some(i);
                }
            }
            y += 6.0;
        }
        if let Some(idx) = to_highlight_m {
            game.highlight_mission_destination(idx);
        }
    }
}

fn draw_ship_modal(game: &mut Game, input: &InputState) {
    let (mx, mut y, mw, mh) = draw_modal_frame("SHIP MANAGEMENT");
    let bottom = y + mh;

    // Current ship stats
    bold_text(
        &format!("Ship: {} ({})", game.ship.name, game.ship.ship_class.name()),
        mx + 8.0,
        y + 16.0,
        FONT_TINY,
        TEXT,
    );
    let fuel_pct = game.ship.fuel / game.ship.fuel_capacity * 100.0;
    bold_text(
        &format!(
            "Fuel: {fuel_pct:.0}%  Cargo: {:.0}/{:.0}kg  Credits: {:.0}",
            game.ship.cargo_mass(),
            game.ship.cargo_capacity,
            game.ship.credits
        ),
        mx + 8.0,
        y + 34.0,
        15.0,
        DIM_TEXT,
    );
    y += 44.0;

    // Section: UPGRADES
    bold_text("UPGRADES", mx + 8.0, y + 16.0, FONT_BODY, BRIGHT);
    y += 22.0;

    for &upgrade in ALL_UPGRADES {
        if y > bottom - 200.0 {
            unreachable!("4 upgrades overflow");
        }
        let level = match upgrade {
            UpgradeType::Engine => game.ship.engine_level,
            UpgradeType::FuelTank => game.ship.fuel_tank_level,
            UpgradeType::CargoHold => game.ship.cargo_level,
            UpgradeType::Navigation => game.ship.nav_level,
        };
        bold_text(&format!("{} Lv{level}", upgrade.name()), mx + 8.0, y + 14.0, FONT_DATA, TEXT);
        if let Some(cost) = game.ship.upgrade_cost(upgrade) {
            let can_afford = game.ship.credits >= cost;
            let color = if can_afford { TEXT } else { DANGER };
            bold_text(&format!("{cost:.0} cr"), mx + 200.0, y + 14.0, FONT_SMALL, color);
            if can_afford && simple_button(mx + 300.0, y - 2.0, 60.0, 20.0, "BUY", input) {
                game.apply_upgrade(upgrade);
            }
        } else {
            bold_text("MAX", mx + 200.0, y + 14.0, FONT_SMALL, WARNING);
        }
        y += 22.0;
    }

    // Section: MODULES
    y += 6.0;
    draw_line(mx + 8.0, y, mx + mw - 8.0, y, 0.5, BORDER);
    y += 4.0;
    let free = game.ship.free_module_slots();
    let total = game.ship.ship_class.module_slots();
    bold_text(
        &format!("MODULES ({}/{total} slots)", total - free),
        mx + 8.0,
        y + 16.0,
        FONT_TINY,
        BRIGHT,
    );
    y += 22.0;

    let mut install_action: Option<(ModuleType, u32)> = None;
    for &mt in ALL_MODULE_TYPES {
        if y > bottom - 100.0 {
            unreachable!("7 modules overflow");
        }
        let current_level = game.ship.module_level(mt);
        let tech_unlocked = game.tech.module_unlocked(mt);
        let name_color = if tech_unlocked { TEXT } else { DIM_TEXT };
        let level_str =
            if current_level > 0 { format!(" Lv{current_level}") } else { String::new() };
        bold_text(&format!("{}{level_str}", mt.name()), mx + 8.0, y + 14.0, FONT_SMALL, name_color);

        if tech_unlocked {
            let next_level = current_level + 1;
            if next_level <= mt.max_level() {
                let cost = mt.cost(next_level);
                let can_afford = game.ship.credits >= cost;
                let has_slot = current_level > 0 || free > 0;
                let label = if current_level == 0 { "Install" } else { "Upgrade" };
                if can_afford && has_slot {
                    if simple_button(
                        mx + 300.0,
                        y - 2.0,
                        80.0,
                        20.0,
                        &format!("{label} {cost:.0}"),
                        input,
                    ) {
                        install_action = Some((mt, next_level));
                    }
                } else if !has_slot {
                    bold_text("no slots", mx + 300.0, y + 14.0, FONT_BODY, WARNING);
                } else {
                    bold_text(&format!("{cost:.0} cr"), mx + 300.0, y + 14.0, FONT_BODY, DANGER);
                }
            } else {
                bold_text("MAX", mx + 300.0, y + 14.0, FONT_BODY, WARNING);
            }
        } else {
            bold_text("locked", mx + 300.0, y + 14.0, FONT_BODY, DIM_TEXT);
        }
        y += 20.0;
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

    // Section: SHIP MARKET
    y += 6.0;
    draw_line(mx + 8.0, y, mx + mw - 8.0, y, 0.5, BORDER);
    y += 4.0;
    bold_text("SHIP MARKET", mx + 8.0, y + 16.0, FONT_BODY, BRIGHT);
    y += 22.0;

    let available = game.available_ships();
    if available.is_empty() {
        bold_text("No ships for sale here", mx + 8.0, y + 14.0, FONT_DATA, DIM_TEXT);
    } else {
        let resale = game.ship.resale_value();
        bold_text(
            &format!("Trade-in value: {resale:.0} cr"),
            mx + 8.0,
            y + 14.0,
            FONT_SMALL,
            DIM_TEXT,
        );
        y += 20.0;
        let mut buy_action: Option<crate::ship::ShipClass> = None;
        for &class in &available {
            if y > bottom - 30.0 {
                break;
            }
            let price = class.base_price();
            let net = price - resale;
            let can_afford = game.ship.credits >= net;
            let is_current = class == game.ship.ship_class;
            let name_color = if is_current { DIM_TEXT } else { TEXT };
            bold_text(
                &format!("{} — {}", class.name(), class.description()),
                mx + 8.0,
                y + 14.0,
                15.0,
                name_color,
            );
            if !is_current {
                let cost_color = if can_afford { TEXT } else { DANGER };
                bold_text(&format!("{net:.0} cr"), mx + 420.0, y + 14.0, FONT_SMALL, cost_color);
                if can_afford && simple_button(mx + 520.0, y - 2.0, 50.0, 20.0, "Buy", input) {
                    buy_action = Some(class);
                }
            }
            y += 22.0;
        }
        if let Some(class) = buy_action {
            game.buy_ship(class);
        }
    }
}

// Old draw_missions_panel removed — merged into draw_missions_modal above.

fn draw_stats_modal(game: &mut Game, input: &InputState) {
    let (mx, mut y, mw, mh) = draw_modal_frame("STATISTICS & GOALS");
    let bottom = y + mh;
    let stats = &game.stats;

    // Player age
    let bio = game.player_age.bio_age_years();
    let chrono = game.player_age.chrono_age_years();
    let age_color = if game.player_age.is_retired() { WARNING } else { TEXT };
    bold_text(
        &format!("Age: {bio:.1} yrs (chrono: {chrono:.1})"),
        mx + 8.0,
        y + 16.0,
        FONT_TINY,
        age_color,
    );
    y += 22.0;
    if game.player_age.is_retired() {
        bold_text("RETIRED — reputation gains reduced", mx + 8.0, y + 16.0, FONT_SMALL, WARNING);
        y += 20.0;
    }
    if game.player_age.is_dead() {
        bold_text("GAME OVER — died of old age", mx + 8.0, y + 16.0, FONT_DATA, DANGER);
        y += 24.0;
    }

    // Stats
    let stat_lines = [
        format!("Play time: {}", Game::format_time(stats.play_time)),
        format!("Bodies visited: {}", stats.bodies_visited.len()),
        format!("Trades completed: {}", stats.trades_completed),
        format!("Missions completed: {}", stats.missions_completed),
        format!("Credits earned: {:.0}", stats.credits_earned),
        format!("Fuel consumed: {:.0} kg", stats.fuel_consumed),
    ];
    for line in &stat_lines {
        bold_text(line, mx + 8.0, y + 16.0, FONT_DATA, TEXT);
        y += 20.0;
    }

    y += 10.0;
    draw_line(mx + 8.0, y, mx + mw - 8.0, y, 1.0, BORDER);
    y += 6.0;

    // Scenario-specific goals OR generic trade empire goals
    if let Some(ref progress) = game.scenario_progress {
        let scenarios = get_scenarios();
        if let Some(scen) = scenarios.iter().find(|s| s.id == progress.scenario_id) {
            bold_text(
                &format!("SCENARIO: {}", scen.title),
                mx + 8.0,
                y + 16.0,
                FONT_SUBHEAD,
                BRIGHT,
            );
            y += 22.0;
            let desc_lines = wrap_text(scen.briefing, mw - 20.0, 14.0);
            for line in &desc_lines {
                bold_text(line, mx + 8.0, y + 14.0, FONT_SMALL, TEXT);
                y += 18.0;
            }
            y += 6.0;
            bold_text("VICTORY CONDITIONS:", mx + 8.0, y + 16.0, FONT_BODY, BRIGHT);
            y += 22.0;
            draw_victory_progress(&scen.victory, game, progress, mx + 8.0, &mut y, bottom);

            if game.scenario_won {
                y += 10.0;
                bold_text(
                    "VICTORY!",
                    mx + 8.0,
                    y + 16.0,
                    FONT_MODAL_TITLE,
                    Color::new(1.0, 0.85, 0.0, 1.0),
                );
            }

            // Re-open briefing button
            y += 10.0;
            if simple_button(mx + 8.0, y, 120.0, 24.0, "View Briefing", input) {
                game.active_modal = Some(Modal::ScenarioBriefing);
            }
        }
    } else {
        bold_text("TRADE EMPIRE GOALS", mx + 8.0, y + 16.0, FONT_SUBHEAD, BRIGHT);
        y += 22.0;
        let goals = game.goals_progress();
        let labels = [
            "Visit 50 stations",
            "Earn 2,000,000 cr",
            "Complete 20 missions",
            "Fully upgrade ship",
        ];
        for (i, &(current, target)) in goals.iter().enumerate() {
            let done = current >= target;
            let color = if done { BRIGHT } else { DIM_TEXT };
            let mark = if done { "[x]" } else { "[ ]" };
            bold_text(
                &format!("{mark} {}: {current}/{target}", labels[i]),
                mx + 8.0,
                y + 16.0,
                16.0,
                color,
            );
            y += 22.0;
        }
        if game.goals_met() {
            bold_text(
                "TRADE EMPIRE ACHIEVED!",
                mx + 8.0,
                y + 16.0,
                FONT_HEADING,
                Color::new(1.0, 0.85, 0.0, 1.0),
            );
        }
    }
}

fn draw_victory_progress(
    condition: &crate::scenario::VictoryCondition,
    game: &Game,
    progress: &crate::scenario::ScenarioProgress,
    x: f32,
    y: &mut f32,
    bottom: f32,
) {
    use crate::scenario::VictoryCondition;
    let met = crate::scenario::check_victory(condition, game, progress);
    let mark = if met { "[x]" } else { "[ ]" };
    let color = if met { BRIGHT } else { TEXT };
    let desc = victory_description(condition);
    if *y < bottom - 20.0 {
        bold_text(&format!("{mark} {desc}"), x, *y + 14.0, FONT_DATA, color);
        *y += 20.0;
    }
    if let VictoryCondition::All(conditions) | VictoryCondition::Any(conditions) = condition {
        for c in conditions {
            draw_victory_progress(c, game, progress, x + 16.0, y, bottom);
        }
    }
}

fn draw_crew_modal(game: &mut Game, input: &InputState) {
    let (mx, mut y, mw, mh) = draw_modal_frame("CREW");
    let bottom = y + mh;

    let max_crew = crate::crew::Crew::max_crew(game.ship.ship_class);
    let current = game.crew.members.len() as u32;
    bold_text(
        &format!("Crew: {current}/{max_crew} | Wages/trip: {:.0} cr", game.crew.total_wages()),
        mx + 8.0,
        y + 16.0,
        FONT_TINY,
        TEXT,
    );
    y += 24.0;

    // Bonuses
    let fuel = (1.0 - game.crew.fuel_multiplier()) * 100.0;
    let trade = (1.0 - game.crew.trade_multiplier()) * 100.0;
    let aging = (1.0 - game.crew.aging_factor()) * 100.0;
    let mut bonus_parts = Vec::new();
    if fuel > 0.01 {
        bonus_parts.push(format!("Fuel -{fuel:.0}%"));
    }
    if trade > 0.01 {
        bonus_parts.push(format!("Trade +{trade:.0}%"));
    }
    if aging > 0.01 {
        bonus_parts.push(format!("Aging -{aging:.0}%"));
    }
    if !bonus_parts.is_empty() {
        bold_text(
            &format!("Bonuses: {}", bonus_parts.join("  ")),
            mx + 8.0,
            y + 14.0,
            15.0,
            DIM_TEXT,
        );
        y += 20.0;
    }

    // Current crew
    let mut dismiss_idx = None;
    for (i, member) in game.crew.members.iter().enumerate() {
        if y > bottom - 150.0 {
            unreachable!("crew overflow");
        }
        bold_text(
            &format!(
                "{} - {} L{} ({:.0} cr/trip)",
                member.name,
                member.role.name(),
                member.skill,
                member.wage
            ),
            mx + 8.0,
            y + 14.0,
            16.0,
            TEXT,
        );
        if simple_button(mx + mw - 70.0, y - 2.0, 60.0, 20.0, "Fire", input) {
            dismiss_idx = Some(i);
        }
        y += 22.0;
    }
    if let Some(idx) = dismiss_idx {
        game.dismiss_crew(idx);
    }

    y += 8.0;
    draw_line(mx + 8.0, y, mx + mw - 8.0, y, 0.5, BORDER);
    y += 6.0;
    bold_text("AVAILABLE RECRUITS", mx + 8.0, y + 16.0, FONT_BODY, BRIGHT);
    y += 22.0;

    let at_capacity = game.crew.members.len() as u32 >= max_crew;
    if at_capacity {
        bold_text("Crew at maximum capacity", mx + 8.0, y + 14.0, FONT_DATA, DIM_TEXT);
    } else if game.available_crew.is_empty() {
        bold_text("No recruits at this station", mx + 8.0, y + 14.0, FONT_DATA, DIM_TEXT);
    } else {
        let mut hire_idx = None;
        for (i, member) in game.available_crew.iter().enumerate() {
            if y > bottom - 30.0 {
                unreachable!("recruits overflow");
            }
            bold_text(
                &format!(
                    "{} - {} L{} | {:.0} cr",
                    member.name,
                    member.role.name(),
                    member.skill,
                    member.hire_cost()
                ),
                mx + 8.0,
                y + 14.0,
                16.0,
                TEXT,
            );
            if simple_button(mx + mw - 70.0, y - 2.0, 60.0, 20.0, "Hire", input) {
                hire_idx = Some(i);
            }
            y += 22.0;
        }
        if let Some(idx) = hire_idx {
            let member = game.available_crew.remove(idx);
            game.hire_crew(member);
        }
    }
}

fn draw_contracts_modal(game: &mut Game, input: &InputState) {
    let (mx, mut y, mw, mh) = draw_modal_frame("CONTRACTS");
    let bottom = y + mh;

    if game.contract_board.contracts.is_empty() {
        bold_text(
            "No contracts available at this station",
            mx + 8.0,
            y + 16.0,
            FONT_BODY,
            DIM_TEXT,
        );
        return;
    }

    let mut accept_idx = None;
    for (i, contract) in game.contract_board.contracts.iter().enumerate() {
        if y > bottom - 40.0 {
            break;
        }
        let reward = contract.contract_type.reward();
        let dest = contract.contract_type.destination();
        let dest_name = &game.system.bodies[dest].name;
        bold_text(
            &format!(
                "[{}] {}",
                contract.contract_type.label(),
                contract.contract_type.resource().name()
            ),
            mx + 8.0,
            y + 16.0,
            FONT_TINY,
            BRIGHT,
        );
        y += 22.0;
        bold_text(
            &format!(
                "{:.0} kg to {} | +{reward:.0} cr",
                contract.contract_type.amount_kg(),
                dest_name
            ),
            mx + 8.0,
            y + 14.0,
            16.0,
            TEXT,
        );
        if let Some(deadline) = contract.contract_type.deadline() {
            let days_left = (deadline - game.time) / 86_400.0;
            let color = if days_left < 10.0 { WARNING } else { DIM_TEXT };
            bold_text(
                &format!("Deadline: {days_left:.0} days"),
                mx + 300.0,
                y + 14.0,
                FONT_SMALL,
                color,
            );
        }
        if simple_button(mx + mw - 80.0, y - 4.0, 70.0, 22.0, "Accept", input) {
            accept_idx = Some(i);
        }
        y += 26.0;
    }
    if let Some(idx) = accept_idx {
        game.accept_contract(idx);
    }
}

// Old draw_reputation_panel removed — reputation/anomalies/insurance folded into stats modal.

fn draw_tech_modal(game: &mut Game, input: &InputState) {
    let (mx, mut y, mw, mh) = draw_modal_frame("TECH TREE");
    let bottom = y + mh;

    let settlement = game.docked_at.and_then(|idx| game.system.bodies[idx].settlement);
    let mut research_action: Option<Tech> = None;

    for &tech in ALL_TECHS {
        if y > bottom - 40.0 {
            unreachable!("16 techs overflow");
        }
        let researched = game.tech.has(tech);
        let can_research = !researched && game.tech.can_research(tech);
        let at_lab = settlement.is_some_and(|s| crate::tech::TechState::can_research_at(tech, s));

        let name_color = if researched { DIM_TEXT } else { TEXT };
        let mark = if researched { "[x]" } else { "[ ]" };
        bold_text(&format!("{mark} {}", tech.name()), mx + 8.0, y + 14.0, FONT_DATA, name_color);
        bold_text(tech.description(), mx + 250.0, y + 14.0, FONT_BODY, DIM_TEXT);

        if !researched {
            let cost = tech.research_cost();
            let can_afford = game.ship.credits >= cost;
            if can_research && at_lab && can_afford {
                if simple_button(
                    mx + mw - 100.0,
                    y - 2.0,
                    90.0,
                    20.0,
                    &format!("{cost:.0} cr"),
                    input,
                ) {
                    research_action = Some(tech);
                }
            } else if can_research && !at_lab {
                bold_text(
                    &format!("{cost:.0} cr (wrong station)"),
                    mx + mw - 180.0,
                    y + 14.0,
                    14.0,
                    WARNING,
                );
            } else if can_research {
                bold_text(&format!("{cost:.0} cr"), mx + mw - 100.0, y + 14.0, FONT_BODY, DANGER);
            } else {
                bold_text("prereqs needed", mx + mw - 120.0, y + 14.0, FONT_BODY, DIM_TEXT);
            }
        }
        y += 22.0;
    }
    if let Some(tech) = research_action {
        game.research_tech(tech);
    }
}

// Old draw_ships_panel removed — merged into draw_ship_modal.

// Old draw_modules_panel removed — merged into draw_ship_modal.

fn draw_news_modal(game: &Game) {
    let (mx, mut y, mw, mh) = draw_modal_frame("NEWS BROADCASTS");
    let bottom = y + mh;

    if game.news_feed.is_empty() {
        bold_text("No news broadcasts received", mx + 8.0, y + 16.0, FONT_BODY, DIM_TEXT);
        return;
    }

    for item in game.news_feed.iter().rev().take(15) {
        if y > bottom - 40.0 {
            break;
        }
        bold_text(&item.headline, mx + 8.0, y + 16.0, FONT_BODY, BRIGHT);
        y += 22.0;
        let lines = wrap_text(&item.body, mw - 20.0, 14.0);
        for line in &lines {
            if y > bottom - 20.0 {
                break;
            }
            bold_text(line, mx + 8.0, y + 14.0, FONT_SMALL, DIM_TEXT);
            y += 16.0;
        }
        y += 10.0;
    }
}

fn draw_scenario_briefing_modal(game: &mut Game, input: &InputState) {
    let (mx, mut y, mw, mh) = draw_modal_frame("SCENARIO BRIEFING");
    let bottom = y + mh;

    if let Some(ref progress) = game.scenario_progress {
        let scenarios = get_scenarios();
        if let Some(scen) = scenarios.iter().find(|s| s.id == progress.scenario_id) {
            bold_text(
                &format!("#{}: {}", scen.id, scen.title),
                mx + 8.0,
                y + 18.0,
                FONT_MODAL_TITLE,
                BRIGHT,
            );
            y += 30.0;
            bold_text(
                &format!(
                    "Tier {} | {} | {}",
                    (scen.id - 1) / 10 + 1,
                    scen.play_time.label(),
                    scen.starting.ship_class.name()
                ),
                mx + 8.0,
                y + 14.0,
                16.0,
                DIM_TEXT,
            );
            y += 24.0;

            let desc_lines = wrap_text(scen.briefing, mw - 20.0, 16.0);
            for line in &desc_lines {
                bold_text(line, mx + 8.0, y + 16.0, FONT_BODY, TEXT);
                y += 22.0;
            }

            y += 16.0;
            bold_text("VICTORY CONDITIONS:", mx + 8.0, y + 16.0, FONT_SUBHEAD, BRIGHT);
            y += 24.0;
            draw_victory_progress(&scen.victory, game, progress, mx + 8.0, &mut y, bottom);

            if game.scenario_won {
                y += 16.0;
                bold_text(
                    "VICTORY ACHIEVED!",
                    mx + 8.0,
                    y + 20.0,
                    FONT_MENU_BTN,
                    Color::new(1.0, 0.85, 0.0, 1.0),
                );
            }
        }
    } else {
        bold_text("No scenario active", mx + 8.0, y + 16.0, FONT_BODY, DIM_TEXT);
    }

    if simple_button(mx + mw - 80.0, bottom - 30.0, 70.0, 24.0, "OK", input) {
        game.active_modal = None;
    }
}

/// Draw the new game configuration screen.
pub fn draw_new_game_config(
    settings: &mut NewGameSettings,
    input: &InputState,
) -> NewGameConfigResult {
    let sw = screen_width();
    let _sh = screen_height();
    clear_background(BG);

    bold_text("NEW GAME", sw / 2.0 - 70.0, 60.0, FONT_SCREEN_TITLE, BRIGHT);

    // Back button
    if menu_button(20.0, 20.0, 100.0, 36.0, "BACK", true, input) {
        return NewGameConfigResult::Back;
    }

    let cx = sw / 2.0;
    let mut y = 120.0;

    // System size
    bold_text("System Size:", cx - 200.0, y + 18.0, FONT_HEADING, TEXT);
    let sizes = [
        (SystemSize::Small, "Small"),
        (SystemSize::Medium, "Medium"),
        (SystemSize::Large, "Large (Recommended)"),
        (SystemSize::Huge, "Huge"),
    ];
    let mut bx = cx - 10.0;
    for (size, label) in &sizes {
        let active = settings.system_size == *size;
        if action_bar_button(bx, y, 120.0, 28.0, label, active, input) {
            settings.system_size = *size;
        }
        bx += 124.0;
    }
    y += 50.0;

    // Starting credits
    bold_text("Starting Credits:", cx - 200.0, y + 18.0, FONT_HEADING, TEXT);
    let credit_opts = [5_000.0, 10_000.0, 25_000.0, 50_000.0];
    let credit_labels = ["5,000", "10,000", "25,000", "50,000"];
    bx = cx - 10.0;
    for (credits, label) in credit_opts.iter().zip(credit_labels.iter()) {
        let active = (settings.starting_credits - credits).abs() < 1.0;
        if action_bar_button(bx, y, 80.0, 28.0, label, active, input) {
            settings.starting_credits = *credits;
        }
        bx += 84.0;
    }
    y += 50.0;

    // Tech toggle
    bold_text("All Tech Unlocked:", cx - 200.0, y + 18.0, FONT_HEADING, TEXT);
    let tech_label = if settings.all_tech { "YES" } else { "NO" };
    if action_bar_button(cx - 10.0, y, 80.0, 28.0, tech_label, settings.all_tech, input) {
        settings.all_tech = !settings.all_tech;
    }
    y += 50.0;

    // Seed
    bold_text("Seed (blank = random):", cx - 200.0, y + 18.0, FONT_HEADING, TEXT);
    draw_rectangle(cx - 10.0, y, 200.0, 28.0, Color::new(0.0, 0.06, 0.03, 0.9));
    draw_rectangle_lines(cx - 10.0, y, 200.0, 28.0, 1.0, BORDER);
    bold_text(&settings.seed_text, cx - 4.0, y + 20.0, FONT_DATA, TEXT);
    y += 70.0;

    // START button
    if menu_button(cx - 130.0, y, MENU_BTN_W, MENU_BTN_H, "START GAME", true, input) {
        let seed = settings.seed_text.parse::<u64>().ok();
        let config = SandboxConfig {
            system_size: settings.system_size,
            starting: StartingConditions {
                credits: settings.starting_credits,
                ..StartingConditions::default()
            },
            all_tech_unlocked: settings.all_tech,
            seed,
        };
        return NewGameConfigResult::Start(config);
    }

    NewGameConfigResult::None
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
        _ => unreachable!("draw_transfer_select_ui called outside TransferSelect"),
    };

    let dest_name = game.system.bodies[to].name.clone();
    let settlement = game.system.bodies[to].settlement;
    let distance_au = game.docked_at.map(|d| {
        let from = game.system.body_position(d, game.time);
        let to_pos = game.system.body_position(to, game.time);
        from.distance(to_pos) / AU
    });

    let mut y = 5.0;
    let panel_h = sh.min(500.0);
    draw_panel_bg(px, y, PANEL_W, panel_h, &format!("TRANSFER TO: {dest_name}"));
    y += 30.0;

    // Station info header
    if let Some(s) = settlement {
        bold_text(&format!("Type: {}", s.name()), px + 8.0, y + 14.0, FONT_BODY, TEXT);
        y += 20.0;
        let produces: Vec<&str> = s.produces().iter().map(|r| r.name()).collect();
        let consumes: Vec<&str> = s.consumes().iter().map(|r| r.name()).collect();
        if !produces.is_empty() {
            bold_text(
                &format!("Produces: {}", produces.join(", ")),
                px + 8.0,
                y + 14.0,
                FONT_SMALL,
                BRIGHT,
            );
            y += 18.0;
        }
        if !consumes.is_empty() {
            bold_text(
                &format!("Needs: {}", consumes.join(", ")),
                px + 8.0,
                y + 14.0,
                FONT_SMALL,
                WARNING,
            );
            y += 18.0;
        }
    }
    if let Some(dist) = distance_au {
        bold_text(&format!("Distance: {dist:.2} AU"), px + 8.0, y + 14.0, FONT_SMALL, DIM_TEXT);
        y += 18.0;
    }
    draw_line(px + 8.0, y + 4.0, px + PANEL_W - 8.0, y + 4.0, 0.5, BORDER);
    y += 10.0;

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
        bold_text(
            &format!("{marker} {label}{wait_str}"),
            px + 8.0,
            y + 18.0,
            FONT_INTRO_BODY,
            color,
        );
        bold_text(
            &format!(
                "  dv: {}  time: {}",
                Game::format_delta_v(*dv),
                Game::format_time(*travel_time),
            ),
            px + 8.0,
            y + 36.0,
            FONT_BODY,
            if *affordable { DIM_TEXT } else { DANGER },
        );
        let fuel_color = if *affordable { BRIGHT } else { DANGER };
        let fuel_cost_cr = fuel_req * 0.5;
        bold_text(
            &format!("  Fuel: {fuel_req:.0} / {:.0} kg ({fuel_cost_cr:.0} cr)", game.ship.fuel),
            px + 8.0,
            y + 52.0,
            FONT_BODY,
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
        bold_text(
            &format!("Need {gap:.0} more kg fuel ({refuel_cost:.0} cr to refuel)"),
            px + 8.0,
            y + 20.0,
            FONT_HEADING,
            DANGER,
        );
    }

    y += 36.0;
    if simple_button(px + 8.0, y, PANEL_W - 16.0, 30.0, "CANCEL [Esc]", input) {
        game.cancel_transfer();
    }
}

fn draw_transit_ui(game: &Game, px: f32, _sh: f32, _input: &InputState) {
    let (to, elapsed, total_time) = match &game.state {
        GameState::InTransit { to, ref transfer, elapsed, .. } => {
            (*to, *elapsed, transfer.travel_time)
        }
        _ => unreachable!("draw_transit_ui called outside InTransit"),
    };

    let dest_name = game.system.bodies[to].name.clone();
    let progress = (elapsed / total_time).clamp(0.0, 1.0);
    let remaining = total_time - elapsed;

    let mut y = 5.0;
    draw_panel_bg(px, y, PANEL_W, 240.0, &format!("EN ROUTE: {dest_name}"));
    y += 34.0;

    // Progress bar
    draw_rectangle(px + 8.0, y, PANEL_W - 16.0, 22.0, Color::new(0.0, 0.1, 0.05, 1.0));
    draw_rectangle(px + 8.0, y, (PANEL_W - 16.0) * progress as f32, 22.0, BRIGHT);
    bold_text(
        &format!("{:.0}%", progress * 100.0),
        px + PANEL_W / 2.0 - 15.0,
        y + 18.0,
        FONT_SUBHEAD,
        if progress > 0.4 { BG } else { TEXT },
    );
    y += 26.0;

    bold_text(
        &format!("ETA: {}", Game::format_time(remaining)),
        px + 8.0,
        y + 14.0,
        FONT_HEADING,
        TEXT,
    );
    y += LINE_H;
    bold_text(
        &format!("Time warp: {:.0}x  [+/-]", game.time_warp),
        px + 8.0,
        y + 14.0,
        FONT_HEADING,
        TEXT,
    );
    y += LINE_H;
    bold_text(
        &format!("Fuel: {:.0}/{:.0} kg", game.ship.fuel, game.ship.fuel_capacity),
        px + 8.0,
        y + 14.0,
        FONT_HEADING,
        TEXT,
    );
    y += LINE_H;

    // Player age during transit
    let bio = game.player_age.bio_age_years();
    let cryo = game.ship.cryo_factor();
    let aging_str =
        if cryo < 0.99 { format!(" (cryo: {:.0}% rate)", cryo * 100.0) } else { String::new() };
    bold_text(&format!("Age: {bio:.1}{aging_str}"), px + 8.0, y + 14.0, FONT_DATA, DIM_TEXT);
    y += LINE_H;

    // Hint: click a body on the map to divert mid-transit
    bold_text("Click a body to change course (+20% dv)", px + 8.0, y + 14.0, FONT_DATA, DIM_TEXT);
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
        bold_text(&n.message, 10.0, y, FONT_MENU_BTN, color);
        y -= 34.0;
    }
}

fn draw_hud(game: &Game) {
    let sw = screen_width();

    // Top-left: game time
    bold_text(
        &format!("Time: {}", Game::format_time(game.time)),
        10.0,
        28.0,
        FONT_HEADING,
        DIM_TEXT,
    );
    if game.paused {
        bold_text("PAUSED", 10.0, 52.0, FONT_HEADING, WARNING);
    } else {
        bold_text(&format!("Warp: {:.0}x", game.time_warp), 10.0, 52.0, FONT_HEADING, DIM_TEXT);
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
    bold_text(&status, 10.0, bar_y + 20.0, FONT_INTRO_BODY, TEXT);

    // Fuel gauge bar
    let gauge_x = sw - PANEL_W - 120.0;
    let gauge_w = 100.0;
    let gauge_h = 8.0;
    let gauge_y = bar_y + 10.0;
    let fuel_frac = (game.ship.fuel / game.ship.fuel_capacity) as f32;
    let fuel_color = if fuel_frac > 0.3 { BRIGHT } else { WARNING };
    draw_rectangle(gauge_x, gauge_y, gauge_w, gauge_h, Color::new(0.15, 0.15, 0.15, 0.8));
    draw_rectangle(gauge_x, gauge_y, gauge_w * fuel_frac, gauge_h, fuel_color);
    bold_text("FUEL", gauge_x - 45.0, gauge_y + 8.0, FONT_SMALL, DIM_TEXT);

    // Controls help (top right, above panel)
    let help_x = sw - PANEL_W - 280.0;
    bold_text("[Space] Pause  [+/-] Time warp", help_x, 28.0, FONT_BODY, DIM_TEXT);
    bold_text("[WASD] Pan  [Scroll] Zoom  [Tab] Panels", help_x, 48.0, FONT_BODY, DIM_TEXT);
    bold_text(
        "[R] Refuel  [O] Options  [1-4] Trade  [Esc] Menu",
        help_x,
        68.0,
        FONT_BODY,
        DIM_TEXT,
    );
}

fn draw_arrival_summary(game: &Game) {
    if game.arrival_timer <= 0.0 {
        return;
    }
    let Some(body_idx) = game.docked_at else {
        return;
    };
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

    bold_text(
        &body.name,
        cx - bw / 2.0 + 12.0,
        cy - bh / 2.0 + 24.0,
        FONT_HEADING,
        Color::new(1.0, 1.0, 1.0, alpha),
    );

    if let Some(settlement) = &body.settlement {
        bold_text(
            &format!("{settlement:?}"),
            cx - bw / 2.0 + 12.0,
            cy - bh / 2.0 + 48.0,
            FONT_DATA,
            Color::new(0.7, 0.7, 0.7, alpha),
        );
    }

    let events_count = game.available_events.len();
    if events_count > 0 {
        bold_text(
            &format!("{events_count} events available"),
            cx - bw / 2.0 + 12.0,
            cy - bh / 2.0 + 72.0,
            FONT_TINY,
            Color::new(0.5, 0.8, 0.5, alpha),
        );
    }
}

#[allow(missing_docs)]
pub fn wrap_text(text: &str, max_width: f32, font_size: f32) -> Vec<String> {
    let char_width = font_size * 0.58;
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
