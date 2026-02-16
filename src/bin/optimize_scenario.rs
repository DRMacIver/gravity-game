//! Optimize scenario parameters and write to data file.
//!
//! Saves progress after each outer iteration so partial results are preserved if killed.
use gravity_game::scenario_data::{optimize_scenario_with_progress, registered_scenarios};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let Some(name) = args.get(1).map(String::as_str) else {
        eprintln!("Usage: optimize-scenario <name>");
        eprintln!("Available: {:?}", registered_scenarios());
        std::process::exit(1);
    };

    if !registered_scenarios().contains(&name) {
        eprintln!("Unknown scenario: {name}");
        eprintln!("Available: {:?}", registered_scenarios());
        std::process::exit(1);
    }

    let max_iters: usize =
        std::env::var("OPTIMIZE_MAX_ITERS").ok().and_then(|s| s.parse().ok()).unwrap_or(200);

    let path = format!("data/scenarios/{name}.json");
    let mut iter = 0_usize;
    let (json, result) = optimize_scenario_with_progress(name, max_iters, &mut |json, result| {
        iter += 1;
        eprintln!(
            "iter {iter}: obj={:.4} feasible={} violation={:.4}",
            result.objective,
            result.is_feasible(),
            result.max_violation()
        );
        std::fs::write(&path, json).expect("failed to write progress");
    });

    eprintln!("Objective: {:.4}", result.objective);
    for (i, &g) in result.constraints.iter().enumerate() {
        let status = if g >= 0.0 { "OK" } else { "VIOLATED" };
        eprintln!("  constraint[{i}]: {g:.4} ({status})");
    }
    eprintln!("Feasible: {}", result.is_feasible());

    std::fs::write(&path, &json).expect("failed to write data file");
    eprintln!("Wrote {path}");
    print!("{json}");
}
