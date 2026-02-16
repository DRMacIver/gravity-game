// Externalized scenario parameters and optimizer.

use crate::economy::SettlementType;
use crate::ephemeris::EphemerisCache;
use crate::orbit::{OrbitalElements, AU};
use crate::planner::{quick_transfer_cost, PlannerConfig};
use crate::ship::{Ship, ShipConfig};
use crate::world::{Body, BodyType, SolarSystem};

// ---------------------------------------------------------------------------
// Constrained optimization (augmented Lagrangian)
// ---------------------------------------------------------------------------

/// Result of evaluating a scenario: an objective value plus constraint values.
///
/// Constraints use the convention `g_i(x) >= 0` (satisfied when non-negative).
#[derive(Clone, Debug)]
pub struct ScoreResult {
    /// Objective to maximize.
    pub objective: f64,
    /// Constraint values; `g_i >= 0` means satisfied.
    pub constraints: Vec<f64>,
}

impl ScoreResult {
    /// Are all constraints satisfied (non-negative)?
    pub fn is_feasible(&self) -> bool {
        self.constraints.iter().all(|&g| g >= 0.0)
    }

    /// Maximum constraint violation (positive = worst violation, 0 = feasible).
    pub fn max_violation(&self) -> f64 {
        self.constraints.iter().map(|&g| (-g).max(0.0)).fold(0.0, f64::max)
    }
}

/// Named constraint for reporting.
pub struct Constraint {
    /// Human-readable constraint name.
    pub name: &'static str,
}

/// Problem definition for constrained optimization.
pub struct ConstrainedProblem<'a> {
    /// Parameter bounds `(lo, hi)` per dimension.
    pub bounds: &'a [(f64, f64)],
    /// Constraint metadata (same order as `ScoreResult::constraints`).
    pub constraints: &'a [Constraint],
    /// Evaluator: maps parameter vector to objective + constraints.
    pub scorer: &'a dyn Fn(&[f64]) -> ScoreResult,
}

/// Configuration for the augmented-Lagrangian optimizer.
pub struct ConstrainedConfig {
    /// Number of outer (multiplier-update) iterations.
    pub outer_iters: usize,
    /// Penalty growth factor when constraints are violated.
    pub penalty_growth: f64,
    /// Initial penalty weight.
    pub initial_penalty: f64,
    /// Optional parameter index for a 1D sweep after the final iteration.
    pub sweep_param: Option<usize>,
}

impl Default for ConstrainedConfig {
    fn default() -> Self {
        Self { outer_iters: 5, penalty_growth: 2.0, initial_penalty: 1.0, sweep_param: None }
    }
}

/// Augmented Lagrangian value for maximization with `g_i(x) >= 0` constraints.
///
/// `L_A = f(x) - (mu/2) * sum_i max(0, lambda_i/mu - g_i(x))^2`
fn augmented_objective(result: &ScoreResult, lambda: &[f64], mu: f64) -> f64 {
    let penalty: f64 = result
        .constraints
        .iter()
        .zip(lambda.iter())
        .map(|(&g, &lam)| {
            let term = (lam / mu - g).max(0.0);
            term * term
        })
        .sum();
    (mu / 2.0).mul_add(-penalty, result.objective)
}

/// Constrained optimization via augmented Lagrangian.
///
/// Splits `max_evals` across `outer_iters` inner solves. Each inner solve
/// uses `random_search` to maximize the augmented objective, then multipliers
/// and penalty are updated.
///
/// The optional `on_progress` callback is invoked after each outer iteration
/// with the current best parameters and score result.
pub fn constrained_optimize(
    initial: &[f64],
    problem: &ConstrainedProblem<'_>,
    max_evals: usize,
    config: &ConstrainedConfig,
) -> (Vec<f64>, ScoreResult) {
    constrained_optimize_with_progress(initial, problem, max_evals, config, &mut |_, _| {})
}

/// Like `constrained_optimize` but calls `on_progress` after each outer iteration.
pub fn constrained_optimize_with_progress(
    initial: &[f64],
    problem: &ConstrainedProblem<'_>,
    max_evals: usize,
    config: &ConstrainedConfig,
    on_progress: &mut dyn FnMut(&[f64], &ScoreResult),
) -> (Vec<f64>, ScoreResult) {
    let n_constraints = problem.constraints.len();
    let mut lambda = vec![0.0_f64; n_constraints];
    let mut mu = config.initial_penalty;

    let mut best = initial.to_vec();
    let mut best_result = (problem.scorer)(&best);
    let evals_per_iter = max_evals / config.outer_iters.max(1);

    for _ in 0..config.outer_iters {
        // Capture current lambda/mu for the closure
        let lam_snapshot = lambda.clone();
        let mu_snapshot = mu;
        let aug_fn = |v: &[f64]| -> f64 {
            let r = (problem.scorer)(v);
            augmented_objective(&r, &lam_snapshot, mu_snapshot)
        };

        let mut aug_score = aug_fn(&best);
        random_search(&mut best, &mut aug_score, problem.bounds, evals_per_iter, &aug_fn);

        best_result = (problem.scorer)(&best);
        on_progress(&best, &best_result);

        // Update multipliers: lambda_i = max(0, lambda_i - mu * g_i(x*))
        for (lam, &g) in lambda.iter_mut().zip(best_result.constraints.iter()) {
            *lam = mu.mul_add(-g, *lam).max(0.0);
        }

        // Grow penalty if any constraint is violated
        if !best_result.is_feasible() {
            mu *= config.penalty_growth;
        }
    }

    // Optional sweep on a single parameter
    if let Some(idx) = config.sweep_param {
        let (lo, hi) = problem.bounds[idx];
        let lam_snapshot = lambda;
        let mu_snapshot = mu;
        let aug_fn = |v: &[f64]| -> f64 {
            let r = (problem.scorer)(v);
            augmented_objective(&r, &lam_snapshot, mu_snapshot)
        };
        let mut aug_score = aug_fn(&best);
        sweep_parameter(&mut best, &mut aug_score, idx, lo, hi, 20, &aug_fn);
        best_result = (problem.scorer)(&best);
    }

    (best, best_result)
}

// ---------------------------------------------------------------------------
// Scenario inspection
// ---------------------------------------------------------------------------

/// Summary of a body in a scenario system.
#[derive(Clone, Debug)]
pub struct BodySummary {
    /// Body index.
    pub index: usize,
    /// Body name.
    pub name: String,
    /// Body type description.
    pub body_type: String,
    /// Orbital radius in AU (0 for the star).
    pub orbit_radius_au: f64,
    /// Body mass in kg.
    pub mass: f64,
    /// Whether the body has a settlement.
    pub inhabited: bool,
}

/// Cost summary for a single transfer hop.
#[derive(Clone, Debug)]
pub struct HopCost {
    /// Source body index.
    pub from: usize,
    /// Destination body index.
    pub to: usize,
    /// Total time (wait + travel) in seconds.
    pub total_time_s: f64,
    /// Fuel required in kg.
    pub fuel_kg: f64,
    /// Whether the hop is affordable.
    pub affordable: bool,
}

/// Per-constraint status.
#[derive(Clone, Debug)]
pub struct ConstraintStatus {
    /// Constraint name.
    pub name: String,
    /// Constraint value (>= 0 means satisfied).
    pub value: f64,
    /// Whether satisfied.
    pub satisfied: bool,
}

/// Full inspection report for a scenario.
#[derive(Clone, Debug)]
pub struct ScenarioReport {
    /// Scenario name.
    pub scenario_name: String,
    /// Body summaries.
    pub bodies: Vec<BodySummary>,
    /// Route costs for inhabited pairs.
    pub routes: Vec<HopCost>,
    /// Constraint status.
    pub constraint_status: Vec<ConstraintStatus>,
    /// Objective value.
    pub objective: f64,
    /// Whether all constraints are satisfied.
    pub feasible: bool,
}

// ---------------------------------------------------------------------------
// Basic scenario — two massless stations around a star
// ---------------------------------------------------------------------------

const BASIC_N_PARAMS: usize = 4;

fn basic_bounds() -> Vec<(f64, f64)> {
    vec![
        (0.0, std::f64::consts::TAU), // inner_a: inner station anomaly
        (0.0, std::f64::consts::TAU), // outer_a: outer station anomaly
        (0.8, 1.5),                   // inner_r: inner station radius (AU)
        (1.5, 3.0),                   // outer_r: outer station radius (AU)
    ]
}

const BASIC_CONSTRAINT_NAMES: [&str; 1] = ["direct_affordable"];

const BASIC_KEYS: [&str; 4] = ["inner_a", "outer_a", "inner_r", "outer_r"];

fn build_basic_system(v: &[f64]) -> (SolarSystem, Ship) {
    let star_mass = 1.989e30;
    let inner_a = v[0];
    let outer_a = v[1];
    let inner_r = v[2];
    let outer_r = v[3];

    let bodies = vec![
        Body {
            name: "Sol".to_string(),
            mass: star_mass,
            radius: 7e8,
            body_type: BodyType::Star,
            parent: None,
            orbit: None,
            inhabited: false,
            settlement: None,
        },
        Body {
            name: "Inner Station".to_string(),
            mass: 1.0,
            radius: 1e3,
            body_type: BodyType::Rocky,
            parent: Some(0),
            orbit: Some(OrbitalElements::circular(inner_r * AU, inner_a, star_mass)),
            inhabited: true,
            settlement: Some(SettlementType::Colony),
        },
        Body {
            name: "Outer Station".to_string(),
            mass: 1.0,
            radius: 1e3,
            body_type: BodyType::Rocky,
            parent: Some(0),
            orbit: Some(OrbitalElements::circular(outer_r * AU, outer_a, star_mass)),
            inhabited: true,
            settlement: Some(SettlementType::TechHub),
        },
    ];

    let system = SolarSystem { bodies, star_mass };
    let ship = Ship::new_from_config(&ShipConfig {
        fuel_fraction: 1.0,
        engine_level: 2,
        fuel_tank_level: 1,
    });
    (system, ship)
}

fn basic_eval_with_cache(system: &SolarSystem, ship: &Ship, cache: &EphemerisCache) -> ScoreResult {
    // Score = average distance between stations over 1 year (365 daily samples)
    let mut total_dist = 0.0;
    let year = 86_400.0 * 365.0;
    let n = 365;
    for i in 0..n {
        let t = year * f64::from(i) / f64::from(n);
        let p1 = system.body_position(1, t);
        let p2 = system.body_position(2, t);
        total_dist += (p2 - p1).length();
    }
    let avg_dist = total_dist / f64::from(n);

    // Constraint: direct transfer from 1->2 affordable at t=0
    if let Some((_time, fuel, _affordable)) = quick_transfer_cost(cache, system, ship, 1, 2, 0.0) {
        ScoreResult { objective: avg_dist / AU, constraints: vec![ship.fuel - fuel] }
    } else {
        ScoreResult { objective: avg_dist / AU, constraints: vec![-1.0] }
    }
}

fn basic_eval(v: &[f64]) -> ScoreResult {
    let (system, ship) = build_basic_system(v);
    let config = PlannerConfig::coverage().for_transfer(&system, 1, 2);
    let cache = EphemerisCache::precompute(&system, 0.0, config.horizon, config.ephemeris_dt);
    basic_eval_with_cache(&system, &ship, &cache)
}

/// Parse basic scenario parameters from JSON.
fn parse_basic_params(json: &str) -> Vec<f64> {
    let mut v = vec![0.0; BASIC_N_PARAMS];
    for line in json.lines() {
        let line = line.trim().trim_end_matches(',');
        let Some((key, val)) = line.split_once(':') else {
            continue;
        };
        let key = key.trim().trim_matches('"');
        let Ok(value) = val.trim().parse::<f64>() else {
            continue;
        };
        if let Some(i) = BASIC_KEYS.iter().position(|&k| k == key) {
            v[i] = value;
        }
    }
    v
}

/// Serialize basic scenario parameters to JSON.
fn basic_to_json(v: &[f64]) -> String {
    use std::fmt::Write;
    let mut s = String::from("{\n");
    for (i, &key) in BASIC_KEYS.iter().enumerate() {
        let comma = if i + 1 < BASIC_KEYS.len() { "," } else { "" };
        let _ = writeln!(s, "  \"{key}\": {}{comma}", v[i]);
    }
    s += "}\n";
    s
}

/// Load basic scenario parameters from the embedded data file.
fn load_basic_params() -> Vec<f64> {
    parse_basic_params(include_str!("../data/scenarios/basic.json"))
}

/// Build the basic system and ship from the embedded data file.
pub fn build_basic_from_data() -> (SolarSystem, Ship) {
    let params = load_basic_params();
    build_basic_system(&params)
}

fn optimize_basic_progress(
    initial: &[f64],
    max_evals: usize,
    on_progress: &mut dyn FnMut(&str, &ScoreResult),
) -> (Vec<f64>, ScoreResult) {
    let bounds = basic_bounds();
    let constraints = BASIC_CONSTRAINT_NAMES.map(|name| Constraint { name });
    let problem =
        ConstrainedProblem { bounds: &bounds, constraints: &constraints, scorer: &basic_eval };
    let config = ConstrainedConfig::default();
    let mut progress_cb = |v: &[f64], r: &ScoreResult| {
        let json = basic_to_json(v);
        on_progress(&json, r);
    };
    constrained_optimize_with_progress(initial, &problem, max_evals, &config, &mut progress_cb)
}

/// Build an inspection report for the basic scenario.
fn inspect_basic() -> ScenarioReport {
    let params = load_basic_params();
    let (system, ship) = build_basic_system(&params);

    let bodies: Vec<BodySummary> = system
        .bodies
        .iter()
        .enumerate()
        .map(|(i, b)| BodySummary {
            index: i,
            name: b.name.clone(),
            body_type: format!("{:?}", b.body_type),
            orbit_radius_au: b.orbit.as_ref().map_or(0.0, |o| o.semi_major_axis / AU),
            mass: b.mass,
            inhabited: b.inhabited,
        })
        .collect();

    let inhabited = system.inhabited_indices();
    let mut horizon: f64 = 86_400.0 * 365.0 * 3.0;
    for &from in &inhabited {
        for &to in &inhabited {
            if from != to {
                let cfg = PlannerConfig::default().for_transfer(&system, from, to);
                horizon = horizon.max(cfg.horizon);
            }
        }
    }
    let cache = EphemerisCache::precompute(&system, 0.0, horizon, 86_400.0);

    let mut routes = Vec::new();
    for &from in &inhabited {
        for &to in &inhabited {
            if from == to {
                continue;
            }
            if let Some((time, fuel, affordable)) =
                quick_transfer_cost(&cache, &system, &ship, from, to, 0.0)
            {
                routes.push(HopCost { from, to, total_time_s: time, fuel_kg: fuel, affordable });
            }
        }
    }

    let result = basic_eval_with_cache(&system, &ship, &cache);
    let constraint_status: Vec<ConstraintStatus> = BASIC_CONSTRAINT_NAMES
        .iter()
        .zip(result.constraints.iter())
        .map(|(&name, &v)| ConstraintStatus {
            name: name.to_string(),
            value: v,
            satisfied: v >= 0.0,
        })
        .collect();

    ScenarioReport {
        scenario_name: "basic".to_string(),
        bodies,
        routes,
        constraint_status,
        objective: result.objective,
        feasible: result.is_feasible(),
    }
}

// ---------------------------------------------------------------------------
// Scenario registry
// ---------------------------------------------------------------------------

/// Like `optimize_scenario` but calls `on_progress(json, result)` after each outer iteration.
///
/// # Panics
///
/// Panics if the scenario name is not registered.
pub fn optimize_scenario_with_progress(
    name: &str,
    max_evals: usize,
    on_progress: &mut dyn FnMut(&str, &ScoreResult),
) -> (String, ScoreResult) {
    match name {
        "basic" => {
            let initial = load_basic_params();
            let (optimized, result) = optimize_basic_progress(&initial, max_evals, on_progress);
            (basic_to_json(&optimized), result)
        }
        _ => panic!("unknown scenario: {name}"),
    }
}

/// Dispatch inspection to the named scenario.
///
/// # Panics
///
/// Panics if the scenario name is not registered.
pub fn inspect_scenario(name: &str) -> ScenarioReport {
    match name {
        "basic" => inspect_basic(),
        _ => panic!("unknown scenario: {name}"),
    }
}

/// List all registered scenario names.
pub fn registered_scenarios() -> Vec<&'static str> {
    vec!["basic"]
}

/// Generic gradient ascent using forward finite-difference gradients.
///
/// Tracks best-ever params/score to handle overshooting.
pub fn gradient_ascent(
    initial: &[f64],
    bounds: &[(f64, f64)],
    score_fn: &dyn Fn(&[f64]) -> f64,
    learning_rate: f64,
    eps: f64,
    max_steps: usize,
) -> (Vec<f64>, f64) {
    let n = initial.len();
    let mut params = initial.to_vec();
    let mut best_params = params.clone();
    let mut best_score = f64::NEG_INFINITY;

    for _ in 0..max_steps {
        let base_score = score_fn(&params);
        if base_score > best_score {
            best_score = base_score;
            best_params.clone_from(&params);
        }

        let mut grad = vec![0.0; n];
        for i in 0..n {
            let mut perturbed = params.clone();
            perturbed[i] = (params[i] + eps).clamp(bounds[i].0, bounds[i].1);
            let delta = perturbed[i] - params[i];
            grad[i] = (score_fn(&perturbed) - base_score) / delta.max(eps);
        }

        for i in 0..n {
            params[i] = learning_rate.mul_add(grad[i], params[i]);
            params[i] = params[i].clamp(bounds[i].0, bounds[i].1);
        }
    }

    (best_params, best_score)
}

/// Random search: perturb or randomize parameters, keeping the best score.
pub fn random_search(
    best: &mut Vec<f64>,
    best_score: &mut f64,
    bounds: &[(f64, f64)],
    max_evals: usize,
    score_fn: &dyn Fn(&[f64]) -> f64,
) {
    use crate::rng::Rng;
    let mut rng = Rng::new(42);
    for _ in 0..max_evals {
        let candidate: Vec<f64> = bounds
            .iter()
            .zip(best.iter())
            .map(|((lo, hi), cur)| {
                if rng.gen_range(0.0, 1.0) < 0.5 {
                    let scale = (hi - lo) * 0.2;
                    (cur + rng.gen_range(-1.0, 1.0) * scale).clamp(*lo, *hi)
                } else {
                    rng.gen_range(*lo, *hi)
                }
            })
            .collect();
        let score = score_fn(&candidate);
        if score > *best_score {
            *best_score = score;
            best.clone_from(&candidate);
        }
    }
}

/// Sweep a single parameter dimension, keeping the best score.
pub fn sweep_parameter(
    best: &mut Vec<f64>,
    best_score: &mut f64,
    param_idx: usize,
    lo: f64,
    hi: f64,
    steps: usize,
    score_fn: &dyn Fn(&[f64]) -> f64,
) {
    for i in 0..steps {
        let mut candidate = best.clone();
        candidate[param_idx] = lo + (hi - lo) * f64::from(i as u32) / f64::from((steps - 1) as u32);
        let score = score_fn(&candidate);
        if score > *best_score {
            *best_score = score;
            best.clone_from(&candidate);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_gradient_ascent_quadratic() {
        let score_fn = |params: &[f64]| (params[0] - 3.0).mul_add(-(params[0] - 3.0), 10.0);
        let (best, best_score) = gradient_ascent(&[0.0], &[(0.0, 6.0)], &score_fn, 0.5, 0.01, 100);
        assert!((best[0] - 3.0).abs() < 0.1);
        assert!(best_score > 9.9);
    }

    #[test]
    fn test_random_search_improves_score() {
        let scorer = |v: &[f64]| -(v[0] - 3.0).powi(2);
        let bounds = [(0.0, 6.0)];
        let mut best = vec![0.0];
        let mut best_score = scorer(&best);
        random_search(&mut best, &mut best_score, &bounds, 100, &scorer);
        assert!(best_score > scorer(&[0.0]));
    }

    #[test]
    fn test_sweep_parameter_improves_score() {
        let scorer = |v: &[f64]| -(v[0] - 3.0).powi(2);
        let mut best = vec![0.0];
        let mut best_score = scorer(&best);
        sweep_parameter(&mut best, &mut best_score, 0, 0.0, 6.0, 20, &scorer);
        assert!(best_score > scorer(&[0.0]));
        assert!((best[0] - 3.0).abs() < 0.5);
    }

    // --- Constrained optimizer tests ---

    #[test]
    fn test_score_result_feasible() {
        let r = ScoreResult { objective: 1.0, constraints: vec![0.5, 0.1] };
        assert!(r.is_feasible());
        assert!((r.max_violation()).abs() < 1e-10);
    }

    #[test]
    fn test_score_result_infeasible() {
        let r = ScoreResult { objective: 1.0, constraints: vec![0.5, -0.3] };
        assert!(!r.is_feasible());
        assert!((r.max_violation() - 0.3).abs() < 1e-10);
    }

    #[test]
    fn test_score_result_empty_constraints() {
        let r = ScoreResult { objective: 5.0, constraints: vec![] };
        assert!(r.is_feasible());
        assert!((r.max_violation()).abs() < 1e-10);
    }

    #[test]
    fn test_augmented_objective_satisfied() {
        // g=1.0 >= 0, lambda=0, mu=1: term = max(0, 0/1 - 1.0) = 0
        let r = ScoreResult { objective: 10.0, constraints: vec![1.0] };
        let val = augmented_objective(&r, &[0.0], 1.0);
        assert!((val - 10.0).abs() < 1e-10);
    }

    #[test]
    fn test_augmented_objective_violated() {
        // g=-1.0 < 0, lambda=0, mu=2: term = max(0, 0/2 - (-1.0)) = 1.0
        // penalty = (2/2)*1^2 = 1.0, so L_A = 10 - 1 = 9
        let r = ScoreResult { objective: 10.0, constraints: vec![-1.0] };
        let val = augmented_objective(&r, &[0.0], 2.0);
        assert!((val - 9.0).abs() < 1e-10);
    }

    #[test]
    fn test_augmented_objective_with_multiplier() {
        // g=-0.5, lambda=1.0, mu=2: term = max(0, 1/2 - (-0.5)) = 1.0
        // penalty = (2/2)*1^2 = 1.0, so L_A = 5 - 1 = 4
        let r = ScoreResult { objective: 5.0, constraints: vec![-0.5] };
        let val = augmented_objective(&r, &[1.0], 2.0);
        assert!((val - 4.0).abs() < 1e-10);
    }

    #[test]
    fn test_constrained_no_constraints() {
        // Unconstrained: maximize -(x-3)^2 on [0,6]
        let scorer =
            |v: &[f64]| ScoreResult { objective: -(v[0] - 3.0).powi(2), constraints: vec![] };
        let problem =
            ConstrainedProblem { bounds: &[(0.0, 6.0)], constraints: &[], scorer: &scorer };
        let config = ConstrainedConfig::default();
        let (best, result) = constrained_optimize(&[0.0], &problem, 200, &config);
        assert!((best[0] - 3.0).abs() < 1.0);
        assert!(result.objective > -2.0);
    }

    #[test]
    fn test_constrained_single_constraint() {
        // Maximize -(x-3)^2 subject to x <= 2 (i.e. g(x) = 2-x >= 0)
        // Constrained optimum is x=2
        let scorer = |v: &[f64]| ScoreResult {
            objective: -(v[0] - 3.0).powi(2),
            constraints: vec![2.0 - v[0]],
        };
        let problem = ConstrainedProblem {
            bounds: &[(0.0, 6.0)],
            constraints: &[Constraint { name: "x_le_2" }],
            scorer: &scorer,
        };
        let config = ConstrainedConfig { outer_iters: 10, ..ConstrainedConfig::default() };
        let (best, result) = constrained_optimize(&[0.0], &problem, 500, &config);
        // Should be near 2.0 (feasible boundary)
        assert!(best[0] <= 2.5);
        assert!(result.is_feasible() || result.max_violation() < 0.5);
    }

    #[test]
    fn test_constrained_two_constraints_2d() {
        // Maximize x+y subject to x<=3, y<=2 on [0,5]x[0,5]
        let scorer = |v: &[f64]| ScoreResult {
            objective: v[0] + v[1],
            constraints: vec![3.0 - v[0], 2.0 - v[1]],
        };
        let problem = ConstrainedProblem {
            bounds: &[(0.0, 5.0), (0.0, 5.0)],
            constraints: &[Constraint { name: "x_le_3" }, Constraint { name: "y_le_2" }],
            scorer: &scorer,
        };
        let config = ConstrainedConfig { outer_iters: 10, ..ConstrainedConfig::default() };
        let (best, result) = constrained_optimize(&[0.0, 0.0], &problem, 500, &config);
        // Should converge near (3, 2) with objective ~5
        assert!(result.objective > 3.0);
        assert!(best[0] <= 3.5);
        assert!(best[1] <= 2.5);
    }

    #[test]
    fn test_constrained_infeasible_start() {
        // Start at x=5, constraint x<=2. Should converge toward feasible.
        let scorer = |v: &[f64]| ScoreResult { objective: v[0], constraints: vec![2.0 - v[0]] };
        let problem = ConstrainedProblem {
            bounds: &[(0.0, 6.0)],
            constraints: &[Constraint { name: "x_le_2" }],
            scorer: &scorer,
        };
        let config = ConstrainedConfig { outer_iters: 10, ..ConstrainedConfig::default() };
        let (_best, result) = constrained_optimize(&[5.0], &problem, 500, &config);
        // Penalty should push toward feasible region
        assert!(result.max_violation() < 1.0);
    }

    #[test]
    fn test_constrained_with_sweep() {
        // Maximize -((x-3)^2 + (y-2)^2), sweep on dimension 1 (y)
        let scorer = |v: &[f64]| ScoreResult {
            objective: (v[1] - 2.0).mul_add(-(v[1] - 2.0), -(v[0] - 3.0).powi(2)),
            constraints: vec![],
        };
        let problem = ConstrainedProblem {
            bounds: &[(0.0, 6.0), (0.0, 4.0)],
            constraints: &[],
            scorer: &scorer,
        };
        let config = ConstrainedConfig { sweep_param: Some(1), ..ConstrainedConfig::default() };
        let (best, _result) = constrained_optimize(&[0.0, 0.0], &problem, 200, &config);
        // Sweep should improve y toward 2.0
        assert!((best[1] - 2.0).abs() < 1.5);
    }

    // --- Basic scenario tests ---

    #[test]
    fn test_basic_bounds() {
        let bounds = basic_bounds();
        assert_eq!(bounds.len(), BASIC_N_PARAMS);
        for &(lo, hi) in &bounds {
            assert!(lo < hi);
        }
    }

    #[test]
    fn test_basic_build_system() {
        let v = load_basic_params();
        let (system, _ship) = build_basic_system(&v);
        assert_eq!(system.bodies.len(), 3);
        let inhabited_count = system.bodies.iter().filter(|b| b.inhabited).count();
        assert_eq!(inhabited_count, 2);
    }

    #[test]
    fn test_basic_eval_returns_correct_structure() {
        let v = load_basic_params();
        let result = basic_eval(&v);
        assert_eq!(result.constraints.len(), 1);
        assert!(result.objective.is_finite());
    }

    #[test]
    fn test_basic_json_roundtrip() {
        let v = load_basic_params();
        let json = basic_to_json(&v);
        let v2 = parse_basic_params(&json);
        for (a, b) in v.iter().zip(v2.iter()) {
            assert!((a - b).abs() < 1e-6);
        }
    }

    #[test]
    fn test_basic_inspect() {
        let report = inspect_basic();
        assert_eq!(report.scenario_name, "basic");
        assert_eq!(report.bodies.len(), 3);
    }

    #[test]
    fn test_basic_constraints_feasible() {
        let v = load_basic_params();
        let result = basic_eval(&v);
        assert!(result.is_feasible());
    }

    #[test]
    fn test_registered_scenarios() {
        let names = registered_scenarios();
        assert_eq!(names.len(), 1);
        assert!(names.contains(&"basic"));
    }
}
