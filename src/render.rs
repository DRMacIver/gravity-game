use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

use macroquad::prelude::*;
use macroquad::text::{draw_text_ex, TextParams};

use crate::game::{CameraFollow, Game, GameState};
use crate::input_state::InputState;
use crate::music::ScaleType;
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
const ORBIT_DIM: Color = Color::new(0.15, 0.15, 0.25, 0.4);
const TRAJECTORY: Color = Color::new(1.0, 0.9, 0.2, 0.7);
const BURN_COLOR: Color = Color::new(1.0, 0.4, 0.1, 0.9);
const SHIP_COLOR: Color = Color::new(0.0, 1.0, 1.0, 1.0);

const PANEL_W: f32 = 400.0;
const FONT_TITLE: f32 = 60.0;
const FONT_SCREEN_TITLE: f32 = 42.0;
const FONT_MENU_BTN: f32 = 30.0;
const FONT_HEADING: f32 = 24.0;
const FONT_INTRO_BODY: f32 = 24.0;
const FONT_SUBHEAD: f32 = 22.0;
const FONT_BODY: f32 = 20.0;
const FONT_DATA: f32 = 19.0;
const FONT_SMALL: f32 = 18.0;
const FONT_TINY: f32 = 17.0;
const LINE_H: f32 = 32.0;
const ACTION_BAR_H: f32 = 44.0;

/// Animated dots string for loading indicators (cycles `.` `..` `...`).
fn loading_dots() -> &'static str {
    ["", ".", "..", "..."][(get_time() * 2.0) as usize % 4]
}

/// Result from the scenario list screen.
pub enum ScenarioListResult {
    /// Launch scenario at given index.
    Launch(usize),
    /// Quit the application.
    Quit,
    /// No action this frame.
    None,
}

/// Result of processing a single game frame.
pub enum FrameResult {
    /// Keep running.
    Continue,
    /// Return to main menu.
    BackToMenu,
    /// Quit the application entirely.
    Quit,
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
    if !game.show_suggestions {
        return false;
    }

    // Handle escape while worker is active (cancel scanning)
    if game.suggested_transfers.is_empty() {
        if input.is_key_pressed(KeyCode::Escape) {
            game.show_suggestions = false;
            game.suggestions_worker = None;
            return true;
        }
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
    if !game.show_suggestions {
        return;
    }

    let sw = screen_width();
    let px = sw - PANEL_W - 5.0;

    // Show loading state while worker is active
    if game.suggested_transfers.is_empty() {
        if game.suggestions_worker.is_some() {
            let mut y = 5.0;
            draw_panel_bg(px, y, PANEL_W, 65.0, "SUGGESTED TRANSFERS [O]");
            y += 30.0;
            let dots = loading_dots();
            bold_text(
                &format!("Scanning destinations{dots}"),
                px + 8.0,
                y + 18.0,
                FONT_BODY,
                DIM_TEXT,
            );
        }
        return;
    }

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

    // Zoom with scroll wheel — zoom toward followed object or mouse cursor
    let scroll = input.mouse_wheel_y();
    if scroll != 0.0 {
        let factor = if scroll > 0.0 { 0.9 } else { 1.0 / 0.9 };
        if let Some(follow) = game.camera_follow {
            let follow_pos = match follow {
                CameraFollow::Body(idx) => game.timeline.body_position(idx, game.display_time()),
                CameraFollow::Ship => game.ship_position(),
            };
            let (fx, fy) = game.camera.world_to_screen(follow_pos, sw, sh);
            game.camera.set_zoom_anchor(fx, fy, sw, sh);
        } else {
            game.camera.set_zoom_anchor(mx, my, sw, sh);
        }
        game.camera.target_zoom *= factor;
        game.camera.target_zoom =
            game.camera.target_zoom.clamp(AU * 0.0001 / 600.0, AU * 100.0 / 600.0);
    }

    // Pan with right mouse button or WASD — clears zoom anchor and camera follow
    if input.is_mouse_button_down(MouseButton::Right) {
        game.camera.clear_zoom_anchor();
        game.camera_follow = None;
        game.camera.center.x -= f64::from(pixel_delta.0) * game.camera.zoom;
        game.camera.center.y += f64::from(pixel_delta.1) * game.camera.zoom;
    }

    let pan_speed = game.camera.zoom * 400.0;
    let dt = f64::from(input.frame_time());
    let in_transfer_select = matches!(game.state, GameState::TransferSelect { .. });
    // Ignore WASD/arrow panning when modifier keys are held (e.g. Cmd-Shift-S for screenshot)
    let no_mod = !input.has_modifier();
    if no_mod
        && (input.is_key_down(KeyCode::W)
            || (!in_transfer_select && input.is_key_down(KeyCode::Up)))
    {
        game.camera.clear_zoom_anchor();
        game.camera_follow = None;
        game.camera.center.y += pan_speed * dt;
    }
    if no_mod
        && (input.is_key_down(KeyCode::S)
            || (!in_transfer_select && input.is_key_down(KeyCode::Down)))
    {
        game.camera.clear_zoom_anchor();
        game.camera_follow = None;
        game.camera.center.y -= pan_speed * dt;
    }
    if no_mod && (input.is_key_down(KeyCode::A) || input.is_key_down(KeyCode::Left)) {
        game.camera.clear_zoom_anchor();
        game.camera_follow = None;
        game.camera.center.x -= pan_speed * dt;
    }
    if no_mod && (input.is_key_down(KeyCode::D) || input.is_key_down(KeyCode::Right)) {
        game.camera.clear_zoom_anchor();
        game.camera_follow = None;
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

    // Escape: close navcomputer if open, otherwise cancel transfer select
    if input.is_key_pressed(KeyCode::Escape) {
        if game.navcomputer.is_some() {
            game.close_navcomputer();
        } else {
            game.cancel_transfer();
        }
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
    // Don't start drag when clicking on the right-side panel (slider, buttons)
    let panel_x = sw - PANEL_W - 5.0;
    let on_panel = mx >= panel_x && !matches!(game.state, GameState::Docked);
    if input.is_mouse_button_pressed(MouseButton::Left) && !on_panel {
        game.drag.start = Some((mx, my));
        game.drag.dragging = false;
    }
    if input.is_mouse_button_down(MouseButton::Left) {
        if let Some((sx, sy)) = game.drag.start {
            if !game.drag.dragging && (mx - sx).hypot(my - sy) > 5.0 {
                game.drag.dragging = true;
            }
            if game.drag.dragging {
                game.camera.clear_zoom_anchor();
                game.camera_follow = None;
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
                let click_on_panel = sx >= panel_x && !matches!(game.state, GameState::Docked);
                if !click_on_bar && !click_on_panel {
                    // Double-click on a body → follow it
                    let body_idx = body_at_screen_pos(game, sx, sy, sw, sh);
                    if game.drag.is_double_click((sx, sy)) {
                        game.camera_follow = body_idx.map(CameraFollow::Body);
                    }
                    game.drag.record_click((sx, sy));
                    if game.navcomputer.is_some() {
                        if body_idx.is_some() {
                            handle_body_click_navcomputer(game, body_idx);
                        } else if matches!(game.state, GameState::TransferSelect { .. }) {
                            if let Some(opt_idx) = trajectory_at_screen_pos(game, sx, sy, sw, sh) {
                                game.jump_to_option(opt_idx);
                            }
                        }
                    } else {
                        handle_body_click(game, body_idx);
                    }
                }
            }
        }
        game.drag.start = None;
        game.drag.dragging = false;
    }

    // Store current mouse position for next frame's delta
    game.prev_mouse_pos = Some((mx, my));
}

/// Find the body closest to the given screen position, or `None`.
fn body_at_screen_pos(game: &Game, mx: f32, my: f32, sw: f32, sh: f32) -> Option<usize> {
    let click_world = game.camera.screen_to_world(mx, my, sw, sh);
    let mut closest_idx = None;
    let mut closest_dist = f64::MAX;

    for (i, _body) in game.system.bodies.iter().enumerate() {
        let pos = game.timeline.body_position(i, game.display_time());
        let (bx, by) = game.camera.world_to_screen(pos, sw, sh);
        let screen_dist = (mx - bx).hypot(my - by);
        let world_dist = click_world.distance(pos);

        if screen_dist < 20.0 && world_dist < closest_dist {
            closest_dist = world_dist;
            closest_idx = Some(i);
        }
    }

    // Also check label rects if no body circle matched
    if closest_idx.is_none() {
        for &(idx, lx, ly, lw, lh) in &game.label_rects {
            if mx >= lx && mx <= lx + lw && my >= ly && my <= ly + lh {
                return Some(idx);
            }
        }
    }

    closest_idx
}

/// Find the closest transfer option trajectory to the given screen position.
/// Returns the option index if any trajectory is within 15px.
fn trajectory_at_screen_pos(game: &Game, mx: f32, my: f32, sw: f32, sh: f32) -> Option<usize> {
    let GameState::TransferSelect { ref options, .. } = game.state else {
        unreachable!();
    };
    let mut closest_idx = None;
    let mut closest_dist = 15.0_f32;

    for (i, opt) in options.iter().enumerate() {
        let wps = opt.trajectory.waypoints();
        // Sample a few waypoints (every 10th, plus endpoints)
        let step = wps.len().max(1) / 10;
        let step = step.max(1);
        for j in (0..wps.len()).step_by(step) {
            let (sx, sy) = game.camera.world_to_screen(wps[j], sw, sh);
            let d = (mx - sx).hypot(my - sy);
            if d < closest_dist {
                closest_dist = d;
                closest_idx = Some(i);
            }
        }
    }
    closest_idx
}

fn handle_body_click(game: &mut Game, closest_idx: Option<usize>) {
    if let Some(idx) = closest_idx {
        game.selected_body = Some(idx);
        let body = &game.system.bodies[idx];
        if !body.inhabited && body.body_type != BodyType::Star {
            let name = body.name.clone();
            game.notify(format!("{name} — uninhabited"), crate::game::NotificationLevel::Info, 3.0);
        }
    } else {
        game.selected_body = None;
    }
}

/// Handle body click while navcomputer modal is open.
/// Clicking an inhabited body changes the destination.
fn handle_body_click_navcomputer(game: &mut Game, closest_idx: Option<usize>) {
    let Some(idx) = closest_idx else {
        unreachable!();
    };
    let body = &game.system.bodies[idx];
    if body.inhabited && game.docked_at != Some(idx) {
        game.select_destination(idx);
    }
}

struct LabelPlacement {
    body_idx: usize,
    text: String,
    text_w: f32,
    text_h: f32,
    label_x: f32,
    label_y: f32,
    color: Color,
}

fn draw_system_map(game: &mut Game) {
    let sw = screen_width();
    let sh = screen_height();

    // Determine transit origin/destination indices for orbit highlighting
    let (transit_from, transit_dest) = match &game.state {
        GameState::TransferSelect { to, .. } => (game.docked_at, Some(*to)),
        GameState::InTransit { from, to, .. } => (Some(*from), Some(*to)),
        GameState::Docked => (None, None),
    };

    // Draw orbits from timeline (smooth Hermite-interpolated points, no forced loop-closing)
    for (i, body) in game.system.bodies.iter().enumerate() {
        if let Some(orbit) = &body.orbit {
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
                let points = game.timeline.orbit_points(i, game.display_time(), orbit.period, 256);
                draw_orbit_from_timeline(&points, game, color);
            }
        }
    }

    // Draw bodies — collect labels for de-overlap pass
    let mut labels: Vec<LabelPlacement> = Vec::new();
    let dt = game.display_time();
    for (i, body) in game.system.bodies.iter().enumerate() {
        let pos = game.timeline.body_position(i, dt);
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

        // Collect labels for de-overlap pass
        let show_label = size > 4.0 || is_selected || is_docked || body.inhabited;
        if show_label {
            let label_color = if is_docked {
                BRIGHT
            } else if is_selected {
                TEXT
            } else {
                DIM_TEXT
            };
            let dims = measure_text(&body.name, game_font(), FONT_INTRO_BODY as u16, 1.0);
            labels.push(LabelPlacement {
                body_idx: i,
                text: body.name.clone(),
                text_w: dims.width,
                text_h: dims.height,
                label_x: bx + size + 5.0,
                label_y: by + 4.0,
                color: label_color,
            });
        }
    }

    // Draw labels (no de-overlap — labels smoothly track their body)
    game.label_rects.clear();
    for label in &labels {
        bold_text(&label.text, label.label_x, label.label_y, FONT_INTRO_BODY, label.color);
        game.label_rects.push((
            label.body_idx,
            label.label_x,
            label.label_y - label.text_h,
            label.text_w,
            label.text_h,
        ));
    }

    // Draw transfer trajectory
    match &game.state {
        GameState::TransferSelect { options, selected, .. } => {
            // In navcomputer, show capped set of affordable trajectories dimmed
            if game.navcomputer.is_some() {
                let dim = Color::new(TRAJECTORY.r, TRAJECTORY.g, TRAJECTORY.b, 0.2);
                let affordable: Vec<usize> = options
                    .iter()
                    .enumerate()
                    .filter(|(_, o)| o.affordable)
                    .map(|(i, _)| i)
                    .collect();
                let indices = crate::game::select_trajectory_indices(options, *selected, 10);
                let dim_burn = Color::new(BURN_COLOR.r, BURN_COLOR.g, BURN_COLOR.b, 0.2);
                for &i in &indices {
                    if i != *selected && affordable.contains(&i) {
                        draw_trajectory(options[i].trajectory.waypoints(), game, dim);
                        draw_burn_markers_colored(&options[i].burns, game, dim_burn);
                        if let Some(pt) = game.preview_time {
                            let opt = &options[i];
                            let t_dep = game.time + opt.wait_time;
                            if pt > t_dep {
                                let frac = ((pt - t_dep) / opt.travel_time).clamp(0.0, 1.0);
                                let ship_pos = opt.trajectory.position_at(frac);
                                let (sx, sy) = game.camera.world_to_screen(ship_pos, sw, sh);
                                draw_circle(sx, sy, 3.0, dim);
                            }
                        }
                    }
                }
            }
            // Draw correction step animation for the selected option.
            // Each step appears sequentially (0.4s apart), showing how the
            // Newton-Raphson solver converges from the deflected Lambert
            // trajectory to the final corrected path.
            if *selected < options.len() {
                let steps = &options[*selected].correction_steps;
                if !steps.is_empty() {
                    let step_interval = 0.4_f64;
                    let fade_duration = 0.6_f64;
                    let t = game.correction_anim_timer;
                    for (i, wps) in steps.iter().enumerate() {
                        let appear_at = f64::from(i as u32) * step_interval;
                        let age = t - appear_at;
                        if age < 0.0 {
                            continue; // not yet revealed
                        }
                        // Fade from bright to dim as newer steps appear
                        let next_appear = f64::from(i as u32 + 1) * step_interval;
                        let alpha = if t >= next_appear {
                            // Subsequent step has appeared — fade this one out
                            let fade_progress =
                                ((t - next_appear) / fade_duration).clamp(0.0, 1.0) as f32;
                            0.5 * (1.0 - fade_progress * 0.8)
                        } else {
                            // This is the newest visible step — bright
                            0.5_f32
                        };
                        // Color gradient: early steps red, later steps closer to trajectory yellow
                        let progress = i as f32 / steps.len().max(1) as f32;
                        let r = (TRAJECTORY.r - DANGER.r).mul_add(progress, DANGER.r);
                        let g = (TRAJECTORY.g - DANGER.g).mul_add(progress, DANGER.g);
                        let b = (TRAJECTORY.b - DANGER.b).mul_add(progress, DANGER.b);
                        let color = Color::new(r, g, b, alpha);
                        draw_trajectory(wps, game, color);
                    }
                }
            }
            if *selected < options.len() {
                draw_trajectory(options[*selected].trajectory.waypoints(), game, TRAJECTORY);
                draw_burn_markers(&options[*selected].burns, game);
                // Draw ship marker at preview position on trajectory
                if let Some(pt) = game.preview_time {
                    let opt = &options[*selected];
                    let t_dep = game.time + opt.wait_time;
                    if pt > t_dep {
                        let frac = ((pt - t_dep) / opt.travel_time).clamp(0.0, 1.0);
                        let ship_pos = opt.trajectory.position_at(frac);
                        let (sx, sy) = game.camera.world_to_screen(ship_pos, sw, sh);
                        draw_circle(sx, sy, 5.0, BRIGHT);
                        draw_circle_lines(sx, sy, 8.0, 1.5, BRIGHT);
                    }
                }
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
}

fn draw_orbit_from_timeline(points: &[glam::DVec2], game: &Game, color: Color) {
    let sw = screen_width();
    let sh = screen_height();
    let n = points.len().saturating_sub(1).max(1);
    for (idx, pair) in points.windows(2).enumerate() {
        let (x0, y0) = game.camera.world_to_screen(pair[0], sw, sh);
        let (x1, y1) = game.camera.world_to_screen(pair[1], sw, sh);
        // Fade orbit from full alpha near body (idx=0) to 20% at the tail
        let frac = idx as f32 / n as f32;
        let alpha = color.a * 0.8f32.mul_add(-frac, 1.0);
        let faded = Color::new(color.r, color.g, color.b, alpha);
        draw_line(x0, y0, x1, y1, 2.0, faded);
        // Direction arrows every 64 segments (4 arrows per 256-point orbit)
        if idx % 64 == 32 {
            let dx = x1 - x0;
            let dy = y1 - y0;
            let mid_x = (x0 + x1) / 2.0;
            let mid_y = (y0 + y1) / 2.0;
            draw_arrowhead(mid_x, mid_y, dx, dy, 8.0, faded);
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

fn draw_burn_markers_colored(burns: &[BurnMarker], game: &Game, color: Color) {
    let sw = screen_width();
    let sh = screen_height();
    for burn in burns {
        let (bx, by) = game.camera.world_to_screen(burn.position, sw, sh);
        draw_circle_lines(bx, by, 6.0, 2.0, color);
        let dv_mag = burn.dv_vector.length();
        if dv_mag < 1.0 {
            continue;
        }
        let dir = burn.dv_vector / dv_mag;
        let arrow_len = (dv_mag.ln().max(1.0) * 3.0).clamp(15.0, 30.0) as f32;
        let dx = dir.x as f32 * arrow_len;
        let dy = -(dir.y as f32) * arrow_len; // screen Y is inverted
        draw_line(bx, by, bx + dx, by + dy, 2.0, color);
        draw_arrowhead(bx + dx * 0.5, by + dy * 0.5, dx, dy, 8.0, color);
    }
}

fn draw_burn_markers(burns: &[BurnMarker], game: &Game) {
    draw_burn_markers_colored(burns, game, BURN_COLOR);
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

/// Grid resolution for the gravity field heatmap.
const GRAVITY_GRID_W: usize = 160;
const GRAVITY_GRID_H: usize = 120;

/// Map a gravity acceleration magnitude to a blue-tinted color.
/// Uses logarithmic scaling. Returns (r, g, b) in 0..=255.
pub fn gravity_color(accel: f64, log_min: f64, log_range: f64) -> (u8, u8, u8) {
    if accel <= 0.0 || !accel.is_finite() {
        return (0, 0, 0);
    }
    let log_a = accel.log10();
    let t = ((log_a - log_min) / log_range).clamp(0.0, 1.0);
    let r = (t * 0.05 * 255.0) as u8;
    let g = (t * 0.15 * 255.0) as u8;
    let b = (t * 0.6 * 255.0) as u8;
    (r, g, b)
}

fn draw_gravity_field(game: &Game) {
    let sw = screen_width();
    let sh = screen_height();

    // Viewport in world coordinates. Screen y=0 is top (world y_max),
    // screen y=sh is bottom (world y_min) — camera inverts the y axis.
    let x_min = (f64::from(-sw / 2.0)).mul_add(game.camera.zoom, game.camera.center.x);
    let x_max = (f64::from(sw / 2.0)).mul_add(game.camera.zoom, game.camera.center.x);
    let y_top = (f64::from(sh / 2.0)).mul_add(game.camera.zoom, game.camera.center.y);
    let y_bot = (f64::from(-sh / 2.0)).mul_add(game.camera.zoom, game.camera.center.y);

    let dx = (x_max - x_min) / GRAVITY_GRID_W as f64;
    // Negative dy: grid row 0 = screen top = world y_top, row N = screen bottom = world y_bot
    let dy = (y_bot - y_top) / GRAVITY_GRID_H as f64;

    // Fixed color scale derived from star mass — prevents flickering when
    // panning/zooming by keeping log_min/log_range constant across frames.
    let a_max_fixed = crate::orbit::G * game.system.star_mass
        / (crate::orrery::MIN_BODY_DISTANCE * crate::orrery::MIN_BODY_DISTANCE);
    let a_min_fixed = crate::orbit::G * game.system.star_mass / (50.0 * AU * 50.0 * AU);
    let log_min = a_min_fixed.log10();
    let log_range = a_max_fixed.log10() - log_min;

    // Compute accelerations and build RGBA pixel buffer
    let mut pixels = vec![0_u8; GRAVITY_GRID_W * GRAVITY_GRID_H * 4];
    for gy in 0..GRAVITY_GRID_H {
        let world_y = (gy as f64 + 0.5).mul_add(dy, y_top);
        for gx in 0..GRAVITY_GRID_W {
            let world_x = (gx as f64 + 0.5).mul_add(dx, x_min);
            let pos = glam::DVec2::new(world_x, world_y);
            let a = game.timeline.gravity_at(pos, game.time).length();
            let (r, g, b) = gravity_color(a, log_min, log_range);
            let base = (gy * GRAVITY_GRID_W + gx) * 4;
            pixels[base] = r;
            pixels[base + 1] = g;
            pixels[base + 2] = b;
            pixels[base + 3] = 255;
        }
    }

    let texture = Texture2D::from_rgba8(GRAVITY_GRID_W as u16, GRAVITY_GRID_H as u16, &pixels);
    texture.set_filter(FilterMode::Linear);
    draw_texture_ex(
        &texture,
        0.0,
        0.0,
        WHITE,
        DrawTextureParams { dest_size: Some(Vec2::new(sw, sh)), ..Default::default() },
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

fn draw_ui(game: &mut Game, input: &InputState) {
    let sw = screen_width();
    let sh = screen_height();

    if game.navcomputer.is_some() {
        draw_navcomputer_frame(game, sw, sh, input);
        return;
    }

    match &game.state {
        GameState::Docked => {
            draw_action_bar(game, input);
        }
        GameState::TransferSelect { .. } => {
            let px = sw - PANEL_W - 5.0;
            draw_transfer_select_ui(game, px, sh, input);
            draw_navcomputer_timeline(game, sw, sh, input);
        }
        GameState::InTransit { .. } => {
            let px = sw - PANEL_W - 5.0;
            draw_transit_ui(game, px, sh, input);
        }
    }
}

/// Draw the docked action bar at the bottom of the screen (above status bar).
fn draw_action_bar(game: &mut Game, input: &InputState) {
    let sw = screen_width();
    let sh = screen_height();
    let bar_y = sh - 28.0 - ACTION_BAR_H;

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

    // PLAN ROUTE button — when a valid inhabited destination is selected
    if let Some(sel) = game.selected_body {
        let is_valid_dest = game.docked_at != Some(sel)
            && game.system.bodies[sel].inhabited
            && game.navcomputer.is_none();
        if is_valid_dest {
            let btn_w = 180.0;
            let btn_h = 30.0;
            let btn_x = sw - PANEL_W - btn_w - 20.0;
            let btn_y = bar_y + (ACTION_BAR_H - btn_h) / 2.0;
            if simple_button(btn_x, btn_y, btn_w, btn_h, "PLAN ROUTE [N]", input) {
                game.open_navcomputer(sel, sw, sh);
            }
        }
    }
}

/// Draw the navcomputer modal frame: border, title, and the transfer panel.
fn draw_navcomputer_frame(game: &mut Game, sw: f32, sh: f32, input: &InputState) {
    // Defensive: if state drifted away from TransferSelect, close the modal
    if !matches!(game.state, GameState::TransferSelect { .. }) {
        game.navcomputer = None;
        return;
    }

    // Border around the screen edge
    let border_w = 3.0;
    draw_rectangle_lines(
        border_w,
        border_w,
        2.0f32.mul_add(-border_w, sw),
        2.0f32.mul_add(-border_w, sh),
        3.0,
        BRIGHT,
    );

    // Title centered at top
    let nav_title = "NAVCOMPUTER";
    let nav_tw = text_width(nav_title, FONT_HEADING);
    let nav_x = (sw - nav_tw) / 2.0;
    bold_text(nav_title, nav_x, 28.0, FONT_HEADING, BRIGHT);
    bold_text("[Esc] Close", nav_x + nav_tw + 12.0, 28.0, FONT_SMALL, DIM_TEXT);

    // Transfer select panel on the right
    let px = sw - PANEL_W - 5.0;
    draw_transfer_select_ui(game, px, sh, input);

    // --- Time preview slider at bottom of screen ---
    draw_navcomputer_timeline(game, sw, sh, input);
}

/// Draw the time preview slider at the bottom of the navcomputer screen.
fn draw_navcomputer_timeline(game: &mut Game, sw: f32, sh: f32, input: &InputState) {
    let GameState::TransferSelect { ref options, selected, .. } = game.state else {
        return;
    };
    let max_total = options.iter().map(|o| o.wait_time + o.travel_time).fold(0.0_f64, f64::max);
    let (selected_wait, selected_travel) =
        options.get(selected).map_or((0.0, 0.0), |o| (o.wait_time, o.travel_time));
    if max_total <= 0.0 {
        return;
    }

    let margin = 20.0;
    let status_bar_h = 28.0;
    let ts_x = margin;
    let ts_w = 2.0f32.mul_add(-margin, sw);
    let ts_h = 16.0;
    let ts_y = sh - status_bar_h - margin - ts_h;

    // Track background
    draw_rectangle(ts_x, ts_y, ts_w, ts_h, Color::new(0.0, 0.05, 0.02, 1.0));
    draw_rectangle_lines(ts_x, ts_y, ts_w, ts_h, 1.0, BORDER);

    // Selected transfer arrival marker (dimmer vertical line)
    let sel_total = selected_wait + selected_travel;
    let sel_frac = (sel_total / max_total) as f32;
    let sel_x = sel_frac.mul_add(ts_w, ts_x);
    draw_line(sel_x, ts_y, sel_x, ts_y + ts_h, 1.0, DIM_TEXT);

    // Wait/transit boundary marker for selected option
    if selected_wait > 86_400.0 {
        let wait_frac = (selected_wait / max_total) as f32;
        let boundary_x = wait_frac.mul_add(ts_w, ts_x);
        draw_line(boundary_x, ts_y, boundary_x, ts_y + ts_h, 1.0, BORDER);
    }

    // Current preview position (bright vertical line)
    let preview_frac =
        game.preview_time.map_or(0.0, |pt| ((pt - game.time) / max_total).clamp(0.0, 1.0) as f32);
    let thumb_x = preview_frac.mul_add(ts_w, ts_x);
    draw_line(thumb_x, ts_y, thumb_x, ts_y + ts_h, 3.0, BRIGHT);

    // Labels
    bold_text("now", ts_x, ts_y - 4.0, FONT_SMALL, DIM_TEXT);
    let arr_label = Game::format_time(max_total);
    let arr_tw = text_width(&arr_label, FONT_SMALL);
    bold_text(&arr_label, ts_x + ts_w - arr_tw, ts_y - 4.0, FONT_SMALL, DIM_TEXT);

    // Interaction: click/drag to scrub time
    if input.is_mouse_button_down(MouseButton::Left) {
        let (mx, my) = input.mouse_position();
        if mx >= ts_x && mx <= ts_x + ts_w && my >= ts_y - 5.0 && my <= ts_y + ts_h + 5.0 {
            let frac = ((mx - ts_x) / ts_w).clamp(0.0, 1.0);
            game.preview_time = Some(f64::from(frac).mul_add(max_total, game.time));
            // Cancel camera drag so timeline scrub doesn't also pan
            game.drag.start = None;
            game.drag.dragging = false;
        }
    }

    // Right-click resets preview
    if input.is_mouse_button_pressed(MouseButton::Right) && game.preview_time.is_some() {
        game.preview_time = None;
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

fn draw_transfer_select_ui(game: &mut Game, px: f32, sh: f32, input: &InputState) {
    // Extract data before mutably borrowing game
    let (to, selected, fuel_slider, fuel_min, fuel_max, options_data) = match &game.state {
        GameState::TransferSelect {
            to,
            options,
            selected,
            fuel_slider,
            fuel_min,
            fuel_max,
            ..
        } => {
            let data: Vec<(f64, f64, f64, f64, bool)> = options
                .iter()
                .map(|o| (o.delta_v, o.travel_time, o.wait_time, o.fuel_required, o.affordable))
                .collect();
            (*to, *selected, *fuel_slider, *fuel_min, *fuel_max, data)
        }
        _ => unreachable!("draw_transfer_select_ui called outside TransferSelect"),
    };

    let dest_name = game.system.bodies[to].name.clone();
    let settlement = game.system.bodies[to].settlement;
    let dt = game.display_time();
    let distance_au = game.docked_at.map(|d| {
        let from = game.timeline.body_position(d, dt);
        let to_pos = game.timeline.body_position(to, dt);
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
    }
    if let Some(dist) = distance_au {
        bold_text(&format!("Distance: {dist:.2} AU"), px + 8.0, y + 14.0, FONT_SMALL, DIM_TEXT);
        y += 18.0;
    }
    draw_line(px + 8.0, y + 4.0, px + PANEL_W - 8.0, y + 4.0, 0.5, BORDER);
    y += 10.0;

    // Show loading indicator when options are being computed
    if options_data.is_empty() && game.destination_worker.is_some() {
        let dots = loading_dots();
        let computing_text = format!("Computing transfer options{dots}");
        // Left-justify below the centered NAVCOMPUTER title (dots don't shift position)
        let sw_approx = px + PANEL_W + 5.0;
        let base_text = "Computing transfer options...";
        let base_tw = text_width(base_text, FONT_BODY);
        let comp_x = (sw_approx - base_tw) / 2.0;
        bold_text(&computing_text, comp_x, 52.0, FONT_BODY, DIM_TEXT);
        y += 34.0;
        if simple_button(px + 8.0, y, PANEL_W - 16.0, 30.0, "CANCEL [Esc]", input) {
            game.cancel_transfer();
        }
        return;
    }

    // No options at all (not loading)
    if options_data.is_empty() {
        bold_text("Transfer not available", px + 8.0, y + 20.0, FONT_HEADING, DANGER);
        y += 36.0;
        if simple_button(px + 8.0, y, PANEL_W - 16.0, 30.0, "CANCEL [Esc]", input) {
            game.cancel_transfer();
        }
        return;
    }

    // --- Selected option stats ---
    if let Some(&(dv, travel_time, wait_time, fuel_req, affordable)) = options_data.get(selected) {
        let total_time = travel_time + wait_time;
        let color = if affordable { BRIGHT } else { DANGER };
        let detail_color = if affordable { DIM_TEXT } else { DANGER };

        bold_text(
            &format!("Time: {}", Game::format_time(total_time)),
            px + 8.0,
            y + 14.0,
            FONT_BODY,
            color,
        );
        y += 18.0;
        bold_text(
            &format!("Delta-v: {}", Game::format_delta_v(dv)),
            px + 8.0,
            y + 14.0,
            FONT_BODY,
            detail_color,
        );
        y += 18.0;
        bold_text(
            &format!("Fuel: {fuel_req:.0} / {:.0} kg", game.ship.fuel),
            px + 8.0,
            y + 14.0,
            FONT_BODY,
            color,
        );
        y += 18.0;
        if wait_time > 86_400.0 {
            bold_text(
                &format!("Wait: {}", Game::format_time(wait_time)),
                px + 8.0,
                y + 14.0,
                FONT_SMALL,
                DIM_TEXT,
            );
            y += 16.0;
        }
    }
    y += 4.0;

    // --- Fuel-vs-time chart (interactive — acts as the slider) ---
    let chart_x = px + 8.0;
    let chart_w = PANEL_W - 16.0;
    let chart_h = 80.0;
    let chart_y = y;

    // Compute slider fraction from fuel range
    let slider_lo = fuel_min.min(fuel_max);
    let slider_hi = fuel_min.max(fuel_max);
    let fuel_range = (slider_hi - slider_lo).max(1.0);
    let slider_frac = ((fuel_slider - slider_lo) / fuel_range).clamp(0.0, 1.0) as f32;

    // Chart background
    draw_rectangle(chart_x, chart_y, chart_w, chart_h, Color::new(0.0, 0.05, 0.02, 1.0));
    draw_rectangle_lines(chart_x, chart_y, chart_w, chart_h, 1.0, BORDER);

    if options_data.len() > 1 {
        // Chart axes use the slider's fuel range (fuel_min to fuel_max)
        let time_min_data = options_data.iter().map(|o| o.1 + o.2).fold(f64::INFINITY, f64::min);
        let time_max_data =
            options_data.iter().map(|o| o.1 + o.2).fold(f64::NEG_INFINITY, f64::max);

        let time_data_range = (time_max_data - time_min_data).max(1.0);
        let margin = 4.0;

        // Plot each frontier point using slider fuel range for x-axis
        for (i, &(_, travel_time, wait_time, fuel_req, _)) in options_data.iter().enumerate() {
            let fx = ((fuel_req - slider_lo) / fuel_range).clamp(0.0, 1.0) as f32;
            let fy = 1.0 - ((travel_time + wait_time - time_min_data) / time_data_range) as f32;
            let dot_x = fx.mul_add(2.0f32.mul_add(-margin, chart_w), chart_x + margin);
            let dot_y = fy.mul_add(2.0f32.mul_add(-margin, chart_h), chart_y + margin);

            let dot_color = if i == selected { BRIGHT } else { DIM_TEXT };
            let dot_r = if i == selected { 4.0 } else { 2.0 };
            draw_circle(dot_x, dot_y, dot_r, dot_color);
        }

        // Vertical slider line (thicker since it's now the primary control)
        let slider_chart_x =
            slider_frac.mul_add(2.0f32.mul_add(-margin, chart_w), chart_x + margin);
        draw_line(
            slider_chart_x,
            chart_y + 2.0,
            slider_chart_x,
            chart_y + chart_h - 2.0,
            2.0,
            BRIGHT,
        );

        // Fuel value label above the slider line
        bold_text(
            &format!("{fuel_slider:.0} kg"),
            (slider_chart_x - 20.0).max(chart_x),
            chart_y - 4.0,
            FONT_SMALL,
            TEXT,
        );

        // Axis labels (use slider range, not data range)
        bold_text(
            &format!("{slider_lo:.0}"),
            chart_x + 2.0,
            chart_y + chart_h + 12.0,
            FONT_SMALL,
            DIM_TEXT,
        );
        bold_text(
            &format!("{slider_hi:.0} kg"),
            chart_x + chart_w - 40.0,
            chart_y + chart_h + 12.0,
            FONT_SMALL,
            DIM_TEXT,
        );

        // Chart interaction: click/drag to set fuel position
        if input.is_mouse_button_down(MouseButton::Left) {
            let (mx, my) = input.mouse_position();
            if mx >= chart_x
                && mx <= chart_x + chart_w
                && my >= chart_y - 5.0
                && my <= chart_y + chart_h + 5.0
            {
                let frac =
                    ((mx - chart_x - margin) / (2.0f32.mul_add(-margin, chart_w))).clamp(0.0, 1.0);
                let new_fuel = f64::from(frac).mul_add(fuel_range, slider_lo);
                game.update_fuel_slider(new_fuel);
            }
        }
    } else {
        bold_text("Single option", chart_x + 4.0, chart_y + chart_h / 2.0, FONT_SMALL, DIM_TEXT);
    }
    y += chart_h + 18.0;

    // --- LAUNCH / not enough fuel ---
    let can_launch = options_data.get(selected).is_some_and(|&(_, _, _, _, affordable)| affordable);
    if can_launch {
        if simple_button(px + 8.0, y, PANEL_W - 16.0, 30.0, "LAUNCH [Enter]", input) {
            game.launch_transfer();
        }
    } else {
        let fuel_needed = options_data.get(selected).map_or(0.0, |&(_, _, _, f, _)| f);
        let gap = (fuel_needed - game.ship.fuel).max(0.0);
        if gap > 0.0 {
            bold_text(
                &format!("Need {gap:.0} more kg fuel"),
                px + 8.0,
                y + 20.0,
                FONT_HEADING,
                DANGER,
            );
        } else {
            bold_text("Transfer not available", px + 8.0, y + 20.0, FONT_HEADING, DANGER);
        }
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
    let waiting = elapsed < 0.0;
    let progress = if waiting { 0.0 } else { (elapsed / total_time).clamp(0.0, 1.0) };
    let remaining = total_time - elapsed;

    let mut y = 5.0;
    let header =
        if waiting { format!("WAITING: {dest_name}") } else { format!("EN ROUTE: {dest_name}") };
    draw_panel_bg(px, y, PANEL_W, 200.0, &header);
    y += 34.0;

    // Progress bar
    draw_rectangle(px + 8.0, y, PANEL_W - 16.0, 22.0, Color::new(0.0, 0.1, 0.05, 1.0));
    draw_rectangle(px + 8.0, y, (PANEL_W - 16.0) * progress as f32, 22.0, BRIGHT);
    let progress_text = if waiting {
        format!("Departs in {}", Game::format_time(-elapsed))
    } else {
        format!("{:.0}%", progress * 100.0)
    };
    bold_text(
        &progress_text,
        px + PANEL_W / 2.0 - 15.0,
        y + 18.0,
        FONT_SUBHEAD,
        if waiting {
            DIM_TEXT
        } else if progress > 0.4 {
            BG
        } else {
            TEXT
        },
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

    let fuel_pct = game.ship.fuel / game.ship.fuel_capacity * 100.0;

    let status = format!("Fuel: {fuel_pct:.0}%  |  Ship: {}", game.ship.name);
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

    // Controls help (top right, above panel) — suppress when navcomputer is open
    if game.navcomputer.is_none() {
        let help_x = sw - PANEL_W - 280.0;
        bold_text("[Space] Pause  [+/-] Time warp", help_x, 28.0, FONT_BODY, DIM_TEXT);
        bold_text("[WASD] Pan  [Scroll] Zoom  [Tab] Panels", help_x, 48.0, FONT_BODY, DIM_TEXT);
        bold_text("[O] Options  [N] Route  [Esc] Menu", help_x, 68.0, FONT_BODY, DIM_TEXT);
    }
}

/// Draw the scenario selection screen.
pub fn draw_scenario_list(input: &InputState) -> ScenarioListResult {
    let sw = screen_width();
    let sh = screen_height();
    let cx = sw / 2.0;

    // Title
    bold_text("GRAVITY", cx - text_width("GRAVITY", FONT_TITLE) / 2.0, 50.0, FONT_TITLE, BRIGHT);
    let ver = format!("v{}", crate::VERSION);
    bold_text(&ver, cx - text_width(&ver, FONT_BODY) / 2.0, 75.0, FONT_BODY, DIM_TEXT);

    bold_text(
        "SCENARIOS",
        cx - text_width("SCENARIOS", FONT_SCREEN_TITLE) / 2.0,
        115.0,
        FONT_SCREEN_TITLE,
        BRIGHT,
    );
    let subtitle = "Playtest scenarios with hand-crafted setups";
    bold_text(subtitle, cx - text_width(subtitle, FONT_BODY) / 2.0, 145.0, FONT_BODY, DIM_TEXT);

    let scenarios = crate::scenario::scenarios();
    let mut y = 175.0;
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
    if simple_button(card_x, y, 100.0, 30.0, "QUIT", input) || input.is_key_pressed(KeyCode::Escape)
    {
        return ScenarioListResult::Quit;
    }

    // Version at bottom-right
    bold_text(&ver, sw - text_width(&ver, FONT_BODY) - 10.0, sh - 10.0, FONT_BODY, DIM_TEXT);

    ScenarioListResult::None
}

/// Process one game frame. Returns whether to return to menu.
pub fn run_game_frame(game: &mut Game, input: &InputState) -> FrameResult {
    let nc_was_open = game.navcomputer.is_some();
    handle_input(game, input);

    // N key to open navcomputer while docked with valid selection
    if input.is_key_pressed(KeyCode::N)
        && matches!(game.state, GameState::Docked)
        && game.navcomputer.is_none()
    {
        if let Some(sel) = game.selected_body {
            if game.docked_at != Some(sel) && game.system.bodies[sel].inhabited {
                let sw = screen_width();
                let sh = screen_height();
                game.open_navcomputer(sel, sw, sh);
            }
        }
    }

    // O key for suggestions while docked (not in navcomputer)
    if input.is_key_pressed(KeyCode::O)
        && matches!(game.state, GameState::Docked)
        && game.navcomputer.is_none()
    {
        if game.show_suggestions {
            game.show_suggestions = false;
        } else {
            game.compute_suggestions();
        }
    }
    let suggestions_consumed_esc = handle_suggestions_input(game, input);

    // Draw and handle pause/settings menus when open (before ESC check)
    if game.show_settings {
        return draw_settings_menu(game, input);
    }
    if game.show_pause_menu {
        return draw_pause_menu(game, input);
    }

    // Escape: open pause menu (unless navcomputer or suggestions consumed it)
    // Works from any game state (Docked, TransferSelect, InTransit)
    if input.is_key_pressed(KeyCode::Escape)
        && !game.show_suggestions
        && !suggestions_consumed_esc
        && !nc_was_open
    {
        game.show_pause_menu = true;
        game.paused = true;
        return FrameResult::Continue;
    }

    game.update(f64::from(input.frame_time()));

    // Camera follows the tracked object (body or ship)
    match game.camera_follow {
        Some(CameraFollow::Body(idx)) => {
            game.camera.center = game.timeline.body_position(idx, game.display_time());
        }
        Some(CameraFollow::Ship) => {
            game.camera.center = game.ship_position();
        }
        None => {}
    }

    clear_background(BG);
    draw_gravity_field(game);
    draw_system_map(game);
    if game.navcomputer.is_none() {
        draw_suggestions_trajectories(game);
    }
    draw_ship(game);
    draw_ui(game, input);
    if game.navcomputer.is_none() {
        draw_suggestions_panel(game);
    }
    draw_notifications(game);
    draw_hud(game);
    draw_loading_indicator(game);

    FrameResult::Continue
}

fn draw_loading_indicator(game: &Game) {
    if !game.has_active_workers() {
        return;
    }
    let dots = loading_dots();
    bold_text(&format!("COMPUTING{dots}"), 220.0, 28.0, FONT_BODY, WARNING);
}

/// Draw the pause menu overlay. Returns the appropriate `FrameResult`.
fn draw_pause_menu(game: &mut Game, input: &InputState) -> FrameResult {
    let sw = screen_width();
    let sh = screen_height();

    // Dim overlay
    draw_rectangle(0.0, 0.0, sw, sh, Color::new(0.0, 0.0, 0.0, 0.6));

    let menu_w = 280.0_f32;
    let btn_h = 40.0_f32;
    let gap = 12.0_f32;
    let n_buttons = 4.0_f32;
    let menu_h = n_buttons.mul_add(btn_h + gap, 60.0);
    let mx = (sw - menu_w) / 2.0;
    let my = (sh - menu_h) / 2.0;

    // Menu background
    draw_rectangle(mx, my, menu_w, menu_h, PANEL_BG);
    draw_rectangle_lines(mx, my, menu_w, menu_h, 1.0, BORDER);

    // Title
    bold_text("PAUSED", mx + menu_w / 2.0 - 40.0, my + 32.0, FONT_HEADING, BRIGHT);
    let mut y = my + 52.0;

    // Continue
    if simple_button(mx + 16.0, y, menu_w - 32.0, btn_h, "CONTINUE", input)
        || input.is_key_pressed(KeyCode::Escape)
    {
        game.show_pause_menu = false;
        game.paused = false;
        return FrameResult::Continue;
    }
    y += btn_h + gap;

    // Main Menu
    if simple_button(mx + 16.0, y, menu_w - 32.0, btn_h, "MAIN MENU", input) {
        game.show_pause_menu = false;
        return FrameResult::BackToMenu;
    }
    y += btn_h + gap;

    // Settings
    if simple_button(mx + 16.0, y, menu_w - 32.0, btn_h, "SETTINGS", input) {
        game.show_settings = true;
        return FrameResult::Continue;
    }
    y += btn_h + gap;

    // Quit
    if simple_button(mx + 16.0, y, menu_w - 32.0, btn_h, "QUIT", input) {
        return FrameResult::Quit;
    }

    FrameResult::Continue
}

/// Draw a horizontal slider and return the new value if dragged.
/// `range` is `(min, max)`.
#[allow(clippy::too_many_arguments)]
fn settings_slider(
    x: f32,
    y: f32,
    w: f32,
    label: &str,
    value: f32,
    range: (f32, f32),
    fmt: &str,
    input: &InputState,
) -> f32 {
    let (min, max) = range;
    bold_text(label, x, y + 14.0, FONT_SMALL, TEXT);

    let bar_x = x + 140.0;
    let bar_w = w - 200.0;
    let bar_h = 12.0_f32;
    let bar_y = y + 6.0;
    let span = max - min;

    // Track background
    draw_rectangle(bar_x, bar_y, bar_w, bar_h, Color::new(0.0, 0.1, 0.05, 1.0));
    draw_rectangle_lines(bar_x, bar_y, bar_w, bar_h, 1.0, BORDER);

    // Filled portion
    let frac = ((value - min) / span).clamp(0.0, 1.0);
    draw_rectangle(bar_x + 1.0, bar_y + 1.0, frac * (bar_w - 2.0), bar_h - 2.0, BORDER);

    // Value text
    let val_text = match fmt {
        "pct" => format!("{:.0}%", value * 100.0),
        "hz" => format!("{value:.0} Hz"),
        "x" => format!("{value:.1}x"),
        _ => format!("{value:.2}"),
    };
    bold_text(&val_text, bar_x + bar_w + 8.0, y + 14.0, FONT_SMALL, DIM_TEXT);

    // Interaction: click/drag on slider bar
    let (mx, my) = input.mouse_position();
    if input.is_mouse_button_down(MouseButton::Left)
        && mx >= bar_x
        && mx <= bar_x + bar_w
        && my >= bar_y - 4.0
        && my <= bar_y + bar_h + 4.0
    {
        let new_frac = ((mx - bar_x) / bar_w).clamp(0.0, 1.0);
        return new_frac.mul_add(span, min);
    }
    value
}

/// Draw the settings menu overlay. Returns the appropriate `FrameResult`.
fn draw_settings_menu(game: &mut Game, input: &InputState) -> FrameResult {
    let sw = screen_width();
    let sh = screen_height();

    // Dim overlay
    draw_rectangle(0.0, 0.0, sw, sh, Color::new(0.0, 0.0, 0.0, 0.6));

    let menu_w = 440.0_f32;
    let menu_h = 340.0_f32;
    let mx = (sw - menu_w) / 2.0;
    let my = (sh - menu_h) / 2.0;

    // Panel background
    draw_rectangle(mx, my, menu_w, menu_h, PANEL_BG);
    draw_rectangle_lines(mx, my, menu_w, menu_h, 1.0, BORDER);

    // Title
    bold_text("SETTINGS", mx + menu_w / 2.0 - 52.0, my + 30.0, FONT_HEADING, BRIGHT);

    let mut cfg = game.music_config();
    let mut changed = false;
    let pad = 16.0_f32;
    let row_h = 32.0_f32;
    let slider_w = (-2.0_f32).mul_add(pad, menu_w);
    let mut y = my + 48.0;

    // Master Volume
    let new_vol = settings_slider(
        mx + pad,
        y,
        slider_w,
        "Volume",
        cfg.master_volume,
        (0.0, 1.0),
        "pct",
        input,
    );
    changed |= (new_vol - cfg.master_volume).abs() > f32::EPSILON;
    cfg.master_volume = new_vol;
    y += row_h;

    // Drone Volume
    let new_drone =
        settings_slider(mx + pad, y, slider_w, "Drone", cfg.drone_volume, (0.0, 1.0), "pct", input);
    changed |= (new_drone - cfg.drone_volume).abs() > f32::EPSILON;
    cfg.drone_volume = new_drone;
    y += row_h;

    // Root Note
    let new_root = settings_slider(
        mx + pad,
        y,
        slider_w,
        "Root Note",
        cfg.root_note,
        (55.0, 880.0),
        "hz",
        input,
    );
    changed |= (new_root - cfg.root_note).abs() > f32::EPSILON;
    cfg.root_note = new_root;
    y += row_h;

    // Tempo Scale
    let new_tempo = settings_slider(
        mx + pad,
        y,
        slider_w,
        "Tempo",
        cfg.tempo_scale as f32,
        (0.5, 4.0),
        "x",
        input,
    );
    changed |= (new_tempo - cfg.tempo_scale as f32).abs() > f32::EPSILON;
    cfg.tempo_scale = f64::from(new_tempo);
    y += row_h;

    // Doppler Intensity (speed of sound: lower = more doppler)
    // Expose as a 0-2 "intensity" slider that maps inversely to speed_of_sound
    let doppler_intensity = (1_000_000.0 / cfg.speed_of_sound).clamp(0.0, 2.0) as f32;
    let new_doppler =
        settings_slider(mx + pad, y, slider_w, "Doppler", doppler_intensity, (0.0, 2.0), "", input);
    changed |= (new_doppler - doppler_intensity).abs() > f32::EPSILON;
    cfg.speed_of_sound = 1_000_000.0 / f64::from(new_doppler.max(0.01));
    y += row_h;

    // Scale Type toggle
    bold_text("Scale", mx + pad, y + 14.0, FONT_SMALL, TEXT);
    let btn_w = 100.0_f32;
    let major_x = mx + 140.0;
    let minor_x = major_x + btn_w + 8.0;
    let is_major = cfg.scale_type == ScaleType::MajorPentatonic;
    if toggle_button(major_x, y, btn_w, 24.0, "MAJOR", is_major, input) && !is_major {
        cfg.scale_type = ScaleType::MajorPentatonic;
        changed = true;
    }
    if toggle_button(minor_x, y, btn_w, 24.0, "MINOR", !is_major, input) && is_major {
        cfg.scale_type = ScaleType::MinorPentatonic;
        changed = true;
    }
    y += row_h + 12.0;

    // Apply changes
    if changed {
        game.apply_music_config(cfg);
    }

    // Back button
    let btn_h = 36.0_f32;
    if simple_button(mx + pad, y, (-2.0_f32).mul_add(pad, menu_w), btn_h, "BACK", input)
        || input.is_key_pressed(KeyCode::Escape)
    {
        game.show_settings = false;
    }

    FrameResult::Continue
}

/// A toggle-style button that appears highlighted when active.
fn toggle_button(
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
        Color::new(0.0, 0.3, 0.15, 0.95)
    } else if hovered {
        Color::new(0.0, 0.15, 0.08, 0.9)
    } else {
        Color::new(0.0, 0.06, 0.03, 0.9)
    };
    draw_rectangle(x, y, w, h, bg);
    let border = if active { BRIGHT } else { BORDER };
    draw_rectangle_lines(x, y, w, h, 1.0, border);
    let color = if active { BRIGHT } else { DIM_TEXT };
    let tw = text_width(label, FONT_SMALL);
    bold_text(label, x + (w - tw) / 2.0, h.mul_add(0.72, y), FONT_SMALL, color);
    hovered && input.is_mouse_button_pressed(MouseButton::Left)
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
