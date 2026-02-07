use macroquad::prelude::*;

use crate::game::{Game, GameState, UiPanel};
use crate::orbit::AU;
use crate::ship::{UpgradeType, ALL_UPGRADES};
use crate::world::BodyType;

const BG: Color = Color::new(0.02, 0.02, 0.05, 1.0);
const TEXT: Color = Color::new(0.0, 0.85, 0.4, 1.0);
const DIM_TEXT: Color = Color::new(0.0, 0.4, 0.2, 1.0);
const BRIGHT: Color = Color::new(0.0, 1.0, 0.5, 1.0);
const WARNING: Color = Color::new(1.0, 0.8, 0.0, 1.0);
const DANGER: Color = Color::new(1.0, 0.2, 0.2, 1.0);
const PANEL_BG: Color = Color::new(0.0, 0.05, 0.1, 0.92);
const BORDER: Color = Color::new(0.0, 0.6, 0.3, 0.8);
const ORBIT_DIM: Color = Color::new(0.15, 0.15, 0.25, 0.4);
const TRAJECTORY: Color = Color::new(1.0, 0.9, 0.2, 0.7);
const SHIP_COLOR: Color = Color::new(0.0, 1.0, 1.0, 1.0);

const PANEL_W: f32 = 340.0;
const FONT_SIZE: f32 = 16.0;
const LINE_H: f32 = 20.0;

pub async fn run_game_loop(game: &mut Game) {
    loop {
        handle_input(game);
        game.update(f64::from(get_frame_time()));
        clear_background(BG);
        draw_system_map(game);
        draw_ship(game);
        draw_ui(game);
        draw_notifications(game);
        draw_hud(game);
        next_frame().await;
    }
}

fn handle_input(game: &mut Game) {
    let sw = screen_width();
    let sh = screen_height();

    // Zoom with scroll wheel
    let scroll = mouse_wheel().1;
    if scroll != 0.0 {
        let factor = if scroll > 0.0 { 0.8 } else { 1.25 };
        game.camera.target_zoom *= factor;
        game.camera.target_zoom =
            game.camera.target_zoom.clamp(AU * 0.0001 / 600.0, AU * 100.0 / 600.0);
    }

    // Pan with right mouse button or WASD
    if is_mouse_button_down(MouseButton::Right) {
        let delta = mouse_delta_position();
        game.camera.center.x -= f64::from(delta.x) * game.camera.zoom;
        game.camera.center.y += f64::from(delta.y) * game.camera.zoom;
    }

    let pan_speed = game.camera.zoom * 400.0;
    let dt = f64::from(get_frame_time());
    if is_key_down(KeyCode::W) || is_key_down(KeyCode::Up) {
        game.camera.center.y += pan_speed * dt;
    }
    if is_key_down(KeyCode::S) || is_key_down(KeyCode::Down) {
        game.camera.center.y -= pan_speed * dt;
    }
    if is_key_down(KeyCode::A) || is_key_down(KeyCode::Left) {
        game.camera.center.x -= pan_speed * dt;
    }
    if is_key_down(KeyCode::D) || is_key_down(KeyCode::Right) {
        game.camera.center.x += pan_speed * dt;
    }

    // Time controls
    if is_key_pressed(KeyCode::Space) {
        game.paused = !game.paused;
    }
    if is_key_pressed(KeyCode::Equal) || is_key_pressed(KeyCode::KpAdd) {
        game.time_warp = (game.time_warp * 2.0).min(100_000.0);
    }
    if is_key_pressed(KeyCode::Minus) || is_key_pressed(KeyCode::KpSubtract) {
        game.time_warp = (game.time_warp / 2.0).max(1.0);
    }

    // Escape to cancel transfer select
    if is_key_pressed(KeyCode::Escape) {
        game.cancel_transfer();
    }

    // Tab cycle panels
    if is_key_pressed(KeyCode::Tab) && matches!(game.state, GameState::Docked) {
        game.ui_panel = match &game.ui_panel {
            Some(UiPanel::Market) => Some(UiPanel::Events),
            Some(UiPanel::Events) => Some(UiPanel::Upgrades),
            Some(UiPanel::Upgrades) => Some(UiPanel::Missions),
            Some(UiPanel::Missions) | None => Some(UiPanel::Market),
        };
    }

    // Enter to launch
    if is_key_pressed(KeyCode::Enter) {
        game.launch_transfer();
    }

    // R to refuel
    if is_key_pressed(KeyCode::R) && matches!(game.state, GameState::Docked) {
        game.refuel();
    }

    // Click on body to select (only if not clicking on the panel)
    if is_mouse_button_pressed(MouseButton::Left) {
        let (mx, my) = mouse_position();
        // Don't handle clicks on the right panel area
        if mx < sw - PANEL_W - 10.0 {
            handle_body_click(game, mx, my, sw, sh);
        }
    }

    // Trade amount adjustment
    if is_key_pressed(KeyCode::Key1) {
        game.trade_amount = 10.0;
    }
    if is_key_pressed(KeyCode::Key2) {
        game.trade_amount = 50.0;
    }
    if is_key_pressed(KeyCode::Key3) {
        game.trade_amount = 100.0;
    }
    if is_key_pressed(KeyCode::Key4) {
        game.trade_amount = 500.0;
    }
}

fn handle_body_click(game: &mut Game, mx: f32, my: f32, sw: f32, sh: f32) {
    let click_world = game.camera.screen_to_world(mx, my, sw, sh);
    let mut closest_idx = None;
    let mut closest_dist = f64::MAX;

    for (i, body) in game.system.bodies.iter().enumerate() {
        if !body.inhabited && body.body_type != BodyType::Star {
            continue;
        }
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
        if matches!(game.state, GameState::Docked) && game.system.bodies[idx].inhabited {
            game.select_destination(idx);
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

    // Draw orbits
    for body in &game.system.bodies {
        if let (Some(orbit), Some(parent_idx)) = (&body.orbit, body.parent) {
            let parent_pos = game.system.body_position(parent_idx, time);
            let (px, py) = game.camera.world_to_screen(parent_pos, sw, sh);

            // Only draw if orbit is visible on screen
            let orbit_radius_px = (orbit.semi_major_axis / game.camera.zoom) as f32;
            if orbit_radius_px > 3.0 && orbit_radius_px < sw * 2.0 {
                draw_orbit_ellipse(
                    px,
                    py,
                    orbit.semi_major_axis,
                    orbit.eccentricity,
                    orbit.argument_of_periapsis,
                    game.camera.zoom,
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
            draw_text(&body.name, bx + size + 5.0, by + 4.0, 14.0, label_color);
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
}

fn draw_orbit_ellipse(
    cx: f32,
    cy: f32,
    semi_major: f64,
    eccentricity: f64,
    arg_peri: f64,
    zoom: f64,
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

        draw_line(ecx + rx0, ecy + ry0, ecx + rx1, ecy + ry1, 1.0, ORBIT_DIM);
    }
}

fn draw_trajectory(waypoints: &[glam::DVec2], game: &Game, color: Color) {
    let sw = screen_width();
    let sh = screen_height();
    for pair in waypoints.windows(2) {
        let (x0, y0) = game.camera.world_to_screen(pair[0], sw, sh);
        let (x1, y1) = game.camera.world_to_screen(pair[1], sw, sh);
        draw_line(x0, y0, x1, y1, 1.5, color);
    }
}

fn draw_ship(game: &Game) {
    let sw = screen_width();
    let sh = screen_height();
    let pos = game.ship_position();
    let (sx, sy) = game.camera.world_to_screen(pos, sw, sh);

    // Draw ship as a small diamond
    let s = 6.0;
    draw_line(sx, sy - s, sx + s, sy, 1.5, SHIP_COLOR);
    draw_line(sx + s, sy, sx, sy + s, 1.5, SHIP_COLOR);
    draw_line(sx, sy + s, sx - s, sy, 1.5, SHIP_COLOR);
    draw_line(sx - s, sy, sx, sy - s, 1.5, SHIP_COLOR);

    if matches!(game.state, GameState::InTransit { .. }) {
        // Engine glow
        draw_circle(sx, sy, 3.0, Color::new(0.0, 0.8, 1.0, 0.4));
    }
}

fn draw_ui(game: &mut Game) {
    let sw = screen_width();
    let sh = screen_height();
    let px = sw - PANEL_W - 5.0;

    match &game.state {
        GameState::Docked => {
            draw_docked_ui(game, px, sh);
        }
        GameState::TransferSelect { .. } => {
            draw_transfer_select_ui(game, px, sh);
        }
        GameState::InTransit { .. } => {
            draw_transit_ui(game, px, sh);
        }
    }
}

fn draw_panel_bg(x: f32, y: f32, w: f32, h: f32, title: &str) {
    draw_rectangle(x, y, w, h, PANEL_BG);
    draw_rectangle_lines(x, y, w, h, 1.5, BORDER);
    draw_text(title, x + 8.0, y + 18.0, 18.0, BRIGHT);
}

fn simple_button(x: f32, y: f32, w: f32, h: f32, label: &str) -> bool {
    let (mx, my) = mouse_position();
    let hovered = mx >= x && mx <= x + w && my >= y && my <= y + h;
    let bg =
        if hovered { Color::new(0.0, 0.2, 0.1, 0.9) } else { Color::new(0.0, 0.08, 0.05, 0.9) };
    draw_rectangle(x, y, w, h, bg);
    draw_rectangle_lines(x, y, w, h, 1.0, BORDER);
    draw_text(label, x + 4.0, y + h - 5.0, FONT_SIZE, TEXT);
    hovered && is_mouse_button_pressed(MouseButton::Left)
}

fn draw_docked_ui(game: &mut Game, px: f32, sh: f32) {
    let Some(body_idx) = game.docked_at else {
        return;
    };
    let body = &game.system.bodies[body_idx];

    // Location header
    let mut y = 5.0;
    draw_panel_bg(px, y, PANEL_W, 70.0, &format!("DOCKED: {}", body.name));
    y += 28.0;
    if let Some(settlement) = body.settlement {
        draw_text(&format!("Type: {}", settlement.name()), px + 8.0, y + LINE_H, FONT_SIZE, TEXT);
    }
    y = 80.0;

    // Tab buttons
    let tabs = ["Market", "Events", "Upgrades", "Missions"];
    let tab_w = PANEL_W / tabs.len() as f32;
    for (i, &tab) in tabs.iter().enumerate() {
        let tx = tab_w.mul_add(i as f32, px);
        let active = matches!(
            (&game.ui_panel, i),
            (Some(UiPanel::Market), 0)
                | (Some(UiPanel::Events), 1)
                | (Some(UiPanel::Upgrades), 2)
                | (Some(UiPanel::Missions), 3)
        );
        let bg = if active {
            Color::new(0.0, 0.15, 0.08, 0.9)
        } else {
            Color::new(0.0, 0.05, 0.03, 0.9)
        };
        draw_rectangle(tx, y, tab_w, 22.0, bg);
        draw_rectangle_lines(tx, y, tab_w, 22.0, 1.0, BORDER);
        let tc = if active { BRIGHT } else { DIM_TEXT };
        draw_text(tab, tx + 4.0, y + 16.0, 14.0, tc);
        if is_mouse_button_pressed(MouseButton::Left) {
            let (mx, my) = mouse_position();
            if mx >= tx && mx <= tx + tab_w && my >= y && my <= y + 22.0 {
                game.ui_panel = Some(match i {
                    0 => UiPanel::Market,
                    1 => UiPanel::Events,
                    2 => UiPanel::Upgrades,
                    _ => UiPanel::Missions,
                });
            }
        }
    }
    y += 27.0;

    match &game.ui_panel {
        Some(UiPanel::Market) => draw_market_panel(game, px, y, sh),
        Some(UiPanel::Events) => draw_events_panel(game, px, y, sh),
        Some(UiPanel::Upgrades) => draw_upgrades_panel(game, px, y, sh),
        Some(UiPanel::Missions) => draw_missions_panel(game, px, y, sh),
        None => {}
    }
}

fn draw_market_panel(game: &mut Game, px: f32, mut y: f32, sh: f32) {
    let Some(body_idx) = game.docked_at else {
        return;
    };

    let panel_h = sh - y - 5.0;
    draw_panel_bg(px, y, PANEL_W, panel_h, "MARKET");
    y += 25.0;

    // Trade amount selector
    draw_text(
        &format!("Trade: {} kg  [1]10 [2]50 [3]100 [4]500", game.trade_amount),
        px + 8.0,
        y + LINE_H,
        13.0,
        DIM_TEXT,
    );
    y += LINE_H + 5.0;

    // Refuel button
    let fuel_pct = game.ship.fuel / game.ship.fuel_capacity * 100.0;
    if simple_button(
        px + 8.0,
        y,
        PANEL_W - 16.0,
        20.0,
        &format!(
            "REFUEL (Fuel: {:.0}% | {:.0}/{:.0} kg)",
            fuel_pct, game.ship.fuel, game.ship.fuel_capacity
        ),
    ) {
        game.refuel();
    }
    y += 25.0;

    // Column headers
    draw_text("Resource", px + 8.0, y + 14.0, 13.0, DIM_TEXT);
    draw_text("Buy", px + 130.0, y + 14.0, 13.0, DIM_TEXT);
    draw_text("Sell", px + 180.0, y + 14.0, 13.0, DIM_TEXT);
    draw_text("Have", px + 230.0, y + 14.0, 13.0, DIM_TEXT);
    y += 18.0;

    // Clone market data to avoid borrow issues
    let market_entries = game.system.bodies[body_idx].market.as_ref().map(|m| m.entries.clone());

    if let Some(entries) = market_entries {
        for entry in &entries {
            if y > sh - 30.0 {
                break;
            }
            let have = game.ship.cargo_amount(entry.resource);
            let name = entry.resource.name();
            let short_name = if name.len() > 12 { &name[..12] } else { name };

            draw_text(short_name, px + 8.0, y + 14.0, 13.0, TEXT);
            draw_text(&format!("{:.1}", entry.buy_price), px + 130.0, y + 14.0, 13.0, TEXT);
            draw_text(&format!("{:.1}", entry.sell_price), px + 180.0, y + 14.0, 13.0, TEXT);
            draw_text(&format!("{have:.0}"), px + 230.0, y + 14.0, 13.0, TEXT);

            if simple_button(px + 275.0, y, 25.0, 18.0, "B") {
                game.buy_resource(entry.resource);
            }
            if simple_button(px + 305.0, y, 25.0, 18.0, "S") {
                game.sell_resource(entry.resource);
            }
            y += LINE_H;
        }
    }
}

fn draw_events_panel(game: &mut Game, px: f32, mut y: f32, sh: f32) {
    let panel_h = sh - y - 5.0;
    draw_panel_bg(px, y, PANEL_W, panel_h, "EVENTS");
    y += 25.0;

    if game.available_events.is_empty() {
        draw_text("No events available", px + 8.0, y + LINE_H, FONT_SIZE, DIM_TEXT);
        return;
    }

    // Clone to avoid borrow issues
    let events: Vec<String> = game.available_events.iter().map(|e| e.description.clone()).collect();

    let mut to_accept = None;
    for (i, desc) in events.iter().enumerate() {
        if y > sh - 40.0 {
            break;
        }
        // Word wrap the description
        let lines = wrap_text(desc, PANEL_W - 50.0, 13.0);
        for line in &lines {
            draw_text(line, px + 8.0, y + 14.0, 13.0, TEXT);
            y += LINE_H * 0.8;
        }
        if simple_button(px + PANEL_W - 55.0, LINE_H.mul_add(-0.5, y), 45.0, 18.0, "Accept") {
            to_accept = Some(i);
        }
        y += LINE_H;
        draw_line(px + 8.0, y, px + PANEL_W - 8.0, y, 0.5, DIM_TEXT);
        y += 5.0;
    }

    if let Some(idx) = to_accept {
        game.accept_event(idx);
    }
}

fn draw_upgrades_panel(game: &mut Game, px: f32, mut y: f32, sh: f32) {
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

        draw_text(&format!("{} (Lv {})", upgrade.name(), level), px + 8.0, y + 14.0, 14.0, TEXT);
        y += LINE_H;
        draw_text(&format!("  {}", upgrade.description(level)), px + 8.0, y + 14.0, 13.0, DIM_TEXT);
        y += LINE_H;

        if let Some(cost) = game.ship.upgrade_cost(upgrade) {
            let can_afford = game.ship.credits >= cost;
            let label = format!("Upgrade: {cost:.0} cr");
            let color = if can_afford { TEXT } else { DANGER };
            draw_text(&label, px + 8.0, y + 14.0, 13.0, color);
            if can_afford && simple_button(px + PANEL_W - 70.0, y, 60.0, 18.0, "BUY") {
                game.apply_upgrade(upgrade);
            }
        } else {
            draw_text("  MAX LEVEL", px + 8.0, y + 14.0, 13.0, WARNING);
        }
        y += LINE_H + 5.0;
    }
}

fn draw_missions_panel(game: &Game, px: f32, mut y: f32, sh: f32) {
    let panel_h = sh - y - 5.0;
    draw_panel_bg(px, y, PANEL_W, panel_h, "ACTIVE MISSIONS");
    y += 25.0;

    if game.active_missions.is_empty() {
        draw_text("No active missions", px + 8.0, y + LINE_H, FONT_SIZE, DIM_TEXT);
        return;
    }

    for mission in &game.active_missions {
        if y > sh - 40.0 {
            break;
        }
        let lines = wrap_text(&mission.description, PANEL_W - 20.0, 13.0);
        for line in &lines {
            draw_text(line, px + 8.0, y + 14.0, 13.0, TEXT);
            y += LINE_H * 0.8;
        }
        y += LINE_H;
    }
}

fn draw_transfer_select_ui(game: &mut Game, px: f32, sh: f32) {
    // We need to extract the data we need before mutably borrowing game
    let (to, selected, options_data) = match &game.state {
        GameState::TransferSelect { to, options, selected } => {
            let data: Vec<(String, f64, f64, f64, bool)> = options
                .iter()
                .map(|o| (o.label.clone(), o.delta_v, o.travel_time, o.fuel_required, o.affordable))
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

    for (i, (label, dv, travel_time, fuel_req, affordable)) in options_data.iter().enumerate() {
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
        draw_text(&format!("{marker} {label}"), px + 8.0, y + 14.0, 14.0, color);
        draw_text(
            &format!(
                "  dv: {}  time: {}  fuel: {:.0}kg",
                Game::format_delta_v(*dv),
                Game::format_time(*travel_time),
                fuel_req
            ),
            px + 8.0,
            y + 28.0,
            12.0,
            if *affordable { DIM_TEXT } else { DANGER },
        );

        // Click to select
        if is_mouse_button_pressed(MouseButton::Left) {
            let (mx, my) = mouse_position();
            if mx >= px && mx <= px + PANEL_W && my >= y && my <= y + 35.0 {
                if let GameState::TransferSelect { ref mut selected, .. } = game.state {
                    *selected = i;
                }
            }
        }

        y += 38.0;
    }

    // Launch button
    y += 5.0;
    let can_launch = options_data.get(selected).is_some_and(|(_, _, _, _, affordable)| *affordable);
    if can_launch {
        if simple_button(px + 8.0, y, PANEL_W - 16.0, 25.0, "LAUNCH [Enter]") {
            game.launch_transfer();
        }
    } else {
        draw_text("Insufficient fuel", px + 8.0, y + 16.0, FONT_SIZE, DANGER);
    }

    y += 30.0;
    if simple_button(px + 8.0, y, PANEL_W - 16.0, 25.0, "CANCEL [Esc]") {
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
    draw_panel_bg(px, y, PANEL_W, 160.0, &format!("EN ROUTE: {dest_name}"));
    y += 30.0;

    // Progress bar
    draw_rectangle(px + 8.0, y, PANEL_W - 16.0, 14.0, Color::new(0.0, 0.1, 0.05, 1.0));
    draw_rectangle(px + 8.0, y, (PANEL_W - 16.0) * progress as f32, 14.0, BRIGHT);
    draw_text(
        &format!("{:.0}%", progress * 100.0),
        px + PANEL_W / 2.0 - 15.0,
        y + 12.0,
        13.0,
        if progress > 0.4 { BG } else { TEXT },
    );
    y += 22.0;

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
    let mut y = screen_height() - 50.0;
    for (msg, t) in game.notifications.iter().rev().take(3) {
        let alpha = t.clamp(0.0, 1.0) as f32;
        let color = Color::new(0.0, 1.0, 0.5, alpha);
        draw_text(msg, 10.0, y, 18.0, color);
        y -= 24.0;
    }
}

fn draw_hud(game: &Game) {
    let sw = screen_width();

    // Top-left: game time
    draw_text(&format!("Time: {}", Game::format_time(game.time)), 10.0, 20.0, 16.0, DIM_TEXT);
    if game.paused {
        draw_text("PAUSED", 10.0, 38.0, 16.0, WARNING);
    } else {
        draw_text(&format!("Warp: {:.0}x", game.time_warp), 10.0, 38.0, 16.0, DIM_TEXT);
    }

    // Bottom status bar
    let bar_y = screen_height() - 22.0;
    draw_rectangle(0.0, bar_y, sw, 22.0, Color::new(0.0, 0.03, 0.06, 0.9));
    draw_line(0.0, bar_y, sw, bar_y, 1.0, BORDER);

    let credits = game.ship.credits;
    let fuel_pct = game.ship.fuel / game.ship.fuel_capacity * 100.0;
    let cargo_used = game.ship.cargo_mass();
    let cargo_cap = game.ship.cargo_capacity;

    let status = format!(
        "Credits: {credits:.0}  |  Fuel: {fuel_pct:.0}%  |  Cargo: {cargo_used:.0}/{cargo_cap:.0} kg  |  Ship: {}",
        game.ship.name
    );
    draw_text(&status, 10.0, bar_y + 16.0, 14.0, TEXT);

    // Controls help (top right, above panel)
    let help_x = sw - PANEL_W - 200.0;
    draw_text("[Space] Pause  [+/-] Time warp", help_x, 20.0, 12.0, DIM_TEXT);
    draw_text("[WASD] Pan  [Scroll] Zoom  [Tab] Panels", help_x, 34.0, 12.0, DIM_TEXT);
    draw_text("[R] Refuel  [1-4] Trade amount", help_x, 48.0, 12.0, DIM_TEXT);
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
