# Navigation Pipeline

## Overview

A simple, reliable pipeline for computing transfer trajectories between two points in an N-body system. The philosophy: generate a crude initial trajectory using a simplified gravity model, correct it under full N-body physics, then optimize twice (once for speed, once for fuel) to produce two route options.

The pipeline does not search for gravity assists or slingshots. It finds direct transfers — the kind where you burn to leave, coast, maybe correct once or twice, and burn to arrive. Slingshot routes are a separate planning layer that can feed into this pipeline's optimizer if desired.

### Pipeline stages

```
Stage 1: Pork chop scan (~40ms)
    Simplified single-star Lambert over a grid of (t_dep, t_arr).
    Finds the feasible region. Pareto frontier of Lambert candidates
    populates the initial display set.

Stage 2: Corrected Lambert transfer (<1ms each)
    Propagate Lambert trajectories under full N-body gravity,
    applying ZEM correction burns to stay on course.

Stage 3: Optimization (~100-500ms each, progressive)
    Optimize the fast pick for speed and the economy pick for fuel.
    Frontier updates stream to the UI as trajectories improve.
    Cross-check for accidental improvements.

Output: A Pareto frontier of trajectories for display, with two
        highlighted picks — "fast" and "economy".
```

## Stage 1: Pork Chop Scan

### The simplified gravity model

Replace the full N-body system with a single central mass at the barycentre:

```
μ_total = Σ μᵢ   (sum of all massive bodies' gravitational parameters)
```

All orbits in this model are Keplerian (conic sections). The approximation is reasonable for interplanetary transfers where the star dominates, and deliberately crude near moons or in binary systems — the correction burns in Stage 2 absorb the error.

### Departure and arrival states

**Departure point (station A):** Compute A's position and velocity at any candidate departure time using its known orbit or ephemeris. If A orbits a moon or planet (not the star directly), you have two options:

**Option A (simple):** Ignore the local body entirely. Use A's barycentre-frame position and velocity. The Lambert solve will produce a departure burn that implicitly includes escaping the local body's gravity well. The correction burns in Stage 2 handle the actual escape dynamics. This is crude but works — the optimizer fixes it.

**Option B (better initial guess):** Add the local body's escape velocity to the Lambert departure Δv. If the Lambert solve says you need to depart at velocity `v_lambert`, and you're in a circular orbit at radius `r` around a body with parameter `μ_local`, the actual Δv is:

```
v_inf = |v_lambert - v_body|          (hyperbolic excess velocity relative to local body)
v_orbit = √(μ_local / r)             (circular orbit speed)
v_depart = √(v_inf² + 2·μ_local/r)   (vis-viva at periapsis of escape hyperbola)
Δv_escape = v_depart - v_orbit
```

This gives a more accurate fuel estimate for the pork chop plot, which means the feasibility boundary is more reliable. But the actual trajectory still uses the simple approach (Lambert departure + corrections).

**Arrival point (target B):** B follows a known trajectory — either a Keplerian orbit, or a precomputed path with planned burns. At any candidate arrival time `t_arr`, compute B's position `r_B(t_arr)` and velocity `v_B(t_arr)`. The Lambert solve gives the transfer orbit's arrival velocity `v_lambert_arr`, and the cost of velocity matching at arrival is `|v_lambert_arr - v_B|` — included in the total Δv.

If B has planned burns, its trajectory is piecewise Keplerian in the single-star model. For each segment (between consecutive burns), you can evaluate position and velocity analytically. Just pick the right segment for each `t_arr`.

### The grid search

The search space is two-dimensional: departure time `t_dep` and arrival time `t_arr` (equivalently, `t_dep` and time of flight `TOF = t_arr - t_dep`).

```python
def pork_chop_scan(
    station_a: Orbiter,
    target_b: Orbiter,      # has method .state(t) -> (pos, vel)
    mu_total: float,
    t_now: float,
    t_dep_range: tuple[float, float],   # (earliest, latest) departure
    t_arr_range: tuple[float, float],   # (earliest, latest) arrival
    n_dep: int = 200,
    n_arr: int = 200,
    dv_max: float = float('inf'),
) -> PorkChopResult:
    """Evaluate Lambert transfers over a grid of (t_dep, t_arr).
    
    For each grid point:
    1. Compute departure position and velocity (station A's orbit).
    2. Compute arrival position and velocity (target B's trajectory).
    3. Solve Lambert's problem for the transfer orbit.
    4. Compute departure Δv = |v_lambert_departure - v_station|.
    5. Compute arrival Δv = |v_lambert_arrival - v_target|.
    6. Total Δv = departure + arrival. This is the true cost of the
       transfer: the departure burn plus an implicit braking burn at
       arrival to match the target's velocity.
    
    Args:
        t_dep_range: search window for departure. Typically 
            (t_now, t_now + a few orbital periods).
        t_arr_range: search window for arrival. Must satisfy 
            t_arr > t_dep for all grid points.
        n_dep, n_arr: grid resolution. 200×200 = 40,000 evaluations,
            each ~1μs = ~40ms total.
        dv_max: fuel budget as total Δv (departure + arrival).
            Points exceeding this are marked infeasible.
    
    Returns a PorkChopResult containing the grid, Δv values, and
    the locations of key features (minimum Δv, minimum time, Pareto
    front of Δv vs time).
    """
    dep_times = linspace(t_dep_range[0], t_dep_range[1], n_dep)
    arr_times = linspace(t_arr_range[0], t_arr_range[1], n_arr)
    
    results = []
    
    for t_dep in dep_times:
        r1, v1 = station_a.state(t_dep)
        
        for t_arr in arr_times:
            tof = t_arr - t_dep
            if tof <= 0:
                continue
            
            r2, v2 = target_b.state(t_arr)
            
            # Lambert solve
            try:
                v_dep, v_arr = lambert(r1, r2, tof, mu_total)
            except NoSolution:
                continue  # near-180° transfer or other degeneracy
            
            dv_departure = norm(v_dep - v1)
            dv_arrival = norm(v_arr - v2)
            dv_total = dv_departure + dv_arrival
            
            results.append(PorkChopPoint(
                t_dep=t_dep,
                t_arr=t_arr,
                tof=tof,
                dv_departure=dv_departure,
                dv_arrival=dv_arrival,
                dv_total=dv_total,
                v_lambert_dep=v_dep,
                v_lambert_arr=v_arr,
                feasible=(dv_total <= dv_max),
            ))
    
    return PorkChopResult(results)
```

### Selecting candidates from the pork chop plot

The scan produces a 2D map of Δv vs (t_dep, t_arr). From this, extract two candidates:

**Fastest feasible:** The point with the smallest `t_arr` where `Δv ≤ dv_max`. This is the earliest you can possibly arrive given your fuel budget.

**Cheapest feasible:** The point with the smallest `Δv`. This is the most fuel-efficient transfer.

Both are initial guesses — the optimizer will improve them. If the pork chop plot has multiple local minima (common when the orbital geometry allows both short-way and long-way transfers), extract one candidate from each basin. The optimizer can't jump between basins (it's local), so you need at least one starting point per basin.

```python
def extract_candidates(scan: PorkChopResult, 
                        dv_max: float,
                        t_max: float,
) -> list[PorkChopPoint]:
    """Extract candidate (t_dep, t_arr) pairs from the pork chop scan.
    
    Returns candidates for:
    1. Minimum arrival time with Δv ≤ dv_max.
    2. Minimum Δv with t_arr ≤ t_max.
    3. Any other local minima in Δv that represent distinct transfer
       geometries (different basins in the pork chop plot).
    """
    feasible = [p for p in scan.points if p.feasible and p.t_arr <= t_max]
    
    if not feasible:
        return []  # no feasible transfer exists in the search window
    
    candidates = []
    
    # Fastest: minimum t_arr
    fastest = min(feasible, key=lambda p: p.t_arr)
    candidates.append(fastest)
    
    # Cheapest: minimum total Δv
    cheapest = min(feasible, key=lambda p: p.dv_total)
    if cheapest.t_arr != fastest.t_arr:  # avoid duplicate
        candidates.append(cheapest)
    
    # Additional basins: cluster the feasible points by (t_dep, t_arr)
    # and extract the minimum-Δv point from each cluster.
    # Simple approach: if there's a feasible point with t_dep differing
    # from all existing candidates by more than 1 orbital period,
    # it's likely a different basin.
    # This is a heuristic. For a more robust approach, use the pork
    # chop plot's topology (contour connectivity).
    
    return candidates
```

### Refining the grid

The coarse grid (200×200) identifies the feasible region and approximate minima. For precise starting points, refine around each candidate:

```python
def refine_candidate(
    candidate: PorkChopPoint,
    station_a: Orbiter,
    target_b: Orbiter,
    mu_total: float,
    mode: str,             # 'min_time' or 'min_fuel'
    dv_max: float,
    t_max: float,
    n_refine: int = 50,
) -> PorkChopPoint:
    """Refine a candidate from the coarse grid.
    
    For min_time: bisect on t_arr to find the earliest feasible arrival.
    For each trial t_arr, sweep t_dep to find the cheapest departure.
    
    For min_fuel: Nelder-Mead or grid search in a small window around
    the candidate to find the true minimum-Δv point.
    
    Total evaluations: ~2500 (50×50 fine grid), ~2.5ms.
    """
    # Fine grid around candidate
    dt_dep = (candidate.t_dep - station_a.period * 0.1, 
              candidate.t_dep + station_a.period * 0.1)
    dt_arr = (candidate.t_arr - candidate.tof * 0.1,
              candidate.t_arr + candidate.tof * 0.1)
    
    fine_scan = pork_chop_scan(
        station_a, target_b, mu_total,
        t_now=dt_dep[0],
        t_dep_range=dt_dep,
        t_arr_range=dt_arr,
        n_dep=n_refine,
        n_arr=n_refine,
        dv_max=dv_max,
    )
    
    feasible = [p for p in fine_scan.points if p.feasible and p.t_arr <= t_max]
    if not feasible:
        return candidate  # refinement didn't help
    
    if mode == 'min_time':
        return min(feasible, key=lambda p: p.t_arr)
    else:
        return min(feasible, key=lambda p: p.dv_total)
```

### Choosing the search window

The departure and arrival time ranges determine what transfers the scan can find. Too narrow and you miss good options. Too wide and the grid is too coarse.

**Departure window:** `t_now` to `t_now + P_A`, where `P_A` is the departure station's orbital period (or the period of its parent body if it orbits a moon). There's rarely benefit to waiting more than one orbit — the geometry repeats.

**Arrival window:** `t_now + TOF_min` to `t_now + TOF_max`, where:
- `TOF_min`: Rough lower bound. For a Hohmann-like transfer, `TOF = π√(a³/μ)` where `a = (r₁+r₂)/2`. Halve this for an aggressive lower bound.
- `TOF_max`: Upper bound based on patience. A few multiples of the Hohmann TOF, or the synodic period of the two bodies, whichever is larger.

For the first scan, be generous with the window and use a coarse grid. The refinement step narrows down cheaply.

## Stage 2: Corrected Lambert Transfer

### Purpose

The Lambert solution from Stage 1 assumes a single central mass. The actual system has multiple massive bodies. The corrected Lambert transfer propagates the ship under full N-body gravity while applying small correction burns to stay approximately on the Lambert trajectory. The result is a trajectory that actually reaches the target in the real gravity field.

The corrections are deliberately crude — dozens to hundreds of small burns, not optimized at all. The Stage 3/4 optimizer will clean them up. The only goal here is to produce a trajectory that gets within a reasonable distance of the target.

### ZEM (Zero-Effort Miss) Guidance

At each guidance step, compute where the ship would arrive by coasting (no more burns) under full N-body gravity, compare to where it should arrive, and compute a correction burn.

The full N-body coast prediction is expensive (it requires propagating to arrival). Instead, use a quadratic approximation: predict the coast endpoint assuming only the current gravitational acceleration persists:

```
coast_pos(t_arr) ≈ pos + vel · T + 0.5 · a_grav · T²
coast_vel(t_arr) ≈ vel + a_grav · T
```

where `T = t_arr - t_current` is the time remaining. This is the "zero-effort miss" prediction — where you'd end up with zero effort (no more burns).

The miss vector is:

```
miss_pos = target_pos(t_arr) - coast_pos(t_arr)
miss_vel = target_vel(t_arr) - coast_vel(t_arr)   (if velocity matching desired)
```

For a position-only intercept (no velocity matching):

```
miss_pos = target_pos(t_arr) - coast_pos(t_arr)
```

The optimal correction from linear guidance theory:

```
a_correction = 6 · miss_pos / T² - 2 · (vel_error) / T    (with velocity matching)
a_correction = 2 · miss_pos / T²                            (position only)
```

As a discrete impulse applied at the current time:

```
Δv_correction = a_correction · dt_guidance
```

where `dt_guidance` is the interval between guidance updates (e.g. every 1000 propagation steps).

### Implementation

```python
def corrected_lambert_transfer(
    station_a: Orbiter,
    target_b: Orbiter,
    candidate: PorkChopPoint,
    massive_bodies: list[MassiveBody],
    dt_prop: float = 600.0,          # propagation timestep (seconds)
    dt_guidance: float = 3600.0,     # guidance update interval (seconds)
) -> tuple[list[Burn], State, float]:
    """Build a corrected Lambert transfer under full N-body gravity.
    
    Starts from the Lambert departure velocity, propagates under N-body
    gravity, and applies ZEM correction burns at regular intervals to
    stay on course toward the target's predicted position at t_arr.
    
    The guidance targets both position and velocity at arrival. This 
    doesn't mean the corrections achieve exact velocity matching — 
    the ZEM guidance is approximate. But it produces a trajectory 
    that's roughly aimed at the right velocity, giving the optimizer 
    a better starting point. The optimizer then adjusts the trajectory
    to find the optimal trade-off between en-route fuel and arrival 
    velocity mismatch.
    
    Args:
        candidate: the (t_dep, t_arr, v_lambert_dep) from the pork chop scan.
        dt_prop: N-body propagation timestep.
        dt_guidance: how often to apply corrections. Longer intervals
            mean fewer (but larger) correction burns. 3600s (1 hour) is
            a good default — corrections are frequent enough to track 
            the real gravity field without producing absurdly many burns.
    
    Returns:
        burns: list of Burn (departure burn + correction burns)
        ship_state: initial state at departure
        t_arr: arrival time (unchanged from candidate)
    """
    t_dep = candidate.t_dep
    t_arr = candidate.t_arr
    
    # Departure state
    r_dep, v_station = station_a.state(t_dep)
    v_lambert = candidate.v_lambert_dep
    
    # Departure burn: from station velocity to Lambert velocity
    dv_depart = v_lambert - v_station
    burns = [Burn(t_dep, dv_depart)]
    
    # Initial state after departure burn
    s = State(r_dep, v_lambert)
    
    # Propagate under N-body gravity with periodic corrections
    t = t_dep
    steps_since_correction = 0
    steps_per_correction = max(1, int(dt_guidance / dt_prop))
    
    while t < t_arr - dt_guidance:
        # N-body propagation step
        a_grav = compute_gravity(s.pos, massive_bodies, t)
        half_vel = s.vel + 0.5 * dt_prop * a_grav
        new_pos = s.pos + dt_prop * half_vel
        a_new = compute_gravity(new_pos, massive_bodies, t + dt_prop)
        new_vel = half_vel + 0.5 * dt_prop * a_new
        s = State(new_pos, new_vel)
        t += dt_prop
        steps_since_correction += 1
        
        # Apply correction?
        if steps_since_correction >= steps_per_correction:
            steps_since_correction = 0
            
            T = t_arr - t  # time remaining
            if T < dt_guidance:
                break  # too close to arrival for meaningful correction
            
            # Target position and velocity at arrival
            r_target, v_target = target_b.state(t_arr)
            
            # Zero-effort miss: where we'd arrive by coasting
            a_current = compute_gravity(s.pos, massive_bodies, t)
            coast_pos = s.pos + s.vel * T + 0.5 * a_current * T * T
            coast_vel = s.vel + a_current * T
            
            miss_pos = r_target - coast_pos
            miss_vel = v_target - coast_vel
            
            # Optimal linear guidance (position + velocity)
            dv_correction = (6.0 * miss_pos / (T * T) + 2.0 * miss_vel / T)
            dv_correction *= dt_guidance
            
            # Cap correction magnitude to avoid instability
            max_correction = 100.0  # m/s per correction step
            dv_mag = norm(dv_correction)
            if dv_mag > max_correction:
                dv_correction *= max_correction / dv_mag
            
            if dv_mag > 0.001:  # skip negligible corrections (< 1 mm/s)
                burns.append(Burn(t, dv_correction))
                s = State(s.pos, s.vel + dv_correction)
    
    return burns, State(r_dep, v_station), t_arr
```

### How many correction burns?

For a 30-day transfer at 1-hour guidance intervals: ~720 burns. For a 1-year transfer: ~8700 burns. Most will be tiny (< 1 m/s) because the gravity model error between the simplified and real system is small over 1 hour.

The optimizer's adaptive threshold (Phase A) instantly reduces this to ~20 by keeping only the largest burns by magnitude. The optimize-threshold loop (Phase B) then finds the true structure.

### The departure burn includes escape energy

If station A orbits a moon or planet, the Lambert departure velocity `v_lambert` is in the barycentre frame and doesn't account for the local body's gravity well. The departure burn `v_lambert - v_station` will be larger than the Lambert Δv suggests — it includes the energy needed to escape the local gravity well.

This is correct, not a bug. The N-body propagation in Stage 2 handles the actual escape trajectory under the local body's gravity. The departure burn is large enough to escape (because it targets the Lambert velocity, which is far from the local orbital velocity), and the correction burns fine-tune the trajectory as the ship climbs out.

The pork chop scan's Δv estimate will underestimate the departure cost if it doesn't account for escape energy (Option A in Stage 1). This means some "feasible" points on the pork chop plot may actually exceed the fuel budget. The arrival Δv estimate is accurate (Lambert gives the correct arrival velocity in the simplified model). This is acceptable — the optimizer will discover the true cost. If accurate fuel estimates matter for the pork chop plot (e.g. to show the player a reliable cost estimate before committing), use Option B (add escape velocity to the departure cost).

### What if the target has planned burns?

If B has a known schedule of future burns, its trajectory is no longer a smooth orbit — it has velocity discontinuities at each burn time. The ZEM guidance doesn't care: it calls `target_b.state(t_arr)` at each guidance step, which returns wherever B will actually be at arrival time, accounting for all planned burns. As long as B's trajectory prediction is accurate, the corrections track it correctly.

If B's planned burns change after the transfer begins (the target ship re-plans), the guidance naturally adapts — subsequent corrections steer toward the updated arrival point. The trajectory will need re-optimization (Stages 3-4) to account for the changed target.

## Stage 3: Optimization and Progressive Display

### Architecture

The planner runs on a background thread. The UI thread receives a stream of frontier updates and renders trajectories. The player interacts via a fuel budget slider, and the system finds and optimizes the fastest route within that budget.

The Pareto frontier (set of non-dominated trajectories in (Δv, t_arr) space) is the core data structure. It starts populated with Lambert candidates from the pork chop scan, and accumulates optimized trajectories as the player explores different fuel budgets. The frontier serves three purposes: backing data for the slider (instant lookup of best trajectory at any fuel level), the dataset for a fuel-vs-time chart, and a set of trajectories to render faintly on the map.

### The fuel budget slider

The player controls a single slider: "How much fuel to spend?" The range is:

- **Minimum:** The cheapest frontier member's Δv. You can't do better than this without slingshots.
- **Maximum:** The ship's total available Δv (full tank), or the fastest frontier member's Δv if that's lower (no point budgeting more fuel than the fastest option needs).

At any slider position `dv_budget`, the **selected trajectory** is the frontier member with the smallest `t_arr` whose `total_dv ≤ dv_budget`. This is a simple scan over the frontier — O(n) where n is typically 10-50 — and runs in microseconds. The player sees a trajectory snap instantly as they drag.

When the slider stops moving (debounced ~300ms), the system kicks off optimization: take the selected trajectory, optimize for minimum `t_arr` subject to `total_dv ≤ dv_budget`. The optimized result enters the frontier, potentially displacing others. The trajectory on the map visibly improves.

```rust
struct NavState {
    frontier: Arc<Mutex<ParetoFrontier>>,
    selected_id: Option<TrajectoryId>,
    dv_budget: f64,
    optimization_handle: Option<OptimizationHandle>,
}

impl NavState {
    /// Called each frame while the slider is being dragged.
    /// Instant — just picks from the existing frontier.
    fn on_slider_move(&mut self, dv_budget: f64) {
        self.dv_budget = dv_budget;

        // Cancel any in-flight optimization (slider moved, budget changed)
        if let Some(handle) = self.optimization_handle.take() {
            handle.cancel();
        }

        // Find fastest frontier member within budget
        let frontier = self.frontier.lock().unwrap();
        self.selected_id = frontier.fastest_within(dv_budget);
    }

    /// Called after the slider stops moving (debounced ~300ms).
    /// Kicks off background optimization.
    fn on_slider_commit(&mut self, dv_budget: f64) {
        self.dv_budget = dv_budget;

        let frontier = self.frontier.lock().unwrap();
        let selected = match frontier.fastest_within(dv_budget) {
            Some(id) => id,
            None => return,  // nothing feasible at this budget
        };

        let traj = frontier.get(selected);

        // Don't re-optimize if already optimized at this budget
        if traj.stage == TrajectoryStage::Optimized
           && traj.optimized_at_budget == Some(dv_budget)
        {
            return;
        }

        // Need to correct the Lambert trajectory before optimizing
        let starting = if traj.stage == TrajectoryStage::Lambert {
            corrected_lambert_transfer(...)  // <1ms, can do synchronously
        } else {
            traj.to_starting_trajectory()
        };

        // Launch optimization on background thread
        self.optimization_handle = Some(spawn_optimization(
            starting,
            dv_budget,
            self.frontier.clone(),
        ));
    }
}
```

### How the frontier evolves over a session

1. **Pork chop scan completes (~40ms).** The Lambert Pareto frontier populates — maybe 10-50 trajectories spanning cheap-and-slow to expensive-and-fast. The slider appears. The chart shows a coarse staircase curve.

2. **Initial optimization.** The system automatically optimizes the extreme points — the cheapest route and the fastest route. This sharpens the frontier endpoints and gives the player reliable bounds before they start exploring.

3. **Player drags slider.** Trajectories snap as the player explores. Each snapped trajectory is a Lambert conic (or a previously optimized result if the player visited that fuel level before).

4. **Player releases slider.** Background optimization starts at the selected fuel budget. The trajectory on the map visibly tightens. The optimized result enters the frontier, creating a new point on the chart. The staircase refines.

5. **Player drags again.** The previous optimization result is still in the frontier. If the player returns to that fuel level, it snaps instantly to the optimized trajectory. Previous optimization work is never wasted.

Over time, the frontier accumulates optimized trajectories at various fuel levels. The chart curve becomes smoother and the instant-snap results become increasingly good.

### Frontier lookup

On a proper Pareto frontier (no member dominates another), higher Δv always corresponds to lower t_arr. The frontier is kept sorted by `total_dv` ascending, so "fastest within budget" is just "rightmost member with total_dv ≤ budget" — a binary search:

```rust
impl ParetoFrontier {
    /// Find the fastest frontier member with total_dv <= budget.
    /// On a sorted Pareto frontier, this is the rightmost member
    /// within the budget (highest dv = lowest t_arr).
    fn fastest_within(&self, dv_budget: f64) -> Option<TrajectoryId> {
        let idx = self.members.partition_point(|t| t.total_dv <= dv_budget);
        if idx == 0 {
            None
        } else {
            Some(self.members[idx - 1].id)
        }
    }
}
```

### The fuel-vs-time chart

A small chart in the nav screen corner. The x-axis is Δv (fuel), the y-axis is travel time. The frontier is a monotonically decreasing staircase: more fuel → faster arrival.

```
Travel time
│
│ ●                          (cheapest: slow, minimal fuel)
│   ╲
│     ●                      
│       ╲
│         ●──●               (optimized points fill in)
│              ╲
│                ●           
│                  ──●       (fastest: quick, expensive)
│                          
└───────────────────────── Δv (fuel)
        ▲
        │ slider position (vertical line)
```

The slider position is drawn as a vertical line on the chart. The selected trajectory is a highlighted dot where the vertical line meets the frontier curve. As optimization runs, the dot slides downward (faster arrival time at the same fuel budget).

Lambert candidates appear as faint dots. Optimized trajectories are solid dots — they're more trustworthy, since Lambert estimates are approximate in the N-body system.

### Data model

```rust
type TrajectoryId = u64;

struct FrontierTrajectory {
    id: TrajectoryId,
    total_dv: f64,
    t_arr: f64,
    burns: Vec<Burn>,
    samples: Vec<[f64; 3]>,           // ~200-500 positions for rendering
    stage: TrajectoryStage,
    optimized_at_budget: Option<f64>,  // if Optimized, what budget was used?
}

enum TrajectoryStage {
    Lambert,
    Corrected,
    Optimizing { iteration: u32 },
    Optimized,
}

struct FrontierUpdate {
    added: Vec<FrontierTrajectory>,
    removed: Vec<TrajectoryId>,
    selected: Option<TrajectoryId>,
    status: PlannerStatus,
}

enum PlannerStatus {
    Scanning,
    Optimizing { dv_budget: f64, progress: f32 },
    Idle,
}
```

### Frontier management

```rust
struct ParetoFrontier {
    next_id: TrajectoryId,
    members: Vec<FrontierTrajectory>,  // sorted by total_dv ascending
    selected_id: Option<TrajectoryId>,
    tx: mpsc::Sender<FrontierUpdate>,
    last_emit: Instant,
    throttle: Duration,
    pending_adds: Vec<FrontierTrajectory>,
    pending_removes: Vec<TrajectoryId>,
    selection_changed: bool,
}

impl ParetoFrontier {
    fn insert(
        &mut self,
        total_dv: f64,
        t_arr: f64,
        burns: Vec<Burn>,
        samples: Vec<[f64; 3]>,
        stage: TrajectoryStage,
    ) -> TrajectoryId {
        let id = self.next_id;
        self.next_id += 1;

        let new = FrontierTrajectory {
            id, total_dv, t_arr, burns, samples, stage,
            optimized_at_budget: None,
        };

        // Remove members dominated by the new trajectory
        let mut i = 0;
        while i < self.members.len() {
            let m = &self.members[i];
            if new.total_dv <= m.total_dv && new.t_arr <= m.t_arr
               && (new.total_dv < m.total_dv || new.t_arr < m.t_arr)
            {
                let removed = self.members.remove(i);  // preserve sort order
                self.pending_removes.push(removed.id);
            } else {
                i += 1;
            }
        }

        // Check if dominated by existing member
        let dominated = self.members.iter().any(|m|
            m.total_dv <= new.total_dv && m.t_arr <= new.t_arr
            && (m.total_dv < new.total_dv || m.t_arr < new.t_arr)
        );

        if !dominated {
            // Insert in sorted position (by total_dv ascending)
            let pos = self.members.partition_point(|m| m.total_dv < new.total_dv);
            self.pending_adds.push(new.clone());
            self.members.insert(pos, new);
        }

        self.maybe_emit();
        id
    }

    fn replace(
        &mut self,
        old_id: TrajectoryId,
        total_dv: f64,
        t_arr: f64,
        burns: Vec<Burn>,
        samples: Vec<[f64; 3]>,
        stage: TrajectoryStage,
    ) -> TrajectoryId {
        if let Some(pos) = self.members.iter().position(|m| m.id == old_id) {
            self.members.remove(pos);
            self.pending_removes.push(old_id);
        }
        let new_id = self.insert(total_dv, t_arr, burns, samples, stage);

        if self.selected_id == Some(old_id) {
            self.selected_id = Some(new_id);
            self.selection_changed = true;
        }

        new_id
    }

    fn set_selected(&mut self, id: TrajectoryId) {
        if self.selected_id != Some(id) {
            self.selected_id = Some(id);
            self.selection_changed = true;
            self.maybe_emit();
        }
    }

    fn maybe_emit(&mut self) {
        let has_changes = !self.pending_adds.is_empty()
            || !self.pending_removes.is_empty()
            || self.selection_changed;

        if has_changes && self.last_emit.elapsed() >= self.throttle {
            let _ = self.tx.send(FrontierUpdate {
                added: std::mem::take(&mut self.pending_adds),
                removed: std::mem::take(&mut self.pending_removes),
                selected: self.selected_id,
                status: PlannerStatus::Idle,
            });
            self.selection_changed = false;
            self.last_emit = Instant::now();
        }
    }

    fn flush(&mut self, status: PlannerStatus) {
        let _ = self.tx.send(FrontierUpdate {
            added: std::mem::take(&mut self.pending_adds),
            removed: std::mem::take(&mut self.pending_removes),
            selected: self.selected_id,
            status,
        });
        self.selection_changed = false;
        self.last_emit = Instant::now();
    }
}
```

### Background optimization

When the player commits a fuel budget (slider stops), the system optimizes the selected trajectory for minimum time at that budget. The optimizer reports progress through the frontier, and intermediate trajectories that happen to be Pareto-improving get added — enriching the frontier for future slider positions.

```rust
struct OptimizationHandle {
    cancel: Arc<AtomicBool>,
    join: JoinHandle<()>,
}

impl OptimizationHandle {
    fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

fn spawn_optimization(
    starting: CorrectedTrajectory,
    dv_budget: f64,
    frontier: Arc<Mutex<ParetoFrontier>>,
    cancel: Arc<AtomicBool>,
    target: Orbiter,
    massive_bodies: Vec<MassiveBody>,
    t_now: f64,
) -> OptimizationHandle {
    let cancel_clone = cancel.clone();
    let handle = std::thread::spawn(move || {
        let mut frontier_id = {
            let mut f = frontier.lock().unwrap();
            let id = f.insert(
                starting.total_dv, starting.t_arr,
                starting.burns.clone(), starting.samples.clone(),
                TrajectoryStage::Corrected,
            );
            f.set_selected(id);
            id
        };

        let result = full_local_optimization_with_callback(
            &starting.burns, &starting.ship_state,
            &target, &massive_bodies,
            t_now, starting.t_arr,
            Mode::MinTime,
            dv_budget,
            &cancel_clone,
            |iter_state| {
                let mut f = frontier.lock().unwrap();
                // Replace updates the selected trajectory in-place.
                // But the intermediate also enters the frontier if it's
                // Pareto-improving — the insert logic handles this.
                frontier_id = f.replace(
                    frontier_id,
                    iter_state.total_dv, iter_state.t_arr,
                    iter_state.burns.clone(), iter_state.samples.clone(),
                    TrajectoryStage::Optimizing { iteration: iter_state.iteration },
                );
                f.set_selected(frontier_id);
            },
        );

        if let Ok((final_burns, final_t_arr)) = result {
            let mut f = frontier.lock().unwrap();
            frontier_id = f.replace(
                frontier_id,
                total_dv_including_arrival(&final_burns, &target, final_t_arr),
                final_t_arr,
                final_burns.clone(),
                sample_trajectory(&final_burns, &starting.ship_state,
                                  &massive_bodies, t_now, final_t_arr, 300),
                TrajectoryStage::Optimized,
            );
            // Record what budget this was optimized at
            if let Some(traj) = f.members.iter_mut().find(|t| t.id == frontier_id) {
                traj.optimized_at_budget = Some(dv_budget);
            }
            f.set_selected(frontier_id);
            f.flush(PlannerStatus::Idle);
        }
    });

    OptimizationHandle { cancel, join: handle }
}
```

### Initial population

On nav screen open, before the player touches the slider:

```rust
fn initial_planning(
    station_a: &Orbiter,
    target_b: &Orbiter,
    massive_bodies: &[MassiveBody],
    ship: &Ship,
    t_now: f64,
    frontier: &mut ParetoFrontier,
    cancel: &AtomicBool,
) -> Result<(), Cancelled> {
    // --- Pork chop scan (~40ms) ---
    let mu_total = massive_bodies.iter().map(|b| b.mu).sum();
    let scan = pork_chop_scan(station_a, target_b, mu_total, t_now, ...);

    // Populate frontier with Lambert Pareto set
    let lambert_pareto = scan.pareto_frontier();
    for candidate in &lambert_pareto {
        let samples = sample_lambert_conic(candidate, mu_total, 300);
        frontier.insert(
            candidate.dv_total, candidate.t_arr,
            vec![departure_burn(candidate, station_a)],
            samples,
            TrajectoryStage::Lambert,
        );
    }
    frontier.flush(PlannerStatus::Scanning);

    check_cancelled(cancel)?;

    // Pre-optimize the two extremes: cheapest and fastest.
    // This gives the player accurate slider bounds and good
    // endpoints before they start exploring.
    
    if let Some(cheapest) = frontier.members.first().cloned() {
        let corrected = corrected_lambert_transfer(
            station_a, target_b, &cheapest.as_candidate(), massive_bodies,
        );
        let mut id = frontier.replace(
            cheapest.id, corrected.total_dv, corrected.t_arr,
            corrected.burns.clone(), corrected.samples.clone(),
            TrajectoryStage::Corrected,
        );

        // Optimize for fuel — find the true minimum Δv
        full_local_optimization_with_callback(
            &corrected.burns, &corrected.ship_state,
            target_b, massive_bodies,
            t_now, corrected.t_arr,
            Mode::MinFuel,
            corrected.t_arr * 1.05,  // don't take much longer
            cancel,
            |iter_state| {
                id = frontier.replace(
                    id, iter_state.total_dv, iter_state.t_arr,
                    iter_state.burns.clone(), iter_state.samples.clone(),
                    TrajectoryStage::Optimizing { iteration: iter_state.iteration },
                );
            },
        )?;
    }

    check_cancelled(cancel)?;

    if let Some(fastest) = frontier.members.last().cloned() {
        let corrected = corrected_lambert_transfer(
            station_a, target_b, &fastest.as_candidate(), massive_bodies,
        );
        let mut id = frontier.replace(
            fastest.id, corrected.total_dv, corrected.t_arr,
            corrected.burns.clone(), corrected.samples.clone(),
            TrajectoryStage::Corrected,
        );

        // Optimize for speed at full fuel budget
        full_local_optimization_with_callback(
            &corrected.burns, &corrected.ship_state,
            target_b, massive_bodies,
            t_now, corrected.t_arr,
            Mode::MinTime,
            ship.max_delta_v(),
            cancel,
            |iter_state| {
                id = frontier.replace(
                    id, iter_state.total_dv, iter_state.t_arr,
                    iter_state.burns.clone(), iter_state.samples.clone(),
                    TrajectoryStage::Optimizing { iteration: iter_state.iteration },
                );
            },
        )?;
    }

    // Default slider position: cheapest feasible route (conservative)
    if let Some(id) = frontier.fastest_within(
        frontier.members.first().map(|m| m.total_dv).unwrap_or(0.0)
    ) {
        frontier.set_selected(id);
    }

    frontier.flush(PlannerStatus::Idle);
    Ok(())
}
```

### Cancellation

The background thread checks an `AtomicBool` between optimizer iterations. If the player moves the slider (new budget), the current optimization is cancelled and a new one starts. If the player closes the nav screen, everything cancels.

```rust
fn check_cancelled(cancel: &AtomicBool) -> Result<(), Cancelled> {
    if cancel.load(Ordering::Relaxed) {
        Err(Cancelled)
    } else {
        Ok(())
    }
}
```

Cancellation on slider move is important for responsiveness. If the player drags from 2000 m/s to 4000 m/s, each pause triggers optimization. The previous optimization must cancel quickly so the new one can start. The `AtomicBool` check happens every optimizer iteration (~3ms), so cancellation latency is at most a few milliseconds.

### What the UI does each frame

```rust
fn update_nav_display(
    rx: &mpsc::Receiver<FrontierUpdate>,
    displayed: &mut DisplayedFrontier,
) {
    // Drain all pending updates
    while let Ok(update) = rx.try_recv() {
        for id in &update.removed {
            displayed.remove_trajectory(*id);
        }
        for traj in &update.added {
            displayed.add_trajectory(traj);
        }
        displayed.selected = update.selected;
        displayed.status = update.status;
    }

    // Render frontier trajectories as faint lines
    for traj in displayed.trajectories() {
        let style = if Some(traj.id) == displayed.selected {
            TrajectoryStyle::Selected   // bold, highlighted, labelled with Δv and time
        } else {
            TrajectoryStyle::Frontier   // thin, faint
        };
        render_trajectory(&traj.samples, style);
        for burn in &traj.burns {
            render_burn_marker(burn, style);
        }
    }

    // Render the fuel-vs-time chart
    render_frontier_chart(
        &displayed.frontier_points(),  // (dv, t_arr) pairs
        displayed.slider_position,     // vertical line
        displayed.selected,            // highlighted dot
    );
}
```

### Trajectory sampling for events

The full propagated trajectory may be tens of thousands of points. For the frontier events, downsample to ~300 points. More points near burns and close encounters, fewer on straight coasts:

```rust
fn sample_trajectory(
    burns: &[Burn],
    ship_state: &State,
    massive_bodies: &[MassiveBody],
    t_now: f64,
    t_arr: f64,
    target_samples: usize,
) -> Vec<[f64; 3]> {
    // Propagate the full trajectory
    let (_, _, full_traj) = propagate_full_trajectory(
        ship_state, burns, massive_bodies, t_now, t_arr,
        dt=600.0, compute_stms=false,
    );

    // Downsample: keep every Nth point, plus always keep points
    // near burns (within 1% of transfer duration on each side).
    let burn_radius = (t_arr - t_now) * 0.01;
    let stride = full_traj.len() / target_samples;

    full_traj.iter()
        .enumerate()
        .filter(|(i, (t, _))| {
            i % stride == 0
            || burns.iter().any(|b| (t - b.time).abs() < burn_radius)
            || *i == 0
            || *i == full_traj.len() - 1
        })
        .map(|(_, (_, state))| state.pos.into())
        .collect()
}
```

## Terminal Constraint and Cost Model

The optimizer uses a **position-only terminal constraint** (3 equations) with the **arrival velocity mismatch as part of the cost**.

### Terminal constraint (3 equations)

```
c(x) = r_ship(t_arr) - r_B(t_arr) = 0
```

Match the target's position at arrival. The ship's arrival velocity is free — the optimizer chooses it.

### Cost function

The total cost includes all explicit burns **plus** the implicit arrival burn needed to match the target's velocity:

```
total_Δv = Σᵢ |Δvᵢ| + |v_ship(t_arr) - v_B(t_arr)|
```

The last term is the arrival velocity mismatch. The optimizer doesn't insert an explicit arrival burn — it just accounts for the cost of one. This lets the optimizer trade off naturally: spend more fuel en route to arrive at a favourable velocity, or do a cheap transfer and pay for a big braking burn.

**Min-fuel mode:**

```
minimize    Σᵢ |Δvᵢ|_ε + |v_ship(t_arr) - v_B(t_arr)|_ε
subject to  r_ship(t_arr) = r_B(t_arr)        (3 equality)
            t_arr ≤ t_max                       (1 inequality)
```

**Min-time mode:**

```
minimize    t_arr + λ · (Σᵢ |Δvᵢ|_ε + |v_ship(t_arr) - v_B(t_arr)|_ε)
subject to  r_ship(t_arr) = r_B(t_arr)        (3 equality)
            total_fuel ≤ fuel_max              (1 inequality)
```

### Gradient of the arrival velocity cost

The arrival velocity mismatch `|v_ship(t_arr) - v_B(t_arr)|` depends on all the free variables (burns, burn times, arrival time) because they all affect the ship's terminal velocity. The gradient flows through the STM:

```
∂|Δv_arrival|/∂x = (Δv_arr / |Δv_arr|_ε) · ∂v_ship(t_arr)/∂x
```

where `Δv_arr = v_ship(t_arr) - v_B(t_arr)`, and `∂v_ship(t_arr)/∂x` comes from rows 4-6 of the constraint Jacobian (the velocity rows of the STM sensitivities). These are the same sensitivities already computed for a 6-component constraint — we just use them differently: the position rows go into the constraint Jacobian, the velocity rows go into the objective gradient.

```python
def arrival_dv_gradient(
    J_full: Mat,          # 6 × (4N+1) — full position+velocity sensitivities
    v_ship: Vec3,         # ship velocity at arrival
    v_target: Vec3,       # target velocity at arrival
    epsilon: float = 0.01,
) -> Vec:
    """Gradient of |v_ship - v_target| with respect to all free variables.
    
    J_full[0:3, :] are position sensitivities (used for the constraint).
    J_full[3:6, :] are velocity sensitivities (used here for the cost).
    """
    dv_arr = v_ship - v_target
    dv_mag = sqrt(dot(dv_arr, dv_arr) + epsilon * epsilon)
    dv_hat = dv_arr / dv_mag  # 3-vector
    
    # Chain rule: ∂|Δv_arr|/∂x = dv_hat · ∂v_ship/∂x
    # ∂v_ship/∂x is rows 3:6 of J_full
    J_vel = J_full[3:6, :]   # 3 × (4N+1)
    
    return dv_hat @ J_vel     # (4N+1)-vector
```

### Changes to the optimizer

The local optimizer (local_trajectory_optimization.md) needs these modifications:

1. **Jacobian:** Still compute the full 6×(4N+1) sensitivity matrix (position and velocity rows). Use rows 0:3 as the constraint Jacobian (3×(4N+1)). Use rows 3:6 for the arrival Δv gradient.

2. **Objective gradient:** Add the arrival Δv gradient to the burn Δv gradient:
   ```
   grad_f = grad_burns + grad_arrival_dv
   ```

3. **Null space:** The constraint Jacobian is 3×(4N+1), so the null space has dimension 4N−2. This gives the optimizer more freedom than the 6-component case (4N−5), which is appropriate — the extra freedom is used to optimize the arrival velocity rather than being forced to match it exactly.

4. **Convergence check:** Only check position miss (3 components), not velocity miss.

These are minor changes — a few different slices and one extra term in the gradient.

## Edge Cases

**No feasible transfer:** If the pork chop scan finds no point with `Δv ≤ dv_max`, the transfer is infeasible with the current fuel budget. Report this to the player with the minimum Δv found and how much additional fuel would be needed.

**Target is very close:** If A and B are in similar orbits (e.g. two stations around the same planet), the Lambert transfer is nearly degenerate (very short TOF, near-zero Δv). The pork chop scan still works but the interesting region is very small. Use a finer grid or adjust the search window.

**Target behind a body:** The simplified Lambert doesn't know about occlusion. The N-body correction in Stage 2 will handle the gravity correctly, but won't avoid flying through a planet. The optimizer might produce a trajectory that passes through a body. If collision avoidance is needed, add an inequality constraint (minimum distance to each body) to the optimizer — but this is a significant complication and probably not needed for a game where bodies are small relative to orbital distances.

**Target with many planned burns:** If B has a complex maneuver schedule, its predicted position at `t_arr` depends on all those burns. The pork chop scan evaluates `target_b.state(t_arr)` at each grid point, which is cheap as long as B's trajectory is precomputed. No special handling needed.

**Binary star systems:** The single-mass approximation is worst in binary systems (the barycentre doesn't coincide with either star). The Lambert trajectory will be particularly crude, requiring large correction burns in Stage 2. The optimizer handles this fine — it just starts from a worse initial guess and needs more iterations. For very wide binaries, consider using the nearest star's μ instead of the total.

## Performance Budget

| Stage | Operations | Wall time |
|---|---|---|
| Pork chop scan (200×200) | 40,000 Lambert solves | ~40ms |
| Pork chop refinement (50×50, ×2) | 5,000 Lambert solves | ~5ms |
| Lambert frontier extraction | Pareto filter of scan results | ~1ms |
| Pre-optimize cheapest endpoint | ~100-300 iterations | ~100-500ms |
| Pre-optimize fastest endpoint | ~100-300 iterations | ~100-500ms |
| **Initial population total** | | **~250ms-1.1s** |
| Slider snap (per drag event) | Binary search over frontier | ~1μs |
| On-demand optimization (per commit) | ~100-300 iterations | ~100-500ms |

The player sees the Lambert frontier immediately (~50ms after opening the nav screen). The endpoints optimize over the next ~0.5-1s. Then the slider is live: dragging snaps instantly to the best known trajectory at each fuel level, and releasing triggers optimization that completes in a few hundred milliseconds. Repeated visits to the same fuel level are instant (cached in the frontier).

## What This Doesn't Handle

**Gravity assists / slingshots:** A direct transfer can't exploit a flyby of an intermediate body. Slingshots require a fundamentally different trajectory topology — they must be found by a separate planner (e.g. the Lambert sampling with flybys from the route planning doc) and can then be fed into the local optimizer for refinement.

**Multi-leg routes:** Transfers with intermediate stops (A → C → B) require planning each leg separately, or using the full route planner from the route planning doc.

**Continuous thrust (brachistochrone):** The pipeline assumes impulsive burns. For ships with high-thrust engines where continuous burn is optimal, the brachistochrone solver from the route planning doc is more appropriate.

**Orbital insertion at arrival:** The pipeline computes the cost of velocity matching at arrival (the implicit braking burn). If the player wants to enter a specific orbit around the target rather than just match its velocity, that requires an additional circularization cost which can be estimated analytically and added to the fuel budget.
