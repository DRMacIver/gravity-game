//! Optimize slingshot scenario parameters and write to data file.
use gravity_game::scenario_data::{load_slingshot_params, optimize_slingshot, slingshot_score};

fn main() {
    let initial = load_slingshot_params();
    let initial_score = slingshot_score(&initial);
    eprintln!("Initial score: {initial_score:.4}");

    let optimized = optimize_slingshot(&initial, 200);
    let optimized_score = slingshot_score(&optimized);
    eprintln!("Optimized score: {optimized_score:.4}");

    let json = optimized.to_json();
    let path = "data/scenarios/slingshot.json";
    std::fs::write(path, &json).expect("failed to write data file");
    eprintln!("Wrote {path}");
    print!("{json}");
}
