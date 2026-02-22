# Hierarchical Black-Box Optimizer: Rust Implementation Notes

## Problem Summary

Minimize a smooth black-box function `f(x)` where `x` is an N-dimensional real vector. Key properties:

- No gradient available; f is smooth (twice-differentiable)
- Some coordinates must be >= 0 (bound constraints)
- f values span ~6 orders of magnitude; the minimum is ~10⁶× smaller than typical values
- **Hierarchical sensitivity**: early coordinates (x_0, x_1, ...) have much larger gradients and can completely change the meaning of later coordinates. Think of it as a path through a cost landscape where each x_i chooses a direction — a small change to x_0 can cause x_5 to navigate into a completely different region.
- **Warm start**: the caller provides one or more starting seeds expected to be within roughly an order of magnitude of the optimum. Domain knowledge is used to generate these seeds, and at least one is expected to be in the right basin. This is a refinement problem, not a global search.

## Strategy Overview

Two phases, run independently from each seed, then take the best result:

1. **Log-transform + layered coordinate descent** (cheap, exploits hierarchical structure to settle early coordinates before optimizing later ones)
2. **BOBYQA local refinement** (builds quadratic model of the local landscape for fast convergence on smooth functions)

The caller provides multiple starting seeds. Each seed is optimized independently through both phases, and the best result across all seeds is returned.

Always optimize `g(x) = ln(f(x))` instead of `f(x)` directly. This compresses the 6-order-of-magnitude dynamic range to ~14 units and amplifies the gradient signal near the minimum where f is small.

### Why not CMA-ES?

CMA-ES was evaluated experimentally and found to perform poorly on this problem class. Its strength is global exploration via population-based search, which is unnecessary given good starting seeds. The evaluation budget is better spent on coordinate descent (which exploits the known hierarchical structure) and BOBYQA (which exploits smoothness). Global coverage is handled instead by running the pipeline from multiple domain-informed starting seeds.

## Crate Dependencies

```toml
[dependencies]
argmin = { version = "0.10", features = ["slog-logger"] }
argmin-math = { version = "0.4", features = ["ndarray_latest-serde"] }
nlopt = "0.7"
ndarray = "0.16"
```

- `argmin`: Brent's method for 1D bounded optimization, L-BFGS for optional finite-difference gradient polishing
- `nlopt`: Rust bindings to NLopt (statically linked). Provides BOBYQA with native bound constraints and per-coordinate initial step sizes
- `ndarray`: Array backend for argmin

## Core Interface

Define the objective function as a trait so both phases can share it:

```rust
/// The black-box objective. Implementations must be Clone + Send.
trait Objective: Clone + Send {
    /// Evaluate f(x). Must return f64 > 0 for all valid x.
    fn evaluate(&self, x: &[f64]) -> f64;

    /// Dimension of the problem.
    fn dim(&self) -> usize;

    /// Lower bounds per coordinate. Use f64::NEG_INFINITY for unbounded.
    fn lower_bounds(&self) -> Vec<f64>;

    /// Upper bounds per coordinate. Use f64::INFINITY for unbounded.
    fn upper_bounds(&self) -> Vec<f64>;
}

/// Log-transformed wrapper. Use this everywhere instead of calling f directly.
fn log_objective(obj: &impl Objective, x: &[f64]) -> f64 {
    let val = obj.evaluate(x);
    assert!(val > 0.0, "f(x) must be strictly positive for log-transform");
    val.ln()
}
```

## Coordinate Prescaling

Before any optimizer sees the coordinates, rescale each dimension so that expected ranges are O(1). This is critical for BOBYQA's single trust-region radius to work reasonably across all coordinates.

```rust
struct PrescaledObjective<O: Objective> {
    inner: O,
    /// scale[i] and offset[i] define: x_original[i] = x_scaled[i] * scale[i] + offset[i]
    scale: Vec<f64>,
    offset: Vec<f64>,
}

impl<O: Objective> PrescaledObjective<O> {
    /// Create prescaling that maps [lower, upper] -> [0, 1] for each coordinate.
    /// For unbounded coordinates, use a reasonable estimate of the expected range.
    fn from_bounds(inner: O) -> Self {
        let lb = inner.lower_bounds();
        let ub = inner.upper_bounds();
        let n = inner.dim();
        let mut scale = vec![1.0; n];
        let mut offset = vec![0.0; n];
        for i in 0..n {
            if lb[i].is_finite() && ub[i].is_finite() {
                scale[i] = ub[i] - lb[i];
                offset[i] = lb[i];
            }
            // For unbounded dims, leave scale=1, offset=0 or set manually
        }
        Self { inner, scale, offset }
    }

    fn to_original(&self, x_scaled: &[f64]) -> Vec<f64> {
        x_scaled.iter().enumerate()
            .map(|(i, &v)| v * self.scale[i] + self.offset[i])
            .collect()
    }

    fn to_scaled(&self, x_original: &[f64]) -> Vec<f64> {
        x_original.iter().enumerate()
            .map(|(i, &v)| (v - self.offset[i]) / self.scale[i])
            .collect()
    }

    fn evaluate_log(&self, x_scaled: &[f64]) -> f64 {
        let x_orig = self.to_original(x_scaled);
        self.inner.evaluate(&x_orig).ln()
    }
}
```

## Phase 1: Layered Coordinate Descent

Exploit the known sensitivity ordering. Optimize coordinates sequentially: x_0 first, then x_1, etc. This respects the hierarchical structure — settling early coordinates before later ones prevents BOBYQA from wasting evaluations building quadratic models in a region that will shift once an early coordinate moves.

Since we start near the optimum, 1-2 forward+backward sweeps are sufficient. The goal is alignment, not deep optimization.

### Algorithm

```
function layered_coordinate_descent(obj, x0, n_sweeps=2):
    x = x0
    for sweep in 0..n_sweeps:
        for i in 0..N:
            x[i] = argmin_{v in [lb[i], ub[i]]} log_objective(obj, x with x[i] = v)
        for i in (0..N).rev():
            x[i] = argmin_{v in [lb[i], ub[i]]} log_objective(obj, x with x[i] = v)
    return x
```

### 1D subproblem solver

Use Brent's method from `argmin` for each coordinate:

```rust
use argmin::solver::brent::BrentOpt;
use argmin::core::{CostFunction, Executor};

struct OneDSlice<'a, O: Objective> {
    obj: &'a PrescaledObjective<O>,
    x: Vec<f64>,       // current full vector (scaled)
    coord_index: usize, // which coordinate to optimize
}

impl<O: Objective> CostFunction for OneDSlice<'_, O> {
    type Param = f64;
    type Output = f64;

    fn cost(&self, v: &f64) -> Result<f64, argmin::core::Error> {
        let mut x = self.x.clone();
        x[self.coord_index] = *v;
        Ok(self.obj.evaluate_log(&x))
    }
}

fn optimize_one_coord<O: Objective>(
    obj: &PrescaledObjective<O>,
    x: &mut Vec<f64>,
    i: usize,
    lb: f64,
    ub: f64,
) {
    let problem = OneDSlice { obj, x: x.clone(), coord_index: i };
    let solver = BrentOpt::new(lb, ub);
    let result = Executor::new(problem, solver)
        .configure(|state| state.max_iters(100))
        .run()
        .unwrap();
    x[i] = *result.state.best_param.as_ref().unwrap();
}
```

### Full Phase 1

```rust
fn phase1_layered_descent<O: Objective>(
    obj: &PrescaledObjective<O>,
    x0: &[f64],
    n_sweeps: usize,
) -> Vec<f64> {
    let n = x0.len();
    let mut x = x0.to_vec();

    for _sweep in 0..n_sweeps {
        // Forward pass: settle early (sensitive) coordinates first
        for i in 0..n {
            optimize_one_coord(obj, &mut x, i, 0.0, 1.0); // scaled bounds
        }
        // Backward pass: re-adjust early coords given optimized later ones
        for i in (0..n).rev() {
            optimize_one_coord(obj, &mut x, i, 0.0, 1.0);
        }
    }

    x
}
```

**Tuning**: With a warm start, 1-2 sweeps should suffice. Track log(f) improvement per sweep — if a sweep improves by less than 0.01 in log-space, stop early. If the starting point is further from optimal than expected, increase to 3-5 sweeps.

## Phase 2: BOBYQA Refinement

BOBYQA builds a quadratic interpolation model of the objective within a trust region and minimizes the model subject to bounds. For smooth functions near a minimum, this converges rapidly — it effectively learns the local Hessian structure. This is the main optimization phase.

```rust
use nlopt::{Nlopt, Algorithm, Target};

fn phase2_bobyqa<O: Objective>(
    obj: &PrescaledObjective<O>,
    x0: &[f64],
) -> Vec<f64> {
    let n = x0.len();
    let mut x = x0.to_vec();

    // Wrap for nlopt's expected signature
    let objective = |x: &[f64], _gradient: Option<&mut [f64]>, _data: &mut ()| -> f64 {
        obj.evaluate_log(x)
    };

    let mut opt = Nlopt::new(
        Algorithm::Bobyqa,
        n,
        objective,
        Target::Minimize,
        (),
    );

    // Bounds in scaled space
    opt.set_lower_bounds(&vec![0.0; n]).unwrap();
    opt.set_upper_bounds(&vec![1.0; n]).unwrap();

    // Initial trust region radius (RHOBEG).
    // For a warm start on [0,1]-scaled vars, 0.05 is a good default.
    // Smaller (0.01-0.02) if the start is very close to optimal.
    // Larger (0.1-0.2) if the start might be further off.
    opt.set_initial_step1(0.05).unwrap();

    // Termination criteria
    opt.set_xtol_rel(1e-10).unwrap();
    opt.set_ftol_rel(1e-12).unwrap();
    opt.set_maxeval(10_000).unwrap();

    match opt.optimize(&mut x) {
        Ok((_target, fmin)) => {
            eprintln!("BOBYQA converged: log(f) = {fmin:.6}");
        }
        Err(e) => {
            eprintln!("BOBYQA finished with: {e:?}");
            // BOBYQA may return RoundoffLimited — the result is usually still good
        }
    }

    x
}
```

### BOBYQA tuning notes

- **Per-coordinate initial step sizes**: `opt.set_initial_step()` takes a `&[f64]` and sets different RHOBEG values per coordinate. NLopt internally rescales proportional to these steps. This is valuable if prescaling doesn't fully equalize sensitivities — give smaller initial steps to more sensitive (earlier) coordinates.
- **RHOBEG for warm starts**: Since the starting point is expected to be within an order of magnitude, `RHOBEG = 0.05` on [0,1]-scaled coordinates is reasonable. If coordinate descent (Phase 1) has already refined the point, BOBYQA mostly needs to handle the diagonal/cross-coordinate adjustments that coordinate descent misses.
- BOBYQA requires `n >= 2`.
- BOBYQA uses `2*n + 1` interpolation points by default. This is a good default; don't change it unless you have a reason.
- `RoundoffLimited` is a common termination status and does not indicate failure. The result is usually still good — it means BOBYQA has refined to the point where further progress is limited by floating-point precision.

## Multi-Seed Runner

The caller provides multiple starting seeds from domain knowledge. Run the full pipeline (Phase 1 → Phase 2) independently from each seed and return the best result.

```rust
struct OptimizationResult {
    x_original: Vec<f64>,
    x_scaled: Vec<f64>,
    log_f: f64,
    seed_index: usize,
}

fn optimize<O: Objective>(obj: O, seeds: &[Vec<f64>]) -> OptimizationResult {
    assert!(!seeds.is_empty(), "Must provide at least one starting seed");
    let prescaled = PrescaledObjective::from_bounds(obj);

    let mut best: Option<OptimizationResult> = None;

    for (idx, seed) in seeds.iter().enumerate() {
        let x0_scaled = prescaled.to_scaled(seed);

        // Phase 1: Layered coordinate descent
        eprintln!("Seed {idx}: Phase 1 (coordinate descent)");
        let x1 = phase1_layered_descent(&prescaled, &x0_scaled, 2);
        let cost1 = prescaled.evaluate_log(&x1);
        eprintln!("  log(f) = {cost1:.6}");

        // Phase 2: BOBYQA refinement
        eprintln!("Seed {idx}: Phase 2 (BOBYQA)");
        let x2 = phase2_bobyqa(&prescaled, &x1);
        let cost2 = prescaled.evaluate_log(&x2);
        eprintln!("  log(f) = {cost2:.6}");

        let result = OptimizationResult {
            x_original: prescaled.to_original(&x2),
            x_scaled: x2,
            log_f: cost2,
            seed_index: idx,
        };

        if best.as_ref().map_or(true, |b| result.log_f < b.log_f) {
            best = Some(result);
        }
    }

    let best = best.unwrap();
    eprintln!(
        "Best result from seed {}: log(f) = {:.6}, f = {:.6e}",
        best.seed_index, best.log_f, best.log_f.exp()
    );
    best
}
```

### Parallelism

If `Objective` is `Send + Sync` and evaluations are independent, the seeds can be optimized in parallel trivially with rayon:

```rust
use rayon::prelude::*;

fn optimize_parallel<O: Objective + Sync>(obj: O, seeds: &[Vec<f64>]) -> OptimizationResult {
    let prescaled = PrescaledObjective::from_bounds(obj);

    seeds.par_iter().enumerate()
        .map(|(idx, seed)| {
            let x0_scaled = prescaled.to_scaled(seed);
            let x1 = phase1_layered_descent(&prescaled, &x0_scaled, 2);
            let x2 = phase2_bobyqa(&prescaled, &x1);
            let cost = prescaled.evaluate_log(&x2);
            OptimizationResult {
                x_original: prescaled.to_original(&x2),
                x_scaled: x2,
                log_f: cost,
                seed_index: idx,
            }
        })
        .min_by(|a, b| a.log_f.partial_cmp(&b.log_f).unwrap())
        .unwrap()
}
```

Add `rayon = "1.10"` to dependencies if using this.

## Handling Non-Negativity Constraints

Two options, in order of preference:

1. **Use bounds directly**: Set `lower_bounds[i] = 0.0`. Both Brent's method and BOBYQA support bound constraints natively. This is the simplest and best approach.

2. **Log-space transformation for coordinates**: If a coordinate must be > 0 and you want the optimizer to explore multiplicatively rather than additively (useful when the optimal value might be 0.001 or 1000), optimize `y_i = ln(x_i)` and convert back via `x_i = exp(y_i)`. This makes the coordinate unbounded in y-space. Be careful: this changes the effective step sizes and can interact poorly with the prescaling.

Prefer option 1 unless you have a specific reason to use option 2.

## Practical Tuning Advice

### Evaluation budget

- Phase 1 costs `2 * n_sweeps * N * (evals_per_brent)` evaluations, where `evals_per_brent` is typically 20-50. For N=100, 2 sweeps: ~4K-20K evals per seed.
- Phase 2 (BOBYQA): typically 1K-10K evals for local refinement.
- Total per seed: ~5K-30K evals. With 10 seeds: ~50K-300K evals total.

### When Phase 1 alone might suffice

If the cross-coordinate coupling is weak (i.e., optimizing x_i doesn't drastically change the optimal x_j for j != i), then layered coordinate descent may converge well on its own. Check by comparing Phase 1 result to Phase 2 result — if they're similar, Phase 2 is adding little value and can be dropped or given a tighter evaluation budget for future runs.

### Monitoring convergence

Log `log(f(x))` at each stage. Expected pattern with a warm start:
- Phase 1: moderate improvement (aligning the hierarchy, maybe 1-3 units in log-space)
- Phase 2: smaller improvement (cross-coordinate refinement, maybe 0.1-1 units in log-space)

If Phase 1 doesn't improve much, the starting point was already well-aligned — Phase 2 may still help if there's diagonal coupling. If Phase 2 doesn't improve on Phase 1, the function may be approximately separable along coordinate axes near the optimum.

### Dimensionality limits

Both phases scale well to N ~ 1000+. BOBYQA's per-iteration cost is O(N²) for the quadratic model update, so it starts getting slow around N ~ 1000-2000, but evaluation cost usually dominates.

### Choosing RHOBEG

RHOBEG (initial trust region radius) is the most important BOBYQA tuning parameter.

- **Too large**: BOBYQA wastes evaluations building models over regions where the quadratic approximation is poor (especially problematic with the hierarchical sensitivity — large steps in early coordinates invalidate the model everywhere).
- **Too small**: BOBYQA converges to a nearby local feature without exploring enough. Since Phase 1 has already done coordinate-wise refinement, this is less of a concern.
- **Rule of thumb**: After prescaling to [0, 1], set RHOBEG to roughly the expected distance from the Phase 1 result to the true optimum. With a warm start, 0.02-0.1 is reasonable.

## Alternative: Finite-Difference L-BFGS-B

Since f is smooth, you can estimate gradients via central differences: `∂f/∂x_i ≈ (f(x + h*e_i) - f(x - h*e_i)) / (2h)`. This costs 2N evaluations per gradient. If f is cheap, this converges much faster than BOBYQA for local polishing because each step uses full gradient information rather than building it up incrementally via interpolation.

Use it as a Phase 2 alternative to BOBYQA:

```rust
use argmin::solver::linesearch::MoreThuenteLineSearch;
use argmin::solver::quasinewton::LBFGS;

// Implement both CostFunction and Gradient for your problem,
// where Gradient uses central differences on log(f(x)).
// The Gradient impl computes:
//   g[i] = (log_f(x + h*e_i) - log_f(x - h*e_i)) / (2*h)
// with h = eps_sqrt * max(|x[i]|, 1.0)
// where eps_sqrt = f64::EPSILON.sqrt() ≈ 1.49e-8
```

Set `h ≈ 1e-7 * max(|x_i|, 1)` for double precision. The trade-off: 2N evaluations per step but much more informative steps. Worth trying if f evaluations are fast (<1ms). Does not handle bound constraints directly — clamp the gradient to zero at active bounds, or use a projected gradient approach.

Note: argmin's L-BFGS does not natively support bounds. For bound-constrained gradient-based optimization, NLopt provides `Algorithm::Lbfgs` (requires gradient) or you can implement L-BFGS-B yourself. Alternatively, use NLopt's `Algorithm::Slsqp` which handles bounds and uses gradient information.

### When to prefer L-BFGS-B over BOBYQA

- f evaluations are cheap (< 1ms each)
- N is large (> 200): L-BFGS-B needs O(N) evaluations per step vs BOBYQA's slower model-building
- The function is well-conditioned near the optimum (no near-singular Hessian)
- You don't need absolute precision at bounds (gradient-based methods can be finicky at active bound constraints)

### When to prefer BOBYQA

- f evaluations are moderately expensive (> 10ms each) — BOBYQA extracts more information per evaluation
- N is moderate (< 200)
- Robust bound constraint handling matters
- You want simplicity (no gradient step size tuning)
