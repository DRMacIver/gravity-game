use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

use macroquad::prelude::*;
use macroquad::text::{draw_text_ex, TextParams};

use crate::economy::{best_sell_elsewhere, ALL_RESOURCES};
use crate::game::{Game, GameConfig, GameState, Modal, NewGameSettings};
use crate::input_state::InputState;
use crate::orbit::AU;
use crate::transfer::BurnMarker;
use crate::world::BodyType;

/// Bundled monospace font with full Unicode support.
static GAME_FONT: OnceLock<Font> = OnceLock::new();

/// Initialize the game font. Must be called once before any rendering.
///
/// # Panics
///
/// Panics if the bundled font data is corrupt.
pub fn init_font() {
    let font_bytes = include_bytes!("../assets/font.ttf");
    let font = load_ttf_font_from_bytes(font_bytes).expect("failed to load bundled font");
    GAME_FONT.set(font).ok();
}

fn game_font() -> Option<&'static Font> {
    GAME_FONT.get()
}

static COLLECT_TEXT_RECTS: AtomicBool = AtomicBool::new(false);
static TEXT_RECTS: Mutex<Vec<(f32, f32, f32, f32)>> = Mutex::new(Vec::new());

/// Enable or disable text bounding-box collection for overlap detection.
///
/// # Panics
///
/// Panics if the internal mutex is poisoned.
pub fn set_collect_text_rects(enabled: bool) {
    COLLECT_TEXT_RECTS.store(enabled, Ordering::Relaxed);
    if enabled {
        TEXT_RECTS.lock().unwrap().clear();
    }
}

/// Drain all collected text bounding boxes as `(x, y, width, height)`.
///
/// # Panics
///
/// Panics if the internal mutex is poisoned.
pub fn drain_text_rects() -> Vec<(f32, f32, f32, f32)> {
    let mut rects = TEXT_RECTS.lock().unwrap();
    std::mem::take(&mut *rects)
}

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
const BURN_COLOR: Color = Color::new(1.0, 0.4, 0.1, 0.9);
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
    /// Open scenario list.
    Scenarios,
    /// Quit the game.
    Quit,
    /// No selection this frame.
    None,
}

/// Result from the scenario list screen.
pub enum ScenarioListResult {
    /// Launch scenario at given index.
    Launch(usize),
    /// Go back to main menu.
    Back,
    /// No action this frame.
    None,
}

/// Result from the new game config screen.
pub enum NewGameConfigResult {
    /// Start the game with the given config.
    Start(GameConfig),
    /// Go back to main menu.
    Back,
    /// No action this frame.
    None,
}

/// Result of processing a single game frame.
pub enum FrameResult {
    /// Keep running.
    Continue,
    /// Return to main menu.
    BackToMenu,
}

/// Measure the rendered width of `text` at `font_size` using the game font.
pub fn text_width(text: &str, font_size: f32) -> f32 {
    measure_text(text, game_font(), font_size as u16, 1.0).width
}

fn bold_text(text: &str, x: f32, y: f32, font_size: f32, color: Color) {
    if COLLECT_TEXT_RECTS.load(Ordering::Relaxed) && !text.is_empty() {
        let dims = measure_text(text, game_font(), font_size as u16, 1.0);
        TEXT_RECTS.lock().unwrap().push((x, y - dims.offset_y, dims.width, dims.height));
    }
    let params = TextParams {
        font: game_font(),
        font_size: font_size as u16,
        font_scale: 1.0,
        font_scale_aspect: 1.0,
        rotation: 0.0,
        color,
    };
    draw_text_ex(text, x, y, params.clone());
    draw_text_ex(text, x + 0.75, y, params);
}

/// Draw the main menu screen and return the user's choice.
#[allow(clippy::useless_let_if_seq)]
pub fn draw_main_menu(input: &InputState) -> MenuChoice {
    let sw = screen_width();
    let sh = screen_height();
    let cx = sw / 2.0;
    let cy = sh / 2.0;

    // Title
    bold_text(
        "GRAVITY",
        cx - text_width("GRAVITY", FONT_TITLE) / 2.0,
        cy - 100.0,
        FONT_TITLE,
        BRIGHT,
    );
    let subtitle = "A Space Trading Game";
    bold_text(
        subtitle,
        cx - text_width(subtitle, FONT_HEADING) / 2.0,
        cy - 65.0,
        FONT_HEADING,
        DIM_TEXT,
    );

    // Version
    let ver = format!("v{}", crate::VERSION);
    bold_text(&ver, sw - text_width(&ver, FONT_BODY) - 10.0, sh - 10.0, FONT_BODY, DIM_TEXT);

    let btn_x = cx - MENU_BTN_W / 2.0;
    let mut btn_y = cy - 20.0;

    let mut choice = MenuChoice::None;

    if menu_button(btn_x, btn_y, MENU_BTN_W, MENU_BTN_H, "NEW GAME", true, input) {
        choice = MenuChoice::NewGame;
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
    let text_w = text_width(label, FONT_MENU_BTN);
    bold_text(label, x + (w - text_w) / 2.0, y + h / 2.0 + 8.0, FONT_MENU_BTN, text_color);

    hovered && input.is_mouse_button_pressed(MouseButton::Left)
}

/// Handle suggestion panel input. Returns `true` if Escape was consumed
/// (so it should not also trigger `BackToMenu`).
fn handle_suggestions_input(game: &mut Game, input: &InputState) -> bool {
    if !game.show_suggestions || game.suggested_transfers.is_empty() {
        return false;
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
            return false;
        }
    }

    // Escape hides suggestions
    if input.is_key_pressed(KeyCode::Escape) {
        game.show_suggestions = false;
        game.suggested_transfers.clear();
        return true;
    }
    false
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
        draw_trajectory(sug.option.trajectory.waypoints(), game, color);
        draw_burn_markers(&sug.option.burns, game);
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
        let pos = game.orrery.body_position(i);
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

    // Determine transit origin/destination indices for orbit highlighting
    let (transit_from, transit_dest) = match &game.state {
        GameState::TransferSelect { to, .. } => (game.docked_at, Some(*to)),
        GameState::InTransit { from, to, .. } => (Some(*from), Some(*to)),
        GameState::Docked => (None, None),
    };

    // Draw orbits
    for (i, body) in game.system.bodies.iter().enumerate() {
        if let (Some(orbit), Some(parent_idx)) = (&body.orbit, body.parent) {
            let parent_pos = game.orrery.body_position(parent_idx);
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
        let pos = game.orrery.body_position(i);
        let (bx, by) = game.camera.world_to_screen(pos, sw, sh);

        // Cull off-screen
        if bx < -50.0 || bx > sw + 50.0 || by < -50.0 || by > sh + 50.0 {
            continue;
        }

        let min_size = match body.body_type {
            BodyType::Star => 8.0,
            BodyType::GasGiant => 10.0,
            BodyType::IceGiant => 7.0,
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

        // Gas giant rings
        if body.body_type == BodyType::GasGiant {
            let ring_color = Color::new(color.r, color.g, color.b, 0.5);
            draw_ellipse_lines(bx, by, size * 2.5, size * 0.7, 15.0, 1.0, ring_color);
        }

        // Ice giant atmospheric haze
        if body.body_type == BodyType::IceGiant {
            draw_circle(bx, by, size * 1.4, Color::new(0.3, 0.6, 0.9, 0.2));
        }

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
                draw_trajectory(options[*selected].trajectory.waypoints(), game, TRAJECTORY);
                draw_burn_markers(&options[*selected].burns, game);
            }
        }
        GameState::InTransit { ref transfer, .. } => {
            draw_trajectory(transfer.trajectory.waypoints(), game, TRAJECTORY);
            draw_burn_markers(&transfer.burns, game);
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
            draw_trajectory(hop.transfer.trajectory.waypoints(), game, route_color);
            draw_burn_markers(&hop.transfer.burns, game);
            // Draw marker at intermediate stop
            let stop_pos = game.orrery.body_position(hop.body_idx);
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

fn draw_burn_markers(burns: &[BurnMarker], game: &Game) {
    let sw = screen_width();
    let sh = screen_height();
    for burn in burns {
        let (bx, by) = game.camera.world_to_screen(burn.position, sw, sh);
        draw_circle_lines(bx, by, 6.0, 2.0, BURN_COLOR);
        let dv_mag = burn.dv_vector.length();
        if dv_mag < 1.0 {
            continue;
        }
        let dir = burn.dv_vector / dv_mag;
        let arrow_len = (dv_mag.ln().max(1.0) * 3.0).clamp(15.0, 30.0) as f32;
        let dx = dir.x as f32 * arrow_len;
        let dy = -(dir.y as f32) * arrow_len; // screen Y is inverted
        draw_line(bx, by, bx + dx, by + dy, 2.0, BURN_COLOR);
        draw_arrowhead(bx + dx * 0.5, by + dy * 0.5, dx, dy, 8.0, BURN_COLOR);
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

const EQUIP_COLOR: Color = Color::new(0.4, 0.7, 1.0, 0.35);
const EQUIP_GRID_NX: usize = 80;
const EQUIP_GRID_NY: usize = 60;
const EQUIP_NUM_LEVELS: usize = 12;

const EQUIP_DASH: f32 = 6.0;
const EQUIP_GAP: f32 = 4.0;

fn draw_dashed_segment(x0: f32, y0: f32, x1: f32, y1: f32, color: Color) {
    let dx = x1 - x0;
    let dy = y1 - y0;
    let total = dx.hypot(dy);
    if total < 0.5 {
        return;
    }
    let ux = dx / total;
    let uy = dy / total;
    let cycle = EQUIP_DASH + EQUIP_GAP;
    let steps = (total / cycle).ceil() as u32;
    for i in 0..steps {
        let d = f32::from(i as u16) * cycle;
        let seg_end = (d + EQUIP_DASH).min(total);
        draw_line(
            ux.mul_add(d, x0),
            uy.mul_add(d, y0),
            ux.mul_add(seg_end, x0),
            uy.mul_add(seg_end, y0),
            1.0,
            color,
        );
    }
}

fn draw_equipotential_lines(game: &Game) {
    let sw = screen_width();
    let sh = screen_height();

    // Convert screen corners to world coordinates
    let viewport_min = glam::DVec2::new(
        (f64::from(-sw / 2.0)).mul_add(game.camera.zoom, game.camera.center.x),
        (f64::from(-sh / 2.0)).mul_add(game.camera.zoom, game.camera.center.y),
    );
    let viewport_max = glam::DVec2::new(
        (f64::from(sw / 2.0)).mul_add(game.camera.zoom, game.camera.center.x),
        (f64::from(sh / 2.0)).mul_add(game.camera.zoom, game.camera.center.y),
    );

    let orrery = &game.orrery;
    let ship_phi = orrery.potential_at(game.ship_position());

    // Sample potential at viewport corners + center
    let corners = [
        viewport_min,
        glam::DVec2::new(viewport_max.x, viewport_min.y),
        viewport_max,
        glam::DVec2::new(viewport_min.x, viewport_max.y),
        (viewport_min + viewport_max) * 0.5,
    ];
    let phi_samples: Vec<f64> = corners.iter().map(|&c| orrery.potential_at(c)).collect();

    let levels = crate::contour::equipotential_levels(ship_phi, &phi_samples, EQUIP_NUM_LEVELS);

    let contours = crate::contour::compute_contours(
        &|pos| orrery.potential_at(pos),
        viewport_min,
        viewport_max,
        &levels,
        EQUIP_GRID_NX,
        EQUIP_GRID_NY,
    );

    for (_level, segments) in &contours {
        for seg in segments {
            let (x0, y0) = game.camera.world_to_screen(seg.start, sw, sh);
            let (x1, y1) = game.camera.world_to_screen(seg.end, sw, sh);
            draw_dashed_segment(x0, y0, x1, y1, EQUIP_COLOR);
        }
    }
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
    bold_text(
        "[Esc]",
        mx + mw - text_width("[Esc]", FONT_BODY) - 8.0,
        my + 22.0,
        FONT_BODY,
        DIM_TEXT,
    );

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
    let buttons = [("Market", Modal::Market), ("Ship", Modal::Ship), ("Stats", Modal::Stats)];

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
    let text_w = text_width(label, FONT_BODY);
    bold_text(label, x + (w - text_w) / 2.0, y + h - 8.0, FONT_BODY, tc);
    hovered && input.is_mouse_button_pressed(MouseButton::Left)
}

/// Dispatch modal drawing to the correct panel function.
fn draw_modal(game: &mut Game, modal: &Modal, input: &InputState) {
    match modal {
        Modal::Market => draw_market_modal(game, input),
        Modal::Ship => draw_ship_modal(game),
        Modal::Stats => draw_stats_modal(game),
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
    let font_size = (h - 4.0).min(FONT_BODY);
    let tw = text_width(label, font_size);
    bold_text(label, x + (w - tw) / 2.0, h.mul_add(0.72, y), font_size, TEXT);
    hovered && input.is_mouse_button_pressed(MouseButton::Left)
}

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
                let price_str = format!("{:.0}", entry.buy_price());
                let x_off = text_width(&price_str, fs);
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
            bold_text(&format!("have:{have:.0}"), mx + mw - 180.0, y + 14.0, FONT_SMALL, TEXT);
            if simple_button(mx + mw - 78.0, y - 2.0, 70.0, 20.0, "Process", input) {
                game.process_resource(idx);
            }
            y += 20.0;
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

fn draw_ship_modal(game: &Game) {
    let (mx, mut y, _mw, _mh) = draw_modal_frame("SHIP");

    // Current ship stats
    bold_text(&format!("Ship: {}", game.ship.name), mx + 8.0, y + 16.0, FONT_TINY, TEXT);
    y += 24.0;

    let fuel_pct = game.ship.fuel / game.ship.fuel_capacity * 100.0;
    bold_text(
        &format!("Fuel: {:.0}/{:.0} kg ({fuel_pct:.0}%)", game.ship.fuel, game.ship.fuel_capacity),
        mx + 8.0,
        y + 16.0,
        FONT_DATA,
        TEXT,
    );
    y += 22.0;

    bold_text(
        &format!("Cargo: {:.0}/{:.0} kg", game.ship.cargo_mass(), game.ship.cargo_capacity),
        mx + 8.0,
        y + 16.0,
        FONT_DATA,
        TEXT,
    );
    y += 22.0;

    bold_text(&format!("Credits: {:.0}", game.ship.credits), mx + 8.0, y + 16.0, FONT_DATA, TEXT);
    y += 22.0;

    bold_text(
        &format!("Exhaust Velocity: {:.0} m/s", game.ship.exhaust_velocity),
        mx + 8.0,
        y + 16.0,
        FONT_DATA,
        TEXT,
    );
}

fn draw_stats_modal(game: &Game) {
    let (mx, mut y, _mw, _mh) = draw_modal_frame("STATISTICS");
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
        format!("Credits earned: {:.0}", stats.credits_earned),
        format!("Fuel consumed: {:.0} kg", stats.fuel_consumed),
    ];
    for line in &stat_lines {
        bold_text(line, mx + 8.0, y + 16.0, FONT_DATA, TEXT);
        y += 20.0;
    }
}

/// Draw the new game configuration screen.
/// Field indices for the config screen text fields.
const FIELD_SEED: usize = 0;
const FIELD_SYSTEM_SCALE: usize = 1;
const FIELD_INHABITED_DENSITY: usize = 2;
const FIELD_OUTER_EXTENT: usize = 3;
const FIELD_INNER_MIN: usize = 4;
const FIELD_INNER_MAX: usize = 5;
const FIELD_ASTEROID_MIN: usize = 6;
const FIELD_ASTEROID_MAX: usize = 7;
const FIELD_GAS_MIN: usize = 8;
const FIELD_GAS_MAX: usize = 9;
const FIELD_ICE_MIN: usize = 10;
const FIELD_ICE_MAX: usize = 11;
const FIELD_OUTER_MIN: usize = 12;
const FIELD_OUTER_MAX: usize = 13;
const FIELD_CREDITS: usize = 14;
const FIELD_FUEL_FRAC: usize = 15;
const FIELD_ENGINE_LVL: usize = 16;
const FIELD_FUEL_LVL: usize = 17;
const FIELD_CARGO_LVL: usize = 18;
const FIELD_NAV_LVL: usize = 19;
const FIELD_SUPPLY_MULT: usize = 20;
const FIELD_PRICE_VOL: usize = 21;
const FIELD_COUNT: usize = 22;

fn config_field_text(settings: &NewGameSettings, field: usize) -> String {
    let c = &settings.config;
    match field {
        FIELD_SEED => settings.seed_text.clone(),
        FIELD_SYSTEM_SCALE => format!("{:.2}", c.world.system_scale),
        FIELD_INHABITED_DENSITY => format!("{:.2}", c.world.inhabited_density),
        FIELD_OUTER_EXTENT => format!("{:.0}", c.world.outer_extent_au),
        FIELD_INNER_MIN => c.world.inner_planets.0.to_string(),
        FIELD_INNER_MAX => c.world.inner_planets.1.to_string(),
        FIELD_ASTEROID_MIN => c.world.asteroid_belt_size.0.to_string(),
        FIELD_ASTEROID_MAX => c.world.asteroid_belt_size.1.to_string(),
        FIELD_GAS_MIN => c.world.gas_giants.0.to_string(),
        FIELD_GAS_MAX => c.world.gas_giants.1.to_string(),
        FIELD_ICE_MIN => c.world.ice_giants.0.to_string(),
        FIELD_ICE_MAX => c.world.ice_giants.1.to_string(),
        FIELD_OUTER_MIN => c.world.outer_belt_size.0.to_string(),
        FIELD_OUTER_MAX => c.world.outer_belt_size.1.to_string(),
        FIELD_CREDITS => format!("{:.0}", c.ship.starting_credits),
        FIELD_FUEL_FRAC => format!("{:.2}", c.ship.fuel_fraction),
        FIELD_ENGINE_LVL => c.ship.engine_level.to_string(),
        FIELD_FUEL_LVL => c.ship.fuel_tank_level.to_string(),
        FIELD_CARGO_LVL => c.ship.cargo_level.to_string(),
        FIELD_NAV_LVL => c.ship.nav_level.to_string(),
        FIELD_SUPPLY_MULT => format!("{:.2}", c.economy.supply_multiplier),
        FIELD_PRICE_VOL => format!("{:.2}", c.economy.price_volatility),
        _ => unreachable!(),
    }
}

fn apply_config_field(settings: &mut NewGameSettings, field: usize, text: &str) {
    let c = &mut settings.config;
    match field {
        FIELD_SEED => settings.seed_text = text.to_string(),
        FIELD_SYSTEM_SCALE => {
            if let Ok(v) = text.parse::<f64>() {
                c.world.system_scale = v.clamp(0.1, 5.0);
            }
        }
        FIELD_INHABITED_DENSITY => {
            if let Ok(v) = text.parse::<f64>() {
                c.world.inhabited_density = v.clamp(0.0, 2.0);
            }
        }
        FIELD_OUTER_EXTENT => {
            if let Ok(v) = text.parse::<f64>() {
                c.world.outer_extent_au = v.clamp(31.0, 200.0);
            }
        }
        FIELD_INNER_MIN => {
            if let Ok(v) = text.parse::<usize>() {
                c.world.inner_planets.0 = v.min(c.world.inner_planets.1);
            }
        }
        FIELD_INNER_MAX => {
            if let Ok(v) = text.parse::<usize>() {
                c.world.inner_planets.1 = v.max(c.world.inner_planets.0).max(1);
            }
        }
        FIELD_ASTEROID_MIN => {
            if let Ok(v) = text.parse::<usize>() {
                c.world.asteroid_belt_size.0 = v.min(c.world.asteroid_belt_size.1);
            }
        }
        FIELD_ASTEROID_MAX => {
            if let Ok(v) = text.parse::<usize>() {
                c.world.asteroid_belt_size.1 = v.max(c.world.asteroid_belt_size.0).max(1);
            }
        }
        FIELD_GAS_MIN => {
            if let Ok(v) = text.parse::<usize>() {
                c.world.gas_giants.0 = v.min(c.world.gas_giants.1);
            }
        }
        FIELD_GAS_MAX => {
            if let Ok(v) = text.parse::<usize>() {
                c.world.gas_giants.1 = v.max(c.world.gas_giants.0).max(1);
            }
        }
        FIELD_ICE_MIN => {
            if let Ok(v) = text.parse::<usize>() {
                c.world.ice_giants.0 = v.min(c.world.ice_giants.1);
            }
        }
        FIELD_ICE_MAX => {
            if let Ok(v) = text.parse::<usize>() {
                c.world.ice_giants.1 = v.max(c.world.ice_giants.0).max(1);
            }
        }
        FIELD_OUTER_MIN => {
            if let Ok(v) = text.parse::<usize>() {
                c.world.outer_belt_size.0 = v.min(c.world.outer_belt_size.1);
            }
        }
        FIELD_OUTER_MAX => {
            if let Ok(v) = text.parse::<usize>() {
                c.world.outer_belt_size.1 = v.max(c.world.outer_belt_size.0).max(1);
            }
        }
        FIELD_CREDITS => {
            if let Ok(v) = text.parse::<f64>() {
                c.ship.starting_credits = v.clamp(0.0, 1_000_000.0);
            }
        }
        FIELD_FUEL_FRAC => {
            if let Ok(v) = text.parse::<f64>() {
                c.ship.fuel_fraction = v.clamp(0.0, 1.0);
            }
        }
        FIELD_ENGINE_LVL => {
            if let Ok(v) = text.parse::<u32>() {
                c.ship.engine_level = v.clamp(1, 5);
            }
        }
        FIELD_FUEL_LVL => {
            if let Ok(v) = text.parse::<u32>() {
                c.ship.fuel_tank_level = v.clamp(1, 4);
            }
        }
        FIELD_CARGO_LVL => {
            if let Ok(v) = text.parse::<u32>() {
                c.ship.cargo_level = v.clamp(1, 4);
            }
        }
        FIELD_NAV_LVL => {
            if let Ok(v) = text.parse::<u32>() {
                c.ship.nav_level = v.clamp(1, 3);
            }
        }
        FIELD_SUPPLY_MULT => {
            if let Ok(v) = text.parse::<f64>() {
                c.economy.supply_multiplier = v.clamp(0.1, 5.0);
            }
        }
        FIELD_PRICE_VOL => {
            if let Ok(v) = text.parse::<f64>() {
                c.economy.price_volatility = v.clamp(0.1, 5.0);
            }
        }
        _ => unreachable!(),
    }
}

/// Draw an editable text field. Returns true if it was clicked (to set focus).
fn draw_text_field(x: f32, y: f32, w: f32, text: &str, focused: bool, input: &InputState) -> bool {
    let bg =
        if focused { Color::new(0.0, 0.1, 0.06, 0.95) } else { Color::new(0.0, 0.06, 0.03, 0.9) };
    let border = if focused { BRIGHT } else { BORDER };
    draw_rectangle(x, y, w, 24.0, bg);
    draw_rectangle_lines(x, y, w, 24.0, 1.0, border);
    let display = if focused { format!("{text}_") } else { text.to_string() };
    bold_text(&display, x + 4.0, y + 17.0, FONT_SMALL, TEXT);

    let (mx, my) = input.mouse_position();
    input.is_mouse_button_pressed(MouseButton::Left)
        && mx >= x
        && mx <= x + w
        && my >= y
        && my <= y + 24.0
}

/// Draw a slider bar. Returns the new value if clicked.
fn draw_slider(
    x: f32,
    y: f32,
    w: f32,
    value: f64,
    min: f64,
    max: f64,
    input: &InputState,
) -> Option<f64> {
    let bar_h: f32 = 12.0;
    let bar_y = y + 6.0;
    draw_rectangle(x, bar_y, w, bar_h, Color::new(0.0, 0.06, 0.03, 0.9));
    draw_rectangle_lines(x, bar_y, w, bar_h, 1.0, BORDER);

    let frac = ((value - min) / (max - min)).clamp(0.0, 1.0) as f32;
    draw_rectangle(x + 1.0, bar_y + 1.0, (w - 2.0) * frac, bar_h - 2.0, DIM_TEXT);

    let (mx, my) = input.mouse_position();
    if input.is_mouse_button_pressed(MouseButton::Left)
        && mx >= x
        && mx <= x + w
        && my >= bar_y
        && my <= bar_y + bar_h
    {
        let click_frac = f64::from(((mx - x) / w).clamp(0.0, 1.0));
        Some(click_frac.mul_add(max - min, min))
    } else {
        None
    }
}

/// Draw a labeled config row with a text field and optional slider.
/// Returns the field y-offset for the next row.
fn draw_config_row(
    x: f32,
    y: f32,
    label: &str,
    field_id: usize,
    settings: &mut NewGameSettings,
    input: &InputState,
    slider: Option<(f64, f64)>,
) -> f32 {
    bold_text(label, x, y + 15.0, FONT_DATA, TEXT);

    let field_x = x + 220.0;
    let field_w = 120.0;

    let is_focused = settings.focused_field == Some(field_id);
    let display_text = if is_focused {
        settings.edit_buffer.clone()
    } else {
        config_field_text(settings, field_id)
    };

    let clicked = draw_text_field(field_x, y, field_w, &display_text, is_focused, input);

    if clicked && !is_focused {
        // Commit any previous field
        if let Some(prev) = settings.focused_field {
            let buf = settings.edit_buffer.clone();
            apply_config_field(settings, prev, &buf);
        }
        settings.focused_field = Some(field_id);
        settings.edit_buffer = config_field_text(settings, field_id);
    }

    // Handle text input when focused
    if settings.focused_field == Some(field_id) {
        for &ch in input.typed_chars() {
            if field_id == FIELD_SEED {
                if ch.is_ascii_graphic() {
                    settings.edit_buffer.push(ch);
                }
            } else if ch.is_ascii_digit() || ch == '.' || ch == '-' {
                settings.edit_buffer.push(ch);
            }
        }
        if input.is_key_pressed(KeyCode::Backspace) {
            settings.edit_buffer.pop();
        }
        if input.is_key_pressed(KeyCode::Enter) {
            let buf = settings.edit_buffer.clone();
            apply_config_field(settings, field_id, &buf);
            settings.focused_field = None;
        }
    }

    // Optional slider
    if let Some((min, max)) = slider {
        let slider_x = field_x + field_w + 10.0;
        let slider_w = 140.0;
        let current = match field_id {
            FIELD_SYSTEM_SCALE => settings.config.world.system_scale,
            FIELD_INHABITED_DENSITY => settings.config.world.inhabited_density,
            FIELD_OUTER_EXTENT => settings.config.world.outer_extent_au,
            FIELD_FUEL_FRAC => settings.config.ship.fuel_fraction,
            FIELD_SUPPLY_MULT => settings.config.economy.supply_multiplier,
            FIELD_PRICE_VOL => settings.config.economy.price_volatility,
            _ => unreachable!(),
        };
        if let Some(new_val) = draw_slider(slider_x, y, slider_w, current, min, max, input) {
            match field_id {
                FIELD_SYSTEM_SCALE => settings.config.world.system_scale = new_val,
                FIELD_INHABITED_DENSITY => settings.config.world.inhabited_density = new_val,
                FIELD_OUTER_EXTENT => settings.config.world.outer_extent_au = new_val,
                FIELD_FUEL_FRAC => settings.config.ship.fuel_fraction = new_val,
                FIELD_SUPPLY_MULT => settings.config.economy.supply_multiplier = new_val,
                FIELD_PRICE_VOL => settings.config.economy.price_volatility = new_val,
                _ => unreachable!(),
            }
            settings.edit_buffer = config_field_text(settings, field_id);
        }
    }

    28.0
}

/// Draw a pair of min/max text fields on one row.
fn draw_range_row(
    x: f32,
    y: f32,
    label: &str,
    min_field: usize,
    max_field: usize,
    settings: &mut NewGameSettings,
    input: &InputState,
) -> f32 {
    bold_text(label, x, y + 15.0, FONT_DATA, TEXT);

    let field_x = x + 220.0;
    let field_w = 55.0;

    // Min field
    let is_min_focused = settings.focused_field == Some(min_field);
    let min_text = if is_min_focused {
        settings.edit_buffer.clone()
    } else {
        config_field_text(settings, min_field)
    };
    let min_clicked = draw_text_field(field_x, y, field_w, &min_text, is_min_focused, input);
    bold_text("-", field_x + field_w + 4.0, y + 15.0, FONT_DATA, DIM_TEXT);

    // Max field
    let max_x = field_x + field_w + 16.0;
    let is_max_focused = settings.focused_field == Some(max_field);
    let max_text = if is_max_focused {
        settings.edit_buffer.clone()
    } else {
        config_field_text(settings, max_field)
    };
    let max_clicked = draw_text_field(max_x, y, field_w, &max_text, is_max_focused, input);

    // Focus handling
    for (field_id, clicked) in [(min_field, min_clicked), (max_field, max_clicked)] {
        if clicked && settings.focused_field != Some(field_id) {
            if let Some(prev) = settings.focused_field {
                let buf = settings.edit_buffer.clone();
                apply_config_field(settings, prev, &buf);
            }
            settings.focused_field = Some(field_id);
            settings.edit_buffer = config_field_text(settings, field_id);
        }
    }

    // Handle text input for whichever is focused
    for &field_id in &[min_field, max_field] {
        if settings.focused_field == Some(field_id) {
            for &ch in input.typed_chars() {
                if ch.is_ascii_digit() {
                    settings.edit_buffer.push(ch);
                }
            }
            if input.is_key_pressed(KeyCode::Backspace) {
                settings.edit_buffer.pop();
            }
            if input.is_key_pressed(KeyCode::Enter) {
                let buf = settings.edit_buffer.clone();
                apply_config_field(settings, field_id, &buf);
                settings.focused_field = None;
            }
        }
    }

    28.0
}

/// Draw the new game configuration screen.
pub fn draw_new_game_config(
    settings: &mut NewGameSettings,
    input: &InputState,
) -> NewGameConfigResult {
    let sw = screen_width();
    let sh = screen_height();
    clear_background(BG);

    bold_text(
        "NEW GAME",
        sw / 2.0 - text_width("NEW GAME", FONT_SCREEN_TITLE) / 2.0,
        60.0,
        FONT_SCREEN_TITLE,
        BRIGHT,
    );

    // Back button
    if menu_button(20.0, 20.0, 100.0, 36.0, "BACK", true, input) {
        return NewGameConfigResult::Back;
    }

    // Unfocus on click outside any field
    if input.is_mouse_button_pressed(MouseButton::Left) && settings.focused_field.is_some() {
        let (mx, _my) = input.mouse_position();
        let field_region_x = sw / 2.0 - 270.0 + 210.0;
        if mx < field_region_x || mx > field_region_x + 400.0 {
            if let Some(prev) = settings.focused_field {
                let buf = settings.edit_buffer.clone();
                apply_config_field(settings, prev, &buf);
                settings.focused_field = None;
            }
        }
    }

    // Scroll
    settings.scroll_offset -= input.mouse_wheel_y() * 30.0;
    if input.is_key_down(KeyCode::Up) {
        settings.scroll_offset -= 5.0;
    }
    if input.is_key_down(KeyCode::Down) {
        settings.scroll_offset += 5.0;
    }
    settings.scroll_offset = settings.scroll_offset.max(0.0);

    let lx = sw / 2.0 - 270.0;
    let mut y = 100.0 - settings.scroll_offset;

    // --- SEED ---
    bold_text("SEED", lx, y + 15.0, FONT_HEADING, BRIGHT);
    y += 28.0;
    draw_config_row(lx, y, "Seed (blank=random):", FIELD_SEED, settings, input, None);
    // Seed allows any chars
    if settings.focused_field == Some(FIELD_SEED) {
        // Re-allow all printable chars for seed (undo the digit-only filter)
        // The draw_config_row only allows digits/dots, but seed needs letters too
        // We handle seed input specially here
    }
    y += 36.0;

    // --- SYSTEM ---
    bold_text("SYSTEM", lx, y + 15.0, FONT_HEADING, BRIGHT);
    y += 28.0;
    y += draw_config_row(
        lx,
        y,
        "System Scale:",
        FIELD_SYSTEM_SCALE,
        settings,
        input,
        Some((0.1, 5.0)),
    );
    y += 4.0;
    y += draw_config_row(
        lx,
        y,
        "Inhabited Density:",
        FIELD_INHABITED_DENSITY,
        settings,
        input,
        Some((0.0, 2.0)),
    );
    y += 4.0;
    y += draw_config_row(
        lx,
        y,
        "Outer Extent (AU):",
        FIELD_OUTER_EXTENT,
        settings,
        input,
        Some((31.0, 200.0)),
    );
    y += 12.0;

    // --- PLANETS ---
    bold_text("PLANETS", lx, y + 15.0, FONT_HEADING, BRIGHT);
    y += 28.0;
    y += draw_range_row(lx, y, "Inner Planets:", FIELD_INNER_MIN, FIELD_INNER_MAX, settings, input);
    y += 4.0;
    y += draw_range_row(
        lx,
        y,
        "Asteroid Belt:",
        FIELD_ASTEROID_MIN,
        FIELD_ASTEROID_MAX,
        settings,
        input,
    );
    y += 4.0;
    y += draw_range_row(lx, y, "Gas Giants:", FIELD_GAS_MIN, FIELD_GAS_MAX, settings, input);
    y += 4.0;
    y += draw_range_row(lx, y, "Ice Giants:", FIELD_ICE_MIN, FIELD_ICE_MAX, settings, input);
    y += 4.0;
    y += draw_range_row(lx, y, "Outer Belt:", FIELD_OUTER_MIN, FIELD_OUTER_MAX, settings, input);
    y += 12.0;

    // --- SHIP ---
    bold_text("SHIP", lx, y + 15.0, FONT_HEADING, BRIGHT);
    y += 28.0;
    y += draw_config_row(lx, y, "Starting Credits:", FIELD_CREDITS, settings, input, None);
    y += 4.0;
    y += draw_config_row(
        lx,
        y,
        "Fuel Fraction:",
        FIELD_FUEL_FRAC,
        settings,
        input,
        Some((0.0, 1.0)),
    );
    y += 4.0;
    y += draw_config_row(lx, y, "Engine Level:", FIELD_ENGINE_LVL, settings, input, None);
    y += 4.0;
    y += draw_config_row(lx, y, "Fuel Tank Level:", FIELD_FUEL_LVL, settings, input, None);
    y += 4.0;
    y += draw_config_row(lx, y, "Cargo Level:", FIELD_CARGO_LVL, settings, input, None);
    y += 4.0;
    y += draw_config_row(lx, y, "Nav Level:", FIELD_NAV_LVL, settings, input, None);
    y += 12.0;

    // --- ECONOMY ---
    bold_text("ECONOMY", lx, y + 15.0, FONT_HEADING, BRIGHT);
    y += 28.0;
    y += draw_config_row(
        lx,
        y,
        "Supply Multiplier:",
        FIELD_SUPPLY_MULT,
        settings,
        input,
        Some((0.1, 5.0)),
    );
    y += 4.0;
    y += draw_config_row(
        lx,
        y,
        "Price Volatility:",
        FIELD_PRICE_VOL,
        settings,
        input,
        Some((0.1, 5.0)),
    );
    y += 24.0;

    // Clamp scroll
    let max_scroll = (y + settings.scroll_offset - sh + 100.0).max(0.0);
    settings.scroll_offset = settings.scroll_offset.min(max_scroll);

    // START button (fixed at bottom)
    let start_y = sh - 60.0;
    draw_rectangle(0.0, start_y - 10.0, sw, 70.0, BG);
    let cx = sw / 2.0;
    if menu_button(cx - 130.0, start_y, MENU_BTN_W, MENU_BTN_H, "START GAME", true, input) {
        // Commit any focused field
        if let Some(prev) = settings.focused_field {
            let buf = settings.edit_buffer.clone();
            apply_config_field(settings, prev, &buf);
            settings.focused_field = None;
        }
        let seed = settings.seed_text.parse::<u64>().unwrap_or_else(|_| {
            use std::time::{SystemTime, UNIX_EPOCH};
            SystemTime::now().duration_since(UNIX_EPOCH).map_or(42, |d| d.as_secs())
        });
        let mut config = settings.config.clone();
        config.seed = seed;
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
        let from = game.orrery.body_position(d);
        let to_pos = game.orrery.body_position(to);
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
    draw_panel_bg(px, y, PANEL_W, 200.0, &format!("EN ROUTE: {dest_name}"));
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
    bold_text(&status, 10.0, bar_y + 20.0, FONT_BODY, TEXT);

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
}

/// Draw the scenario selection screen.
pub fn draw_scenario_list(input: &InputState) -> ScenarioListResult {
    let sw = screen_width();
    let cx = sw / 2.0;

    bold_text(
        "SCENARIOS",
        cx - text_width("SCENARIOS", FONT_SCREEN_TITLE) / 2.0,
        60.0,
        FONT_SCREEN_TITLE,
        BRIGHT,
    );
    let subtitle = "Playtest scenarios with hand-crafted setups";
    bold_text(subtitle, cx - text_width(subtitle, FONT_BODY) / 2.0, 90.0, FONT_BODY, DIM_TEXT);

    let scenarios = crate::scenario::scenarios();
    let mut y = 130.0;
    let card_w = 500.0_f32.min(sw - 40.0);
    let card_x = (sw - card_w) / 2.0;

    for (i, scenario) in scenarios.iter().enumerate() {
        let desc_lines = wrap_text(scenario.description, card_w - 120.0, FONT_SMALL);
        let desc_height = desc_lines.len() as f32 * (FONT_SMALL + 2.0);
        let card_h = 36.0 + desc_height + 10.0;
        draw_rectangle(card_x, y, card_w, card_h, Color::new(0.0, 0.08, 0.05, 0.9));
        draw_rectangle_lines(card_x, y, card_w, card_h, 1.5, BORDER);

        bold_text(scenario.name, card_x + 12.0, y + 26.0, FONT_HEADING, TEXT);
        for (li, line) in desc_lines.iter().enumerate() {
            let ly = (li as f32).mul_add(FONT_SMALL + 2.0, y + 44.0);
            bold_text(line, card_x + 12.0, ly, FONT_SMALL, DIM_TEXT);
        }

        if simple_button(card_x + card_w - 100.0, y + card_h - 34.0, 88.0, 26.0, "Launch", input) {
            return ScenarioListResult::Launch(i);
        }
        y += card_h + 12.0;
    }

    y += 20.0;
    if simple_button(card_x, y, 100.0, 30.0, "Back", input) || input.is_key_pressed(KeyCode::Escape)
    {
        return ScenarioListResult::Back;
    }

    ScenarioListResult::None
}

/// Process one game frame. Returns whether to return to menu.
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
    let suggestions_consumed_esc = handle_suggestions_input(game, input);

    // Escape with no modal and suggestions didn't consume it → return to menu
    // Works from any game state (Docked, TransferSelect, InTransit)
    if input.is_key_pressed(KeyCode::Escape)
        && !game.show_suggestions
        && !had_modal
        && !suggestions_consumed_esc
    {
        return FrameResult::BackToMenu;
    }

    game.update(f64::from(input.frame_time()));

    // Camera follows ship during transit
    if matches!(game.state, GameState::InTransit { .. }) {
        game.camera.center = game.ship_position();
    }

    clear_background(BG);
    draw_system_map(game);
    draw_equipotential_lines(game);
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

#[allow(missing_docs)]
pub fn wrap_text(text: &str, max_width: f32, font_size: f32) -> Vec<String> {
    let char_width = text_width("M", font_size).max(1.0);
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
