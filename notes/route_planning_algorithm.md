# Spacecraft Route Planning Algorithm for N-Body Solar System Game

## Problem Statement

We have a simulated solar system with:

- A small number (~10) of **massive bodies** (stars, planets) whose mutual gravitational interactions are fully simulated. Their trajectories are precomputed and available as ephemerides.
- A larger number (~hundreds) of **small bodies** (moons, planetoids, stations) whose gravity is negligible. They move under the influence of the massive bodies only.
- A **player ship** with realistic Newtonian physics but unrealistically high exhaust velocity, giving it much more delta-v capability than real spacecraft but still a finite fuel budget.

Given a departure body A and destination body B (both small bodies in known orbits), we want to find a set of ~5 route options spanning the Pareto frontier of (total elapsed time, fuel consumed). The player picks one.

### Key design principles

- The ship has enough thrust that a straight-line brachistochrone trajectory is often feasible. Gravity assists are an optimisation that sometimes becomes a necessity when the brachistochrone exceeds the fuel budget.
- The algorithm should handle simple cases (one star, circular orbits) and degrade gracefully in chaotic cases (binary stars, resonant orbits).
- "No feasible routes found" is an acceptable output. The player handles multi-leg journeys by choosing waypoints manually.
- Burns are automated. The player doesn't execute manoeuvres manually.

## Data Structures

```python
@dataclass
class Vec3:
    x: float
    y: float
    z: float

@dataclass
class State:
    """Position and velocity of a body at a given time."""
    pos: Vec3
    vel: Vec3

@dataclass
class MassiveBody:
    """A gravitationally significant body with precomputed trajectory."""
    mu: float  # gravitational parameter GM
    radius: float  # physical radius (for flyby altitude constraints)
    ephemeris: Ephemeris  # callable: time -> State

@dataclass
class SmallBody:
    """A destination or departure point. Gravity is negligible."""
    ephemeris: Ephemeris  # callable: time -> State

@dataclass
class Ship:
    dry_mass: float  # mass without fuel
    fuel_mass: float  # current fuel mass
    exhaust_velocity: float  # v_e in the rocket equation
    fuel_flow_rate: float  # kg/s of propellant consumed at full thrust
    state: State  # current position and velocity
    # Derived: max thrust = exhaust_velocity * fuel_flow_rate (Newton's 3rd law)
    # Derived: max acceleration = max_thrust / total_mass

@dataclass
class RouteOption:
    """A single route presented to the player."""
    total_time: float
    fuel_consumed: float  # in mass units
    departure_time: float
    burn_sequence: list[Burn]  # ordered list of burns
    trajectory: list[tuple[float, State]]  # sampled path for rendering

@dataclass
class Burn:
    time: float
    delta_v: Vec3  # velocity change vector
```

## Coordinate System and Units

All computations are in an inertial frame centred on the system barycentre. Use consistent units throughout — suggest SI (metres, seconds, kg) internally, convert for display. The ephemeris functions return states in this frame.

## Fuel and Delta-V Conversion

The rocket equation relates delta-v to fuel mass:

```python
def fuel_for_delta_v(delta_v: float, ship: Ship) -> float:
    """Fuel mass required for a given delta-v magnitude.
    
    Uses the Tsiolkovsky rocket equation:
        delta_v = v_e * ln(m_initial / m_final)
    
    Returns fuel mass consumed, or float('inf') if impossible.
    """
    m_initial = ship.dry_mass + ship.fuel_mass
    m_final = m_initial * exp(-delta_v / ship.exhaust_velocity)
    fuel_needed = m_initial - m_final
    if fuel_needed > ship.fuel_mass:
        return float('inf')
    return fuel_needed

def max_delta_v(ship: Ship) -> float:
    """Maximum delta-v if all fuel is burned."""
    return ship.exhaust_velocity * log((ship.dry_mass + ship.fuel_mass) / ship.dry_mass)
```

Delta-v is additive across burns regardless of ordering. This is a mathematical property of the rocket equation: the mass ratio for two sequential burns is `exp(dv1/ve) * exp(dv2/ve) = exp((dv1+dv2)/ve)`, so the total fuel consumed depends only on the *sum* of all burn magnitudes, not on their individual values or the order in which they are applied.

**Do not** compute fuel per burn and sum the results. This is wrong because it would use the initial mass for each burn independently, ignoring that the ship is lighter after earlier burns. Instead, always compute `fuel_for_delta_v(total_dv)` where `total_dv = sum of all |Δv| magnitudes`.

The Pareto frontier can be computed in either delta-v or fuel-mass space — they are monotonically related for a single engine type.

## Phase 0: Precomputation

All trajectories except the player ship's are fully determined at game load. The gravitational field at any (position, time) is a pure function: look up each massive body's position from its ephemeris, compute the sum of point-mass forces. The planner and the runtime simulation both query this same function, so there is no possibility of divergence between planned and executed trajectories. Once the player commits to a route, the burn sequence is executed exactly as planned and the resulting trajectory is identical to what the planner computed.

The only reason to replan is a player-initiated change: overriding a burn, changing destination, or a game event altering the system.

### Massive body ephemerides

At game load or when the system configuration changes, integrate the mutual N-body problem for all massive bodies over the full planning horizon (e.g. several in-game years). Store the results for fast evaluation. This integration is done once using REBOUND and cached.

**Ephemeris storage:** Store sampled (time, position, velocity) tuples at fixed timesteps and interpolate between them using **cubic Hermite interpolation** (also called Hermite splines). This is the simplest correct approach: given (pos₀, vel₀) at t₀ and (pos₁, vel₁) at t₁, the Hermite interpolant is a cubic polynomial that exactly matches both position and velocity at the endpoints, giving C¹ continuity. It requires no fitting step — you just store the raw integration output.

The interpolation formula for a single coordinate, with `s = (t - t₀) / (t₁ - t₀)` in [0, 1]:
```
p(s) = (2s³ - 3s² + 1) * pos₀ + (s³ - 2s² + s) * dt * vel₀ 
     + (-2s³ + 3s²) * pos₁ + (s³ - s²) * dt * vel₁
```
where `dt = t₁ - t₀`. Apply independently to x, y, z. The derivative gives the interpolated velocity.

For a timestep of 60s and a planning horizon of a few years, this is ~500k samples per body — trivially small in memory. If memory becomes a concern (very long horizons, many bodies), upgrade to Chebyshev polynomial fits over longer segments, which achieve the same accuracy with fewer stored coefficients. But start with Hermite — it's much simpler to implement and impossible to get wrong.

```python
def precompute_ephemerides(massive_bodies: list[MassiveBody], 
                           t_start: float, t_end: float,
                           dt: float) -> None:
    """Integrate massive bodies mutually and store as interpolatable ephemerides.
    
    Uses REBOUND for the mutual N-body integration, stores (time, pos, vel) 
    samples at each timestep. Evaluation at arbitrary times uses cubic Hermite
    interpolation between the two bracketing samples.
    This is done once at game load.
    """
    # 1. Set up REBOUND simulation with all massive bodies
    # 2. Integrate from t_start to t_end with timestep dt
    # 3. At each step, record (t, pos, vel) for each body
    # 4. Build an interpolatable Ephemeris from the samples:
    #    ephemeris.at(t) -> State, using cubic Hermite between 
    #    the two samples bracketing t
    pass
```

### Small body ephemerides

Small bodies (moons, planetoids, stations) have negligible gravity, so they are test particles in the massive bodies' gravitational field. Their trajectories are also fully determined and can be precomputed at game load, independently and in parallel. Store using the same cubic Hermite interpolation as massive bodies.

```python
def precompute_small_body_trajectories(small_bodies: list[SmallBody],
                                        massive_bodies: list[MassiveBody],
                                        t_start: float, t_end: float,
                                        dt: float) -> None:
    """Integrate each small body forward in the precomputed gravitational field.
    
    Each small body is independent — no mutual interactions. Store as 
    (time, pos, vel) samples with cubic Hermite interpolation, same as 
    massive bodies. This means that target body positions at any future 
    time are known exactly at planning time, so Lambert's problem is 
    given exact endpoint positions.
    """
    for body in small_bodies:  # embarrassingly parallel
        trajectory = integrate_test_particle(body.state, massive_bodies, t_start, t_end, dt)
        body.ephemeris = HermiteEphemeris(trajectory)
```

### The gravitational field function

This is the core shared function used by all phases of the planner and by the runtime simulation. It is deterministic and stateless.

```python
def compute_gravity(pos: Vec3, massive_bodies: list[MassiveBody], t: float) -> Vec3:
    """Compute gravitational acceleration at a position from all massive bodies.
    
    Evaluates each massive body's position from its precomputed ephemeris
    (a cubic Hermite interpolation), then sums point-mass forces.
    This is a pure function of (pos, t) with no simulation state.
    
    Uses gravitational softening to prevent division by zero when the
    ship is very close to a body's centre. The softening length should
    be much smaller than any body's physical radius (since the ship 
    shouldn't be inside a body), but prevents NaN/Inf if it happens
    due to a numerical near-miss.
    """
    SOFTENING_LENGTH = 1.0  # metres — much smaller than any body radius
    SOFTENING_SQ = SOFTENING_LENGTH ** 2
    
    a = Vec3(0, 0, 0)
    for body in massive_bodies:
        body_state = body.ephemeris(t)
        r_vec = body_state.pos - pos
        r_sq = dot(r_vec, r_vec) + SOFTENING_SQ  # prevents division by zero
        r_mag = sqrt(r_sq)
        a += body.mu / (r_sq * r_mag) * r_vec  # equivalent to mu/r^3 * r_vec
    return a
```

### Ship unpowered trajectory

Forward-propagate the ship's state with no thrust over the planning horizon using the precomputed gravitational field. Cache as a trajectory spline. This gives the departure state as a function of departure time (for "wait for a better window" transfers).

```python
def compute_unpowered_trajectory(ship: Ship,
                                 massive_bodies: list[MassiveBody],
                                 t_start: float, t_end: float,
                                 dt: float) -> Trajectory:
    """Integrate ship forward with no thrust in the precomputed gravitational field.
    
    Returns a trajectory object that can be queried at any time
    to get the ship's state. Used to determine departure conditions
    for transfers that depart in the future.
    """
    states = []
    state = ship.state
    t = t_start
    while t < t_end:
        a_grav = compute_gravity(state.pos, massive_bodies, t)
        # Velocity Verlet step
        state = verlet_step(state, a_grav, massive_bodies, t, dt)
        states.append((t, state))
        t += dt
    return Trajectory(states)  # interpolatable
```

### Candidate flyby bodies

Identify which massive bodies are plausible flyby targets. A body is a candidate if, at any point during the planning horizon, the ship could reasonably reach it.

```python
def identify_flyby_candidates(ship_trajectory: Trajectory,
                              massive_bodies: list[MassiveBody],
                              t_start: float, t_end: float) -> list[MassiveBody]:
    """Filter massive bodies to those that are reachable flyby targets.
    
    Rough filter: a body is a candidate if the minimum distance between
    the ship's unpowered trajectory and the body's trajectory, over the
    planning horizon, is less than some generous threshold.
    """
    candidates = []
    for body in massive_bodies:
        min_dist = estimate_min_distance(ship_trajectory, body.ephemeris, t_start, t_end)
        # Generous threshold: if the ship could reach this body by burning
        # all its fuel in a straight line. This is very loose by design — 
        # the Lambert sampling will determine actual feasibility.
        max_reach = max_delta_v(ship) * planning_horizon  # rough distance upper bound
        if min_dist < max_reach:
            candidates.append(body)
    return candidates
```

## Phase 1: Reference Endpoints

These two reference trajectories bracket the Pareto frontier and are computed without any search. They also serve as the initial Pareto frontier for pruning in later phases.

### Hohmann-like reference transfer (fuel floor)

Compute a low-energy reference transfer to establish a fuel cost floor. This uses a Lambert solve (not a classical Hohmann transfer) so it handles arbitrary orbital geometry: different planes, elliptical orbits, different parent bodies.

The approach: compute the Hohmann-like *time of flight* from the dominant body's two-body problem (which only needs the radial distances), then use that time of flight in a Lambert solve to get the actual transfer orbit in 3D. This sidesteps all the problems of trying to compute a classical Hohmann (which assumes circular, coplanar orbits).

Then forward-propagate under full N-body gravity with correction burns to measure how much the multi-body perturbations add to the cost.

**Caveat:** The correction controller ("snap velocity back to reference") is a proportional controller with infinite gain. In benign systems (one dominant star, near-circular orbits) the corrections are tiny and this works fine. In chaotic systems (binary stars, close encounters) the corrections may be large — potentially exceeding the transfer burns themselves. This is acceptable: the reference transfer serves as a loose fuel-cost floor, not an optimal trajectory. If it overestimates the minimum fuel cost, it just makes the pruning slightly less aggressive.

```python
def hohmann_with_corrections(ship_state: State, 
                              target: SmallBody,
                              massive_bodies: list[MassiveBody],
                              t_depart: float) -> RouteOption:
    """Compute a low-energy reference transfer with N-body correction burns.
    
    1. Identify the dominant massive body (strongest gravitational 
       acceleration at the departure point) as the two-body reference.
    2. Compute the Hohmann transfer TIME using the two-body approximation.
       This only needs the radial distances, not the full orbital elements,
       so it works regardless of orbital geometry.
    3. Use that time-of-flight in a Lambert solve to get the actual 
       3D transfer orbit. This handles different orbital planes, 
       elliptical orbits, etc.
    4. Forward-propagate under full N-body gravity.
    5. At each timestep, compute the deviation from the Lambert reference
       trajectory and apply a correction burn to cancel it.
    6. Total cost = Lambert delta-v + sum of all correction burns.
    """
    # Pick the dominant body for the two-body reference
    primary_body = max(massive_bodies,
                       key=lambda b: b.mu / norm(b.ephemeris(t_depart).pos - ship_state.pos)**2)
    
    # Step 1: Compute Hohmann-like time of flight
    # Use radial distances from the primary body — works for any geometry
    primary_pos = primary_body.ephemeris(t_depart).pos
    r1 = norm(ship_state.pos - primary_pos)
    r2 = norm(target.ephemeris(t_depart).pos - primary_pos)
    a_transfer = (r1 + r2) / 2  # semi-major axis of Hohmann ellipse
    transfer_time = pi * sqrt(a_transfer**3 / primary_body.mu)  # half-period
    
    # Step 2: Lambert solve for the actual 3D transfer orbit
    t_arrive = t_depart + transfer_time
    target_state = target.ephemeris(t_arrive)
    
    # Use the primary body as the Lambert centre
    primary_dep = primary_body.ephemeris(t_depart)
    primary_arr = primary_body.ephemeris(t_arrive)
    try:
        v1_rel, v2_rel = lambert(
            ship_state.pos - primary_dep.pos,
            target_state.pos - primary_arr.pos,
            transfer_time,
            primary_body.mu
        )
        # Convert to inertial frame
        v1 = v1_rel + primary_dep.vel
        v2 = v2_rel + primary_arr.vel
    except NoSolution:
        # Lambert can fail for near-180° transfers. Fall back to 
        # a slightly perturbed time of flight.
        transfer_time *= 1.05
        t_arrive = t_depart + transfer_time
        target_state = target.ephemeris(t_arrive)
        primary_arr = primary_body.ephemeris(t_arrive)
        v1_rel, v2_rel = lambert(
            ship_state.pos - primary_dep.pos,
            target_state.pos - primary_arr.pos,
            transfer_time,
            primary_body.mu
        )
        v1 = v1_rel + primary_dep.vel
        v2 = v2_rel + primary_arr.vel
    
    departure_burn_dv = v1 - ship_state.vel
    
    # Step 3: Forward-propagate with corrections
    # At each timestep, measure velocity deviation from the Lambert 
    # reference and apply a correction. The Lambert reference trajectory
    # is the two-body conic, which we can evaluate analytically.
    total_correction_dv = 0.0
    state = State(ship_state.pos, v1)  # apply departure burn
    t = t_depart
    while t < t_arrive:
        a_grav = compute_gravity(state.pos, massive_bodies, t)
        state = verlet_step(state, a_grav, massive_bodies, t, dt)
        
        # Two-body reference: where would we be on the Lambert conic?
        # evaluate_lambert_conic propagates the two-body problem analytically
        # using Kepler's equation. Given the initial position and velocity
        # (in the primary body's frame), it returns the state at elapsed time.
        # This is the universal variable formulation of Kepler propagation.
        # Reference: Bate, Mueller & White, "Fundamentals of Astrodynamics",
        # Chapter 4 (universal variable approach to Kepler's problem).
        reference_state = evaluate_lambert_conic(
            ship_state.pos - primary_dep.pos, v1_rel, 
            primary_body.mu, t - t_depart
        )
        # Convert reference to inertial frame (primary body has moved)
        primary_now = primary_body.ephemeris(t)
        ref_vel_inertial = reference_state.vel + primary_now.vel
        
        deviation = state.vel - ref_vel_inertial
        total_correction_dv += norm(deviation)
        state = State(state.pos, ref_vel_inertial)  # snap back
        
        t += dt
    
    # Arrival burn
    arrival_burn_dv = norm(v2 - target_state.vel)
    
    total_dv = norm(departure_burn_dv) + arrival_burn_dv + total_correction_dv
    # ... package as RouteOption ...
```

### Brachistochrone time lower bound (for pruning only)

A cheap analytical estimate of the minimum possible transfer time. This is **not a flyable trajectory** — it treats the entire ship mass as reaction mass and ignores steering constraints. Its sole purpose is pruning: no real trajectory can arrive faster than this, so any partial trajectory whose elapsed time already exceeds this bound is hopeless.

```python
def brachistochrone_time_lower_bound(ship_state: State,
                                      target: SmallBody,
                                      massive_bodies: list[MassiveBody],
                                      t_depart: float) -> float:
    """Compute a lower bound on transfer time. Not a flyable trajectory.
    
    Uses the entire ship mass as reaction mass (ship evaporates) to get
    the theoretical maximum delta-v, then estimates time as a flip-and-burn
    at maximum acceleration with gravity assumed to be maximally helpful.
    
    Returns a time value that no real trajectory can beat.
    """
    # Theoretical max delta-v: entire ship is fuel
    # dv_max = v_e * ln(m_total / epsilon) where epsilon -> 0
    # In practice, use a small residual mass
    epsilon = 0.01  # kg, effectively zero
    dv_theoretical = ship.exhaust_velocity * log(
        (ship.dry_mass + ship.fuel_mass) / epsilon
    )
    
    # Generous max acceleration: use initial thrust/mass ratio
    a_max = ship.exhaust_velocity * fuel_flow_rate / (ship.dry_mass + ship.fuel_mass)
    
    # Iterate on intercept point (target moves during transfer)
    target_state = target.ephemeris(t_depart)
    dist = norm(target_state.pos - ship_state.pos)
    t_min = 2 * sqrt(dist / a_max)  # initial guess
    
    for _ in range(5):
        predicted_target = target.ephemeris(t_depart + t_min)
        dist = norm(predicted_target.pos - ship_state.pos)
        t_min = 2 * sqrt(dist / a_max)
    
    return t_min
```

### Direct flight trajectory (flyable brachistochrone)

A real, integrated trajectory where the ship thrusts continuously to reach the target as fast as possible. This serves three purposes:

1. **Pareto frontier endpoint**: the fastest feasible route (if fuel permits).
2. **Hitbox cleanup manoeuvre**: the same algorithm at short range computes the cost of flying directly to the target from a near-miss state.
3. **Universal upper bound on cost**: for any (A, B) pair, this route always exists (if fuel permits), so the search is optimising downward from a known baseline.

The steering law uses **zero-effort-miss (ZEM) guidance**: at each timestep, compute where the ship would end up if it coasted (no thrust) for the remaining time under gravity alone, then thrust to cancel the miss. This naturally accounts for gravity without the systematic undershoot/overshoot that simpler guidance laws suffer from.

The key insight: if gravity will carry you 500km past the target, you don't need to thrust against that — gravity is doing free work. You only thrust to correct the *residual* miss that gravity alone doesn't fix.

```python
def fly_directly_to_target(ship_state: State,
                            target: SmallBody,
                            massive_bodies: list[MassiveBody],
                            ship: Ship,
                            t_depart: float,
                            t_flight: float,
                            dt: float = 1.0) -> RouteOption | None:
    """Compute a flyable direct trajectory to the target.
    
    Uses zero-effort-miss (ZEM) guidance: at each step, estimate where
    the ship would arrive if it coasted for the remaining time, then 
    thrust to cancel the position and velocity miss at arrival.
    
    The ZEM is approximated as:
        miss_pos = (pos_gap) + (vel_gap) * t_remaining + 0.5 * a_grav * t_remaining^2
        miss_vel = (vel_gap) + a_grav * t_remaining
    
    where pos_gap and vel_gap are relative to the target's predicted 
    state at arrival. The thrust command is then proportional to the 
    miss, with gains that increase as t_remaining shrinks.
    
    This guidance law is well-studied in missile guidance literature 
    (it's a form of proportional navigation / augmented proportional 
    navigation). It converges reliably and handles gravity naturally.
    
    Reference: Zarchan, "Tactical and Strategic Missile Guidance" 
    (standard reference for proportional navigation variants).
    
    Args:
        t_flight: total flight time. The caller should search over this
                  parameter (e.g. by bisection) to find the minimum
                  feasible flight time within the fuel budget.
    
    Returns:
        A RouteOption with the full thrust profile and trajectory,
        or None if the fuel budget is exceeded.
    """
    state = ship_state
    t = t_depart
    t_end = t_depart + t_flight
    fuel_remaining = ship.fuel_mass
    trajectory = [(t, state)]
    total_dv = 0.0
    
    while t < t_end:
        t_remaining = t_end - t
        if t_remaining < dt:
            break
        
        # Target state at arrival (known exactly from precomputed ephemeris)
        target_state = target.ephemeris(t_end)
        
        # Current miss relative to target
        pos_gap = target_state.pos - state.pos
        vel_gap = target_state.vel - state.vel
        
        # Gravitational acceleration at current position
        a_grav = compute_gravity(state.pos, massive_bodies, t)
        
        # Zero-effort-miss: where would we arrive by coasting under gravity?
        # Constant-gravity approximation (re-evaluated each timestep):
        coast_pos = state.pos + state.vel * t_remaining + 0.5 * a_grav * t_remaining**2
        coast_vel = state.vel + a_grav * t_remaining
        
        # Miss vectors: how far off we'd be at arrival without thrust
        miss_pos = target_state.pos - coast_pos
        miss_vel = target_state.vel - coast_vel
        
        # Required thrust acceleration to correct both position and velocity.
        # These gains come from the closed-form optimal constant-thrust 
        # guidance solution that minimises integral of thrust^2:
        #   a_thrust = 6 * miss_pos / T^2 + 2 * miss_vel / T
        # Reference: Battin, "An Introduction to the Mathematics and Methods 
        # of Astrodynamics", Chapter 10.
        # Also derived in Zarchan, "Tactical and Strategic Missile Guidance."
        a_thrust_needed = 6.0 * miss_pos / t_remaining**2 + 2.0 * miss_vel / t_remaining
        a_thrust_mag = norm(a_thrust_needed)
        
        # Cap at maximum thrust
        current_mass = ship.dry_mass + fuel_remaining
        a_max = ship.exhaust_velocity * fuel_flow_rate / current_mass
        if a_thrust_mag > a_max:
            a_thrust = normalise(a_thrust_needed) * a_max
            a_thrust_mag = a_max
        else:
            a_thrust = a_thrust_needed
        
        # Fuel consumption for this timestep
        dv_this_step = a_thrust_mag * dt
        fuel_this_step = fuel_for_delta_v(dv_this_step, 
                                           Ship(ship.dry_mass, fuel_remaining,
                                                ship.exhaust_velocity, state))
        if fuel_this_step > fuel_remaining:
            return None  # ran out of fuel
        
        fuel_remaining -= fuel_this_step
        total_dv += dv_this_step
        
        # Integrate: gravity + thrust
        a_total = a_grav + a_thrust
        new_vel = state.vel + a_total * dt
        new_pos = state.pos + state.vel * dt + 0.5 * a_total * dt**2
        state = State(new_pos, new_vel)
        t += dt
        trajectory.append((t, state))
    
    # Final cleanup: how close did we get?
    target_state = target.ephemeris(t_end)
    cleanup = hitbox_cleanup_cost(state, target_state)
    cleanup_fuel = fuel_for_delta_v(cleanup, 
                                     Ship(ship.dry_mass, fuel_remaining,
                                          ship.exhaust_velocity, state))
    if cleanup_fuel > fuel_remaining:
        return None
    
    total_fuel = ship.fuel_mass - fuel_remaining + cleanup_fuel
    
    return RouteOption(
        total_time=t_flight,
        fuel_consumed=total_fuel,
        departure_time=t_depart,
        burn_sequence=[],  # continuous thrust, not impulsive burns
        trajectory=trajectory
    )


def compute_brachistochrone_route(ship_state: State,
                                  target: SmallBody,
                                  massive_bodies: list[MassiveBody],
                                  ship: Ship,
                                  t_depart: float) -> RouteOption | None:
    """Find the minimum-time flyable direct trajectory via bisection.
    
    Binary searches over flight time to find the shortest transfer
    that fits within the fuel budget. Returns None if no flight time
    produces a feasible trajectory (ship doesn't have enough fuel to
    fly directly to the target at any speed).
    """
    t_lower_bound = brachistochrone_time_lower_bound(
        ship_state, target, massive_bodies, t_depart
    )
    
    # Upper bound: something generous, e.g. 10x the lower bound
    t_upper = t_lower_bound * 10
    
    # First check: is ANY direct flight feasible?
    route_slow = fly_directly_to_target(
        ship_state, target, massive_bodies, ship, t_depart, t_upper
    )
    if route_slow is None:
        return None  # can't reach target directly even with generous time
    
    # Binary search for minimum feasible flight time
    t_lo = t_lower_bound
    t_hi = t_upper
    best_route = route_slow
    
    for _ in range(20):  # ~1e-6 relative precision
        t_mid = (t_lo + t_hi) / 2
        route = fly_directly_to_target(
            ship_state, target, massive_bodies, ship, t_depart, t_mid
        )
        if route is not None:
            best_route = route
            t_hi = t_mid
        else:
            t_lo = t_mid
    
    return best_route

### Initialise the Pareto frontier

```python
def init_pareto_frontier(hohmann: RouteOption, 
                         brach_route: RouteOption | None,
                         brach_time_bound: float) -> ParetoFrontier:
    """Initialise frontier with the reference points.
    
    The frontier tracks (total_elapsed_time, fuel_consumed) pairs.
    A point is Pareto-optimal if no other point is both faster and cheaper.
    
    The brachistochrone route is only added if it exists (i.e. direct
    flight is fuel-feasible). The brachistochrone time lower bound is
    always stored for pruning — no trajectory can arrive faster than
    this, regardless of fuel feasibility.
    """
    frontier = ParetoFrontier()
    frontier.add(hohmann.total_time, hohmann.fuel_consumed)
    if brach_route is not None:
        frontier.add(brach_route.total_time, brach_route.fuel_consumed)
    # Even if no direct flight is feasible, store the analytical time
    # lower bound for pruning
    frontier.min_possible_time = brach_time_bound
    return frontier
```

## Phase 2: Dense Lambert Sampling

This is the main search phase. We sample the space of possible transfers densely, using Lambert's problem as a fast approximate oracle. The goal is to find transfers that improve on the Pareto frontier established by the reference endpoints.

### Lambert solver

**What Lambert's problem is:** Given two position vectors r₁, r₂ and a time of flight T, find the orbit that connects them. The solution gives the velocity vectors v₁ (at departure) and v₂ (at arrival) on the transfer orbit. This is the fundamental building block of trajectory design — it answers "if I want to go from here to there in T seconds, what velocity do I need?"

**Which algorithm to use:** Izzo's algorithm, which uses Householder iterations (4th-order root finding) on the Lancaster-Blanchard formulation of Lambert's problem. It is the standard in the astrodynamics community, handles all geometries (including near-180° transfers and multi-revolution solutions), and converges in 2-3 iterations.

**Reference implementation to port:** The definitive implementation is in PyKEP (ESA's Python astrodynamics library):
- Source: https://github.com/esa/pykep/blob/master/src/lambert_problem.cpp
- Paper: Izzo, D. "Revisiting Lambert's Problem", Celestial Mechanics and Dynamical Astronomy, 2015. https://doi.org/10.1007/s10569-014-9587-y
- The core algorithm is ~250 lines of C++. Port this directly to Rust.

**Existing Rust implementations:** The `nyx-space` crate (https://github.com/nyx-space/nyx) includes astrodynamics utilities and may have a Lambert solver. Check before porting. If using it, validate against PyKEP's test cases.

**Critical edge cases the solver must handle:**
- **Near-180° transfer angle** (r₁ and r₂ nearly antiparallel): The transfer plane is indeterminate. Izzo's algorithm handles this via the Battin transformation, but the orbit normal must be chosen — convention is to use the positive-z half-plane. If `cross(r1, r2)` has near-zero magnitude, the solution is degenerate and should return NoSolution.
- **Very short or very long time of flight**: The Householder iteration's initial guess depends on a parameter λ derived from the geometry. For extreme TOF values, the initial guess may be poor. Izzo's algorithm includes a robust starter that handles these cases.
- **Multi-revolution solutions**: For long enough TOF, multiple solutions exist (the transfer orbit wraps around more than once). Each revolution count gives a different (v₁, v₂) pair. For route planning, the **zero-revolution (short-path) solution** is almost always the one you want. Multi-revolution solutions have higher delta-v and are rarely Pareto-optimal. Return only the zero-revolution solution unless you have a specific reason to include others.
- **Hyperbolic transfers**: When the TOF is very short relative to the distance, the transfer orbit is hyperbolic (eccentricity > 1). This is fine and handled by the algorithm.

```python
def lambert(r1: Vec3, r2: Vec3, tof: float, mu: float, 
            clockwise: bool = False) -> tuple[Vec3, Vec3]:
    """Solve Lambert's problem using Izzo's Householder algorithm.
    
    Given:
        r1: departure position (relative to gravitational centre)
        r2: arrival position (relative to gravitational centre)
        tof: time of flight (must be > 0)
        mu: gravitational parameter of the central body (must be > 0)
        clockwise: if True, use the retrograde (long-way) transfer arc.
                   Default False uses the prograde (short-way) arc.
    
    Returns:
        v1: required departure velocity (relative to gravitational centre)
        v2: arrival velocity on the transfer orbit (relative to centre)
    
    Raises:
        NoSolution: if the geometry is degenerate (near-180° with
                    ambiguous transfer plane) or the iteration fails
                    to converge.
    
    IMPORTANT: All positions and velocities are in the frame of the 
    gravitational centre, NOT the inertial frame. The caller must handle
    the frame conversion (add centre's velocity to get inertial velocities).
    
    Port from: https://github.com/esa/pykep/blob/master/src/lambert_problem.cpp
    Validate against PyKEP test cases before use.
    """
    assert tof > 0, "Time of flight must be positive"
    assert mu > 0, "Gravitational parameter must be positive"
    
    # Check for degenerate geometry
    r1_mag = norm(r1)
    r2_mag = norm(r2)
    assert r1_mag > 0 and r2_mag > 0, "Position vectors must be nonzero"
    
    cross_prod = cross(r1, r2)
    if norm(cross_prod) / (r1_mag * r2_mag) < 1e-12:
        raise NoSolution("Near-180° transfer: transfer plane is indeterminate")
    
    # ... Izzo's algorithm (port from PyKEP lambert_problem.cpp) ...
    pass
```

### Multi-μ Lambert strategy

In a system with multiple massive bodies, no single choice of gravitational parameter is correct for all transfer geometries. Rather than trying to pick the "right" μ, solve Lambert multiple times with different μ values and keep all results as candidates. Each solve is ~1μs, so the overhead is negligible.

**Frame approximation caveat:** Lambert's problem assumes a *non-rotating inertial frame* centred on the gravitational body. When we use a planet as the centre, that planet is itself orbiting a star, so the "planet-centred frame" is not truly inertial — it's accelerating. The Lambert solution is therefore approximate: it ignores the Coriolis and centrifugal effects of the planet's orbital motion during the transfer. For transfers much shorter than the planet's orbital period, this is a good approximation. For transfers comparable to or longer than the orbital period, the error grows. This is acceptable because these are *initial guesses* for the N-body refinement — they don't need to be exact, just close enough for the optimiser to converge. The multi-μ strategy provides multiple guesses with different approximation errors, increasing the chance that at least one is in the convergence basin.

```python
def compute_mu_candidates(r1: Vec3, r2: Vec3,
                          massive_bodies: list[MassiveBody],
                          t_depart: float,
                          t_arrive: float) -> list[tuple[float, Vec3, Vec3, Vec3, Vec3]]:
    """Generate candidate (mu, centre_pos_depart, centre_vel_depart, 
    centre_pos_arrive, centre_vel_arrive) tuples for Lambert solving.
    
    Returns multiple gravitational parameters to try:
    1. The nearest massive body to the departure point (good for local transfers)
    2. The nearest massive body to the arrival point (good when arriving 
       deep in a different gravity well)
    3. Total mu at the barycentre of all massive bodies (good for 
       long-range transfers far from all bodies)
    
    Each candidate includes the centre's position and velocity at both
    departure and arrival times, needed for the frame conversion.
    
    Deduplicate if the same body dominates at both endpoints.
    """
    candidates = []
    
    # Nearest body to departure
    nearest_depart = min(massive_bodies, 
                         key=lambda b: norm(b.ephemeris(t_depart).pos - r1))
    nd_state_dep = nearest_depart.ephemeris(t_depart)
    nd_state_arr = nearest_depart.ephemeris(t_arrive)
    candidates.append((nearest_depart.mu, 
                        nd_state_dep.pos, nd_state_dep.vel,
                        nd_state_arr.pos, nd_state_arr.vel))
    
    # Nearest body to arrival
    nearest_arrive = min(massive_bodies,
                         key=lambda b: norm(b.ephemeris(t_arrive).pos - r2))
    if nearest_arrive is not nearest_depart:
        na_state_dep = nearest_arrive.ephemeris(t_depart)
        na_state_arr = nearest_arrive.ephemeris(t_arrive)
        candidates.append((nearest_arrive.mu,
                            na_state_dep.pos, na_state_dep.vel,
                            na_state_arr.pos, na_state_arr.vel))
    
    # Barycentre of all massive bodies
    total_mu = sum(b.mu for b in massive_bodies)
    bary_pos_dep = sum(b.mu * b.ephemeris(t_depart).pos for b in massive_bodies) / total_mu
    bary_vel_dep = sum(b.mu * b.ephemeris(t_depart).vel for b in massive_bodies) / total_mu
    bary_pos_arr = sum(b.mu * b.ephemeris(t_arrive).pos for b in massive_bodies) / total_mu
    bary_vel_arr = sum(b.mu * b.ephemeris(t_arrive).vel for b in massive_bodies) / total_mu
    candidates.append((total_mu, bary_pos_dep, bary_vel_dep, bary_pos_arr, bary_vel_arr))
    
    return candidates

def lambert_multi_mu(r1: Vec3, r2: Vec3, tof: float,
                     massive_bodies: list[MassiveBody],
                     t_depart: float,
                     t_arrive: float) -> list[tuple[Vec3, Vec3]]:
    """Solve Lambert's problem with multiple mu values.
    
    Returns all successful solutions in the INERTIAL frame. The caller 
    treats each as an independent candidate — the Pareto filter and 
    N-body refinement will sort out which initial guesses were closest 
    to reality.
    
    IMPORTANT: Lambert solves are performed in the frame of each 
    gravitational centre. The returned velocities must be converted
    back to the inertial frame by adding the centre's velocity.
    The centre may be moving (e.g. a planet orbiting a star, or the
    barycentre of a multi-body system), so we need the centre's 
    velocity at both departure and arrival times.
    """
    mu_candidates = compute_mu_candidates(r1, r2, massive_bodies, t_depart, t_arrive)
    solutions = []
    
    for mu, centre_pos_depart, centre_vel_depart, centre_pos_arrive, centre_vel_arrive in mu_candidates:
        try:
            # Lambert positions are relative to the gravitational centre
            v1_rel, v2_rel = lambert(r1 - centre_pos_depart, r2 - centre_pos_arrive, tof, mu)
            # Convert back to inertial frame
            v1 = v1_rel + centre_vel_depart
            v2 = v2_rel + centre_vel_arrive
            solutions.append((v1, v2))
        except NoSolution:
            continue
    
    return solutions
```

All Lambert sampling functions (direct, single-flyby, double-flyby) should call `lambert_multi_mu` instead of `lambert` with a single `primary_body.mu`. Each returned solution becomes a separate candidate in the search. This typically doubles or triples the candidate count at negligible computational cost, and significantly improves convergence of the N-body refinement step in multi-body systems where no single-body approximation is accurate.

### Hitbox cleanup cost

The arrival does not need to match the target's state exactly. The "hitbox" defines a region around the target where the remaining cost to rendezvous is bounded and cheaply computable. This replaces the hard terminal constraint with a smooth cost term.

For the Lambert sampling phase, a cheap linear estimate is sufficient. For final refinement, the cleanup cost can be computed more accurately using `fly_directly_to_target` at short range — this is the same direct-flight algorithm used for the brachistochrone route, just applied over a small distance.

**The estimate:** The cleanup cost has two components — matching velocity and closing any remaining position gap. The velocity component is simply the magnitude of the velocity difference. The position component depends on how long you have to close the gap: if you can brake slowly, it's cheap; if you need to close it fast, it's expensive. We use the ship's maximum acceleration to estimate a characteristic braking time.

```python
def hitbox_cleanup_cost(arrival_state: State, 
                        target_state: State,
                        ship: Ship) -> float:
    """Estimate the delta-v to rendezvous from a near-miss.
    
    Cheap linear estimate for use during Lambert sampling.
    For final route refinement, use fly_directly_to_target over 
    the remaining distance for a more accurate cost.
    
    The position error cost uses the ship's max acceleration to 
    estimate braking time. This automatically scales with the game's
    ship characteristics — a ship with higher thrust pays less for 
    position errors because it can correct faster.
    """
    # Velocity component: must match target velocity exactly
    dv_velocity = norm(arrival_state.vel - target_state.vel)
    
    # Position component: must close any remaining position gap.
    # Estimate using flip-and-burn: accelerate halfway, decelerate the rest.
    # For a distance d with max acceleration a: T = 2*sqrt(d/a), dv = 2*sqrt(d*a)
    # This is the minimum delta-v to close a position gap from rest.
    dr = norm(arrival_state.pos - target_state.pos)
    
    # Max acceleration at current mass (conservative: use dry mass + remaining fuel)
    max_accel = ship.exhaust_velocity * ship.fuel_flow_rate / (ship.dry_mass + ship.fuel_mass)
    
    # Delta-v to close position gap via flip-and-burn
    # dv = 2 * sqrt(dr * a_max), capped to avoid sqrt of negative
    if dr > 0 and max_accel > 0:
        dv_position = 2.0 * sqrt(dr * max_accel)
    else:
        dv_position = 0.0
    
    # Total cleanup cost — the velocity and position corrections are 
    # not perfectly additive (you can do them simultaneously), but this 
    # overestimate is fine for a sampling heuristic. The N-body refinement 
    # will compute the true cost.
    return dv_velocity + dv_position

# NOTE: All call sites should pass the ship parameter for max_accel computation.
# In the pseudocode throughout this document, `ship` is assumed to be in scope.
```

### Direct transfer sampling

```python
def sample_direct_transfers(ship_trajectory: Trajectory,
                            target: SmallBody,
                            massive_bodies: list[MassiveBody],
                            t_now: float,
                            t_horizon: float,
                            frontier: ParetoFrontier,
                            n_depart: int = 200,
                            n_arrive: int = 200) -> list[TransferCandidate]:
    """Sample the (t_depart, t_arrive) space for direct transfers.
    
    This is the classic porkchop plot computation. Uses multi-μ Lambert
    solving to generate multiple candidates per sample point.
    """
    candidates = []
    
    # Minimum time of flight: avoids degenerate Lambert solutions where
    # departure and arrival are very close in time. Set to something like
    # orbital_period / 20, or a fixed minimum (e.g. 3600 seconds = 1 hour).
    # See Tuning Parameters section.
    min_tof = 3600.0  # seconds, adjust based on game scale
    
    for t_depart in linspace(t_now, t_horizon, n_depart):
        ship_state = ship_trajectory.at(t_depart)
        
        for t_arrive in linspace(t_depart + min_tof, t_horizon, n_arrive):
            tof = t_arrive - t_depart
            target_state = target.ephemeris(t_arrive)
            
            # Solve Lambert with multiple μ values
            solutions = lambert_multi_mu(ship_state.pos, target_state.pos,
                                         tof, massive_bodies, t_depart, t_arrive)
            
            for v1, v2 in solutions:
                # Departure burn: difference from ship's current velocity
                dv_depart = norm(v1 - ship_state.vel)
                
                # Arrival cost: hitbox cleanup rather than exact match
                arrival_state = State(target_state.pos, v2)
                dv_arrive = hitbox_cleanup_cost(arrival_state, target_state)
                
                dv_total = dv_depart + dv_arrive
                fuel = fuel_for_delta_v(dv_total, ship)
                elapsed = t_arrive - t_now
                
                # Prune: is this Pareto-dominated?
                if frontier.dominates(elapsed, fuel):
                    continue
                
                # Prune: exceeds fuel budget?
                if fuel > ship.fuel_mass:
                    continue
                
                candidates.append(TransferCandidate(
                    t_depart=t_depart,
                    t_arrive=t_arrive,
                    burns=[Burn(t_depart, v1 - ship_state.vel)],
                    dv_total=dv_total,
                    fuel=fuel,
                    elapsed=elapsed,
                    via=[]  # direct transfer
                ))
                
                # Update frontier with this candidate
                frontier.add(elapsed, fuel)
    
    return candidates
```

### Single-flyby transfer sampling

```python
def sample_single_flyby_transfers(ship_trajectory: Trajectory,
                                   target: SmallBody,
                                   flyby_body: MassiveBody,
                                   massive_bodies: list[MassiveBody],
                                   t_now: float,
                                   t_horizon: float,
                                   frontier: ParetoFrontier,
                                   n_samples: int = 125_000) -> list[TransferCandidate]:
    """Sample (t_depart, t_flyby, t_arrive) for transfers via flyby_body.
    
    Uses Sobol quasi-random sequences for better coverage of 3D space
    than a regular grid. Uses multi-μ Lambert solving for each leg.
    """
    candidates = []
    
    # Generate Sobol samples in [0,1]^3 and map to time ranges.
    #
    # SAMPLING STRATEGY: We use nested intervals — each subsequent time 
    # is sampled within the remaining range after the previous time.
    # This preserves the low-discrepancy property of Sobol sequences
    # (good space-filling) within the ordered simplex.
    #
    # An alternative is to sample 3 independent uniform values, sort them,
    # and map to the time range. This gives uniform coverage of ordered 
    # triples, BUT sorting destroys the low-discrepancy structure of the
    # Sobol sequence — the sorted points are no longer quasi-random in 
    # the simplex. Sobol's advantage over pseudorandom sampling (better 
    # coverage with fewer points) would be lost, making the Sobol sequence
    # no better than plain random sampling.
    #
    # The nested approach has a known bias: late departures get compressed 
    # flyby and arrival windows. This is acceptable because:
    # (a) early-departure transfers tend to be more valuable (less waiting)
    # (b) the bias is smooth, not pathological — we just oversample early
    #     departures, which is arguably desirable
    # (c) the alternative (losing quasi-randomness) is worse
    #
    # If the bias becomes a problem (missing late-departure flyby windows),
    # increase n_samples rather than switching to sorted random sampling.
    sobol_samples = sobol_sequence(n_samples, dimension=3)
    
    for sample in sobol_samples:
        t_depart = t_now + sample[0] * (t_horizon - t_now)
        t_flyby = t_depart + sample[1] * (t_horizon - t_depart)
        t_arrive = t_flyby + sample[2] * (t_horizon - t_flyby)
        
        # Minimum time of flight for each leg
        if t_flyby - t_depart < min_tof or t_arrive - t_flyby < min_tof:
            continue
        
        ship_state = ship_trajectory.at(t_depart)
        flyby_state = flyby_body.ephemeris(t_flyby)
        target_state = target.ephemeris(t_arrive)
        
        # Leg 1: ship -> flyby body (try multiple μ values)
        leg1_solutions = lambert_multi_mu(ship_state.pos, flyby_state.pos,
                                          t_flyby - t_depart, massive_bodies, 
                                          t_depart, t_flyby)
        
        # Leg 2: flyby body -> target (try multiple μ values)
        leg2_solutions = lambert_multi_mu(flyby_state.pos, target_state.pos,
                                          t_arrive - t_flyby, massive_bodies,
                                          t_flyby, t_arrive)
        
        if not leg1_solutions or not leg2_solutions:
            continue
        
        # Try all combinations of leg1 and leg2 solutions
        for v1_depart, v1_arrive in leg1_solutions:
            for v2_depart, v2_arrive in leg2_solutions:
        
                # Check flyby feasibility
                # V_infinity vectors relative to the flyby body
                v_inf_in = v1_arrive - flyby_state.vel
                v_inf_out = v2_depart - flyby_state.vel
                
                v_inf_in_mag = norm(v_inf_in)
                v_inf_out_mag = norm(v_inf_out)
                
                # Skip degenerate cases where V_infinity is near-zero
                # (would mean the ship is nearly co-moving with the flyby 
                # body, so it's not really a flyby — more like a rendezvous)
                if v_inf_in_mag < 1e-6 or v_inf_out_mag < 1e-6:
                    continue
                
                # For an unpowered flyby, |V_inf| is conserved.
                # If magnitudes differ, a powered flyby burn is needed.
                dv_flyby = abs(v_inf_out_mag - v_inf_in_mag)
                
                # Check bending angle is achievable
                cos_delta = dot(v_inf_in, v_inf_out) / (v_inf_in_mag * v_inf_out_mag)
                cos_delta = clamp(cos_delta, -1.0, 1.0)  # guard against floating-point > 1.0
                delta_required = acos(cos_delta)
                
                # Maximum bending at minimum altitude (body radius + margin)
                r_periapsis = flyby_body.radius * 1.1
                
                # Guard against asin argument > 1.0
                # The argument 1 / (1 + r_p * V_inf^2 / mu) is always in (0, 1]
                # because r_p > 0, V_inf > 0, mu > 0. It approaches 0 for 
                # very high-speed flybys (minimal bending possible) and 
                # equals 1 when V_inf = 0 (maximum bending = 180°).
                asin_arg = 1.0 / (1.0 + r_periapsis * v_inf_in_mag**2 / flyby_body.mu)
                asin_arg = clamp(asin_arg, -1.0, 1.0)  # floating-point guard
                delta_max = 2.0 * asin(asin_arg)
                
                if delta_required > delta_max:
                    # Could model as a powered flyby with additional cost,
                    # but for simplicity, skip this sample
                    continue
                
                # Total delta-v
                dv_depart = norm(v1_depart - ship_state.vel)
                arrival_state = State(target_state.pos, v2_arrive)
                dv_arrive = hitbox_cleanup_cost(arrival_state, target_state)
                dv_total = dv_depart + dv_flyby + dv_arrive
                
                fuel = fuel_for_delta_v(dv_total, ship)
                elapsed = t_arrive - t_now
                
                # Prune
                if frontier.dominates(elapsed, fuel):
                    continue
                if fuel > ship.fuel_mass:
                    continue
                
                candidates.append(TransferCandidate(
                    t_depart=t_depart,
                    t_arrive=t_arrive,
                    burns=[
                        Burn(t_depart, v1_depart - ship_state.vel),
                        # Only include flyby burn if powered (dv_flyby > 0)
                        # Direction: along the outgoing V_infinity direction
                        Burn(t_flyby, normalise(v_inf_out) * dv_flyby if dv_flyby > 1e-6 
                             else Vec3(0, 0, 0)),
                    ],
                    dv_total=dv_total,
                    fuel=fuel,
                    elapsed=elapsed,
                    via=[flyby_body]
                ))
                frontier.add(elapsed, fuel)
    
    return candidates
```

### Double-flyby transfer sampling

Same pattern but 4D: (t_depart, t_flyby1, t_flyby2, t_arrive). Three Lambert solves per sample, two flyby feasibility checks. Use Sobol sequences with ~500k-1M samples. Iterate over all ordered pairs of candidate flyby bodies.

```python
def sample_double_flyby_transfers(ship_trajectory: Trajectory,
                                   target: SmallBody,
                                   flyby_body_1: MassiveBody,
                                   flyby_body_2: MassiveBody,
                                   massive_bodies: list[MassiveBody],
                                   t_now: float,
                                   t_horizon: float,
                                   frontier: ParetoFrontier,
                                   n_samples: int = 500_000) -> list[TransferCandidate]:
    """Sample 4D time space for double-flyby transfers.
    
    Same logic as single-flyby but with an additional leg and
    flyby feasibility check. Uses multi-μ Lambert solving for
    each leg. The two flyby bodies may be the same body
    (e.g. Venus-Venus gravity assist).
    
    4D Sobol samples are mapped to ordered times using nested intervals 
    (same approach as single-flyby). Three lambert_multi_mu calls per 
    sample (each taking both endpoint times), two flyby feasibility checks.
    """
    # ... same pattern as single flyby, with 4D Sobol samples ...
    pass
```

## Phase 3: Pareto Selection

```python
def select_pareto_candidates(all_candidates: list[TransferCandidate],
                              n_refine: int = 20) -> list[TransferCandidate]:
    """Select well-spaced candidates along the Pareto frontier.
    
    1. Compute the Pareto-optimal set over (elapsed_time, fuel).
    2. Select n_refine points well-spaced along the frontier.
       Method: divide the fuel range into n_refine equal bins,
       pick the fastest transfer in each bin.
    3. Return more candidates than we'll ultimately show (e.g. 20)
       because some will fail N-body refinement.
    """
    # Extract Pareto-optimal subset
    pareto = []
    for c in sorted(all_candidates, key=lambda c: c.fuel):
        if not any(p.elapsed <= c.elapsed and p.fuel <= c.fuel for p in pareto):
            pareto.append(c)
    
    if len(pareto) <= n_refine:
        return pareto
    
    # Bin by fuel and pick fastest per bin
    fuel_min = min(c.fuel for c in pareto)
    fuel_max = max(c.fuel for c in pareto)
    bin_width = (fuel_max - fuel_min) / n_refine
    
    selected = []
    for i in range(n_refine):
        bin_lo = fuel_min + i * bin_width
        bin_hi = bin_lo + bin_width
        in_bin = [c for c in pareto if bin_lo <= c.fuel < bin_hi]
        if in_bin:
            selected.append(min(in_bin, key=lambda c: c.elapsed))
    
    return selected
```

## Phase 4: N-Body Refinement

Each Pareto candidate from Phase 3 was computed using two-body Lambert approximations. Now we refine against the actual N-body dynamics. The Lambert solution provides a good initial guess; the optimiser adjusts burn vectors to account for gravitational perturbations from all massive bodies.

**Important:** This refinement applies only to Lambert-derived impulsive-burn candidates, not to the brachistochrone route from Phase 1 (which is already a fully integrated trajectory computed by `compute_brachistochrone_route`). The brachistochrone route passes through to Phase 5 as-is.

**Do not prune candidates during refinement.** A candidate that was Pareto-dominated before refinement may become Pareto-optimal after refinement improves it (e.g. the Lambert guess overestimated the fuel cost, and refinement found a cheaper N-body trajectory). Conversely, a candidate that was Pareto-optimal before refinement may become dominated after refinement reveals it was overly optimistic. Recompute the Pareto frontier fresh on the refined set in Phase 5.

Since the gravitational field is precomputed (Phase 0), forward propagation is deterministic and the refined trajectory will be executed exactly as planned at runtime. There is no need for mid-course corrections.

### Forward propagation

Uses the shared `compute_gravity` function defined in Phase 0.

```python
def propagate_with_burns(initial_state: State,
                          burns: list[Burn],
                          massive_bodies: list[MassiveBody],
                          t_start: float,
                          t_end: float,
                          dt: float) -> tuple[State, list[tuple[float, State]]]:
    """Forward-propagate a ship under N-body gravity with impulsive burns.
    
    Uses Velocity Verlet for coast phases. Burns are applied as
    instantaneous velocity changes at their scheduled times.
    
    Returns final state and sampled trajectory for rendering.
    """
    state = initial_state
    t = t_start
    trajectory = [(t, state)]
    burn_idx = 0
    
    while t < t_end:
        # Apply any burns at this time
        while burn_idx < len(burns) and burns[burn_idx].time <= t + dt/2:
            state = State(state.pos, state.vel + burns[burn_idx].delta_v)
            burn_idx += 1
        
        # Velocity Verlet step
        a = compute_gravity(state.pos, massive_bodies, t)
        half_vel = state.vel + 0.5 * dt * a
        new_pos = state.pos + dt * half_vel
        a_new = compute_gravity(new_pos, massive_bodies, t + dt)
        new_vel = half_vel + 0.5 * dt * a_new
        
        state = State(new_pos, new_vel)
        t += dt
        trajectory.append((t, state))
    
    return state, trajectory
```

### Optimisation

```python
def refine_candidate(candidate: TransferCandidate,
                      ship: Ship,
                      target: SmallBody,
                      massive_bodies: list[MassiveBody]) -> RouteOption | None:
    """Refine a Lambert-derived candidate against N-body dynamics.
    
    Free parameters: the delta-v vector of each burn (3 components each).
    Optionally, burn times can also be free parameters.
    
    Objective: minimise total fuel + penalty for missing the target hitbox.
    
    Returns a refined RouteOption, or None if optimisation fails.
    """
    # Pack burn vectors into a flat parameter array
    x0 = []
    for burn in candidate.burns:
        x0.extend([burn.delta_v.x, burn.delta_v.y, burn.delta_v.z])
    x0 = array(x0)
    
    def objective(x):
        # Unpack burn vectors
        burns = []
        for i in range(0, len(x), 3):
            dv = Vec3(x[i], x[i+1], x[i+2])
            burns.append(Burn(candidate.burns[i//3].time, dv))
        
        # Propagate
        ship_state = ship_trajectory.at(candidate.t_depart)
        final_state, traj = propagate_with_burns(
            ship_state, burns, massive_bodies,
            candidate.t_depart, candidate.t_arrive, dt=60.0
        )
        
        # Cost: total delta-v of all planned burns + cleanup
        # IMPORTANT: sum ALL burn magnitudes first, then convert to fuel once.
        # Do NOT convert each burn to fuel separately and sum — that's wrong
        # (see "Fuel and Delta-V Conversion" section for why).
        total_dv = sum(norm(b.delta_v) for b in burns)
        target_state = target.ephemeris(candidate.t_arrive)
        cleanup = hitbox_cleanup_cost(final_state, target_state)
        total_dv += cleanup
        
        # Convert to fuel
        fuel = fuel_for_delta_v(total_dv, ship)
        
        # Penalty for large miss (makes the objective smooth
        # rather than having a hard constraint)
        miss_pos = norm(final_state.pos - target_state.pos)
        miss_vel = norm(final_state.vel - target_state.vel)
        penalty = 1e6 * max(0, miss_pos - hitbox_radius_pos) \
                + 1e4 * max(0, miss_vel - hitbox_radius_vel)
        
        return fuel + penalty
    
    result = scipy.optimize.minimize(objective, x0, method='Nelder-Mead',
                                      options={'maxiter': 500, 'xatol': 0.1})
    
    if result.fun > ship.fuel_mass:
        return None  # infeasible after refinement
    
    # Reconstruct the final trajectory for rendering
    # ... unpack result.x into burns, propagate once more ...
    
    return RouteOption(
        total_time=candidate.t_arrive - t_now,
        fuel_consumed=result.fun,  # minus penalty component
        departure_time=candidate.t_depart,
        burn_sequence=refined_burns,
        trajectory=final_trajectory
    )
```

## Phase 5: Final Selection and Presentation

```python
def select_routes_for_player(refined: list[RouteOption],
                              n_display: int = 5) -> list[RouteOption]:
    """Select n_display routes spanning the Pareto frontier.
    
    Divide the fuel range into n_display bins, pick the fastest
    route in each bin. This gives the player options ranging from
    "cheap but slow" to "expensive but fast."
    """
    # Recompute Pareto frontier on refined routes
    pareto = compute_pareto_frontier(refined)
    
    if len(pareto) <= n_display:
        return sorted(pareto, key=lambda r: r.fuel_consumed)
    
    fuel_min = min(r.fuel_consumed for r in pareto)
    fuel_max = max(r.fuel_consumed for r in pareto)
    bin_width = (fuel_max - fuel_min) / n_display
    
    selected = []
    for i in range(n_display):
        bin_lo = fuel_min + i * bin_width
        bin_hi = bin_lo + bin_width
        in_bin = [r for r in pareto if bin_lo <= r.fuel_consumed < bin_hi]
        if in_bin:
            selected.append(min(in_bin, key=lambda r: r.total_time))
    
    return selected
```

## Pruning Strategy (Applied Throughout)

Pruning is critical for keeping the search tractable. It operates in two dimensions: time and fuel.

### 2D Pareto dominance pruning

```python
class ParetoFrontier:
    """Maintains a 2D Pareto frontier over (time, fuel).
    
    The frontier is sorted by increasing fuel, which (by the Pareto
    property) means it is simultaneously sorted by decreasing time.
    Any point where both fuel and time increase relative to another
    point on the frontier would be dominated and is never stored.
    
    This dual-sorted property enables O(log n) dominance checking
    and amortised O(log n) insertion.
    
    Implementation: a sorted list of (fuel, time) pairs. In Rust,
    use a BTreeMap<OrderedFloat<f64>, f64> keyed on fuel with time
    as value. For the expected frontier sizes (tens to low hundreds
    of points), a sorted Vec with binary search (partition_point)
    is simpler and more cache-friendly.
    """
    def __init__(self):
        self.points = []  # sorted by fuel ascending, time descending
        self.min_possible_time = float('inf')
    
    def add(self, time: float, fuel: float) -> bool:
        """Add a point. Returns True if it's Pareto-optimal.
        
        O(log n) for the dominance check, plus amortised O(log n) for
        insertion and cleanup of newly-dominated points.
        """
        # Binary search: find the rightmost point with fuel <= new fuel
        # If that point's time <= new time, the new point is dominated.
        idx = bisect_right(self.points, fuel, key=lambda p: p[0])
        if idx > 0:
            _, best_time_at_lower_fuel = self.points[idx - 1]
            if best_time_at_lower_fuel <= time:
                return False  # dominated
        
        # The new point is Pareto-optimal. Remove any points it dominates.
        # These are contiguous points starting at idx that have time >= new time.
        # (They have higher fuel AND higher time than the new point.)
        end = idx
        while end < len(self.points) and self.points[end][1] >= time:
            end += 1
        
        # Replace the dominated block with the new point
        self.points[idx:end] = [(fuel, time)]
        return True
    
    def dominates(self, time: float, fuel: float) -> bool:
        """Check if (time, fuel) is dominated by any point on the frontier.
        
        O(log n): binary search for the largest fuel <= candidate's fuel,
        then check if that point's time <= candidate's time.
        """
        idx = bisect_right(self.points, fuel, key=lambda p: p[0])
        if idx > 0:
            _, best_time_at_lower_fuel = self.points[idx - 1]
            return best_time_at_lower_fuel <= time
        return False
```

### Optimistic completion pruning

For any partial trajectory (relevant if using iterative/A* style search rather than one-shot Lambert evaluation), compute the optimistic remaining cost:

```python
def is_prunable(current_time: float,
                current_fuel_spent: float,
                ship_state: State,
                target: SmallBody,
                massive_bodies: list[MassiveBody],
                frontier: ParetoFrontier,
                fuel_budget: float) -> bool:
    """Check if a partial trajectory can be pruned.
    
    Compute optimistic lower bounds on remaining time and fuel:
    - Time lower bound: brachistochrone time from current state to target
    - Fuel lower bound: Hohmann delta-v from current state to target
    
    If the optimistic completion is Pareto-dominated or exceeds
    fuel budget, prune.
    """
    target_state = target.ephemeris(current_time)
    
    # Optimistic remaining time: flip-and-burn at max acceleration
    dist = norm(ship_state.pos - target_state.pos)
    max_accel = ship.exhaust_velocity * ship.fuel_flow_rate / (ship.dry_mass + ship.fuel_mass)
    t_remaining_optimistic = 2 * sqrt(dist / max_accel)  # flip-and-burn
    
    # Optimistic remaining fuel: Hohmann transfer cost
    # Use the dominant body at the current position
    primary = max(massive_bodies,
                  key=lambda b: b.mu / norm(b.ephemeris(current_time).pos - ship_state.pos)**2)
    hohmann_dv = compute_hohmann_dv(ship_state, target_state, primary)
    fuel_remaining_optimistic = fuel_for_delta_v(hohmann_dv, ship)
    
    total_time_optimistic = (current_time - t_now) + t_remaining_optimistic
    total_fuel_optimistic = current_fuel_spent + fuel_remaining_optimistic
    
    # Prune if optimistic completion is dominated
    if frontier.dominates(total_time_optimistic, total_fuel_optimistic):
        return True
    
    # Prune if even optimistic fuel exceeds budget
    if total_fuel_optimistic > fuel_budget:
        return True
    
    return False
```

## Putting It All Together

```python
def plan_route(ship: Ship,
               departure_body: SmallBody,
               target_body: SmallBody,
               massive_bodies: list[MassiveBody],
               t_now: float,
               planning_horizon: float,
               max_flybys: int = 2,
               n_display: int = 5) -> list[RouteOption]:
    """Main entry point for route planning.
    
    Returns up to n_display route options spanning the Pareto frontier
    of (time, fuel), or an empty list if no feasible routes are found.
    """
    t_horizon = t_now + planning_horizon
    
    # Phase 0: Precomputation
    ship_trajectory = compute_unpowered_trajectory(
        ship, massive_bodies, t_now, t_horizon, dt=60.0
    )
    flyby_candidates = identify_flyby_candidates(
        ship_trajectory, massive_bodies, t_now, t_horizon
    )
    
    # Phase 1: Reference endpoints
    hohmann = hohmann_with_corrections(
        ship.state, target_body, massive_bodies, t_now
    )
    brach_time_bound = brachistochrone_time_lower_bound(
        ship.state, target_body, massive_bodies, t_now
    )
    brach_route = compute_brachistochrone_route(
        ship.state, target_body, massive_bodies, ship, t_now
    )
    frontier = init_pareto_frontier(hohmann, brach_route, brach_time_bound)
    
    # Phase 2: Lambert sampling (all using multi-μ solving)
    all_candidates = []
    
    # Direct transfers
    direct = sample_direct_transfers(
        ship_trajectory, target_body, massive_bodies,
        t_now, t_horizon, frontier
    )
    all_candidates.extend(direct)
    
    # Single-flyby transfers
    if max_flybys >= 1:
        for body in flyby_candidates:
            single = sample_single_flyby_transfers(
                ship_trajectory, target_body, body, massive_bodies,
                t_now, t_horizon, frontier
            )
            all_candidates.extend(single)
    
    # Double-flyby transfers
    if max_flybys >= 2:
        for body1 in flyby_candidates:
            for body2 in flyby_candidates:
                double = sample_double_flyby_transfers(
                    ship_trajectory, target_body, body1, body2,
                    massive_bodies, t_now, t_horizon, frontier
                )
                all_candidates.extend(double)
    
    # Include Hohmann reference as a candidate for refinement
    all_candidates.append(hohmann)
    # Note: brach_route bypasses Lambert refinement (already fully integrated)
    
    # Phase 3: Pareto selection
    to_refine = select_pareto_candidates(all_candidates, n_refine=20)
    
    # Phase 4: N-body refinement (Lambert-derived candidates only)
    # The brachistochrone route is already fully integrated and skips this step.
    refined = []
    if brach_route is not None:
        refined.append(brach_route)
    for candidate in to_refine:
        route = refine_candidate(candidate, ship, target_body, massive_bodies)
        if route is not None:
            refined.append(route)
    
    if not refined:
        return []  # "No feasible routes found"
    
    # Phase 5: Select for display
    return select_routes_for_player(refined, n_display)
```

## Performance Notes

- **Lambert sampling** is the bottleneck by count but each solve is ~1μs. The multi-μ strategy typically doubles or triples the solve count: 200×200×~3 direct + 125k×2×~3 per flyby body + 500k×3×~3 per flyby pair. Total: ~3-15M Lambert solves. Expected wall time: 200ms-1.5s.
- **N-body refinement** is the bottleneck per candidate. Each forward propagation takes ~1-10ms depending on flight time and timestep. The optimiser calls this ~200 times. So ~0.2-2s per candidate, ~4-40s for 20 candidates. **Parallelise across candidates.**
- **Total expected wall time**: 5-50 seconds. Acceptable for a "nav computer calculating..." UI with progress indication.
- If performance is tight, reduce Lambert sample counts first (they have diminishing returns), then reduce the refinement candidate count.

## Tuning Parameters

| Parameter | Suggested starting value | Notes |
|---|---|---|
| Direct transfer grid size | 200×200 | Covers departure × arrival times |
| Single-flyby Sobol samples | 125,000 | Per flyby body |
| Double-flyby Sobol samples | 500,000 | Per flyby body pair |
| Minimum time of flight | Orbital period / 20 | Avoids degenerate short transfers |
| Hitbox position tolerance | 1000 km | Depends on game scale |
| Hitbox velocity tolerance | 100 m/s | Depends on ship thrust capability |
| N-body refinement timestep | 60 s | Decrease for accuracy near massive bodies |
| Optimiser max iterations | 500 | Nelder-Mead; increase if convergence is poor |
| Pareto candidates to refine | 20 | Oversample since some will fail |
| Flyby periapsis margin | 1.1 × body radius | Minimum safe flyby altitude |
| Planning horizon | Game-dependent | Longer finds more windows but costs more |

## Edge Cases and Failure Modes

**No massive bodies nearby**: flyby sampling produces nothing, but direct transfers and reference endpoints still work. The algorithm degenerates to a porkchop plot, which is correct.

**Very chaotic systems (binary stars)**: Lambert initial guesses will be poor. The multi-μ strategy helps here — solving with each star's μ individually and with the combined μ at the barycentre provides diverse initial guesses, increasing the chance that at least one is close enough for the N-body refinement to converge. Still, expect higher failure rates and increase the number of Pareto candidates sent to refinement (e.g. 50 instead of 20).

**Target in a very different orbital plane**: the Hohmann-like reference won't capture the plane-change cost well. The Lambert sampling handles this naturally since it's 3D.

**Ship already on a hyperbolic/escape trajectory**: the unpowered trajectory diverges from the departure body. The departure state changes rapidly with departure time, making the transfer landscape more complex. The Lambert sampling handles this since it queries the ship trajectory spline at each departure time.

**All routes exceed fuel budget**: return empty list. The game UI should suggest refuelling or choosing a different destination.

**Zero massive bodies**: If the system has no massive bodies (degenerate test case), `compute_gravity` returns zero everywhere, Lambert solves need *some* μ, and the multi-μ strategy has nothing to iterate over. Guard: if `massive_bodies` is empty, skip Lambert sampling entirely and return only the brachistochrone (which degrades to a straight-line flip-and-burn with no gravity).

**Very short planning horizon**: If the horizon is shorter than the minimum time of flight, no Lambert samples will pass the `min_tof` filter. The algorithm returns only the reference endpoints (if they fit within the horizon). This is correct behaviour.

### Numerical robustness checklist

These are specific numerical traps that must be guarded against:

- **Division by zero in gravity**: guarded by softening in `compute_gravity` (see Phase 0).
- **Lambert near-180° transfers**: guarded by checking `norm(cross(r1, r2))` before solving (see Lambert solver section).
- **asin/acos domain errors**: all calls to `asin` and `acos` must clamp their argument to [-1, 1] before calling. Floating-point arithmetic can produce values like 1.0000000000000002 which cause NaN.
- **Zero-length vectors in normalise()**: `normalise(v)` must handle `norm(v) == 0` — return a zero vector or skip the operation. This can happen when the ship is exactly co-located with a target or when a Lambert solve returns a zero velocity.
- **Very small time_remaining in guidance law**: As `t_remaining → 0`, the guidance gains `6/T²` and `2/T` blow up. Cap the thrust at `a_max` (already done in the code) and stop the guidance loop when `t_remaining < dt`.
- **Fuel exactly zero**: `fuel_for_delta_v(0.0, ship)` should return 0.0, not NaN. Check that `exp(0)` is handled correctly.
- **Massive body at the origin**: The barycentre is at the origin by construction, but individual bodies may be close to it. No special handling needed — gravity is computed from body positions, not from the origin.

## Rust Implementation Notes

The actual codebase is in Rust, using the REBOUND C library for gravity simulation. Here are implementation-specific considerations.

### REBOUND usage

Use REBOUND for the **Phase 0 ephemeris precomputation** — the mutual N-body integration of massive bodies and the test-particle integration of small bodies. REBOUND's high-order integrators (WHFast for symplectic, IAS15 for adaptive) are well-suited to this one-off computation that prioritises accuracy.

**Do not use REBOUND in the Phase 4 refinement hot loop.** Each optimiser evaluation copies the simulation state and integrates forward. Calling REBOUND through FFI hundreds of times per candidate adds overhead. Instead, write a pure Rust Velocity Verlet propagator for the refinement loop — the force evaluation is trivial (sum point-mass gravity from ~10 bodies whose positions come from cubic Hermite ephemeris lookups). The `propagate_with_burns` function in Phase 4 is exactly this propagator. Validate the Rust propagator against REBOUND to within floating-point tolerance during development.

REBOUND documentation: https://rebound.readthedocs.io/en/latest/
REBOUND source: https://github.com/hannorein/rebound

### Lambert solver

Port Izzo's algorithm from the PyKEP C++ source:
https://github.com/esa/pykep/blob/master/src/lambert_problem.cpp

This is ~250 lines of C++ with no external dependencies beyond standard math functions. The port to Rust is mechanical. **Validate** against PyKEP's test suite (or generate test cases by running the Python bindings: `pip install pykep`, then `from pykep import lambert_problem`).

The `nyx-space` crate (https://github.com/nyx-space/nyx) may include a Lambert solver. If it does and it uses Izzo's algorithm, prefer using it to avoid maintaining a port. Check the crate's API and test coverage before committing.

**This is a critical-path dependency.** The entire Phase 2 depends on having a working, validated Lambert solver. Spike on it early in development.

### Pareto frontier

The `ParetoFrontier` maps naturally to either a `BTreeMap<OrderedFloat<f64>, f64>` keyed on fuel with time as value (using `range(..=f)` for predecessor lookup), or a sorted `Vec<(f64, f64)>` with `partition_point` for binary search. The latter is simpler and more cache-friendly given the expected frontier sizes (tens to low hundreds of points).

### Parallelism

The Lambert sampling phase is embarrassingly parallel — each (t_depart, t_arrive) sample is independent. Use Rayon for the grid/Sobol iteration. The Pareto frontier must be shared across threads; consider per-thread local frontiers merged periodically, or an `RwLock` around the shared frontier (reads vastly outnumber writes).

Phase 4 refinement of different candidates is also embarrassingly parallel.

### Sobol sequences

The `sobol_burley` or `quasirandom` crates provide Sobol sequence generation in Rust.

### Optimiser for Phase 4 refinement

Rust doesn't have a scipy.optimize equivalent in the standard ecosystem. Options:
- `argmin` crate (https://github.com/argmin-rs/argmin): provides Nelder-Mead and other gradient-free methods. Most mature Rust optimisation library.
- `cobyla` crate: port of Powell's COBYLA algorithm (constraint optimisation by linear approximation). Good for constrained problems.
- For this problem (3-9 free parameters, smooth objective, no gradients), Nelder-Mead from `argmin` is the natural choice.

### Cubic Hermite interpolation

This is simple enough to implement inline (~10 lines). For reference, the formula per coordinate with `s = (t - t0) / (t1 - t0)`:
```rust
fn hermite(pos0: f64, vel0: f64, pos1: f64, vel1: f64, dt: f64, s: f64) -> (f64, f64) {
    let s2 = s * s;
    let s3 = s2 * s;
    let pos = (2.0*s3 - 3.0*s2 + 1.0) * pos0 
            + (s3 - 2.0*s2 + s) * dt * vel0
            + (-2.0*s3 + 3.0*s2) * pos1 
            + (s3 - s2) * dt * vel1;
    let vel = (6.0*s2 - 6.0*s) / dt * pos0 
            + (3.0*s2 - 4.0*s + 1.0) * vel0
            + (-6.0*s2 + 6.0*s) / dt * pos1 
            + (3.0*s2 - 2.0*s) * vel1;
    (pos, vel)
}
```
Apply independently to x, y, z. The ephemeris lookup is then: binary search for the bracketing timestep, compute `s`, evaluate the cubic.
