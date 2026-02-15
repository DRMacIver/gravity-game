//! Slow correctness tests for scenario data optimization.
//!
//! These tests exercise the slingshot scoring function and optimizer,
//! which internally compute full transfer trajectories.

use gravity_game::scenario_data::*;

#[test]
fn test_slingshot_score_returns_finite() {
    let params = load_slingshot_params();
    let score = slingshot_score(&params);
    assert!(score.is_finite());
    assert!(score > 0.0);
}

#[test]
#[ignore = "~65s optimization — run with `just test-slow`"]
fn test_optimize_slingshot() {
    let initial = load_slingshot_params();
    let optimized = optimize_slingshot(&initial, 3);
    assert!(optimized.jove_dist_au >= 1.5);
    assert!(optimized.jove_dist_au <= 5.0);
    assert!(optimized.jove_mass_mult >= 0.5);
    assert!(optimized.jove_mass_mult <= 10.0);
    let initial_score = slingshot_score(&initial);
    let optimized_score = slingshot_score(&optimized);
    assert!(optimized_score >= initial_score * 0.99);
}
