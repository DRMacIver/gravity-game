//! Route survey: exhaustive transfer analysis for a scenario.
//!
//! Computes pork chop scan data, direct transfers, and slingshot routes
//! for all inhabited body pairs. Outputs JSON to stdout.
//!
//! Usage: `route-survey <scenario> [normal|high|extreme]`
use gravity_game::test_support::{
    planner_plan_route, porkchop_pipeline, porkchop_scan, EphemerisCache, Game, PlannerConfig,
    PorkChopPoint, SolarSystem, TransferOption,
};

const AU: f64 = 1.496e11;

/// Effort-level parameters for the survey.
struct EffortConfig {
    n_depart: usize,
    n_arrive: usize,
    n_single_flyby: usize,
    n_double_flyby: usize,
    n_refine: usize,
    n_display: usize,
}

/// Effort levels for offline analysis — intentionally much higher than the
/// in-game real-time planner (which uses 20×20 / 500 / 500 under a 3-second
/// deadline). The whole point of this tool is exhaustive computation.
fn parse_effort(s: &str) -> EffortConfig {
    match s {
        "high" => EffortConfig {
            n_depart: 100,
            n_arrive: 100,
            n_single_flyby: 20_000,
            n_double_flyby: 10_000,
            n_refine: 30,
            n_display: 20,
        },
        "extreme" => EffortConfig {
            n_depart: 200,
            n_arrive: 200,
            n_single_flyby: 50_000,
            n_double_flyby: 25_000,
            n_refine: 50,
            n_display: 30,
        },
        _ => EffortConfig {
            n_depart: 50,
            n_arrive: 50,
            n_single_flyby: 10_000,
            n_double_flyby: 5000,
            n_refine: 15,
            n_display: 15,
        },
    }
}

fn make_config(effort: &EffortConfig) -> PlannerConfig {
    PlannerConfig {
        n_depart: effort.n_depart,
        n_arrive: effort.n_arrive,
        n_single_flyby: effort.n_single_flyby,
        n_double_flyby: effort.n_double_flyby,
        n_refine: effort.n_refine,
        n_display: effort.n_display,
        ..PlannerConfig::default()
    }
}

fn escape_json(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

fn print_porkchop(points: &[PorkChopPoint]) {
    print!("[");
    for (i, p) in points.iter().enumerate() {
        if i > 0 {
            print!(",");
        }
        let fuel = if p.fuel_required.is_finite() { p.fuel_required } else { -1.0 };
        print!(
            "\n      {{\"t_dep\":{},\"t_arr\":{},\"dv_total\":{:.1},\"fuel\":{:.1}}}",
            p.t_dep, p.t_arr, p.dv_total, fuel
        );
    }
    print!("]");
}

fn print_transfers(options: &[TransferOption]) {
    print!("[");
    for (i, opt) in options.iter().enumerate() {
        if i > 0 {
            print!(",");
        }
        let waypoints = opt.trajectory.waypoints();
        let via: Vec<String> =
            opt.via_bodies.iter().map(std::string::ToString::to_string).collect();

        print!(
            "\n      {{\
             \"label\":\"{}\",\
             \"delta_v\":{:.1},\
             \"fuel_required\":{:.1},\
             \"travel_time\":{:.0},\
             \"wait_time\":{:.0},\
             \"affordable\":{},\
             \"via_bodies\":[{}],\
             \"n_waypoints\":{},\
             \"waypoints\":[",
            escape_json(&opt.label),
            opt.delta_v,
            opt.fuel_required,
            opt.travel_time,
            opt.wait_time,
            opt.affordable,
            via.join(","),
            waypoints.len()
        );

        // Sample every 5th waypoint
        for (j, wp) in waypoints.iter().step_by(5).enumerate() {
            if j > 0 {
                print!(",");
            }
            print!("[{},{}]", wp.x, wp.y);
        }
        print!("]}}");
    }
    print!("]");
}

fn print_body_positions(system: &SolarSystem, n_samples: usize, horizon: f64) {
    print!("[");
    for (bi, body) in system.bodies.iter().enumerate() {
        if bi > 0 {
            print!(",");
        }
        print!(
            "\n    {{\"index\":{},\"name\":\"{}\",\"type\":\"{:?}\",\"inhabited\":{},\"positions\":[",
            bi,
            escape_json(&body.name),
            body.body_type,
            body.inhabited,
        );
        for s in 0..n_samples {
            let t = horizon * (s as f64 / (n_samples - 1).max(1) as f64);
            let pos = system.body_position(bi, t);
            if s > 0 {
                print!(",");
            }
            print!("[{},{}]", pos.x, pos.y);
        }
        print!("]}}");
    }
    print!("]");
}

fn survey_scenario(game: &Game, effort: &EffortConfig) {
    let system = &game.system;
    let ship = &game.ship;
    let time = game.time;
    let inhabited = system.inhabited_indices();

    let config = make_config(effort);
    // Compute max horizon across all inhabited pairs so the ephemeris
    // covers slingshot routes through intermediate bodies.
    let mut horizon = config.horizon;
    for (fi, &from_idx) in inhabited.iter().enumerate() {
        for &to_idx in &inhabited[fi + 1..] {
            let h = config.clone().for_transfer(system, from_idx, to_idx).horizon;
            horizon = horizon.max(h);
        }
    }

    // Precompute ephemeris
    let cache = EphemerisCache::precompute(system, time, horizon, config.ephemeris_dt);

    // System info
    println!("{{");
    println!("  \"au\": {AU},");
    println!("  \"time\": {time},");
    println!("  \"horizon\": {horizon},");
    println!("  \"star_mass\": {},", system.star_mass);

    // Ship info
    println!(
        "  \"ship\": {{\"fuel\":{:.1},\"fuel_capacity\":{:.1},\"exhaust_velocity\":{:.1},\"dry_mass\":{:.1}}},",
        ship.fuel, ship.fuel_capacity, ship.exhaust_velocity, ship.dry_mass
    );

    // Body positions over time
    print!("  \"bodies\": ");
    print_body_positions(system, 100, horizon);
    println!(",");

    // Route pairs
    println!("  \"routes\": [");
    let mut first_route = true;
    for (fi, &from_idx) in inhabited.iter().enumerate() {
        for &to_idx in &inhabited[fi + 1..] {
            for &(a, b) in &[(from_idx, to_idx), (to_idx, from_idx)] {
                if !first_route {
                    println!(",");
                }
                first_route = false;

                let pair_config = config.clone().for_transfer(system, a, b);

                eprintln!(
                    "  Scanning {} -> {} ({}x{} grid)...",
                    system.bodies[a].name,
                    system.bodies[b].name,
                    pair_config.n_depart,
                    pair_config.n_arrive,
                );

                // Pork chop scan (raw Lambert grid)
                let porkchop = porkchop_scan(system, ship, a, b, time, &pair_config);

                // Direct transfers with N-body correction
                let direct =
                    porkchop_pipeline(system, ship, a, b, time, &pair_config, Some(cache.clone()));

                // Full route including slingshots (no deadline)
                let full =
                    planner_plan_route(system, ship, a, b, time, Some(cache.clone()), &pair_config);

                print!("    {{");
                print!(
                    "\"from\":{},\"to\":{},\
                     \"from_name\":\"{}\",\"to_name\":\"{}\",",
                    a,
                    b,
                    escape_json(&system.bodies[a].name),
                    escape_json(&system.bodies[b].name),
                );

                // Pork chop data
                print!("\n    \"porkchop\": ");
                print_porkchop(&porkchop);
                print!(",");

                // Direct transfers
                print!("\n    \"direct_transfers\": ");
                print_transfers(&direct);
                print!(",");

                // Split plan_route output into direct and slingshot
                let slingshots: Vec<_> =
                    full.iter().filter(|t| !t.via_bodies.is_empty()).cloned().collect();

                // Slingshot transfers (separate for dedicated analysis)
                print!("\n    \"slingshot_transfers\": ");
                print_transfers(&slingshots);
                print!(",");

                // Cheapest direct for comparison context
                let cheapest_direct_fuel = direct
                    .iter()
                    .filter(|t| t.affordable)
                    .map(|t| t.fuel_required)
                    .fold(f64::INFINITY, f64::min);
                print!(
                    "\n    \"cheapest_direct_fuel\": {},",
                    if cheapest_direct_fuel.is_finite() { cheapest_direct_fuel } else { -1.0 }
                );

                // Full route options (direct + slingshot)
                print!("\n    \"all_transfers\": ");
                print_transfers(&full);

                print!("}}");
            }
        }
    }
    println!("\n  ]");
    println!("}}");
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let Some(scenario_name) = args.get(1).map(String::as_str) else {
        let scenarios = gravity_game::test_support::scenarios();
        eprintln!("Usage: route-survey <scenario> [normal|high|extreme]");
        eprintln!("Available: {}", scenarios.iter().map(|s| s.id).collect::<Vec<_>>().join(", "));
        std::process::exit(1);
    };

    let effort_str = args.get(2).map_or("normal", String::as_str);
    let effort = parse_effort(effort_str);

    let scenarios = gravity_game::test_support::scenarios();
    let Some(scenario) = scenarios.iter().find(|s| s.id == scenario_name) else {
        eprintln!("Unknown scenario: {scenario_name}");
        eprintln!("Available: {}", scenarios.iter().map(|s| s.id).collect::<Vec<_>>().join(", "));
        std::process::exit(1);
    };

    eprintln!("Surveying scenario '{}' at effort '{}'...", scenario.name, effort_str);
    let game = (scenario.build)();
    survey_scenario(&game, &effort);
    eprintln!("Survey complete.");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_effort_normal() {
        let e = parse_effort("normal");
        assert_eq!(e.n_depart, 50);
        assert_eq!(e.n_arrive, 50);
        assert_eq!(e.n_single_flyby, 10_000);
    }

    #[test]
    fn test_parse_effort_high() {
        let e = parse_effort("high");
        assert_eq!(e.n_depart, 100);
        assert_eq!(e.n_single_flyby, 20_000);
    }

    #[test]
    fn test_parse_effort_extreme() {
        let e = parse_effort("extreme");
        assert_eq!(e.n_depart, 200);
        assert_eq!(e.n_single_flyby, 50_000);
    }

    #[test]
    fn test_parse_effort_unknown_defaults_to_normal() {
        let e = parse_effort("bogus");
        assert_eq!(e.n_depart, 50);
    }

    #[test]
    fn test_escape_json() {
        assert_eq!(escape_json(r#"hello "world""#), r#"hello \"world\""#);
        assert_eq!(escape_json(r"back\slash"), r"back\\slash");
    }

    #[test]
    fn test_make_config() {
        let effort = parse_effort("high");
        let config = make_config(&effort);
        assert_eq!(config.n_depart, 100);
        assert_eq!(config.n_arrive, 100);
        assert_eq!(config.n_single_flyby, 20_000);
    }
}
