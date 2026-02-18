// Externalized scenario parameters and optimizer.

use crate::economy::SettlementType;
use crate::ephemeris::EphemerisCache;
use crate::orbit::{sphere_of_influence, OrbitalElements, AU, G};
use crate::planner::{plan_route, porkchop_pipeline, quick_transfer_cost, PlannerConfig};
use crate::ship::{Ship, ShipConfig};
use crate::transfer::{pareto_filter, TransferOption};
use crate::world::{Body, BodyType, SolarSystem};

use std::f64::consts::TAU;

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
// Jovian Gap scenario — gas giant between two stations
// ---------------------------------------------------------------------------

const JOVIAN_N_PARAMS: usize = 7;

/// Jupiter mass in kg — unit for the `jovian_mass` optimizer parameter.
const JUPITER_MASS: f64 = 1.898e27;

fn jovian_bounds() -> Vec<(f64, f64)> {
    vec![
        (0.0, std::f64::consts::TAU), // inner_a: inner station anomaly
        (0.0, std::f64::consts::TAU), // outer_a: outer station anomaly
        (0.0, std::f64::consts::TAU), // jovian_a: Jovian anomaly
        (0.5, 1.5),                   // inner_r: inner station radius (AU)
        (2.5, 6.0),                   // outer_r: outer station radius (AU)
        (1.0, 4.0),                   // jovian_r: Jovian orbital radius (AU)
        (0.3, 3.0),                   // jovian_mass: mass in Jupiter masses
    ]
}

const JOVIAN_CONSTRAINT_NAMES: [&str; 4] =
    ["direct_affordable", "jovian_between", "hill_sphere_gap", "routes_diverse"];

const JOVIAN_KEYS: [&str; 7] =
    ["inner_a", "outer_a", "jovian_a", "inner_r", "outer_r", "jovian_r", "jovian_mass"];

fn build_jovian_system(v: &[f64]) -> (SolarSystem, Ship) {
    let star_mass = 1.989e30;
    let inner_a = v[0];
    let outer_a = v[1];
    let jovian_a = v[2];
    let inner_r = v[3];
    let outer_r = v[4];
    let jovian_r = v[5];
    let jovian_mass = v[6] * JUPITER_MASS;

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
            name: "Jove".to_string(),
            mass: jovian_mass,
            radius: 7e7,
            body_type: BodyType::GasGiant,
            parent: Some(0),
            orbit: Some(OrbitalElements::circular(jovian_r * AU, jovian_a, star_mass)),
            inhabited: false,
            settlement: None,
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

/// Build a 3-body system (star + two stations) for `sweep_outer_radius`.
fn build_far_transfer_system(outer_r_au: f64) -> (SolarSystem, Ship) {
    let star_mass = 1.989e30;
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
            orbit: Some(OrbitalElements::circular(AU, 0.0, star_mass)),
            inhabited: true,
            settlement: Some(SettlementType::Colony),
        },
        Body {
            name: "Outer Station".to_string(),
            mass: 1.0,
            radius: 1e3,
            body_type: BodyType::Rocky,
            parent: Some(0),
            orbit: Some(OrbitalElements::circular(
                outer_r_au * AU,
                std::f64::consts::PI,
                star_mass,
            )),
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

/// Sweep outer radius to find the value that maximizes trajectory midpoint
/// separation between cheapest and fastest affordable options.
fn sweep_outer_radius() -> (f64, Vec<TransferOption>) {
    let candidates = [2.5, 3.0, 3.5, 4.0, 4.5, 5.0, 5.5, 6.0];
    let mut best_r = 3.5_f64;
    let mut best_sep = 0.0_f64;
    let mut best_options: Vec<TransferOption> = Vec::new();

    for &outer_r in &candidates {
        let (system, ship) = build_far_transfer_system(outer_r);
        let config = PlannerConfig::coverage().for_transfer(&system, 1, 2);
        let options = porkchop_pipeline(&system, &ship, 1, 2, 0.0, &config, None);
        let fuel_budget = ship.fuel * 0.9;
        let affordable: Vec<&TransferOption> =
            options.iter().filter(|o| o.fuel_required <= fuel_budget).collect();
        if affordable.len() < 2 {
            continue;
        }
        let cheapest = affordable
            .iter()
            .min_by(|a, b| a.fuel_required.partial_cmp(&b.fuel_required).unwrap())
            .unwrap();
        let fastest = affordable
            .iter()
            .min_by(|a, b| a.travel_time.partial_cmp(&b.travel_time).unwrap())
            .unwrap();
        let mid_cheap = cheapest.trajectory.position_at(0.5);
        let mid_fast = fastest.trajectory.position_at(0.5);
        let sep = mid_cheap.distance(mid_fast);
        if sep > best_sep {
            best_sep = sep;
            best_r = outer_r;
            best_options = options;
        }
    }
    (best_r, best_options)
}

/// Find the Jovian placement: radius, angle, and midpoint time from
/// the mid-fuel option's trajectory midpoint.
fn compute_jovian_placement(options: &[TransferOption], ship: &Ship) -> (f64, f64, f64) {
    let fuel_budget = ship.fuel * 0.9;
    let affordable: Vec<&TransferOption> =
        options.iter().filter(|o| o.fuel_required <= fuel_budget).collect();

    let cheapest = affordable
        .iter()
        .min_by(|a, b| a.fuel_required.partial_cmp(&b.fuel_required).unwrap())
        .unwrap();
    let fastest = affordable
        .iter()
        .min_by(|a, b| a.travel_time.partial_cmp(&b.travel_time).unwrap())
        .unwrap();

    let mid_fuel = (cheapest.fuel_required + fastest.fuel_required) / 2.0;
    let mid_option = affordable
        .iter()
        .min_by(|a, b| {
            let da = (a.fuel_required - mid_fuel).abs();
            let db = (b.fuel_required - mid_fuel).abs();
            da.partial_cmp(&db).unwrap()
        })
        .unwrap();

    let midpoint = mid_option.trajectory.position_at(0.5);
    let t_mid = mid_option.travel_time.mul_add(0.5, mid_option.wait_time);
    let jovian_r_au = midpoint.length() / AU;
    let angle = midpoint.y.atan2(midpoint.x);
    (jovian_r_au, angle, t_mid)
}

/// Backtrack a circular orbit's true anomaly from its position at `t_mid`
/// to its position at t=0.
fn backtrack_anomaly(jovian_r_au: f64, angle: f64, t_mid: f64, star_mass: f64) -> f64 {
    let r_m = jovian_r_au * AU;
    let period = TAU * (r_m.powi(3) / (G * star_mass)).sqrt();
    let omega = TAU / period;
    (angle - omega * t_mid).rem_euclid(TAU)
}

/// Base geometric construction: place Jove exactly on the trajectory
/// midpoint of the mid-fuel transfer option.
///
/// Returns `[inner_a, outer_a, jovian_a, inner_r, outer_r, jovian_r, jovian_mass]`.
fn construct_jovian_base() -> Vec<f64> {
    let star_mass = 1.989e30;
    let (outer_r, options) = sweep_outer_radius();

    let ship = Ship::new_from_config(&ShipConfig {
        fuel_fraction: 1.0,
        engine_level: 2,
        fuel_tank_level: 1,
    });

    let (jovian_r, angle, t_mid) = compute_jovian_placement(&options, &ship);
    let jovian_a = backtrack_anomaly(jovian_r, angle, t_mid, star_mass);

    vec![0.0, std::f64::consts::PI, jovian_a, 1.0, outer_r, jovian_r, 1.0]
}

/// Construct Jovian scenario parameters geometrically, then sweep
/// anomaly offsets to maximise the closest-approach objective.
fn construct_jovian_params() -> Vec<f64> {
    let base = construct_jovian_base();

    let ship = Ship::new_from_config(&ShipConfig {
        fuel_fraction: 1.0,
        engine_level: 2,
        fuel_tank_level: 1,
    });

    // Sweep anomaly offsets: small first (closer to trajectory = better objective)
    let mut best_params = base.clone();
    let mut best_obj = f64::NEG_INFINITY;

    for step in 0..=16 {
        let offset = f64::from(step) * 0.1;
        for sign in [-1.0_f64, 1.0] {
            let anomaly = sign.mul_add(offset, base[2]).rem_euclid(TAU);
            let mut params = base.clone();
            params[2] = anomaly;
            let (system, _) = build_jovian_system(&params);
            let config =
                PlannerConfig { n_single_flyby: 0, n_double_flyby: 0, ..PlannerConfig::coverage() }
                    .for_transfer(&system, 1, 3);
            let result = jovian_eval_inner(&system, &ship, &config, &params);
            if result.is_feasible() && result.objective > best_obj {
                best_obj = result.objective;
                best_params = params;
            }
        }
    }

    best_params
}

/// Closest-approach objective: compute `AU / min_distance` across all
/// affordable trajectories, where `min_distance` is the closest approach
/// to the Jovian (body 2) along any trajectory waypoint.
fn closest_approach_objective(system: &SolarSystem, affordable: &[&TransferOption]) -> f64 {
    if affordable.is_empty() {
        return 0.0;
    }
    let mut global_min_dist = f64::INFINITY;
    for option in affordable {
        let waypoints = option.trajectory.waypoints();
        let n = waypoints.len();
        if n < 2 {
            continue;
        }
        let step = (n / 40).max(1);
        let travel_time = option.trajectory.travel_time();
        let frac_denom = (n - 1) as f64;
        for (idx, wp) in waypoints.iter().enumerate().step_by(step) {
            let frac = idx as f64 / frac_denom;
            let t = frac.mul_add(travel_time, option.wait_time);
            let jovian_pos = system.body_position(2, t);
            let dist = (*wp - jovian_pos).length();
            if dist < global_min_dist {
                global_min_dist = dist;
            }
        }
    }
    if global_min_dist > 0.0 && global_min_dist.is_finite() {
        AU / global_min_dist
    } else {
        0.0
    }
}

/// Evaluate the Jovian scenario using the game's actual planner pipeline.
///
/// This runs `porkchop_pipeline` — the same code path the game uses when
/// a player selects a destination — so constraints reflect what the player
/// will actually see (including N-body corrections and exclusion zones).
fn jovian_eval_inner(
    system: &SolarSystem,
    ship: &Ship,
    config: &PlannerConfig,
    v: &[f64],
) -> ScoreResult {
    let inner_r = v[3];
    let outer_r = v[4];
    let jovian_r = v[5];

    // Constraint 2: Jovian orbit between stations with 0.3 AU margin
    let margin = 0.3;
    let c_between = (jovian_r - inner_r - margin).min(outer_r - jovian_r - margin);

    // Constraint 3: Hill sphere doesn't overlap station orbits
    let jovian_mass_kg = v[6] * JUPITER_MASS;
    let hill_r = sphere_of_influence(jovian_r * AU, jovian_mass_kg, system.star_mass);
    let hill_r_au = hill_r / AU;
    let c_hill =
        ((jovian_r - inner_r).abs() - hill_r_au).min((outer_r - jovian_r).abs() - hill_r_au);

    // Run the game's actual planner pipeline (Lambert grid + Pareto + N-body + exclusion zones)
    let mut options = porkchop_pipeline(system, ship, 1, 3, 0.0, config, None);
    let slingshot = plan_route(system, ship, 1, 3, 0.0, None, config);
    if !slingshot.is_empty() {
        options.extend(slingshot);
        pareto_filter(&mut options);
    }
    let fuel_budget = ship.fuel * 0.9; // 10% margin for debug/release differences
    let affordable: Vec<&TransferOption> =
        options.iter().filter(|o| o.fuel_required <= fuel_budget).collect();

    // Constraint 1: at least one affordable option from the game's planner
    let c_affordable = affordable
        .iter()
        .min_by(|a, b| a.fuel_required.partial_cmp(&b.fuel_required).unwrap())
        .map_or(-1.0, |cheapest| fuel_budget - cheapest.fuel_required);

    // Constraint 4: both fast and slow routes affordable (>=1.5x travel time spread)
    let c_diverse = if affordable.len() >= 2 {
        let min_t = affordable.iter().map(|o| o.travel_time).fold(f64::INFINITY, f64::min);
        let max_t = affordable.iter().map(|o| o.travel_time).fold(0.0_f64, f64::max);
        if min_t > 0.0 {
            (max_t / min_t) - 1.5
        } else {
            -1.0
        }
    } else {
        -1.0
    };

    // Objective: closest approach of any affordable trajectory to Jovian
    let objective = closest_approach_objective(system, &affordable);

    ScoreResult { objective, constraints: vec![c_affordable, c_between, c_hill, c_diverse] }
}

fn jovian_eval_with_base(v: &[f64], base: PlannerConfig) -> ScoreResult {
    let (system, ship) = build_jovian_system(v);
    let config = base.for_transfer(&system, 1, 3);
    jovian_eval_inner(&system, &ship, &config, v)
}

fn jovian_eval(v: &[f64]) -> ScoreResult {
    jovian_eval_with_base(v, PlannerConfig::default())
}

fn parse_jovian_params(json: &str) -> Vec<f64> {
    let mut v = vec![0.0; JOVIAN_N_PARAMS];
    for line in json.lines() {
        let line = line.trim().trim_end_matches(',');
        let Some((key, val)) = line.split_once(':') else {
            continue;
        };
        let key = key.trim().trim_matches('"');
        let Ok(value) = val.trim().parse::<f64>() else {
            continue;
        };
        if let Some(i) = JOVIAN_KEYS.iter().position(|&k| k == key) {
            v[i] = value;
        }
    }
    v
}

fn jovian_to_json(v: &[f64]) -> String {
    use std::fmt::Write;
    let mut s = String::from("{\n");
    for (i, &key) in JOVIAN_KEYS.iter().enumerate() {
        let comma = if i + 1 < JOVIAN_KEYS.len() { "," } else { "" };
        let _ = writeln!(s, "  \"{key}\": {}{comma}", v[i]);
    }
    s += "}\n";
    s
}

fn load_jovian_params() -> Vec<f64> {
    parse_jovian_params(include_str!("../data/scenarios/jovian.json"))
}

/// Build the Jovian Gap system and ship from the embedded data file.
pub fn build_jovian_from_data() -> (SolarSystem, Ship) {
    let params = load_jovian_params();
    build_jovian_system(&params)
}

fn optimize_jovian_progress(
    initial: &[f64],
    max_evals: usize,
    on_progress: &mut dyn FnMut(&str, &ScoreResult),
) -> (Vec<f64>, ScoreResult) {
    let bounds = jovian_bounds();
    let constraints = JOVIAN_CONSTRAINT_NAMES.map(|name| Constraint { name });
    let problem =
        ConstrainedProblem { bounds: &bounds, constraints: &constraints, scorer: &jovian_eval };
    let config = ConstrainedConfig {
        outer_iters: 10,
        initial_penalty: 10.0,
        penalty_growth: 3.0,
        ..ConstrainedConfig::default()
    };
    let mut progress_cb = |v: &[f64], r: &ScoreResult| {
        let json = jovian_to_json(v);
        on_progress(&json, r);
    };
    constrained_optimize_with_progress(initial, &problem, max_evals, &config, &mut progress_cb)
}

fn inspect_jovian_with_config(base: PlannerConfig) -> ScenarioReport {
    let params = load_jovian_params();
    let (system, ship) = build_jovian_system(&params);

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
                let cfg = base.clone().for_transfer(&system, from, to);
                horizon = horizon.max(cfg.horizon);
                // Cover destination's orbital period for quick_transfer_cost search
                let r2 = system.approx_star_distance(to).max(1.0);
                let dest_period = std::f64::consts::TAU
                    * (r2.powi(3) / (crate::orbit::G * system.star_mass)).sqrt();
                horizon = horizon.max(dest_period * 1.5);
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

    let result = jovian_eval_with_base(&params, base);
    let constraint_status: Vec<ConstraintStatus> = JOVIAN_CONSTRAINT_NAMES
        .iter()
        .zip(result.constraints.iter())
        .map(|(&name, &v)| ConstraintStatus {
            name: name.to_string(),
            value: v,
            satisfied: v >= 0.0,
        })
        .collect();

    ScenarioReport {
        scenario_name: "jovian".to_string(),
        bodies,
        routes,
        constraint_status,
        objective: result.objective,
        feasible: result.is_feasible(),
    }
}

fn inspect_jovian() -> ScenarioReport {
    inspect_jovian_with_config(PlannerConfig::default())
}

// ---------------------------------------------------------------------------
// Slingshot scenario — gas giant flyby, direct transfer too expensive
// ---------------------------------------------------------------------------

const SLINGSHOT_N_PARAMS: usize = 5;

fn slingshot_bounds() -> Vec<(f64, f64)> {
    vec![
        (3.0, 8.0),                   // jove_dist_au: Jove orbital radius (AU)
        (8.0, 25.0),                  // frontier_dist_au: Frontier Post radius (AU)
        (0.0, std::f64::consts::TAU), // jove_anomaly: Jove mean anomaly
        (0.0, std::f64::consts::TAU), // frontier_anomaly: Frontier Post anomaly
        (3.0, 15.0),                  // jove_mass_mult: mass in Jupiter masses
    ]
}

const SLINGSHOT_CONSTRAINT_NAMES: [&str; 2] = ["sling_affordable", "direct_unaffordable"];

const SLINGSHOT_KEYS: [&str; 5] =
    ["jove_dist_au", "frontier_dist_au", "jove_anomaly", "frontier_anomaly", "jove_mass_mult"];

fn build_slingshot_system(v: &[f64]) -> (SolarSystem, Ship) {
    let star_mass = 1.989e30;
    let jove_dist = v[0];
    let frontier_dist = v[1];
    let jove_anomaly = v[2];
    let frontier_anomaly = v[3];
    let jove_mass = v[4] * JUPITER_MASS;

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
            name: "Kepler Station".to_string(),
            mass: 1.0,
            radius: 1e3,
            body_type: BodyType::Rocky,
            parent: Some(0),
            orbit: Some(OrbitalElements::circular(AU, 0.0, star_mass)),
            inhabited: true,
            settlement: Some(SettlementType::Colony),
        },
        Body {
            name: "Jove".to_string(),
            mass: jove_mass,
            radius: 7e7,
            body_type: BodyType::GasGiant,
            parent: Some(0),
            orbit: Some(OrbitalElements::circular(jove_dist * AU, jove_anomaly, star_mass)),
            inhabited: false,
            settlement: None,
        },
        Body {
            name: "Frontier Post".to_string(),
            mass: 1.0,
            radius: 1e3,
            body_type: BodyType::Rocky,
            parent: Some(0),
            orbit: Some(OrbitalElements::circular(frontier_dist * AU, frontier_anomaly, star_mass)),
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

fn slingshot_eval_with_base(v: &[f64], base: PlannerConfig) -> ScoreResult {
    let (system, ship) = build_slingshot_system(v);
    let config = base.for_transfer(&system, 1, 3);

    // Direct transfers
    let direct = porkchop_pipeline(&system, &ship, 1, 3, 0.0, &config, None);
    let cheapest_direct_fuel = direct.iter().map(|t| t.fuel_required).fold(f64::INFINITY, f64::min);

    // Slingshot transfers
    let slingshots = plan_route(&system, &ship, 1, 3, 0.0, None, &config);
    let sling_routes: Vec<_> = slingshots.iter().filter(|t| !t.via_bodies.is_empty()).collect();
    let cheapest_sling_fuel =
        sling_routes.iter().map(|t| t.fuel_required).fold(f64::INFINITY, f64::min);

    let fuel_budget = ship.fuel * 0.9;

    // Constraint 1: slingshot affordable (fuel <= 90% of capacity)
    let c_sling =
        if cheapest_sling_fuel.is_finite() { fuel_budget - cheapest_sling_fuel } else { -1.0 };

    // Constraint 2: direct unaffordable (fuel >= 110% of capacity)
    let c_direct = if cheapest_direct_fuel.is_finite() {
        ship.fuel.mul_add(-1.1, cheapest_direct_fuel)
    } else {
        1.0 // No direct route found = effectively unaffordable
    };

    // Objective: maximize fuel savings gap
    let savings = if cheapest_direct_fuel.is_finite() && cheapest_sling_fuel.is_finite() {
        (cheapest_direct_fuel - cheapest_sling_fuel) / ship.fuel
    } else if cheapest_sling_fuel.is_finite() {
        (ship.fuel - cheapest_sling_fuel) / ship.fuel
    } else {
        0.0
    };

    ScoreResult { objective: savings, constraints: vec![c_sling, c_direct] }
}

fn slingshot_eval(v: &[f64]) -> ScoreResult {
    slingshot_eval_with_base(v, PlannerConfig::default())
}

fn parse_slingshot_params(json: &str) -> Vec<f64> {
    let mut v = vec![0.0; SLINGSHOT_N_PARAMS];
    for line in json.lines() {
        let line = line.trim().trim_end_matches(',');
        let Some((key, val)) = line.split_once(':') else {
            continue;
        };
        let key = key.trim().trim_matches('"');
        let Ok(value) = val.trim().parse::<f64>() else {
            continue;
        };
        if let Some(i) = SLINGSHOT_KEYS.iter().position(|&k| k == key) {
            v[i] = value;
        }
    }
    v
}

fn slingshot_to_json(v: &[f64]) -> String {
    use std::fmt::Write;
    let mut s = String::from("{\n");
    for (i, &key) in SLINGSHOT_KEYS.iter().enumerate() {
        let comma = if i + 1 < SLINGSHOT_KEYS.len() { "," } else { "" };
        let _ = writeln!(s, "  \"{key}\": {}{comma}", v[i]);
    }
    s += "}\n";
    s
}

fn load_slingshot_params() -> Vec<f64> {
    parse_slingshot_params(include_str!("../data/scenarios/slingshot.json"))
}

/// Build the Slingshot Demo system and ship from the embedded data file.
pub fn build_slingshot_from_data() -> (SolarSystem, Ship) {
    let params = load_slingshot_params();
    build_slingshot_system(&params)
}

fn optimize_slingshot_progress(
    initial: &[f64],
    max_evals: usize,
    on_progress: &mut dyn FnMut(&str, &ScoreResult),
) -> (Vec<f64>, ScoreResult) {
    let bounds = slingshot_bounds();
    let constraints = SLINGSHOT_CONSTRAINT_NAMES.map(|name| Constraint { name });
    let problem =
        ConstrainedProblem { bounds: &bounds, constraints: &constraints, scorer: &slingshot_eval };
    let config = ConstrainedConfig {
        outer_iters: 10,
        initial_penalty: 10.0,
        penalty_growth: 3.0,
        ..ConstrainedConfig::default()
    };
    let mut progress_cb = |v: &[f64], r: &ScoreResult| {
        let json = slingshot_to_json(v);
        on_progress(&json, r);
    };
    constrained_optimize_with_progress(initial, &problem, max_evals, &config, &mut progress_cb)
}

fn inspect_slingshot_with_config(base: PlannerConfig) -> ScenarioReport {
    let params = load_slingshot_params();
    let (system, ship) = build_slingshot_system(&params);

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
                let cfg = base.clone().for_transfer(&system, from, to);
                horizon = horizon.max(cfg.horizon);
                let r2 = system.approx_star_distance(to).max(1.0);
                let dest_period = TAU * (r2.powi(3) / (crate::orbit::G * system.star_mass)).sqrt();
                horizon = horizon.max(dest_period * 1.5);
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

    let result = slingshot_eval_with_base(&params, base);
    let constraint_status: Vec<ConstraintStatus> = SLINGSHOT_CONSTRAINT_NAMES
        .iter()
        .zip(result.constraints.iter())
        .map(|(&name, &v)| ConstraintStatus {
            name: name.to_string(),
            value: v,
            satisfied: v >= 0.0,
        })
        .collect();

    ScenarioReport {
        scenario_name: "slingshot".to_string(),
        bodies,
        routes,
        constraint_status,
        objective: result.objective,
        feasible: result.is_feasible(),
    }
}

fn inspect_slingshot() -> ScenarioReport {
    inspect_slingshot_with_config(PlannerConfig::default())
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
        "jovian" => {
            let initial = construct_jovian_params();
            let (optimized, result) = optimize_jovian_progress(&initial, max_evals, on_progress);
            (jovian_to_json(&optimized), result)
        }
        "slingshot" => {
            let initial = load_slingshot_params();
            let (optimized, result) = optimize_slingshot_progress(&initial, max_evals, on_progress);
            (slingshot_to_json(&optimized), result)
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
        "jovian" => inspect_jovian(),
        "slingshot" => inspect_slingshot(),
        _ => panic!("unknown scenario: {name}"),
    }
}

/// List all registered scenario names.
pub fn registered_scenarios() -> Vec<&'static str> {
    vec!["basic", "jovian", "slingshot"]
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
        assert_eq!(names.len(), 3);
        assert!(names.contains(&"basic"));
        assert!(names.contains(&"jovian"));
        assert!(names.contains(&"slingshot"));
    }

    // --- Jovian scenario tests ---

    #[test]
    fn test_jovian_bounds() {
        let bounds = jovian_bounds();
        assert_eq!(bounds.len(), JOVIAN_N_PARAMS);
        for &(lo, hi) in &bounds {
            assert!(lo < hi);
        }
    }

    #[test]
    fn test_jovian_build_system() {
        let v = load_jovian_params();
        let (system, _ship) = build_jovian_system(&v);
        assert_eq!(system.bodies.len(), 4);
        let inhabited_count = system.bodies.iter().filter(|b| b.inhabited).count();
        assert_eq!(inhabited_count, 2);
        assert_eq!(system.bodies[2].body_type, BodyType::GasGiant);
    }

    /// Config for Jovian tests: default grid size (reliable), no slingshot search (fast).
    fn jovian_test_config() -> PlannerConfig {
        PlannerConfig { n_single_flyby: 0, n_double_flyby: 0, ..PlannerConfig::default() }
    }

    #[test]
    fn test_jovian_eval_structure() {
        let v = load_jovian_params();
        let result = jovian_eval_with_base(&v, jovian_test_config());
        assert_eq!(result.constraints.len(), 4);
        assert!(result.objective.is_finite());
    }

    #[test]
    fn test_jovian_json_roundtrip() {
        let v = load_jovian_params();
        let json = jovian_to_json(&v);
        let v2 = parse_jovian_params(&json);
        for (a, b) in v.iter().zip(v2.iter()) {
            assert!((a - b).abs() < 1e-6);
        }
    }

    #[test]
    fn test_jovian_inspect() {
        let report = inspect_jovian_with_config(jovian_test_config());
        assert_eq!(report.scenario_name, "jovian");
        assert_eq!(report.bodies.len(), 4);
    }

    #[test]
    fn test_jovian_constraints_feasible() {
        let v = load_jovian_params();
        let result = jovian_eval_with_base(&v, jovian_test_config());
        assert!(result.is_feasible());
    }

    #[test]
    fn test_build_far_transfer_system() {
        let (system, _ship) = build_far_transfer_system(3.5);
        assert_eq!(system.bodies.len(), 3);
        let inhabited_count = system.bodies.iter().filter(|b| b.inhabited).count();
        assert_eq!(inhabited_count, 2);
    }

    #[test]
    fn test_backtrack_anomaly_identity() {
        let star_mass = 1.989e30;
        // At t=0, angle should remain 0
        let a0 = backtrack_anomaly(2.0, 0.0, 0.0, star_mass);
        assert!(a0.abs() < 1e-10);

        // Known angle/time: backtrack and forward should recover the angle
        let r_au = 3.0;
        let r_m = r_au * AU;
        let period = TAU * (r_m.powi(3) / (G * star_mass)).sqrt();
        // After exactly one full period the angle should return to the original
        let angle = 1.5;
        let a1 = backtrack_anomaly(r_au, angle, period, star_mass);
        assert!((a1 - angle).abs() < 1e-6);
    }

    #[test]
    fn test_closest_approach_objective_finite() {
        let v = load_basic_params();
        let (system, ship) = build_basic_system(&v);
        let config = PlannerConfig::coverage().for_transfer(&system, 1, 2);
        let options = porkchop_pipeline(&system, &ship, 1, 2, 0.0, &config, None);
        assert!(!options.is_empty());
        let affordable: Vec<&TransferOption> = options.iter().collect();
        let score = closest_approach_objective(&system, &affordable);
        assert!(score.is_finite());
        assert!(score > 0.0);
    }

    #[test]
    fn test_construct_jovian_params_in_bounds() {
        let params = construct_jovian_params();
        assert_eq!(params.len(), JOVIAN_N_PARAMS);
        let bounds = jovian_bounds();
        for (i, (&p, &(lo, hi))) in params.iter().zip(bounds.iter()).enumerate() {
            assert!(p >= lo && p <= hi, "param[{i}] = {p} not in [{lo}, {hi}]");
        }
    }

    #[test]
    fn test_construct_produces_valid_system() {
        let params = construct_jovian_params();
        let (system, _ship) = build_jovian_system(&params);
        assert_eq!(system.bodies.len(), 4);
    }

    #[test]
    fn test_construct_jovian_has_affordable_routes() {
        let params = construct_jovian_params();
        let result = jovian_eval_with_base(&params, jovian_test_config());
        // The construction must at least produce affordable transfers
        assert!(result.constraints[0] > 0.0);
        assert!(result.objective > 1.0);
    }

    #[test]
    fn test_jovian_base_construction_has_routes() {
        // The base construction places Jove on the trajectory midpoint.
        // With body-radius exclusion zones (not SOI), routes must still exist.
        let params = construct_jovian_base();
        let (system, ship) = build_jovian_system(&params);
        let config = jovian_test_config().for_transfer(&system, 1, 3);
        let options = porkchop_pipeline(&system, &ship, 1, 3, 0.0, &config, None);
        let fuel_budget = ship.fuel * 0.9;
        assert!(options.iter().any(|o| o.fuel_required <= fuel_budget));
    }

    #[test]
    fn test_jovian_outer_planet_reachable_with_pipeline() {
        // Use the game's actual planner pipeline — the same code path
        // players use when selecting a destination.
        let v = load_jovian_params();
        let (system, ship) = build_jovian_system(&v);
        let config = jovian_test_config().for_transfer(&system, 1, 3);
        let options = porkchop_pipeline(&system, &ship, 1, 3, 0.0, &config, None);
        let fuel_budget = ship.fuel * 0.9;
        // Must have at least one affordable option with 10% fuel margin
        assert!(options.iter().any(|o| o.fuel_required <= fuel_budget));
    }

    #[test]
    fn test_jovian_both_fast_and_slow_routes_affordable() {
        // Use the game's actual planner pipeline to verify route diversity.
        let v = load_jovian_params();
        let (system, ship) = build_jovian_system(&v);
        let config = jovian_test_config().for_transfer(&system, 1, 3);
        let options = porkchop_pipeline(&system, &ship, 1, 3, 0.0, &config, None);
        let fuel_budget = ship.fuel * 0.9;
        let affordable: Vec<&TransferOption> =
            options.iter().filter(|o| o.fuel_required <= fuel_budget).collect();
        assert!(affordable.len() >= 2);
        let min_t = affordable.iter().map(|o| o.travel_time).fold(f64::INFINITY, f64::min);
        let max_t = affordable.iter().map(|o| o.travel_time).fold(0.0_f64, f64::max);
        // Slowest affordable route must be at least 1.5x the fastest
        assert!(max_t >= 1.5 * min_t);
    }

    #[test]
    fn test_jovian_affordable_constraint_uses_margin() {
        // Verify the constraint value reflects 10% margin, not raw fuel
        let v = load_jovian_params();
        let result = jovian_eval_with_base(&v, jovian_test_config());
        // c_affordable is the first constraint
        let c_affordable = result.constraints[0];
        // Must be positive (feasible) and represent fuel_budget - fuel, not ship.fuel - fuel
        assert!(c_affordable > 0.0);
        assert!(c_affordable.is_finite());
    }

    // --- Slingshot scenario tests ---

    #[test]
    fn test_slingshot_bounds() {
        let bounds = slingshot_bounds();
        assert_eq!(bounds.len(), SLINGSHOT_N_PARAMS);
        for &(lo, hi) in &bounds {
            assert!(lo < hi);
        }
    }

    #[test]
    fn test_slingshot_build_system() {
        let v = load_slingshot_params();
        let (system, _ship) = build_slingshot_system(&v);
        assert_eq!(system.bodies.len(), 4);
        let inhabited_count = system.bodies.iter().filter(|b| b.inhabited).count();
        assert_eq!(inhabited_count, 2);
        assert_eq!(system.bodies[2].body_type, BodyType::GasGiant);
    }

    #[test]
    fn test_slingshot_eval_structure() {
        let v = load_slingshot_params();
        let config = PlannerConfig { n_single_flyby: 10, ..PlannerConfig::coverage() };
        let result = slingshot_eval_with_base(&v, config);
        assert_eq!(result.constraints.len(), 2);
        assert!(result.objective.is_finite());
    }

    #[test]
    fn test_slingshot_json_roundtrip() {
        let v = load_slingshot_params();
        let json = slingshot_to_json(&v);
        let v2 = parse_slingshot_params(&json);
        for (a, b) in v.iter().zip(v2.iter()) {
            assert!((a - b).abs() < 1e-6);
        }
    }

    #[test]
    fn test_slingshot_inspect() {
        let config = PlannerConfig { n_single_flyby: 10, ..PlannerConfig::coverage() };
        let report = inspect_slingshot_with_config(config);
        assert_eq!(report.scenario_name, "slingshot");
        assert_eq!(report.bodies.len(), 4);
    }
}
