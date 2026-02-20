//! Route renderer: game-engine screenshots for transfer report.
//!
//! Uses macroquad under xvfb to render system maps, transfer select views,
//! and transit frame sequences as PNG files.
//!
//! Usage: `route-renderer <scenario> <output_dir> [--effort normal|high|extreme]`

use glam::DVec2;
use gravity_game::test_harness::{
    init_font, run_game_frame, scenarios, BurnMarker, Game, GameState, InputState, PlannerConfig,
    Trajectory, TransferOption,
};
use macroquad::prelude::*;
use std::path::Path;

const RENDER_WIDTH: i32 = 1920;
const RENDER_HEIGHT: i32 = 1080;

fn renderer_conf() -> Conf {
    Conf {
        window_title: "Route Renderer".to_string(),
        window_width: RENDER_WIDTH,
        window_height: RENDER_HEIGHT,
        window_resizable: false,
        ..Default::default()
    }
}

/// Save raw RGBA pixel data as a PNG file (flipped vertically).
///
/// macroquad's `get_screen_data()` returns pixels in OpenGL order (bottom-to-top).
/// We flip rows so the PNG is right-side-up.
fn save_png(path: &Path, bytes: &[u8], width: u32, height: u32) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).ok();
    }
    // Flip vertically: OpenGL framebuffer is bottom-to-top
    let row_bytes = (width * 4) as usize;
    let mut flipped = Vec::with_capacity(bytes.len());
    for row in (0..height as usize).rev() {
        let start = row * row_bytes;
        flipped.extend_from_slice(&bytes[start..start + row_bytes]);
    }

    let file = std::fs::File::create(path).unwrap();
    let mut encoder = png::Encoder::new(file, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().unwrap();
    writer.write_image_data(&flipped).unwrap();
}

/// Capture the current frame's back-buffer and save as PNG.
fn capture_and_save(path: &Path) {
    let image = get_screen_data();
    let width = image.width() as u32;
    let height = image.height() as u32;
    save_png(path, &image.bytes, width, height);
}

/// Render one frame of the game and capture it.
async fn render_frame(game: &mut Game, path: &Path) {
    let input = InputState::empty(0.016);
    clear_background(Color::new(0.02, 0.02, 0.05, 1.0));
    run_game_frame(game, &input);
    capture_and_save(path);
    next_frame().await;
}

/// Set camera to show the full system with some padding.
fn zoom_to_system(game: &mut Game) {
    let mut max_r = 0.0_f64;
    for (i, body) in game.system.bodies.iter().enumerate() {
        if body.orbit.is_some() {
            let pos = game.system.body_position(i, game.time);
            max_r = max_r.max(pos.length());
        }
    }
    let sw = f64::from(screen_width());
    game.camera.center = DVec2::ZERO;
    // Scale so the outermost orbit fits in ~80% of the screen
    game.camera.zoom = max_r * 2.5 / sw;
    game.camera.target_zoom = game.camera.zoom;
}

/// Set camera to show both departure and arrival orbits.
fn zoom_to_pair(game: &mut Game, from_idx: usize, to_idx: usize) {
    let from_pos = game.system.body_position(from_idx, game.time);
    let to_pos = game.system.body_position(to_idx, game.time);
    let center = (from_pos + to_pos) * 0.5;
    let dist = from_pos.distance(to_pos);
    let sw = f64::from(screen_width());
    game.camera.center = center;
    game.camera.zoom = dist * 1.8 / sw;
    game.camera.target_zoom = game.camera.zoom;
}

/// Create a mock transfer between two positions for rendering when no real options exist.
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
        finishing_waypoints: vec![],
        finishing_burn_frac: 1.0,
    }
}

/// Select interesting transfers from a list: cheapest, fastest, slingshots, and one mid-range.
fn select_interesting(options: &[TransferOption]) -> Vec<usize> {
    if options.is_empty() {
        return vec![];
    }
    let mut selected = Vec::new();

    // Cheapest by fuel
    if let Some(cheapest) = options
        .iter()
        .enumerate()
        .filter(|(_, o)| o.affordable)
        .min_by(|(_, a), (_, b)| a.fuel_required.partial_cmp(&b.fuel_required).unwrap())
    {
        selected.push(cheapest.0);
    }

    // Fastest by travel time
    if let Some(fastest) = options
        .iter()
        .enumerate()
        .filter(|(_, o)| o.affordable)
        .min_by(|(_, a), (_, b)| a.travel_time.partial_cmp(&b.travel_time).unwrap())
    {
        if !selected.contains(&fastest.0) {
            selected.push(fastest.0);
        }
    }

    // Any slingshot transfers
    for (i, opt) in options.iter().enumerate() {
        if !opt.via_bodies.is_empty() && !selected.contains(&i) {
            selected.push(i);
        }
    }

    // One mid-range option if we have at least 3 affordable options
    let affordable: Vec<usize> =
        options.iter().enumerate().filter(|(_, o)| o.affordable).map(|(i, _)| i).collect();
    if affordable.len() >= 3 {
        let mid_idx = affordable[affordable.len() / 2];
        if !selected.contains(&mid_idx) {
            selected.push(mid_idx);
        }
    }

    // Cap at 5
    selected.truncate(5);
    selected
}

/// Parsed CLI arguments.
struct Args {
    scenario: String,
    output_dir: String,
    effort: String,
}

fn parse_args() -> Args {
    let args: Vec<String> = std::env::args().collect();
    let Some(scenario) = args.get(1).cloned() else {
        let all = scenarios();
        eprintln!("Usage: route-renderer <scenario> <output_dir> [--effort normal|high|extreme]");
        eprintln!("Available: {}", all.iter().map(|s| s.id).collect::<Vec<_>>().join(", "));
        std::process::exit(1);
    };
    let output_dir = args.get(2).cloned().unwrap_or_else(|| "reports/output".to_string());
    let mut effort = "normal".to_string();
    for (i, arg) in args.iter().enumerate() {
        if arg == "--effort" {
            if let Some(val) = args.get(i + 1) {
                effort.clone_from(val);
            }
        }
    }
    Args { scenario, output_dir, effort }
}

/// Effort levels for offline rendering — matches `route_survey` effort levels.
/// Much higher than the in-game planner's real-time defaults.
fn make_config(effort: &str) -> PlannerConfig {
    match effort {
        "high" => PlannerConfig {
            n_depart: 100,
            n_arrive: 100,
            n_single_flyby: 20_000,
            n_double_flyby: 10_000,
            n_refine: 30,
            n_display: 20,
            ..PlannerConfig::default()
        },
        "extreme" => PlannerConfig {
            n_depart: 200,
            n_arrive: 200,
            n_single_flyby: 50_000,
            n_double_flyby: 25_000,
            n_refine: 50,
            n_display: 30,
            ..PlannerConfig::default()
        },
        _ => PlannerConfig {
            n_depart: 50,
            n_arrive: 50,
            n_single_flyby: 10_000,
            n_double_flyby: 5000,
            n_refine: 15,
            n_display: 15,
            ..PlannerConfig::default()
        },
    }
}

#[macroquad::main(renderer_conf)]
async fn main() {
    let cli = parse_args();
    let all_scenarios = scenarios();
    let Some(scenario) = all_scenarios.iter().find(|s| s.id == cli.scenario) else {
        eprintln!("Unknown scenario: {}", cli.scenario);
        std::process::exit(1);
    };

    // Initialise GL context and font
    next_frame().await;
    init_font();

    let output_dir = Path::new(&cli.output_dir);
    std::fs::create_dir_all(output_dir).ok();

    let config = make_config(&cli.effort);

    // Build game
    let mut game = (scenario.build)();
    let inhabited = game.system.inhabited_indices();

    // =================================================================
    // 1. System map
    // =================================================================
    eprintln!("Rendering system map...");
    zoom_to_system(&mut game);
    render_frame(&mut game, &output_dir.join("system_map.png")).await;

    // =================================================================
    // 2. Transfer select views for each route pair
    // =================================================================
    for (fi, &from_idx) in inhabited.iter().enumerate() {
        for &to_idx in &inhabited[fi + 1..] {
            for &(a, b) in &[(from_idx, to_idx), (to_idx, from_idx)] {
                let from_name = game.system.bodies[a].name.replace(' ', "_").to_lowercase();
                let to_name = game.system.bodies[b].name.replace(' ', "_").to_lowercase();
                let pair_label = format!("{from_name}_to_{to_name}");

                eprintln!(
                    "Computing transfers: {} -> {}...",
                    game.system.bodies[a].name, game.system.bodies[b].name
                );

                // Compute transfers using the planner
                let pair_config = config.clone().for_transfer(&game.system, a, b);
                let options = gravity_game::test_harness::plan_route(
                    &game.system,
                    &game.ship,
                    a,
                    b,
                    game.time,
                    None,
                    &pair_config,
                );

                let interesting = select_interesting(&options);

                if interesting.is_empty() {
                    eprintln!("  No affordable transfers found, using mock");
                    // Use a mock transfer for rendering
                    let from_pos = game.system.body_position(a, game.time);
                    let to_pos = game.system.body_position(b, game.time);
                    let opt = mock_transfer(from_pos, to_pos);
                    let fuel_req = opt.fuel_required;
                    game.docked_at = Some(a);
                    game.state = GameState::TransferSelect {
                        to: b,
                        options: vec![opt],
                        selected: 0,
                        computed_at: game.time,
                        fuel_slider: fuel_req,
                        fuel_min: fuel_req,
                        fuel_max: game.ship.fuel,
                    };
                    zoom_to_pair(&mut game, a, b);
                    let path = output_dir.join(format!("transfer_{pair_label}_mock.png"));
                    render_frame(&mut game, &path).await;
                    game.state = GameState::Docked;
                    continue;
                }

                for (ni, &opt_idx) in interesting.iter().enumerate() {
                    let opt = &options[opt_idx];
                    let fuel_req = opt.fuel_required;
                    game.docked_at = Some(a);
                    game.state = GameState::TransferSelect {
                        to: b,
                        options: options.clone(),
                        selected: opt_idx,
                        computed_at: game.time,
                        fuel_slider: fuel_req,
                        fuel_min: options
                            .iter()
                            .map(|o| o.fuel_required)
                            .fold(f64::INFINITY, f64::min),
                        fuel_max: game.ship.fuel,
                    };
                    zoom_to_pair(&mut game, a, b);

                    let path = output_dir.join(format!("transfer_{pair_label}_{ni}.png"));
                    eprintln!("  Rendering transfer view: {}", path.display());
                    render_frame(&mut game, &path).await;

                    // 3. Transit frame sequences for ALL interesting transfers
                    {
                        let frame_dir = output_dir.join(format!("transit_{pair_label}_{ni}"));
                        std::fs::create_dir_all(&frame_dir).ok();
                        eprintln!("  Rendering transit frames: {}", frame_dir.display());

                        // Launch transfer
                        game.launch_transfer();
                        // Pause to prevent update() from advancing elapsed or
                        // triggering the arrival assertion.
                        game.paused = true;

                        let n_frames: usize = 120;
                        if let GameState::InTransit { ref transfer, .. } = game.state {
                            let total_time = transfer.travel_time;
                            for f in 0..n_frames {
                                // Cap at 95% to avoid the arrival teleport guard
                                let frac = f as f64 / (n_frames - 1).max(1) as f64 * 0.95;
                                if let GameState::InTransit { ref mut elapsed, .. } = game.state {
                                    *elapsed = total_time * frac;
                                }
                                // Follow ship
                                game.camera.center = game.ship_position();
                                let frame_path = frame_dir.join(format!("frame_{f:04}.png"));
                                render_frame(&mut game, &frame_path).await;
                            }
                        }

                        // Reset to docked
                        game.paused = false;
                        game.docked_at = Some(a);
                        game.state = GameState::Docked;
                    }
                }
                game.state = GameState::Docked;
            }
        }
    }

    eprintln!("Rendering complete. Output: {}", output_dir.display());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_select_interesting_empty() {
        assert!(select_interesting(&[]).is_empty());
    }

    #[test]
    fn test_select_interesting_single() {
        let opts = vec![TransferOption {
            label: "A".into(),
            delta_v: 1000.0,
            fuel_required: 100.0,
            travel_time: 86_400.0,
            wait_time: 0.0,
            affordable: true,
            trajectory: Trajectory::from_waypoints(vec![DVec2::ZERO, DVec2::X], 86_400.0),
            departure_vel: DVec2::ZERO,
            orbital_vel: DVec2::ZERO,
            arrival_pos: DVec2::X,
            via_bodies: vec![],
            burns: vec![],
            fuel_per_burn: vec![],
            burn_fractions: vec![],
            correction_steps: vec![],
            finishing_waypoints: vec![],
            finishing_burn_frac: 1.0,
        }];
        let selected = select_interesting(&opts);
        assert_eq!(selected, vec![0]);
    }

    #[test]
    fn test_select_interesting_caps_at_five() {
        let make = |i: usize, via: Vec<usize>| TransferOption {
            label: format!("Opt{i}"),
            delta_v: (i as f64) * 100.0,
            fuel_required: (i as f64).mul_add(50.0, 50.0),
            travel_time: (i as f64).mul_add(86_400.0, 86_400.0),
            wait_time: 0.0,
            affordable: true,
            trajectory: Trajectory::from_waypoints(vec![DVec2::ZERO, DVec2::X], 86_400.0),
            departure_vel: DVec2::ZERO,
            orbital_vel: DVec2::ZERO,
            arrival_pos: DVec2::X,
            via_bodies: via,
            burns: vec![],
            fuel_per_burn: vec![],
            burn_fractions: vec![],
            correction_steps: vec![],
            finishing_waypoints: vec![],
            finishing_burn_frac: 1.0,
        };
        let opts: Vec<TransferOption> = (0..10)
            .map(|i| {
                let via = if i >= 7 { vec![3] } else { vec![] };
                make(i, via)
            })
            .collect();
        let selected = select_interesting(&opts);
        assert!(selected.len() <= 5);
    }

    #[test]
    fn test_make_config_normal() {
        let c = make_config("normal");
        assert_eq!(c.n_depart, 50);
        assert_eq!(c.n_single_flyby, 10_000);
    }

    #[test]
    fn test_make_config_high() {
        let c = make_config("high");
        assert_eq!(c.n_depart, 100);
        assert_eq!(c.n_single_flyby, 20_000);
    }

    #[test]
    fn test_make_config_extreme() {
        let c = make_config("extreme");
        assert_eq!(c.n_depart, 200);
        assert_eq!(c.n_single_flyby, 50_000);
    }

    #[test]
    fn test_renderer_conf() {
        let conf = renderer_conf();
        assert_eq!(conf.window_width, 1920);
        assert_eq!(conf.window_height, 1080);
        assert!(!conf.window_resizable);
    }

    #[test]
    fn test_save_png_flips_vertically() {
        let dir = std::env::temp_dir().join("route_renderer_test");
        std::fs::create_dir_all(&dir).ok();
        let path = dir.join("flip_test.png");

        // 2x2 RGBA image: row 0 = red, row 1 = blue (OpenGL bottom-to-top)
        let bytes: Vec<u8> = vec![
            255, 0, 0, 255, 255, 0, 0, 255, // row 0 (bottom in GL) = red
            0, 0, 255, 255, 0, 0, 255, 255, // row 1 (top in GL) = blue
        ];
        save_png(&path, &bytes, 2, 2);

        // Read back and verify the flip happened
        let file = std::io::BufReader::new(std::fs::File::open(&path).unwrap());
        let decoder = png::Decoder::new(file);
        let mut reader = decoder.read_info().unwrap();
        let mut buf = vec![0u8; reader.output_buffer_size().unwrap()];
        reader.next_frame(&mut buf).unwrap();

        // After flip: row 0 in PNG should be blue (was row 1 / top in GL)
        assert_eq!(buf[0..4], [0, 0, 255, 255]);
        // row 1 in PNG should be red (was row 0 / bottom in GL)
        assert_eq!(buf[8..12], [255, 0, 0, 255]);

        std::fs::remove_dir_all(&dir).ok();
    }
}
