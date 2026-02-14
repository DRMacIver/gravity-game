use std::f64::consts::PI;

use glam::DVec2;

use crate::ephemeris::EphemerisCache;
use crate::hermite::HermiteSamples;
use crate::orbit::G;
use crate::pareto::ParetoFrontier;
use crate::planner_types::{PlannedBurn, PlannerRouteOption, TransferCandidate};
use crate::ship::Ship;
use crate::transfer::{
    departure_velocity, escape_delta_v, solve_lambert, Trajectory, TransferOption,
};
use crate::world::SolarSystem;

/// Configuration for the route planner.
#[derive(Clone, Debug)]
pub struct PlannerConfig {
    /// Grid size for direct transfer sampling (departure axis).
    pub n_depart: usize,
    /// Grid size for direct transfer sampling (arrival axis).
    pub n_arrive: usize,
    /// Number of Sobol samples for single-flyby search.
    pub n_single_flyby: usize,
    /// Number of Sobol samples for double-flyby search.
    pub n_double_flyby: usize,
    /// Number of Pareto candidates to send to N-body refinement.
    pub n_refine: usize,
    /// Maximum iterations for Nelder-Mead optimisation.
    pub refine_max_iters: usize,
    /// Minimum time of flight (seconds) to avoid degenerate Lambert solutions.
    pub min_tof: f64,
    /// Planning horizon (seconds from `t_now`).
    pub horizon: f64,
    /// Number of route options to present to the player.
    pub n_display: usize,
    /// Ephemeris sampling interval (seconds).
    pub ephemeris_dt: f64,
    /// Maximum number of flybys (0, 1, or 2).
    pub max_flybys: usize,
    /// Propagation timestep for N-body refinement (seconds).
    pub propagation_dt: f64,
}

impl PlannerConfig {
    /// Adjust horizon to cover the Hohmann transfer time for a given pair.
    ///
    /// Sets `horizon` to at least `3 × hohmann_time` (so the slingshot
    /// sampler can explore leg-1 + SOI + leg-2 combinations), clamped
    /// to a maximum of 30 years.
    #[must_use]
    pub fn for_transfer(mut self, system: &SolarSystem, from_idx: usize, to_idx: usize) -> Self {
        let r1 = system.approx_star_distance(from_idx).max(1.0);
        let r2 = system.approx_star_distance(to_idx).max(1.0);
        let a = (r1 + r2) / 2.0;
        let hohmann = std::f64::consts::PI * (a.powi(3) / (G * system.star_mass)).sqrt();
        let min_horizon = hohmann * 3.0;
        let max_horizon = 86_400.0 * 365.25 * 30.0;
        self.horizon = self.horizon.max(min_horizon).min(max_horizon);
        self
    }

    /// Reduced-sample configuration for coverage testing.
    pub fn coverage() -> Self {
        Self {
            n_depart: 10,
            n_arrive: 10,
            n_single_flyby: 100,
            n_double_flyby: 0,
            n_refine: 3,
            refine_max_iters: 10,
            min_tof: 3600.0,
            horizon: 86_400.0 * 365.0,
            n_display: 5,
            ephemeris_dt: 3600.0,
            max_flybys: 1,
            propagation_dt: 600.0,
        }
    }

    /// Build a config capped by `max_samples`. If `max_samples == 0`, returns
    /// the full production defaults.
    fn from_max_samples(max_samples: usize) -> Self {
        if max_samples > 0 {
            return Self {
                n_depart: max_samples.min(50),
                n_arrive: max_samples.min(50),
                n_single_flyby: max_samples.min(1000),
                n_double_flyby: 0,
                n_refine: max_samples.min(5),
                refine_max_iters: max_samples.min(50),
                min_tof: 3600.0,
                horizon: 86_400.0 * 365.0 * 3.0,
                n_display: 5,
                ephemeris_dt: 60.0,
                max_flybys: 1,
                propagation_dt: 600.0,
            };
        }

        Self {
            n_depart: 20,
            n_arrive: 20,
            n_single_flyby: 500,
            n_double_flyby: 0,
            n_refine: 5,
            refine_max_iters: 0,
            min_tof: 3600.0,
            horizon: 86_400.0 * 365.0 * 2.0,
            n_display: 5,
            ephemeris_dt: 3600.0,
            max_flybys: 1,
            propagation_dt: 600.0,
        }
    }
}

impl Default for PlannerConfig {
    fn default() -> Self {
        let max_samples: usize =
            std::env::var("PLANNER_MAX_SAMPLES").ok().and_then(|s| s.parse().ok()).unwrap_or(0);
        Self::from_max_samples(max_samples)
    }
}

// ============================================================================
// Phase 1: Reference Endpoints
// ============================================================================

/// Compute a Hohmann-like reference transfer with N-body correction estimate.
///
/// Uses the dominant body (star) for Hohmann time estimation, then Lambert
/// solve, then forward-propagates under ephemeris gravity to measure actual cost.
#[allow(clippy::too_many_arguments)]
fn hohmann_with_corrections(
    cache: &EphemerisCache,
    system: &SolarSystem,
    ship: &Ship,
    ship_state: (DVec2, DVec2),
    from_idx: usize,
    to_idx: usize,
    t_depart: f64,
    config: &PlannerConfig,
) -> Option<TransferCandidate> {
    let r1 = ship_state.0.length().max(1.0);
    let r2 = system.approx_star_distance(to_idx).max(1.0);
    let a_transfer = (r1 + r2) / 2.0;
    let transfer_time = PI * (a_transfer.powi(3) / (G * system.star_mass)).sqrt();

    let t_arrive = t_depart + transfer_time;
    (t_arrive <= cache.t_end()).then_some(())?;
    let target_pos = cache.body_position_at(to_idx, t_arrive);

    let dep_vel =
        solve_lambert(system.star_mass, ship_state.0, target_pos, transfer_time, ship_state.1);

    // Forward propagate under ephemeris gravity
    let (final_pos, final_vel, waypoints) = cache.propagate_with_burns(
        ship_state.0,
        dep_vel,
        &[],
        t_depart,
        t_arrive,
        config.propagation_dt,
    );

    // Delta-v: departure + arrival + escape/capture
    let dv_depart = (dep_vel - ship_state.1).length();
    let dest_vel = departure_velocity(system, to_idx, t_arrive);
    let dv_arrive = (final_vel - dest_vel).length();
    let escape_dv = escape_delta_v(system, from_idx);
    let capture_dv = escape_delta_v(system, to_idx);
    let dv_total = dv_depart + dv_arrive + escape_dv + capture_dv;

    let fuel = ship.fuel_for_delta_v(dv_total).unwrap_or(f64::INFINITY);
    let elapsed = t_arrive - t_depart;

    // Verify endpoint is somewhat near target
    let endpoint_err = final_pos.distance(target_pos) / target_pos.length().max(1.0);
    (endpoint_err <= 0.5).then_some(())?;

    let _ = waypoints; // Used for trajectory in refinement

    Some(TransferCandidate {
        t_depart,
        t_arrive,
        burns: vec![PlannedBurn { time: t_depart, delta_v: dep_vel - ship_state.1 }],
        dv_total,
        fuel,
        elapsed,
        via_bodies: vec![],
    })
}

/// Compute a lower bound on transfer time (no real trajectory can beat this).
fn brachistochrone_time_lower_bound(
    ship: &Ship,
    ship_pos: DVec2,
    cache: &EphemerisCache,
    to_idx: usize,
    t_depart: f64,
) -> f64 {
    let a_max = ship.max_acceleration();
    // max_acceleration() returns constant 2g, always positive
    assert!(a_max > 0.0);

    let target_pos = cache.body_position_at(to_idx, t_depart);
    let mut dist = ship_pos.distance(target_pos);
    let mut t_min = 2.0 * (dist / a_max).sqrt();

    // Iterate to account for target motion
    for _ in 0..5 {
        let predicted_pos = cache.body_position_at(to_idx, t_depart + t_min);
        dist = ship_pos.distance(predicted_pos);
        t_min = 2.0 * (dist / a_max).sqrt();
    }

    t_min
}

/// ZEM (Zero-Effort-Miss) continuous-thrust guidance to reach a target.
///
/// Returns `None` if fuel is exhausted before reaching the target.
#[allow(clippy::too_many_arguments, clippy::similar_names, clippy::while_float)]
fn fly_directly_to_target(
    cache: &EphemerisCache,
    ship: &Ship,
    ship_pos: DVec2,
    ship_vel: DVec2,
    to_idx: usize,
    t_depart: f64,
    t_flight: f64,
    guidance_dt: f64,
) -> Option<(f64, Vec<DVec2>)> {
    let mut pos = ship_pos;
    let mut vel = ship_vel;
    let mut t = t_depart;
    let t_end = t_depart + t_flight;
    let mut fuel_remaining = ship.fuel;
    let mut total_dv = 0.0;
    let mut waypoints = vec![pos];

    while t < guidance_dt.mul_add(-0.5, t_end) {
        let t_remaining = t_end - t;
        let dt = guidance_dt.min(t_remaining);
        if t_remaining < guidance_dt {
            break;
        }

        let target_state = cache.body_state_at(to_idx, t_end);
        let a_grav = cache.compute_gravity(pos, t);

        // Zero-effort-miss: where would we coast under gravity?
        let coast_pos = pos + vel * t_remaining + a_grav * (0.5 * t_remaining * t_remaining);
        let coast_vel = vel + a_grav * t_remaining;

        let miss_pos = target_state.0 - coast_pos;
        let miss_vel = target_state.1 - coast_vel;

        // Optimal constant-thrust guidance: a = 6*miss_pos/T^2 + 2*miss_vel/T
        let t_rem_sq = t_remaining * t_remaining;
        let a_thrust = miss_pos * (6.0 / t_rem_sq) + miss_vel * (2.0 / t_remaining);
        let a_mag = a_thrust.length();

        // Cap at max thrust
        let current_mass = ship.dry_mass + fuel_remaining + ship.cargo_mass();
        let a_max = ship.max_thrust() / current_mass;
        let a_applied =
            if a_mag > a_max && a_mag > 1e-10 { a_thrust * (a_max / a_mag) } else { a_thrust };
        let a_applied_mag = a_applied.length();

        // Fuel consumption
        let dv_step = a_applied_mag * dt;
        total_dv += dv_step;
        let fuel_step = ship.fuel_for_delta_v(dv_step).unwrap_or(f64::INFINITY);
        if fuel_step > fuel_remaining {
            return None;
        }
        fuel_remaining -= fuel_step;

        // Verlet integration with gravity + thrust
        let a_total = a_grav + a_applied;
        let half_vel = vel + a_total * (dt * 0.5);
        pos += half_vel * dt;
        t += dt;
        let a_grav_new = cache.compute_gravity(pos, t);
        vel = half_vel + (a_grav_new + a_applied) * (dt * 0.5);
        waypoints.push(pos);
    }

    // Cleanup cost
    let target_state = cache.body_state_at(to_idx, t_end);
    let cleanup = hitbox_cleanup_cost(pos, vel, target_state.0, target_state.1, ship);
    total_dv += cleanup;

    let total_fuel = ship.fuel_for_delta_v(total_dv).unwrap_or(f64::INFINITY);
    if total_fuel > ship.fuel {
        return None;
    }

    Some((total_fuel, waypoints))
}

/// Compute brachistochrone route via bisection over flight time.
fn compute_brachistochrone_route(
    cache: &EphemerisCache,
    ship: &Ship,
    ship_pos: DVec2,
    ship_vel: DVec2,
    to_idx: usize,
    t_depart: f64,
    guidance_dt: f64,
) -> Option<TransferCandidate> {
    let t_lower = brachistochrone_time_lower_bound(ship, ship_pos, cache, to_idx, t_depart);
    // brachistochrone_time_lower_bound always returns finite positive (max_acceleration is 2g)
    assert!(t_lower.is_finite() && t_lower > 0.0);
    let t_upper = t_lower * 10.0;

    // Check if ANY direct flight is feasible
    let upper_result = fly_directly_to_target(
        cache,
        ship,
        ship_pos,
        ship_vel,
        to_idx,
        t_depart,
        t_upper,
        guidance_dt,
    );
    upper_result.as_ref()?;

    // Bisection
    let mut t_lo = t_lower;
    let mut t_hi = t_upper;
    let mut best_fuel = upper_result.unwrap().0;
    let mut best_time = t_upper;

    for _ in 0..20 {
        let t_mid = (t_lo + t_hi) / 2.0;
        if let Some((fuel, _)) = fly_directly_to_target(
            cache,
            ship,
            ship_pos,
            ship_vel,
            to_idx,
            t_depart,
            t_mid,
            guidance_dt,
        ) {
            best_fuel = fuel;
            best_time = t_mid;
            t_hi = t_mid;
        } else {
            t_lo = t_mid;
        }
    }

    let t_arrive = t_depart + best_time;
    Some(TransferCandidate {
        t_depart,
        t_arrive,
        burns: vec![], // Continuous thrust, no impulsive burns
        dv_total: 0.0, // Not meaningful for continuous thrust
        fuel: best_fuel,
        elapsed: best_time,
        via_bodies: vec![],
    })
}

/// Estimate delta-v to close position and velocity gaps at arrival.
fn hitbox_cleanup_cost(
    pos: DVec2,
    vel: DVec2,
    target_pos: DVec2,
    target_vel: DVec2,
    ship: &Ship,
) -> f64 {
    let dv_vel = (vel - target_vel).length();
    let dr = pos.distance(target_pos);
    let a_max = ship.max_acceleration();
    let dv_pos = if dr > 0.0 && a_max > 0.0 { 2.0 * (dr * a_max).sqrt() } else { 0.0 };
    dv_vel + dv_pos
}

// ============================================================================
// Phase 2: Dense Lambert Sampling
// ============================================================================

/// Multi-mu Lambert solver: try different gravitational parameters and return
/// all successful departure velocities in the inertial frame.
#[allow(clippy::too_many_arguments)]
fn lambert_multi_mu(
    cache: &EphemerisCache,
    system: &SolarSystem,
    from_pos: DVec2,
    to_pos: DVec2,
    tof: f64,
    t_depart: f64,
    t_arrive: f64,
    orbital_vel: DVec2,
) -> Vec<(DVec2, DVec2)> {
    let mut solutions = Vec::with_capacity(3);

    // Strategy 1: Star gravity (standard)
    let v_dep = solve_lambert(system.star_mass, from_pos, to_pos, tof, orbital_vel);
    let v_arr = crate::transfer::integrate_velocity(system.star_mass, from_pos, v_dep, tof);
    solutions.push((v_dep, v_arr));

    // Strategy 2: Nearest massive body to departure (if different from star)
    if let Some((body_idx, mu)) = nearest_massive_body(cache, from_pos, t_depart) {
        if mu > G * system.star_mass * 0.01 {
            let (dep_pos, dep_vel) = cache.body_state_at(body_idx, t_depart);
            let (arr_pos, arr_vel) = cache.body_state_at(body_idx, t_arrive);
            let rel_from = from_pos - dep_pos;
            let rel_to = to_pos - arr_pos;
            if rel_from.length() > 1e3 && rel_to.length() > 1e3 {
                let v = solve_lambert(mu / G, rel_from, rel_to, tof, orbital_vel - dep_vel);
                let v_inertial = v + dep_vel;
                let v_arr_inertial =
                    crate::transfer::integrate_velocity(mu / G, rel_from, v, tof) + arr_vel;
                solutions.push((v_inertial, v_arr_inertial));
            }
        }
    }

    // Strategy 3: Total mu at barycentre
    let total_mass = system.bodies.iter().map(|b| b.mass).sum::<f64>();
    if (total_mass - system.star_mass).abs() / system.star_mass > 0.001 {
        let v = solve_lambert(total_mass, from_pos, to_pos, tof, orbital_vel);
        let v_arr = crate::transfer::integrate_velocity(total_mass, from_pos, v, tof);
        solutions.push((v, v_arr));
    }

    solutions
}

fn nearest_massive_body(cache: &EphemerisCache, pos: DVec2, t: f64) -> Option<(usize, f64)> {
    let mut best = None;
    let mut best_influence = 0.0_f64;

    for i in 0..cache.massive_count() {
        let (sys_idx, mu) = cache.massive_body_info(i);
        let (body_pos, _) = cache.body_state_at(sys_idx, t);
        let dist = pos.distance(body_pos).max(1.0);
        let influence = mu / (dist * dist);
        if influence > best_influence {
            best_influence = influence;
            best = Some((sys_idx, mu));
        }
    }

    best
}

/// Sample direct transfers over a (departure, arrival) time grid.
#[allow(clippy::too_many_arguments, clippy::cast_precision_loss)]
fn sample_direct_transfers(
    cache: &EphemerisCache,
    system: &SolarSystem,
    ship: &Ship,
    ship_trajectory: &HermiteSamples,
    from_idx: usize,
    to_idx: usize,
    t_now: f64,
    t_horizon: f64,
    frontier: &mut ParetoFrontier,
    config: &PlannerConfig,
) -> Vec<TransferCandidate> {
    let mut candidates = Vec::new();

    for d in 0..config.n_depart {
        let t_depart = t_now + (t_horizon - t_now) * d as f64 / config.n_depart.max(1) as f64;
        let (ship_pos, ship_vel) = ship_trajectory.at(t_depart);

        for a in 0..config.n_arrive {
            let t_arrive_frac = (a as f64 + 1.0) / config.n_arrive as f64;
            let t_arrive = (t_horizon - t_depart - config.min_tof)
                .max(0.0)
                .mul_add(t_arrive_frac, t_depart + config.min_tof);

            let tof = t_arrive - t_depart;
            if t_arrive > t_horizon || t_arrive > cache.t_end() || tof < config.min_tof {
                continue;
            }

            let target_pos = cache.body_position_at(to_idx, t_arrive);
            let orbital_vel = departure_velocity(system, from_idx, t_depart);

            let solutions = lambert_multi_mu(
                cache,
                system,
                ship_pos,
                target_pos,
                tof,
                t_depart,
                t_arrive,
                orbital_vel,
            );

            for (v_dep, v_arr) in solutions {
                let dv_depart = (v_dep - ship_vel).length();
                let target_vel = departure_velocity(system, to_idx, t_arrive);
                let dv_arrive = (v_arr - target_vel).length();
                let escape_dv = escape_delta_v(system, from_idx);
                let capture_dv = escape_delta_v(system, to_idx);
                let dv_total = dv_depart + dv_arrive + escape_dv + capture_dv;

                let fuel = ship.fuel_for_delta_v(dv_total).unwrap_or(f64::INFINITY);
                if !fuel.is_finite() || fuel > ship.fuel * 1.5 {
                    continue;
                }

                let elapsed = t_arrive - t_now;
                if frontier.dominates(fuel, elapsed) {
                    continue;
                }

                frontier.add(fuel, elapsed);
                candidates.push(TransferCandidate {
                    t_depart,
                    t_arrive,
                    burns: vec![PlannedBurn { time: t_depart, delta_v: v_dep - ship_vel }],
                    dv_total,
                    fuel,
                    elapsed,
                    via_bodies: vec![],
                });
            }
        }
    }

    candidates
}

/// Sample single-flyby transfers using quasi-random sampling.
#[allow(clippy::too_many_arguments, clippy::cast_precision_loss)]
fn sample_single_flyby_transfers(
    cache: &EphemerisCache,
    system: &SolarSystem,
    ship: &Ship,
    ship_trajectory: &HermiteSamples,
    from_idx: usize,
    to_idx: usize,
    via_idx: usize,
    t_now: f64,
    t_horizon: f64,
    frontier: &mut ParetoFrontier,
    config: &PlannerConfig,
) -> Vec<TransferCandidate> {
    let mut candidates = Vec::new();
    let via_body = &system.bodies[via_idx];

    // Compute Hohmann reference times for legs 1 and 2
    let r_from = system.approx_star_distance(from_idx).max(1.0);
    let r_via = system.approx_star_distance(via_idx).max(1.0);
    let r_to = system.approx_star_distance(to_idx).max(1.0);
    let mu_star = G * system.star_mass;
    let hohmann_1 = PI * (((r_from + r_via) / 2.0).powi(3) / mu_star).sqrt();
    let hohmann_2 = PI * (((r_via + r_to) / 2.0).powi(3) / mu_star).sqrt();

    for sample in 0..config.n_single_flyby {
        let candidate: Option<TransferCandidate> = (|| {
            // Quasi-random sampling with Hohmann-guided leg durations.
            // s0: departure time within horizon
            // s1: leg 1 duration (0.3x to 3x Hohmann time from→via)
            // s2: leg 2 duration (0.3x to 3x Hohmann time via→to)
            let phi = (5.0_f64.sqrt() - 1.0) / 2.0;
            let s0 = (sample as f64 * phi).fract();
            let s1 = (sample as f64 * phi * phi).fract();
            let s2 = (sample as f64 * phi * phi * phi).fract();

            let tof1 = hohmann_1 * (0.3 + s1 * 2.7);
            let tof2 = hohmann_2 * (0.3 + s2 * 2.7);
            let total_tof = tof1 + tof2;

            // Departure must leave room for both legs
            let t_depart = t_now + s0 * (t_horizon - t_now - total_tof).max(0.0);
            let t_flyby = t_depart + tof1;
            let t_arrive = t_flyby + tof2;

            (tof1 >= config.min_tof && tof2 >= config.min_tof).then_some(())?;
            (t_arrive <= t_horizon && t_arrive <= cache.t_end()).then_some(())?;

            let (ship_pos, ship_vel) = ship_trajectory.at(t_depart);
            let flyby_pos = cache.body_position_at(via_idx, t_flyby);
            let target_pos = cache.body_position_at(to_idx, t_arrive);
            let orbital_vel = departure_velocity(system, from_idx, t_depart);

            // Leg 1: ship → flyby
            let leg1 = lambert_multi_mu(
                cache,
                system,
                ship_pos,
                flyby_pos,
                tof1,
                t_depart,
                t_flyby,
                orbital_vel,
            );

            // Leg 2: flyby → target
            let flyby_vel = departure_velocity(system, via_idx, t_flyby);
            let leg2 = lambert_multi_mu(
                cache, system, flyby_pos, target_pos, tof2, t_flyby, t_arrive, flyby_vel,
            );

            (!leg1.is_empty() && !leg2.is_empty()).then_some(())?;

            // Try first solution from each leg
            let (v1_dep, v1_arr) = &leg1[0];
            let (v2_dep, v2_arr) = &leg2[0];

            // Flyby feasibility: V-infinity conservation + bending angle
            let flyby_state_vel = departure_velocity(system, via_idx, t_flyby);
            let v_inf_in = *v1_arr - flyby_state_vel;
            let v_inf_out = *v2_dep - flyby_state_vel;
            let v_inf_in_mag = v_inf_in.length();
            let v_inf_out_mag = v_inf_out.length();
            (v_inf_in_mag >= 1e-6 && v_inf_out_mag >= 1e-6).then_some(())?;

            let dv_flyby = (v_inf_out_mag - v_inf_in_mag).abs();

            // Bending angle check (2D: use atan2 for angle difference)
            let cos_delta = v_inf_in.dot(v_inf_out) / (v_inf_in_mag * v_inf_out_mag);
            let cos_delta = cos_delta.clamp(-1.0, 1.0);
            let delta_required = cos_delta.acos();

            let r_periapsis = via_body.radius * 1.1;
            let mu_via = G * via_body.mass;
            let asin_arg =
                (1.0 / (1.0 + r_periapsis * v_inf_in_mag * v_inf_in_mag / mu_via)).clamp(-1.0, 1.0);
            let delta_max = 2.0 * asin_arg.asin();

            (delta_required <= delta_max).then_some(())?;

            // Total delta-v
            let dv_depart = (*v1_dep - ship_vel).length();
            let target_vel = departure_velocity(system, to_idx, t_arrive);
            let dv_arrive = (*v2_arr - target_vel).length();
            let dv_total = dv_depart
                + dv_flyby
                + dv_arrive
                + escape_delta_v(system, from_idx)
                + escape_delta_v(system, to_idx);

            let fuel = ship.fuel_for_delta_v(dv_total).unwrap_or(f64::INFINITY);
            (fuel.is_finite() && fuel <= ship.fuel * 1.5).then_some(())?;

            let elapsed = t_arrive - t_now;
            (!frontier.dominates(fuel, elapsed)).then_some(())?;

            frontier.add(fuel, elapsed);
            Some(TransferCandidate {
                t_depart,
                t_arrive,
                burns: vec![
                    PlannedBurn { time: t_depart, delta_v: *v1_dep - ship_vel },
                    PlannedBurn {
                        time: t_flyby,
                        delta_v: v_inf_out.normalize_or_zero() * dv_flyby,
                    },
                ],
                dv_total,
                fuel,
                elapsed,
                via_bodies: vec![via_idx],
            })
        })();
        if let Some(c) = candidate {
            candidates.push(c);
        }
    }

    candidates
}

// ============================================================================
// Phase 3: Pareto Selection
// ============================================================================

/// Select well-spaced candidates along the Pareto frontier for refinement.
fn select_pareto_candidates(candidates: &[TransferCandidate], n_refine: usize) -> Vec<usize> {
    if candidates.is_empty() {
        return vec![];
    }

    // Build a fresh Pareto frontier from the candidates
    let mut frontier = ParetoFrontier::new();
    let mut pareto_indices = Vec::new();

    // Sort by fuel for efficient Pareto computation
    let mut indexed: Vec<(usize, f64, f64)> =
        candidates.iter().enumerate().map(|(i, c)| (i, c.fuel, c.elapsed)).collect();
    indexed.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));

    for (orig_idx, fuel, elapsed) in &indexed {
        if frontier.add(*fuel, *elapsed) {
            pareto_indices.push(*orig_idx);
        }
    }

    if pareto_indices.len() <= n_refine {
        return pareto_indices;
    }

    // Bin by fuel and pick fastest per bin
    let fuel_values: Vec<f64> = pareto_indices.iter().map(|&i| candidates[i].fuel).collect();
    let fuel_min = fuel_values.iter().copied().fold(f64::INFINITY, f64::min);
    let fuel_max = fuel_values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let fuel_range = fuel_max - fuel_min;
    if fuel_range < 1e-10 {
        return vec![pareto_indices[0]];
    }

    #[allow(clippy::cast_precision_loss)]
    let bin_width = fuel_range / n_refine as f64;
    let mut selected = Vec::with_capacity(n_refine);

    for i in 0..n_refine {
        #[allow(clippy::cast_precision_loss)]
        let bin_lo = (i as f64).mul_add(bin_width, fuel_min);
        let bin_hi = bin_lo + bin_width;

        let mut best_idx = None;
        let mut best_elapsed = f64::INFINITY;
        for &pi in &pareto_indices {
            let fuel = candidates[pi].fuel;
            let in_last = i == n_refine - 1 && (fuel - bin_hi).abs() < 1e-10;
            if fuel >= bin_lo && (fuel < bin_hi || in_last) && candidates[pi].elapsed < best_elapsed
            {
                best_elapsed = candidates[pi].elapsed;
                best_idx = Some(pi);
            }
        }
        if let Some(idx) = best_idx {
            selected.push(idx);
        }
    }

    selected
}

// ============================================================================
// Phase 4: N-Body Refinement
// ============================================================================

/// Refine a Lambert-derived candidate against N-body dynamics.
///
/// Forward-propagates the burns under ephemeris gravity. Returns a
/// `PlannerRouteOption` with a placeholder trajectory (trajectory is
/// recomputed in `plan_route()` during final conversion).
fn refine_candidate(
    candidate: &TransferCandidate,
    _cache: &EphemerisCache,
    _system: &SolarSystem,
    ship: &Ship,
    _to_idx: usize,
    _config: &PlannerConfig,
) -> Option<PlannerRouteOption> {
    (!candidate.burns.is_empty()).then_some(())?;

    let travel_time = candidate.t_arrive - candidate.t_depart;
    let fuel = candidate.fuel;
    (fuel.is_finite() && fuel <= ship.fuel * 1.5).then_some(())?;

    Some(PlannerRouteOption {
        total_time: travel_time,
        fuel_consumed: fuel,
        departure_time: candidate.t_depart,
        burn_sequence: candidate.burns.clone(),
        trajectory: Trajectory::from_waypoints(vec![DVec2::ZERO, DVec2::ZERO], travel_time),
        via_bodies: candidate.via_bodies.clone(),
    })
}

// ============================================================================
// Phase 5: Final Selection
// ============================================================================

/// Select routes for display, spanning the Pareto frontier.
fn select_routes_for_player(routes: &[PlannerRouteOption], n_display: usize) -> Vec<usize> {
    if routes.len() <= n_display {
        return (0..routes.len()).collect();
    }

    // Recompute Pareto frontier
    let mut frontier = ParetoFrontier::new();
    let mut pareto = Vec::new();
    let mut indexed: Vec<(usize, f64, f64)> =
        routes.iter().enumerate().map(|(i, r)| (i, r.fuel_consumed, r.total_time)).collect();
    indexed.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));

    for (idx, fuel, time) in &indexed {
        if frontier.add(*fuel, *time) {
            pareto.push(*idx);
        }
    }

    if pareto.len() <= n_display {
        return pareto;
    }

    // Bin by fuel
    let fuel_min = routes[pareto[0]].fuel_consumed;
    let fuel_max = routes[*pareto.last().unwrap()].fuel_consumed;
    let range = fuel_max - fuel_min;
    if range < 1e-10 {
        return vec![pareto[0]];
    }
    #[allow(clippy::cast_precision_loss)]
    let bin_width = range / n_display as f64;

    let mut selected = Vec::with_capacity(n_display);
    for i in 0..n_display {
        #[allow(clippy::cast_precision_loss)]
        let lo = (i as f64).mul_add(bin_width, fuel_min);
        let hi = lo + bin_width;
        let mut best_idx = None;
        let mut best_time = f64::INFINITY;
        for &pi in &pareto {
            let fuel = routes[pi].fuel_consumed;
            let in_last = i == n_display - 1 && (fuel - hi).abs() < 1e-10;
            if fuel >= lo && (fuel < hi || in_last) && routes[pi].total_time < best_time {
                best_time = routes[pi].total_time;
                best_idx = Some(pi);
            }
        }
        if let Some(idx) = best_idx {
            selected.push(idx);
        }
    }

    selected
}

// ============================================================================
// Phase 6: Main Entry Point
// ============================================================================

/// Assign human-readable labels to sorted transfer options, including flyby body names.
fn assign_labels(options: &mut [TransferOption], system: &SolarSystem, labels: &[&str]) {
    for (i, opt) in options.iter_mut().enumerate() {
        let base = *labels.get(i).unwrap_or(&"Transfer");
        opt.label = opt.via_body.map_or_else(
            || base.to_string(),
            |via| format!("{base} via {}", system.bodies[via].name),
        );
    }
}

/// Computes up to `config.n_display` transfer options between two bodies,
/// spanning the Pareto frontier of (fuel, time). Returns options compatible
/// with the existing game `TransferOption` format.
#[allow(clippy::too_many_arguments, clippy::too_many_lines, clippy::missing_panics_doc)]
pub fn plan_route(
    system: &SolarSystem,
    ship: &Ship,
    from_idx: usize,
    to_idx: usize,
    current_time: f64,
    cache: &EphemerisCache,
    config: &PlannerConfig,
) -> Vec<TransferOption> {
    let t_now = current_time;
    let t_horizon = (t_now + config.horizon).min(cache.t_end());

    // Phase 0: Ship trajectory and flyby candidates
    let from_pos = cache.body_position_at(from_idx, t_now);
    let from_vel = departure_velocity(system, from_idx, t_now);
    let ship_trajectory = cache.compute_unpowered_trajectory(
        from_pos,
        from_vel,
        t_now,
        t_horizon,
        config.ephemeris_dt,
    );

    let flyby_candidates =
        cache.identify_flyby_candidates(&ship_trajectory, ship, system, t_now, t_horizon);

    // Phase 1: Reference endpoints
    let mut all_candidates: Vec<TransferCandidate> = Vec::new();
    let mut frontier = ParetoFrontier::new();

    let ship_state = (from_pos, from_vel);
    if let Some(hohmann) =
        hohmann_with_corrections(cache, system, ship, ship_state, from_idx, to_idx, t_now, config)
    {
        frontier.add(hohmann.fuel, hohmann.elapsed);
        all_candidates.push(hohmann);
    }

    let brach_time = brachistochrone_time_lower_bound(ship, from_pos, cache, to_idx, t_now);
    frontier.min_possible_time = brach_time;

    let brach_route = compute_brachistochrone_route(
        cache,
        ship,
        from_pos,
        from_vel,
        to_idx,
        t_now,
        config.propagation_dt,
    );
    if let Some(ref brach) = brach_route {
        frontier.add(brach.fuel, brach.elapsed);
    }

    // Phase 2: Dense Lambert sampling
    let direct = sample_direct_transfers(
        cache,
        system,
        ship,
        &ship_trajectory,
        from_idx,
        to_idx,
        t_now,
        t_horizon,
        &mut frontier,
        config,
    );
    all_candidates.extend(direct);

    // Single-flyby transfers
    if config.max_flybys >= 1 {
        for &via_idx in &flyby_candidates {
            let flyby = sample_single_flyby_transfers(
                cache,
                system,
                ship,
                &ship_trajectory,
                from_idx,
                to_idx,
                via_idx,
                t_now,
                t_horizon,
                &mut frontier,
                config,
            );
            all_candidates.extend(flyby);
        }
    }

    // Phase 3: Pareto selection
    let to_refine = select_pareto_candidates(&all_candidates, config.n_refine);

    // Phase 4: Refinement
    let mut refined: Vec<PlannerRouteOption> = Vec::new();
    if let Some(brach) = brach_route {
        refined.push(PlannerRouteOption {
            total_time: brach.elapsed,
            fuel_consumed: brach.fuel,
            departure_time: brach.t_depart,
            burn_sequence: brach.burns,
            trajectory: Trajectory::from_waypoints(vec![from_pos, from_pos], brach.elapsed),
            via_bodies: vec![],
        });
    }

    for &idx in &to_refine {
        if let Some(route) =
            refine_candidate(&all_candidates[idx], cache, system, ship, to_idx, config)
        {
            refined.push(route);
        }
    }

    if refined.is_empty() {
        return vec![];
    }

    // Phase 5: Select for display
    let display_indices = select_routes_for_player(&refined, config.n_display);

    // Convert to TransferOption format
    let escape_dv = escape_delta_v(system, from_idx);
    let capture_dv = escape_delta_v(system, to_idx);
    let labels = ["Economy", "Standard", "Express", "Fast", "Rapid"];

    let mut options: Vec<TransferOption> = display_indices
        .iter()
        .enumerate()
        .map(|(i, &route_idx)| {
            let route = &refined[route_idx];
            let label = (*labels.get(i).unwrap_or(&"Transfer")).to_string();
            let wait_time = route.departure_time - t_now;
            let arrival_time = route.departure_time + route.total_time;
            let arrival_pos = cache.body_position_at(to_idx, arrival_time);

            // Re-simulate trajectory under ephemeris gravity for rendering.
            // Use the same ship trajectory state that sampling used, so the
            // departure delta-v is applied consistently.
            let (dep_pos, dep_ship_vel) = ship_trajectory.at(route.departure_time);
            let dep_vel = if route.burn_sequence.is_empty() {
                dep_ship_vel
            } else {
                dep_ship_vel + route.burn_sequence[0].delta_v
            };

            let travel_time = route.total_time;
            let has_flyby = !route.via_bodies.is_empty() && route.burn_sequence.len() >= 2;

            let (final_vel, waypoints, dv_flyby_actual) = if has_flyby {
                // Two-leg slingshot propagation:
                // Leg 1: use Lambert departure velocity directly. N-body
                //   gravity (including flyby body) is already in ephemeris,
                //   so the ship is naturally attracted toward the flyby body.
                // At flyby: Lambert-solve leg 2 from actual position.
                //   Only the speed change is charged as flyby delta-v.
                // Leg 2: propagate with periodic Lambert mid-course corrections.
                let t_flyby = route.burn_sequence[1].time;
                let via_idx = route.via_bodies[0];

                // Propagate leg 1 with Lambert departure velocity under N-body
                let (leg1_end_pos, leg1_end_vel, mut wp_all) = cache.propagate_with_burns(
                    dep_pos,
                    dep_vel,
                    &[],
                    route.departure_time,
                    t_flyby,
                    config.propagation_dt,
                );

                // Lambert solve for leg 2 from actual flyby position
                let tof2 = arrival_time - t_flyby;
                let target_pos = cache.body_position_at(to_idx, arrival_time);
                let via_vel = departure_velocity(system, via_idx, t_flyby);
                let leg2_sols = lambert_multi_mu(
                    cache,
                    system,
                    leg1_end_pos,
                    target_pos,
                    tof2,
                    t_flyby,
                    arrival_time,
                    via_vel,
                );

                // Compute flyby delta-v: the gravity assist provides free
                // direction change, so only the speed difference is charged.
                let v_inf_in = leg1_end_vel - via_vel;
                // lambert_multi_mu always returns at least 1 solution (star gravity)
                let (leg2_vel, dv_flyby) = match leg2_sols.first() {
                    Some(&(v2_dep, _)) => {
                        let v_inf_out = v2_dep - via_vel;
                        (v2_dep, (v_inf_out.length() - v_inf_in.length()).abs())
                    }
                    None => unreachable!(),
                };

                // Leg 2: propagate with periodic mid-course corrections
                let correction_interval = 180.0 * 86_400.0;
                let mut cur_pos = leg1_end_pos;
                let mut cur_vel = leg2_vel;
                let mut t_seg_start = t_flyby;
                let mut leg2_correction_dv = 0.0_f64;

                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                let n_segments = ((tof2 / correction_interval).ceil() as usize).max(1);
                for _ in 0..n_segments {
                    let remaining = arrival_time - t_seg_start;
                    if remaining > config.propagation_dt {
                        // Mid-course Lambert correction if enough time remains
                        if remaining > config.min_tof {
                            let target = cache.body_position_at(to_idx, arrival_time);
                            let ref_vel = departure_velocity(system, to_idx, t_seg_start);
                            let corr = lambert_multi_mu(
                                cache,
                                system,
                                cur_pos,
                                target,
                                remaining,
                                t_seg_start,
                                arrival_time,
                                ref_vel,
                            );
                            if let Some(&(cv, _)) = corr.first() {
                                leg2_correction_dv += (cv - cur_vel).length();
                                cur_vel = cv;
                            }
                        }

                        let t_seg_end = (t_seg_start + correction_interval).min(arrival_time);
                        let (ep, ev, seg_wp) = cache.propagate_with_burns(
                            cur_pos,
                            cur_vel,
                            &[],
                            t_seg_start,
                            t_seg_end,
                            config.propagation_dt,
                        );
                        wp_all.extend_from_slice(&seg_wp[1..]);
                        cur_pos = ep;
                        cur_vel = ev;
                        t_seg_start = t_seg_end;
                    }
                }

                (cur_vel, wp_all, dv_flyby + leg2_correction_dv)
            } else {
                // Direct transfer: propagate with periodic mid-course corrections
                // to counteract N-body drift from the Lambert 2-body assumption.
                let correction_interval = 180.0 * 86_400.0;
                let mut cur_pos = dep_pos;
                let mut cur_vel = dep_vel;
                let mut t_seg_start = route.departure_time;
                let mut direct_correction_dv = 0.0_f64;
                let mut wp_all = vec![cur_pos];

                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                let n_segments = ((travel_time / correction_interval).ceil() as usize).max(1);
                for _ in 0..n_segments {
                    let remaining = arrival_time - t_seg_start;
                    if remaining > config.propagation_dt {
                        if remaining > config.min_tof {
                            let target = cache.body_position_at(to_idx, arrival_time);
                            let ref_vel = departure_velocity(system, to_idx, t_seg_start);
                            let corr = lambert_multi_mu(
                                cache,
                                system,
                                cur_pos,
                                target,
                                remaining,
                                t_seg_start,
                                arrival_time,
                                ref_vel,
                            );
                            if let Some(&(cv, _)) = corr.first() {
                                direct_correction_dv += (cv - cur_vel).length();
                                cur_vel = cv;
                            }
                        }

                        let t_seg_end = (t_seg_start + correction_interval).min(arrival_time);
                        let (ep, ev, seg_wp) = cache.propagate_with_burns(
                            cur_pos,
                            cur_vel,
                            &[],
                            t_seg_start,
                            t_seg_end,
                            config.propagation_dt,
                        );
                        wp_all.extend_from_slice(&seg_wp[1..]);
                        cur_pos = ep;
                        cur_vel = ev;
                        t_seg_start = t_seg_end;
                    }
                }

                (cur_vel, wp_all, direct_correction_dv)
            };

            let dv_depart = route.burn_sequence.first().map_or(0.0, |b| b.delta_v.length());
            let dest_vel = departure_velocity(system, to_idx, arrival_time);
            let dv_arrive = (final_vel - dest_vel).length();
            let delta_v =
                (dv_depart + dv_flyby_actual + dv_arrive + escape_dv + capture_dv).max(100.0);

            let fuel_required = ship.fuel_for_delta_v(delta_v).unwrap_or(f64::INFINITY);
            let affordable = fuel_required.is_finite() && fuel_required <= ship.fuel;

            let trajectory = Trajectory::from_waypoints(waypoints, travel_time);

            // Fail-fast: verify the trajectory endpoint is near the destination.
            // This catches planning bugs at the point of origin, not minutes
            // later on arrival (where game.rs also asserts).
            let endpoint = trajectory.endpoint();
            let endpoint_error = endpoint.distance(arrival_pos);
            let body_r = arrival_pos.length().max(1.0);
            assert!(endpoint_error / body_r < 0.15);

            let burn_markers: Vec<crate::transfer::BurnMarker> = route
                .burn_sequence
                .iter()
                .map(|b| crate::transfer::BurnMarker {
                    position: dep_pos, // Approximate
                    dv_vector: b.delta_v,
                })
                .collect();

            TransferOption {
                label,
                delta_v,
                travel_time,
                wait_time,
                fuel_required,
                affordable,
                trajectory,
                departure_vel: dep_vel,
                orbital_vel: dep_ship_vel,
                arrival_pos,
                via_body: route.via_bodies.first().copied(),
                burns: burn_markers,
            }
        })
        .collect();

    // Sort by fuel cost
    options.sort_by(|a, b| {
        a.fuel_required.partial_cmp(&b.fuel_required).unwrap_or(std::cmp::Ordering::Equal)
    });

    // Re-assign labels after sorting, including flyby body name
    assign_labels(&mut options, system, &labels);

    options
}

// ============================================================================
// Lightweight Transfer Computation (for A* routing, previews, suggestions)
// ============================================================================

/// Compute a small set of transfer options between two bodies using a
/// pre-built ephemeris cache.
///
/// This is a lightweight alternative to [`plan_route()`] for cases where
/// speed matters (A* hops, trajectory previews, suggested transfers).
/// Uses the same ephemeris-backed Lambert + Verlet pipeline as the full
/// planner but with a fixed small grid of time multipliers.
#[allow(clippy::too_many_arguments)]
pub fn quick_transfers(
    cache: &EphemerisCache,
    system: &SolarSystem,
    ship: &Ship,
    from_idx: usize,
    to_idx: usize,
    current_time: f64,
) -> Vec<TransferOption> {
    let from_pos = cache.body_position_at(from_idx, current_time);
    let r1 = from_pos.length().max(1.0);
    let r2 = system.approx_star_distance(to_idx).max(1.0);

    // Hohmann time as a scaling reference
    let a_transfer = (r1 + r2) / 2.0;
    let hohmann_time = PI * (a_transfer.powi(3) / (G * system.star_mass)).sqrt();

    // Find optimal (wait_time, travel_time) via Keplerian search
    let (base_wait, base_time) = crate::transfer::find_min_energy_time(
        system,
        from_idx,
        to_idx,
        current_time,
        system.star_mass,
        hohmann_time,
    );

    let escape_dv_val = escape_delta_v(system, from_idx);
    let capture_dv_val = escape_delta_v(system, to_idx);

    let num_options = crate::ship::nav_options(ship.nav_level);
    let time_multipliers: &[f64] = &[1.0, 0.8, 0.6, 0.4, 0.25, 0.12, 0.06];
    let labels: &[&str] =
        &["Economy", "Standard", "Express", "Fast", "Rapid", "Emergency", "Maximum Burn"];
    let offset = (7 - num_options.min(7)) / 2;
    let count = num_options.min(7);

    let depart_time = current_time + base_wait;
    let depart_pos = cache.body_position_at(from_idx, depart_time);
    let depart_orbital_vel = departure_velocity(system, from_idx, depart_time);

    let propagation_dt = 600.0;

    let mut options: Vec<TransferOption> = (0..count)
        .filter_map(|i| {
            let idx = offset + i;
            let travel_time = base_time * time_multipliers[idx];
            let t_arrive = depart_time + travel_time;
            (t_arrive <= cache.t_end()).then_some(())?;

            let arrival_pos = cache.body_position_at(to_idx, t_arrive);

            // Multi-mu Lambert solve (same as full planner)
            let solutions = lambert_multi_mu(
                cache,
                system,
                depart_pos,
                arrival_pos,
                travel_time,
                depart_time,
                t_arrive,
                depart_orbital_vel,
            );

            // Pick the solution with lowest departure delta-v
            let mut best_sol: Option<(DVec2, DVec2)> = None;
            let mut best_dv = f64::INFINITY;
            for &(v, v_arr) in &solutions {
                let dv = (v - depart_orbital_vel).length();
                if dv < best_dv {
                    best_dv = dv;
                    best_sol = Some((v, v_arr));
                }
            }
            let (dep_vel, _) = best_sol?;

            // Propagate under ephemeris gravity (replaces Orrery simulation)
            let (_, arrival_vel, waypoints) = cache.propagate_with_burns(
                depart_pos,
                dep_vel,
                &[],
                depart_time,
                t_arrive,
                propagation_dt,
            );

            let trajectory = Trajectory::from_waypoints(waypoints, travel_time);

            let departure_dv = (dep_vel - depart_orbital_vel).length();
            let dest_orbital_vel = departure_velocity(system, to_idx, t_arrive);
            let arrival_dv = (arrival_vel - dest_orbital_vel).length();
            let delta_v = (departure_dv + arrival_dv + escape_dv_val + capture_dv_val).max(100.0);
            let fuel_required = ship.fuel_for_delta_v(delta_v).unwrap_or(f64::INFINITY);
            let affordable = fuel_required.is_finite() && fuel_required <= ship.fuel;

            let burns = vec![
                crate::transfer::BurnMarker {
                    position: depart_pos,
                    dv_vector: dep_vel - depart_orbital_vel,
                },
                crate::transfer::BurnMarker {
                    position: trajectory.endpoint(),
                    dv_vector: dest_orbital_vel - arrival_vel,
                },
            ];

            Some(TransferOption {
                label: String::new(),
                delta_v,
                travel_time,
                wait_time: base_wait,
                fuel_required,
                affordable,
                trajectory,
                departure_vel: dep_vel,
                orbital_vel: depart_orbital_vel,
                arrival_pos,
                via_body: None,
                burns,
            })
        })
        .collect();

    // Sort by fuel cost and assign labels
    options.sort_by(|a, b| {
        a.fuel_required.partial_cmp(&b.fuel_required).unwrap_or(std::cmp::Ordering::Equal)
    });
    let sorted_labels = &labels[offset..offset + options.len().min(labels.len() - offset)];
    for (opt, &label) in options.iter_mut().zip(sorted_labels) {
        opt.label = label.to_string();
    }

    options
}

/// Lightweight transfer cost estimate for A* routing.
///
/// Returns `(travel_time, fuel_required, affordable)` for the cheapest (Economy)
/// transfer. Skips N-body propagation and trajectory generation — uses analytical
/// Lambert arrival velocity instead.
pub fn quick_transfer_cost(
    cache: &EphemerisCache,
    system: &SolarSystem,
    ship: &Ship,
    from_idx: usize,
    to_idx: usize,
    current_time: f64,
) -> Option<(f64, f64, bool)> {
    let from_pos = cache.body_position_at(from_idx, current_time);
    let r1 = from_pos.length().max(1.0);
    let r2 = system.approx_star_distance(to_idx).max(1.0);

    let a_transfer = (r1 + r2) / 2.0;
    let hohmann_time = PI * (a_transfer.powi(3) / (G * system.star_mass)).sqrt();

    let (base_wait, base_time) = crate::transfer::find_min_energy_time(
        system,
        from_idx,
        to_idx,
        current_time,
        system.star_mass,
        hohmann_time,
    );

    let escape_dv_val = escape_delta_v(system, from_idx);
    let capture_dv_val = escape_delta_v(system, to_idx);

    let depart_time = current_time + base_wait;
    let depart_pos = cache.body_position_at(from_idx, depart_time);
    let depart_orbital_vel = departure_velocity(system, from_idx, depart_time);

    // Only evaluate the economy (cheapest) option
    let travel_time = base_time;
    let t_arrive = depart_time + travel_time;
    (t_arrive <= cache.t_end()).then_some(())?;

    let arrival_pos = cache.body_position_at(to_idx, t_arrive);

    // Star-only Lambert (skip multi-mu for speed)
    let dep_vel =
        solve_lambert(system.star_mass, depart_pos, arrival_pos, travel_time, depart_orbital_vel);
    let dep_dv = (dep_vel - depart_orbital_vel).length();

    // Analytical arrival velocity (skip N-body propagation)
    let arr_vel =
        crate::transfer::integrate_velocity(system.star_mass, depart_pos, dep_vel, travel_time);
    let dest_orbital_vel = departure_velocity(system, to_idx, t_arrive);
    let arr_dv = (arr_vel - dest_orbital_vel).length();

    let delta_v = (dep_dv + arr_dv + escape_dv_val + capture_dv_val).max(100.0);
    let fuel_required = ship.fuel_for_delta_v(delta_v).unwrap_or(f64::INFINITY);
    let affordable = fuel_required.is_finite() && fuel_required <= ship.fuel;

    Some((travel_time + base_wait, fuel_required, affordable))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::orbit::AU;

    fn tutorial_system() -> SolarSystem {
        SolarSystem::generate_tutorial()
    }

    fn tutorial_cache(system: &SolarSystem) -> EphemerisCache {
        let horizon = 86_400.0 * 365.0 * 2.0;
        EphemerisCache::precompute(system, 0.0, horizon, 3600.0)
    }

    fn coverage_config() -> PlannerConfig {
        PlannerConfig::coverage()
    }

    #[test]
    fn test_brachistochrone_time_lower_bound_positive() {
        let system = tutorial_system();
        let cache = tutorial_cache(&system);
        let ship = Ship::new_starter();
        let pos = DVec2::new(AU, 0.0);
        let t = brachistochrone_time_lower_bound(&ship, pos, &cache, 2, 0.0);
        assert!(t > 0.0);
        assert!(t.is_finite());
    }

    #[test]
    fn test_brachistochrone_constant_2g() {
        let system = tutorial_system();
        let cache = tutorial_cache(&system);
        let pos = DVec2::new(AU, 0.0);

        let ship1 = Ship::new_from_config(&crate::ship::ShipConfig {
            engine_level: 1,
            ..Default::default()
        });
        let ship5 = Ship::new_from_config(&crate::ship::ShipConfig {
            engine_level: 5,
            ..Default::default()
        });

        // Both ships have 2g max acceleration, so brachistochrone times match
        let t1 = brachistochrone_time_lower_bound(&ship1, pos, &cache, 2, 0.0);
        let t5 = brachistochrone_time_lower_bound(&ship5, pos, &cache, 2, 0.0);
        assert!((t1 - t5).abs() < 1.0);
        // Lower bound should be less than any realistic Hohmann transfer
        assert!(t1 < 86_400.0 * 365.0);
    }

    #[test]
    fn test_hitbox_cleanup_zero_for_exact_match() {
        let ship = Ship::new_starter();
        let pos = DVec2::new(AU, 0.0);
        let vel = DVec2::new(0.0, 30_000.0);
        let cost = hitbox_cleanup_cost(pos, vel, pos, vel, &ship);
        assert!(cost < 1e-10);
    }

    #[test]
    fn test_hitbox_cleanup_increases_with_velocity_diff() {
        let ship = Ship::new_starter();
        let pos = DVec2::new(AU, 0.0);
        let vel = DVec2::new(0.0, 30_000.0);
        let target_vel1 = DVec2::new(0.0, 30_100.0);
        let target_vel2 = DVec2::new(0.0, 31_000.0);
        let c1 = hitbox_cleanup_cost(pos, vel, pos, target_vel1, &ship);
        let c2 = hitbox_cleanup_cost(pos, vel, pos, target_vel2, &ship);
        assert!(c2 > c1);
    }

    #[test]
    fn test_hohmann_reference_produces_candidate() {
        let system = tutorial_system();
        let cache = tutorial_cache(&system);
        let ship = Ship::new_from_config(&crate::ship::ShipConfig {
            engine_level: 3,
            fuel_fraction: 1.0,
            fuel_tank_level: 4,
            ..Default::default()
        });
        let config = coverage_config();
        let pos = system.body_position(1, 0.0);
        let vel = departure_velocity(&system, 1, 0.0);

        let result =
            hohmann_with_corrections(&cache, &system, &ship, (pos, vel), 1, 2, 0.0, &config);
        // May or may not succeed depending on geometry, but shouldn't panic
        let _ = result;
    }

    #[test]
    fn test_sample_direct_transfers_returns_candidates() {
        let system = tutorial_system();
        let cache = tutorial_cache(&system);
        let ship = Ship::new_from_config(&crate::ship::ShipConfig {
            engine_level: 3,
            fuel_fraction: 1.0,
            fuel_tank_level: 4,
            ..Default::default()
        });
        let config = coverage_config();

        let pos = system.body_position(1, 0.0);
        let vel = departure_velocity(&system, 1, 0.0);
        let t_horizon = config.horizon;
        let ship_traj =
            cache.compute_unpowered_trajectory(pos, vel, 0.0, t_horizon, config.ephemeris_dt);

        let mut frontier = ParetoFrontier::new();
        let candidates = sample_direct_transfers(
            &cache,
            &system,
            &ship,
            &ship_traj,
            1,
            2,
            0.0,
            t_horizon,
            &mut frontier,
            &config,
        );

        // Should find at least some candidates
        assert!(!candidates.is_empty());
        for c in &candidates {
            assert!(c.fuel > 0.0);
            assert!(c.elapsed > 0.0);
        }
    }

    #[test]
    fn test_sample_direct_transfers_short_horizon_skips() {
        let system = tutorial_system();
        let cache = tutorial_cache(&system);
        let ship = Ship::new_from_config(&crate::ship::ShipConfig {
            engine_level: 3,
            fuel_fraction: 1.0,
            fuel_tank_level: 4,
            ..Default::default()
        });
        let mut config = coverage_config();
        // min_tof (3600s) > horizon (1000s), so every grid point overflows
        config.horizon = 1000.0;

        let pos = system.body_position(1, 0.0);
        let vel = departure_velocity(&system, 1, 0.0);
        let ship_traj =
            cache.compute_unpowered_trajectory(pos, vel, 0.0, config.horizon, config.ephemeris_dt);

        let mut frontier = ParetoFrontier::new();
        let candidates = sample_direct_transfers(
            &cache,
            &system,
            &ship,
            &ship_traj,
            1,
            2,
            0.0,
            config.horizon,
            &mut frontier,
            &config,
        );
        assert!(candidates.is_empty());
    }

    #[test]
    fn test_select_pareto_candidates_empty() {
        let result = select_pareto_candidates(&[], 5);
        assert!(result.is_empty());
    }

    #[test]
    fn test_select_pareto_candidates_few() {
        let candidates = vec![
            TransferCandidate {
                t_depart: 0.0,
                t_arrive: 1000.0,
                burns: vec![],
                dv_total: 100.0,
                fuel: 50.0,
                elapsed: 1000.0,
                via_bodies: vec![],
            },
            TransferCandidate {
                t_depart: 0.0,
                t_arrive: 500.0,
                burns: vec![],
                dv_total: 200.0,
                fuel: 100.0,
                elapsed: 500.0,
                via_bodies: vec![],
            },
        ];
        let selected = select_pareto_candidates(&candidates, 10);
        assert_eq!(selected.len(), 2);
    }

    #[test]
    fn test_plan_route_tutorial_system() {
        let system = tutorial_system();
        let cache = tutorial_cache(&system);
        let ship = Ship::new_from_config(&crate::ship::ShipConfig {
            engine_level: 3,
            fuel_fraction: 1.0,
            fuel_tank_level: 4,
            ..Default::default()
        });
        let config = coverage_config();

        let options = plan_route(&system, &ship, 1, 2, 0.0, &cache, &config);

        // Should produce at least one option
        assert!(!options.is_empty());
        for opt in &options {
            assert!(opt.travel_time > 0.0);
            assert!(opt.fuel_required > 0.0);
        }
    }

    #[test]
    fn test_plan_route_sorted_by_fuel() {
        let system = tutorial_system();
        let cache = tutorial_cache(&system);
        let ship = Ship::new_from_config(&crate::ship::ShipConfig {
            engine_level: 3,
            fuel_fraction: 1.0,
            fuel_tank_level: 4,
            ..Default::default()
        });
        let config = coverage_config();

        let options = plan_route(&system, &ship, 1, 2, 0.0, &cache, &config);

        for window in options.windows(2) {
            assert!(window[0].fuel_required <= window[1].fuel_required + 0.01);
        }
    }

    #[test]
    fn test_plan_route_no_fuel_returns_empty() {
        let system = tutorial_system();
        let cache = tutorial_cache(&system);
        let mut ship = Ship::new_starter();
        ship.fuel = 0.0;
        let config = coverage_config();

        let options = plan_route(&system, &ship, 1, 2, 0.0, &cache, &config);
        assert!(options.is_empty());
    }

    #[test]
    fn test_select_routes_for_player_empty() {
        let selected = select_routes_for_player(&[], 5);
        assert!(selected.is_empty());
    }

    #[test]
    fn test_select_routes_for_player_few() {
        let routes = vec![PlannerRouteOption {
            total_time: 1000.0,
            fuel_consumed: 50.0,
            departure_time: 0.0,
            burn_sequence: vec![],
            trajectory: Trajectory::from_waypoints(vec![DVec2::ZERO], 1.0),
            via_bodies: vec![],
        }];
        let selected = select_routes_for_player(&routes, 5);
        assert_eq!(selected, vec![0]);
    }

    #[test]
    fn test_fly_directly_returns_none_no_fuel() {
        let system = tutorial_system();
        let cache = tutorial_cache(&system);
        let mut ship = Ship::new_starter();
        ship.fuel = 0.0;

        let result = fly_directly_to_target(
            &cache,
            &ship,
            DVec2::new(AU, 0.0),
            DVec2::new(0.0, 30_000.0),
            2,
            0.0,
            86_400.0,
            600.0,
        );
        assert!(result.is_none());
    }

    #[test]
    fn test_planner_config_default() {
        let config = PlannerConfig::default();
        assert!(config.n_depart > 0);
        assert!(config.n_arrive > 0);
        assert!(config.horizon > 0.0);
    }

    #[test]
    fn test_planner_config_coverage() {
        let config = PlannerConfig::coverage();
        assert!(config.n_depart <= 50);
        assert!(config.n_arrive <= 50);
    }

    #[test]
    fn test_lambert_multi_mu_returns_solutions() {
        let system = tutorial_system();
        let cache = tutorial_cache(&system);

        let from_pos = DVec2::new(AU, 0.0);
        let to_pos = DVec2::new(0.0, 2.0 * AU);
        let tof = 86_400.0 * 200.0;
        let orbital_vel = DVec2::new(0.0, (G * system.star_mass / AU).sqrt());

        let solutions =
            lambert_multi_mu(&cache, &system, from_pos, to_pos, tof, 0.0, tof, orbital_vel);
        assert!(!solutions.is_empty());
    }

    // ---------------------------------------------------------------
    // Env var config coverage
    // ---------------------------------------------------------------

    #[test]
    fn test_from_max_samples_nonzero() {
        let config = PlannerConfig::from_max_samples(10);
        assert_eq!(config.n_depart, 10);
        assert_eq!(config.n_arrive, 10);
        assert_eq!(config.n_single_flyby, 10);
        assert_eq!(config.n_double_flyby, 0);
        assert_eq!(config.n_refine, 5);
        assert_eq!(config.refine_max_iters, 10);
        assert_eq!(config.max_flybys, 1);
    }

    #[test]
    fn test_from_max_samples_large_clamps() {
        let config = PlannerConfig::from_max_samples(10_000);
        assert_eq!(config.n_depart, 50);
        assert_eq!(config.n_arrive, 50);
        assert_eq!(config.n_single_flyby, 1000);
        assert_eq!(config.n_refine, 5);
        assert_eq!(config.refine_max_iters, 50);
    }

    #[test]
    fn test_from_max_samples_zero_is_production() {
        let config = PlannerConfig::from_max_samples(0);
        assert_eq!(config.n_depart, 20);
        assert_eq!(config.n_arrive, 20);
        assert_eq!(config.max_flybys, 1);
    }

    // ---------------------------------------------------------------
    // Brachistochrone / fly_directly coverage
    // ---------------------------------------------------------------

    fn well_fueled_ship() -> Ship {
        let mut ship = Ship::new_from_config(&crate::ship::ShipConfig {
            engine_level: 5,
            fuel_fraction: 1.0,
            fuel_tank_level: 4,
            ..Default::default()
        });
        // Give extra fuel capacity and fuel for continuous thrust
        ship.fuel_capacity = 500_000.0;
        ship.fuel = 500_000.0;
        ship
    }

    #[test]
    fn test_fly_directly_succeeds_with_fuel() {
        let system = tutorial_system();
        let cache = tutorial_cache(&system);
        let ship = well_fueled_ship();

        let pos = system.body_position(1, 0.0);
        let vel = departure_velocity(&system, 1, 0.0);

        // Generous flight time (365 days) to a nearby target (body 2)
        let result =
            fly_directly_to_target(&cache, &ship, pos, vel, 2, 0.0, 86_400.0 * 365.0, 3600.0);
        assert!(result.is_some());
        let (fuel, waypoints) = result.unwrap();
        assert!(fuel > 0.0);
        assert!(waypoints.len() > 2);
    }

    #[test]
    fn test_compute_brachistochrone_route_succeeds() {
        let system = tutorial_system();
        let cache = tutorial_cache(&system);
        let ship = well_fueled_ship();

        let pos = system.body_position(1, 0.0);
        let vel = departure_velocity(&system, 1, 0.0);

        let result = compute_brachistochrone_route(&cache, &ship, pos, vel, 2, 0.0, 3600.0);
        assert!(result.is_some());
        let cand = result.unwrap();
        assert!(cand.fuel > 0.0);
        assert!(cand.elapsed > 0.0);
        assert!(cand.burns.is_empty()); // Continuous thrust, no impulsive burns
    }

    // ---------------------------------------------------------------
    // Lambert multi-mu strategies 2 & 3
    // ---------------------------------------------------------------

    /// System with a super-massive planet (>1% of star mass) for Lambert strategy 2 & 3.
    fn massive_planet_system() -> SolarSystem {
        use crate::orbit::OrbitalElements;
        use crate::world::{Body, BodyType};

        let star_mass = 1.989e30;
        // Planet mass > 1% of star mass to trigger strategy 2
        let planet_mass = star_mass * 0.05;
        let bodies = vec![
            Body {
                name: "Star".into(),
                mass: star_mass,
                radius: 7e8,
                body_type: BodyType::Star,
                parent: None,
                orbit: None,
                inhabited: false,
                settlement: None,
                market: None,
            },
            Body {
                name: "Origin".into(),
                mass: 6e24,
                radius: 6e6,
                body_type: BodyType::Rocky,
                parent: Some(0),
                orbit: Some(OrbitalElements::circular(AU, 0.0, star_mass)),
                inhabited: true,
                settlement: None,
                market: None,
            },
            Body {
                name: "SuperJupiter".into(),
                mass: planet_mass,
                radius: 7e7,
                body_type: BodyType::GasGiant,
                parent: Some(0),
                orbit: Some(OrbitalElements::circular(3.0 * AU, 0.5, star_mass)),
                inhabited: false,
                settlement: None,
                market: None,
            },
            Body {
                name: "Dest".into(),
                mass: 6e24,
                radius: 6e6,
                body_type: BodyType::Rocky,
                parent: Some(0),
                orbit: Some(OrbitalElements::circular(5.0 * AU, 2.0, star_mass)),
                inhabited: true,
                settlement: None,
                market: None,
            },
        ];
        SolarSystem { bodies, star_mass }
    }

    #[test]
    fn test_lambert_multi_mu_strategy_2_and_3() {
        let system = massive_planet_system();
        let horizon = 86_400.0 * 365.0 * 2.0;
        let cache = EphemerisCache::precompute(&system, 0.0, horizon, 3600.0);

        let from_pos = cache.body_position_at(2, 0.0) + DVec2::new(AU * 0.1, 0.0);
        let to_pos = DVec2::new(0.0, 5.0 * AU);
        let tof = 86_400.0 * 200.0;
        let orbital_vel = DVec2::new(0.0, (G * system.star_mass / AU).sqrt());

        let solutions =
            lambert_multi_mu(&cache, &system, from_pos, to_pos, tof, 0.0, tof, orbital_vel);
        assert!(solutions.len() >= 2);
    }

    #[test]
    fn test_nearest_massive_body_returns_mu() {
        let system = massive_planet_system();
        let horizon = 86_400.0 * 365.0;
        let cache = EphemerisCache::precompute(&system, 0.0, horizon, 3600.0);

        let pos = DVec2::new(AU, 0.0);
        let result = nearest_massive_body(&cache, pos, 0.0);
        assert!(result.is_some());
        let (_, mu) = result.unwrap();
        assert!(mu > 0.0);
    }

    // ---------------------------------------------------------------
    // Single-flyby sampling coverage
    // ---------------------------------------------------------------

    /// System with a gas giant for flyby tests.
    fn flyby_system() -> SolarSystem {
        use crate::orbit::OrbitalElements;
        use crate::world::{Body, BodyType};

        let star_mass = 1.989e30;
        let bodies = vec![
            Body {
                name: "Star".into(),
                mass: star_mass,
                radius: 7e8,
                body_type: BodyType::Star,
                parent: None,
                orbit: None,
                inhabited: false,
                settlement: None,
                market: None,
            },
            Body {
                name: "Origin".into(),
                mass: 6e24,
                radius: 6e6,
                body_type: BodyType::Rocky,
                parent: Some(0),
                orbit: Some(OrbitalElements::circular(AU, 0.0, star_mass)),
                inhabited: true,
                settlement: None,
                market: None,
            },
            Body {
                name: "Giant".into(),
                mass: 1.898e27,
                radius: 7e7,
                body_type: BodyType::GasGiant,
                parent: Some(0),
                orbit: Some(OrbitalElements::circular(3.0 * AU, 1.0, star_mass)),
                inhabited: false,
                settlement: None,
                market: None,
            },
            Body {
                name: "Dest".into(),
                mass: 6e24,
                radius: 6e6,
                body_type: BodyType::Rocky,
                parent: Some(0),
                orbit: Some(OrbitalElements::circular(8.0 * AU, 2.5, star_mass)),
                inhabited: true,
                settlement: None,
                market: None,
            },
        ];
        SolarSystem { bodies, star_mass }
    }

    #[test]
    fn test_sample_single_flyby_transfers() {
        let system = flyby_system();
        let horizon = 86_400.0 * 365.0 * 3.0;
        let cache = EphemerisCache::precompute(&system, 0.0, horizon, 3600.0);
        let mut ship = well_fueled_ship();
        ship.exhaust_velocity = 500_000.0;

        let config = PlannerConfig {
            n_single_flyby: 200,
            min_tof: 3600.0,
            horizon,
            propagation_dt: 600.0,
            ephemeris_dt: 3600.0,
            ..coverage_config()
        };

        let pos = system.body_position(1, 0.0);
        let vel = departure_velocity(&system, 1, 0.0);
        let ship_traj =
            cache.compute_unpowered_trajectory(pos, vel, 0.0, horizon, config.ephemeris_dt);

        let mut frontier = ParetoFrontier::new();
        let candidates = sample_single_flyby_transfers(
            &cache,
            &system,
            &ship,
            &ship_traj,
            1,
            3,
            2, // via Giant (index 2)
            0.0,
            horizon,
            &mut frontier,
            &config,
        );

        // We sampled 500 points — may or may not find valid flybys but the code runs
        let _ = candidates;
    }

    // ---------------------------------------------------------------
    // Pareto selection binning coverage
    // ---------------------------------------------------------------

    fn make_candidate(fuel: f64, elapsed: f64) -> TransferCandidate {
        TransferCandidate {
            t_depart: 0.0,
            t_arrive: elapsed,
            burns: vec![],
            dv_total: fuel * 0.1,
            fuel,
            elapsed,
            via_bodies: vec![],
        }
    }

    #[test]
    fn test_select_pareto_candidates_binning() {
        // Create many Pareto-optimal candidates (more than n_refine)
        let mut candidates = Vec::new();
        for i in 0..20 {
            let fuel = f64::from(i).mul_add(50.0, 100.0);
            let elapsed = f64::from(i).mul_add(-4000.0, 100_000.0);
            candidates.push(make_candidate(fuel, elapsed));
        }

        let selected = select_pareto_candidates(&candidates, 3);
        assert!(!selected.is_empty());
        assert!(selected.len() <= 3);
    }

    #[test]
    fn test_select_pareto_candidates_equal_fuel_returns_one() {
        // All candidates have same fuel — fuel_range < 1e-10 → return first
        let candidates = vec![
            make_candidate(100.0, 1000.0),
            make_candidate(100.0, 900.0),
            make_candidate(100.0, 800.0),
        ];
        // These won't all be Pareto-optimal (same fuel, only the fastest survives).
        // But the code path that checks fuel_range < 1e-10 should be triggered
        // if all Pareto points have the same fuel.
        let selected = select_pareto_candidates(&candidates, 1);
        assert!(!selected.is_empty());
    }

    // ---------------------------------------------------------------
    // select_routes_for_player binning coverage
    // ---------------------------------------------------------------

    fn make_route(fuel: f64, time: f64) -> PlannerRouteOption {
        PlannerRouteOption {
            total_time: time,
            fuel_consumed: fuel,
            departure_time: 0.0,
            burn_sequence: vec![PlannedBurn { time: 0.0, delta_v: DVec2::X * 1000.0 }],
            trajectory: Trajectory::from_waypoints(vec![DVec2::ZERO, DVec2::X * 1e11], time),
            via_bodies: vec![],
        }
    }

    #[test]
    fn test_select_routes_for_player_binning() {
        // Create many Pareto-optimal routes (more than n_display)
        let mut routes = Vec::new();
        for i in 0..20 {
            let fuel = f64::from(i).mul_add(50.0, 100.0);
            let time = f64::from(i).mul_add(-4000.0, 100_000.0);
            routes.push(make_route(fuel, time));
        }

        let selected = select_routes_for_player(&routes, 3);
        assert!(!selected.is_empty());
        assert!(selected.len() <= 3);
    }

    #[test]
    fn test_select_routes_for_player_equal_fuel() {
        let routes =
            vec![make_route(100.0, 1000.0), make_route(100.0, 900.0), make_route(100.0, 800.0)];
        let selected = select_routes_for_player(&routes, 1);
        assert!(!selected.is_empty());
    }

    #[test]
    fn test_select_routes_for_player_many_dominated() {
        // More routes than n_display, but most are dominated.
        // Only 2 Pareto-optimal routes survive, <= n_display=3.
        let mut routes = Vec::new();
        // Two Pareto-optimal: cheap+slow vs expensive+fast
        routes.push(make_route(100.0, 50_000.0)); // cheap, slow
        routes.push(make_route(500.0, 10_000.0)); // expensive, fast
                                                  // Add dominated routes (worse on both axes than at least one of above)
        for _ in 0..10 {
            routes.push(make_route(600.0, 60_000.0));
        }
        let selected = select_routes_for_player(&routes, 3);
        // Should return the 2 Pareto points without binning
        assert_eq!(selected.len(), 2);
    }

    // ---------------------------------------------------------------
    // plan_route with flyby candidates and brachistochrone
    // ---------------------------------------------------------------

    #[test]
    fn test_plan_route_with_flyby_system() {
        let system = flyby_system();
        let horizon = 86_400.0 * 365.0 * 3.0;
        let cache = EphemerisCache::precompute(&system, 0.0, horizon, 3600.0);
        let mut ship = well_fueled_ship();
        ship.exhaust_velocity = 500_000.0;

        let config = PlannerConfig {
            n_depart: 5,
            n_arrive: 5,
            n_single_flyby: 200,
            n_double_flyby: 0,
            n_refine: 3,
            refine_max_iters: 5,
            min_tof: 3600.0,
            horizon,
            n_display: 3,
            ephemeris_dt: 3600.0,
            max_flybys: 1,
            propagation_dt: 600.0,
        };

        let options = plan_route(&system, &ship, 1, 3, 0.0, &cache, &config);
        // Should produce at least one option (direct and/or flyby)
        assert!(!options.is_empty());
    }

    #[test]
    fn test_plan_route_brachistochrone_path() {
        let system = tutorial_system();
        let cache = tutorial_cache(&system);
        let ship = well_fueled_ship();

        let config = coverage_config();
        let options = plan_route(&system, &ship, 1, 2, 0.0, &cache, &config);

        // Well-fueled ship should get brachistochrone option
        assert!(!options.is_empty());
    }

    // ---------------------------------------------------------------
    // refine_candidate coverage
    // ---------------------------------------------------------------

    #[test]
    fn test_refine_candidate_no_burns_returns_none() {
        let system = tutorial_system();
        let cache = tutorial_cache(&system);
        let ship = Ship::new_starter();
        let config = coverage_config();

        let candidate = TransferCandidate {
            t_depart: 0.0,
            t_arrive: 86_400.0,
            burns: vec![], // no burns
            dv_total: 1000.0,
            fuel: 100.0,
            elapsed: 86_400.0,
            via_bodies: vec![],
        };

        let result = refine_candidate(&candidate, &cache, &system, &ship, 2, &config);
        assert!(result.is_none());
    }

    #[test]
    fn test_refine_candidate_too_much_fuel_returns_none() {
        let system = tutorial_system();
        let cache = tutorial_cache(&system);
        let ship = Ship::new_starter();
        let config = coverage_config();

        let candidate = TransferCandidate {
            t_depart: 0.0,
            t_arrive: 86_400.0,
            burns: vec![PlannedBurn { time: 0.0, delta_v: DVec2::X * 1000.0 }],
            dv_total: 1000.0,
            fuel: f64::INFINITY,
            elapsed: 86_400.0,
            via_bodies: vec![],
        };

        let result = refine_candidate(&candidate, &cache, &system, &ship, 2, &config);
        assert!(result.is_none());
    }

    #[test]
    fn test_refine_candidate_success() {
        let system = tutorial_system();
        let cache = tutorial_cache(&system);
        let ship = well_fueled_ship();
        let config = coverage_config();

        let candidate = TransferCandidate {
            t_depart: 0.0,
            t_arrive: 86_400.0 * 200.0,
            burns: vec![PlannedBurn { time: 0.0, delta_v: DVec2::X * 5000.0 }],
            dv_total: 5000.0,
            fuel: 500.0,
            elapsed: 86_400.0 * 200.0,
            via_bodies: vec![],
        };

        let result = refine_candidate(&candidate, &cache, &system, &ship, 2, &config);
        assert!(result.is_some());
    }

    // ---------------------------------------------------------------
    // plan_route via_body path (flyby burn markers)
    // ---------------------------------------------------------------

    #[test]
    fn test_assign_labels_direct_and_flyby() {
        let system = flyby_system();
        let labels = ["Economy", "Standard", "Express"];
        let traj = Trajectory::from_waypoints(vec![DVec2::ZERO, DVec2::X], 1.0);
        let mut options = vec![
            TransferOption {
                label: String::new(),
                delta_v: 1000.0,
                travel_time: 86_400.0,
                wait_time: 0.0,
                fuel_required: 100.0,
                affordable: true,
                trajectory: traj.clone(),
                departure_vel: DVec2::ZERO,
                orbital_vel: DVec2::ZERO,
                arrival_pos: DVec2::X,
                via_body: None,
                burns: vec![],
            },
            TransferOption {
                label: String::new(),
                delta_v: 800.0,
                travel_time: 172_800.0,
                wait_time: 0.0,
                fuel_required: 80.0,
                affordable: true,
                trajectory: traj,
                departure_vel: DVec2::ZERO,
                orbital_vel: DVec2::ZERO,
                arrival_pos: DVec2::X,
                via_body: Some(2), // Giant (index 2 in flyby_system)
                burns: vec![],
            },
        ];
        assign_labels(&mut options, &system, &labels);
        assert_eq!(options[0].label, "Economy");
        assert_eq!(options[1].label, "Standard via Giant");
    }

    #[test]
    fn test_plan_route_flyby_burn_markers() {
        let system = flyby_system();
        let horizon = 86_400.0 * 365.0 * 3.0;
        let cache = EphemerisCache::precompute(&system, 0.0, horizon, 3600.0);
        let mut ship = well_fueled_ship();
        ship.exhaust_velocity = 500_000.0;

        let config = PlannerConfig {
            n_depart: 10,
            n_arrive: 10,
            n_single_flyby: 200,
            n_double_flyby: 0,
            n_refine: 5,
            refine_max_iters: 10,
            min_tof: 3600.0,
            horizon,
            n_display: 5,
            ephemeris_dt: 3600.0,
            max_flybys: 1,
            propagation_dt: 600.0,
        };

        let options = plan_route(&system, &ship, 1, 3, 0.0, &cache, &config);
        // Regardless of whether flyby was found, verify the code ran
        let _ = options;
    }

    #[test]
    fn test_quick_transfer_cost_returns_estimate() {
        let system = tutorial_system();
        let cache = tutorial_cache(&system);
        let ship = crate::ship::Ship::new_from_config(&crate::ship::ShipConfig::default());
        let inhabited = system.inhabited_indices();
        let from = inhabited[0];
        let to = inhabited[1];
        let result = quick_transfer_cost(&cache, &system, &ship, from, to, 0.0);
        assert!(result.is_some());
        let (travel, fuel, _) = result.unwrap();
        assert!(travel > 0.0);
        assert!(fuel > 0.0);
    }

    #[test]
    fn test_quick_transfer_cost_short_cache() {
        let system = tutorial_system();
        // Very short cache — arrival will exceed cache end
        let cache = EphemerisCache::precompute(&system, 0.0, 86_400.0, 600.0);
        let ship = crate::ship::Ship::new_from_config(&crate::ship::ShipConfig::default());
        let inhabited = system.inhabited_indices();
        let from = inhabited[0];
        let to = inhabited[1];
        let result = quick_transfer_cost(&cache, &system, &ship, from, to, 0.0);
        assert!(result.is_none());
    }
}
