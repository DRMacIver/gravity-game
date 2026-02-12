//! Optimize slingshot scenario parameters and write to data file.
use gravity_game::scenario_data::{load_slingshot_params, optimize_slingshot, slingshot_score};

fn main() {
    let initial = load_slingshot_params();
    let initial_score = slingshot_score(&initial);
    eprintln!("Initial score: {initial_score:.4}");

    let max_iters: usize =
        std::env::var("OPTIMIZE_MAX_ITERS").ok().and_then(|s| s.parse().ok()).unwrap_or(200);
    let optimized = optimize_slingshot(&initial, max_iters);
    let optimized_score = slingshot_score(&optimized);
    eprintln!("Optimized score: {optimized_score:.4}");

    let json = optimized.to_json();
    let path = "data/scenarios/slingshot.json";
    std::fs::write(path, &json).expect("failed to write data file");
    eprintln!("Wrote {path}");
    print!("{json}");
}
