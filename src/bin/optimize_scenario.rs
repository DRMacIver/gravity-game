//! Optimize scenario parameters and write to data file.
use gravity_game::scenario_data::{optimize_scenario, registered_scenarios};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let name = args.get(1).map_or("slingshot", String::as_str);

    if !registered_scenarios().contains(&name) {
        eprintln!("Unknown scenario: {name}");
        eprintln!("Available: {:?}", registered_scenarios());
        std::process::exit(1);
    }

    let max_iters: usize =
        std::env::var("OPTIMIZE_MAX_ITERS").ok().and_then(|s| s.parse().ok()).unwrap_or(200);

    let (json, result) = optimize_scenario(name, max_iters);
    eprintln!("Objective: {:.4}", result.objective);
    for (i, &g) in result.constraints.iter().enumerate() {
        let status = if g >= 0.0 { "OK" } else { "VIOLATED" };
        eprintln!("  constraint[{i}]: {g:.4} ({status})");
    }
    eprintln!("Feasible: {}", result.is_feasible());

    let path = format!("data/scenarios/{name}.json");
    std::fs::write(&path, &json).expect("failed to write data file");
    eprintln!("Wrote {path}");
    print!("{json}");
}
