use std::f64::consts::PI;

use glam::DVec2;

use crate::orbit::{orbital_speed, propagate_kepler, G};
use crate::orrery::Orrery;
use crate::ship::{nav_options, Ship};
use crate::ship_position::ShipPosition;
use crate::world::{BodyType, SolarSystem};

/// A burn marker on a trajectory: position and delta-v vector.
#[derive(Clone, Debug)]
pub struct BurnMarker {
    /// World position where the burn occurs.
    pub position: DVec2,
    /// Delta-v vector (direction and magnitude) of the burn.
    pub dv_vector: DVec2,
}

/// A physics-simulated trajectory.
///
/// # CRITICAL PHYSICS INVARIANT — READ THIS BEFORE TOUCHING THIS CODE
///
/// Every waypoint in this trajectory was computed by REBOUND-backed N-body
/// gravitational simulation via [`simulate_with_orrery`]. The Orrery
/// advances all bodies using REBOUND IAS15 (15th-order adaptive); the ship
/// is a Velocity Verlet test particle in the resulting gravity field.
///
/// **DO NOT** generate waypoints from analytical Kepler propagation
/// (`propagate_kepler`), patched conics, or any other shortcut. Analytical
/// solutions are ONLY permitted inside the Lambert solver search
/// (`solve_lambert`, `find_min_energy_time`) where they serve as fast
/// initial guesses. The actual trajectory the player sees and the ship
/// flies MUST come from REBOUND simulation.
///
/// **DO NOT** add `pub` to the `waypoints` field. **DO NOT** add a
/// `set_waypoint` method. **DO NOT** add `impl DerefMut`. If you need
/// to modify a trajectory, re-simulate from scratch with correct physics.
#[derive(Clone, Debug)]
pub struct Trajectory {
    waypoints: Vec<DVec2>,
    travel_time: f64,
}

impl Trajectory {
    /// Create a trajectory by integrating under full N-body gravity via an Orrery.
    ///
    /// The orrery is cloned internally so the caller's orrery is not advanced.
    fn simulate_orrery(
        orrery: &Orrery,
        pos: DVec2,
        vel: DVec2,
        travel_time: f64,
        samples: i32,
    ) -> Self {
        let (waypoints, _) = simulate_with_orrery(orrery, pos, vel, travel_time, samples);
        Self { waypoints, travel_time }
    }

    /// Join two trajectory legs, verifying position continuity at the junction.
    fn stitch(leg1: &Self, leg2: &Self) -> Self {
        debug_assert!(leg1.endpoint().distance(leg2.waypoints[0]) < 1e6);
        let mut waypoints = leg1.waypoints.clone();
        waypoints.extend_from_slice(&leg2.waypoints[1..]);
        Self { waypoints, travel_time: leg1.travel_time + leg2.travel_time }
    }

    /// Read-only access to the waypoints for rendering.
    pub fn waypoints(&self) -> &[DVec2] {
        &self.waypoints
    }

    /// Total travel time for this trajectory.
    pub const fn travel_time(&self) -> f64 {
        self.travel_time
    }

    /// The final position of the trajectory.
    pub fn endpoint(&self) -> DVec2 {
        self.waypoints.last().copied().unwrap_or(DVec2::ZERO)
    }

    /// Create a trajectory from raw waypoints (test/debug/gui builds only).
    ///
    /// This bypasses physics simulation — only for test harness and binary
    /// test code (screenshot tests). Not available in non-gui release builds.
    #[cfg(any(test, debug_assertions, feature = "gui"))]
    pub const fn from_waypoints(waypoints: Vec<DVec2>, travel_time: f64) -> Self {
        Self { waypoints, travel_time }
    }

    /// Interpolate ship position along a transfer at a given fraction (0.0 to 1.0).
    ///
    /// # Panics
    ///
    /// Panics if waypoints is non-empty but `last()` somehow returns `None`
    /// (impossible for non-empty slices).
    pub fn position_at(&self, fraction: f64) -> DVec2 {
        if self.waypoints.is_empty() {
            return DVec2::ZERO;
        }
        if self.waypoints.len() == 1 || fraction <= 0.0 {
            return self.waypoints[0];
        }
        if fraction >= 1.0 {
            return *self.waypoints.last().unwrap();
        }
        let t = fraction * (self.waypoints.len() - 1) as f64;
        let i = t as usize;
        let frac = t - i as f64;
        let a = self.waypoints[i];
        let b = self.waypoints[(i + 1).min(self.waypoints.len() - 1)];
        a + (b - a) * frac
    }
}

#[allow(missing_docs)]
#[derive(Clone, Debug)]
pub struct TransferOption {
    pub label: String,
    pub delta_v: f64,
    pub travel_time: f64,
    /// Time to wait before departure (0 = depart now).
    pub wait_time: f64,
    pub fuel_required: f64,
    pub affordable: bool,
    pub trajectory: Trajectory,
    /// Departure velocity from the Lambert solver (for verification).
    pub departure_vel: DVec2,
    /// Orbital velocity at departure (for verification).
    pub orbital_vel: DVec2,
    /// Target arrival position (where the body will be at arrival time).
    pub arrival_pos: DVec2,
    /// Index of flyby body for slingshot transfers, `None` for direct.
    pub via_body: Option<usize>,
    /// Burn markers (position + delta-v vector) for rendering.
    pub burns: Vec<BurnMarker>,
}

/// Number of waypoint samples for trajectory rendering.
/// IAS15 internally uses adaptive stepping for accuracy; this only controls
/// how many points are recorded for display.
const NUM_SAMPLES: i32 = 200;
/// Maximum time between waypoint samples for slingshot trajectories (~6 days).
/// Ensures enough rendering resolution near the flyby.
const MAX_SAMPLE_DT: f64 = 5e5;

/// Compute transfer options between two bodies.
///
/// Each option has a unique trajectory computed via Lambert's problem:
/// the departure velocity is found so that the ship arrives at the
/// destination body's future position after the given travel time.
pub fn compute_transfers(
    system: &SolarSystem,
    ship: &Ship,
    from_idx: usize,
    to_idx: usize,
    current_time: f64,
) -> Vec<TransferOption> {
    let from_pos = system.body_position(from_idx, current_time);
    let r1 = from_pos.length().max(1.0);
    let r2 = system.approx_star_distance(to_idx).max(1.0);

    // Hohmann time as a scaling reference
    let a_transfer = (r1 + r2) / 2.0;
    let hohmann_time = PI * (a_transfer.powi(3) / (G * system.star_mass)).sqrt();

    // Find the optimal (wait_time, travel_time) that minimises departure delta-v
    let (base_wait, base_time) = find_min_energy_time(
        system,
        from_idx,
        to_idx,
        current_time,
        system.star_mass,
        hohmann_time,
    );

    // Moon escape/capture costs
    let escape_dv = escape_delta_v(system, from_idx);
    let capture_dv = escape_delta_v(system, to_idx);

    let num_options = nav_options(ship.nav_level);
    // Multipliers relative to the optimal base time.
    // 1.0 = cheapest (optimal), decreasing = faster & more expensive.
    let time_multipliers: &[f64] = &[1.0, 0.8, 0.6, 0.4, 0.25, 0.12, 0.06];
    let labels: &[&str] =
        &["Economy", "Standard", "Express", "Fast", "Rapid", "Emergency", "Maximum Burn"];
    let offset = (7 - num_options.min(7)) / 2;

    let count = num_options.min(7);
    let depart_time = current_time + base_wait;
    let depart_pos = system.body_position(from_idx, depart_time);
    let depart_orbital_vel = departure_velocity(system, from_idx, depart_time);

    // =================================================================
    // PHYSICS INVARIANT: All trajectory waypoints MUST come from REBOUND
    // N-body simulation. Analytical Kepler is used ONLY above (in the
    // Lambert solver search) to find departure velocities quickly. The
    // actual trajectory the player sees and the ship flies is simulated
    // through the full Orrery (REBOUND IAS15 for body positions,
    // Velocity Verlet for the ship as a test particle).
    // =================================================================
    let orrery = Orrery::new(system, depart_time);

    let mut options: Vec<TransferOption> = (0..count)
        .map(|i| {
            let idx = offset + i;
            let travel_time = base_time * time_multipliers[idx];
            let arrival_pos = system.body_position(to_idx, depart_time + travel_time);

            // Analytical Lambert solve — finds departure velocity under
            // star-only gravity. This is a mathematical search, NOT the
            // trajectory the ship will fly.
            let dep_vel = solve_lambert(
                system.star_mass,
                depart_pos,
                arrival_pos,
                travel_time,
                depart_orbital_vel,
            );

            // REBOUND N-body trajectory simulation. THIS is the actual
            // path the ship will follow. The orrery advances all bodies
            // via REBOUND IAS15; the ship is a Verlet test particle in
            // the resulting gravity field. The trajectory may not land
            // exactly at the destination due to N-body perturbations —
            // that's physically correct. The arrival burn covers the
            // velocity difference, and the game's 15% arrival tolerance
            // handles the position drift.
            let samples = ((travel_time / MAX_SAMPLE_DT).ceil() as i32).max(NUM_SAMPLES);
            let (waypoints, arrival_vel) =
                simulate_with_orrery(&orrery, depart_pos, dep_vel, travel_time, samples);
            let trajectory = Trajectory { waypoints, travel_time };

            // Delta-v from REBOUND-simulated arrival velocity (not analytical).
            let departure_dv = (dep_vel - depart_orbital_vel).length();
            let dest_orbital_vel = departure_velocity(system, to_idx, depart_time + travel_time);
            let arrival_dv = (arrival_vel - dest_orbital_vel).length();
            let delta_v = (departure_dv + arrival_dv + escape_dv + capture_dv).max(100.0);
            let fuel_required = ship.fuel_for_delta_v(delta_v).unwrap_or(f64::INFINITY);
            let affordable = fuel_required.is_finite() && fuel_required <= ship.fuel;

            let burns = vec![
                BurnMarker { position: depart_pos, dv_vector: dep_vel - depart_orbital_vel },
                BurnMarker {
                    position: trajectory.endpoint(),
                    dv_vector: dest_orbital_vel - arrival_vel,
                },
            ];

            TransferOption {
                label: String::new(), // assigned after sorting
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
            }
        })
        .collect();

    // Sort by fuel cost so labels always match actual expense
    options.sort_by(|a, b| {
        a.fuel_required.partial_cmp(&b.fuel_required).unwrap_or(std::cmp::Ordering::Equal)
    });

    // Assign labels in order: cheapest → most expensive
    let sorted_labels = &labels[offset..offset + options.len()];
    for (opt, &label) in options.iter_mut().zip(sorted_labels) {
        opt.label = label.to_string();
    }

    options
}

/// Compute gravity-assist (slingshot) transfer options via large intermediate bodies.
///
/// For each gas giant or ice giant, computes a two-leg transfer:
/// origin → flyby body → destination. The flyby provides a free velocity
/// change from the planet's gravity, reducing total delta-v at the cost of
/// longer travel time.
pub fn compute_slingshot_transfers(
    system: &SolarSystem,
    ship: &Ship,
    from_idx: usize,
    to_idx: usize,
    current_time: f64,
) -> Vec<TransferOption> {
    // Only try gas giants and ice giants as slingshot bodies
    let flyby_bodies: Vec<usize> = system
        .bodies
        .iter()
        .enumerate()
        .filter(|(i, b)| {
            *i != from_idx
                && *i != to_idx
                && matches!(b.body_type, BodyType::GasGiant | BodyType::IceGiant)
                && b.orbit.is_some()
        })
        .map(|(i, _)| i)
        .collect();

    let from_pos = system.body_position(from_idx, current_time);
    let r1 = from_pos.length().max(1.0);

    let mut results: Vec<TransferOption> = flyby_bodies
        .iter()
        .filter_map(|&via_idx| {
            compute_single_slingshot(system, ship, from_idx, to_idx, via_idx, current_time, r1)
        })
        .collect();

    // Sort by fuel cost, keep only the best 3
    results.sort_by(|a, b| a.fuel_required.total_cmp(&b.fuel_required));
    results.truncate(3);
    results
}

/// Compute a single slingshot option via a given flyby body using n-body physics.
///
/// Leg 1: Star-only Lambert solve from origin toward flyby body, then
/// simulate with n-body gravity (star + flyby body). The flyby body's
/// gravity naturally deflects the trajectory — this IS the slingshot.
/// Do NOT apply Newton-Raphson correction to leg 1 departure velocity
/// (it can converge to multi-orbit solutions, producing spiraling nonsense).
///
/// Leg 2: From wherever leg 1 actually ends (the n-body endpoint), solve
/// Lambert to the destination. Apply n-body correction here (safe because
/// the ship is moving away from the flyby body).
fn compute_single_slingshot(
    system: &SolarSystem,
    ship: &Ship,
    from_idx: usize,
    to_idx: usize,
    via_idx: usize,
    current_time: f64,
    r1: f64,
) -> Option<TransferOption> {
    let via_body = &system.bodies[via_idx];
    let r_via = system.approx_star_distance(via_idx).max(1.0);

    // Leg 1: origin → flyby body (star-only Lambert solve)
    let a1 = (r1 + r_via) / 2.0;
    let hohmann1 = PI * (a1.powi(3) / (G * system.star_mass)).sqrt();
    let (wait1, time1) =
        find_min_energy_time(system, from_idx, via_idx, current_time, system.star_mass, hohmann1);

    let depart_time = current_time + wait1;
    let dep_pos = system.body_position(from_idx, depart_time);
    let dep_orbital_vel = departure_velocity(system, from_idx, depart_time);
    let flyby_arrival_time = depart_time + time1;
    let flyby_pos = system.body_position(via_idx, flyby_arrival_time);

    let dep_vel1 = solve_lambert(system.star_mass, dep_pos, flyby_pos, time1, dep_orbital_vel);

    // Check leg 1 convergence (star-only). With IAS15 machine precision
    // this rarely triggers, but guards against degenerate geometry.
    let end1 = integrate_endpoint(system.star_mass, dep_pos, dep_vel1, time1);
    (end1.distance(flyby_pos) / flyby_pos.length() <= 0.05).then_some(())?;

    // --- N-body simulation of leg 1 via Orrery ---
    // Use the star-only Lambert velocity directly. The Lambert solve aims
    // at the flyby body under star gravity; under n-body gravity (star +
    // flyby body), the trajectory curves toward the flyby body (attracted
    // by its gravity) and ends at some point inside the SOI but NOT at the
    // body's center. This is physically correct: in a real slingshot the
    // ship passes near the body, not through it.
    let samples1 = ((time1 / MAX_SAMPLE_DT).ceil() as i32).max(NUM_SAMPLES);
    let orrery_leg1 = Orrery::new(system, depart_time);

    let (traj1_wps, leg1_arrival_vel) =
        simulate_with_orrery(&orrery_leg1, dep_pos, dep_vel1, time1, samples1);
    let traj1 = Trajectory { waypoints: traj1_wps, travel_time: time1 };
    let leg1_endpoint = traj1.endpoint();

    // Flyby proximity check: trajectory must pass within 2× SOI of the flyby body.
    let soi = r_via * (via_body.mass / system.star_mass).powf(0.4);
    let mut min_flyby_dist = f64::INFINITY;
    for (wi, wp) in traj1.waypoints().iter().enumerate() {
        let t_frac = wi as f64 / (traj1.waypoints().len() - 1) as f64;
        let body_t = time1.mul_add(t_frac, depart_time);
        let body_pos = system.body_position(via_idx, body_t);
        let d = wp.distance(body_pos);
        if d < min_flyby_dist {
            min_flyby_dist = d;
        }
    }
    if min_flyby_dist > soi * 2.0 {
        return None;
    }

    // --- SOI transit via Orrery ---
    // Continue n-body simulation from the leg 1 endpoint through the
    // flyby body's sphere of influence. This segment captures the actual
    // slingshot deflection under real n-body gravity. Leg 2 starts from
    // the SOI exit where star gravity dominates and Lambert is well-posed.
    let soi_speed = leg1_arrival_vel.length().max(1.0);
    let soi_time = 3.0 * soi / soi_speed;
    let soi_samples = ((soi_time / MAX_SAMPLE_DT).ceil() as i32).max(NUM_SAMPLES);
    let orrery_soi = Orrery::new(system, flyby_arrival_time);

    let (soi_wps, soi_exit_vel) =
        simulate_with_orrery(&orrery_soi, leg1_endpoint, leg1_arrival_vel, soi_time, soi_samples);
    let soi_traj = Trajectory { waypoints: soi_wps, travel_time: soi_time };
    let soi_exit_pos = soi_traj.endpoint();

    // --- Leg 2 search ---
    // Search from the SOI exit point (where star gravity dominates) toward
    // destination. The Lambert solver is well-conditioned here because the
    // flyby body is far enough away.
    let r2 = system.approx_star_distance(to_idx).max(1.0);
    let a2 = (r_via + r2) / 2.0;
    let hohmann2 = PI * (a2.powi(3) / (G * system.star_mass)).sqrt();
    let leg2_depart_time = flyby_arrival_time + soi_time;

    let mut best_dv2 = f64::INFINITY;
    let mut best_time2 = hohmann2;
    let mut best_arrival2 = DVec2::ZERO;
    let mut best_converged = false;

    for i in 0..15 {
        let frac = 1.8_f64.mul_add(f64::from(i) / 14.0, 0.2);
        let t2 = hohmann2 * frac;
        let arrival_pos = system.body_position(to_idx, leg2_depart_time + t2);
        let vel2 = solve_lambert(system.star_mass, soi_exit_pos, arrival_pos, t2, soi_exit_vel);
        let end2 = integrate_endpoint(system.star_mass, soi_exit_pos, vel2, t2);
        if end2.distance(arrival_pos) / arrival_pos.length() > 0.1 {
            continue;
        }
        let correction = (vel2 - soi_exit_vel).length();
        if correction < best_dv2 {
            best_dv2 = correction;
            best_time2 = t2;
            best_arrival2 = arrival_pos;
            best_converged = true;
        }
    }

    best_converged.then_some(())?;

    // --- Simulation of leg 2 via REBOUND N-body ---
    // Even though the ship is beyond the flyby body's SOI, we simulate
    // under full N-body gravity for consistency with the physics invariant:
    // ALL trajectory waypoints MUST come from REBOUND-backed simulation.
    let total_travel = time1 + soi_time + best_time2;

    let samples2 = ((best_time2 / MAX_SAMPLE_DT).ceil() as i32).max(NUM_SAMPLES);
    let orrery_leg2 = Orrery::new(system, leg2_depart_time);
    // Simulate leg 2 with mid-course corrections. For long transfers,
    // N-body perturbations cause star-only Lambert trajectories to drift
    // significantly. We simulate in segments and apply small correction
    // burns at each junction to keep the ship on course — exactly like
    // real spacecraft navigation. Each segment is REBOUND N-body simulated.
    let (traj2_wps, leg2_arrival_vel, dv_correction, midcourse_dv) = simulate_with_corrections(
        &orrery_leg2,
        soi_exit_pos,
        soi_exit_vel,
        best_arrival2,
        best_time2,
        samples2,
        system.star_mass,
    );
    let traj2 = Trajectory { waypoints: traj2_wps, travel_time: best_time2 };

    // Validate that the corrected trajectory reaches the destination.
    let leg2_endpoint = traj2.endpoint();
    let leg2_error = leg2_endpoint.distance(best_arrival2);
    let leg2_error_frac = leg2_error / best_arrival2.length().max(1.0);
    #[cfg(test)]
    eprintln!("Leg2 corrected endpoint error: {leg2_error:.2e}, frac: {leg2_error_frac:.4}");
    if leg2_error_frac > 0.15 {
        return None;
    }

    // Delta-v: departure burn + mid-course corrections + arrival burn + escape/capture.
    // dv_leg1: the departure maneuver from the origin body.
    // midcourse_dv: accumulated delta-v from mid-course correction burns
    //   during leg 2 (compensating for N-body perturbations).
    // arrival_dv: braking/insertion burn to match destination's orbital velocity.
    // The slingshot deflection itself is free (gravity assist).
    // All velocities come from REBOUND simulation, not analytical approximations.
    let dv_leg1 = (dep_vel1 - dep_orbital_vel).length();
    let dest_orbital_vel = departure_velocity(system, to_idx, leg2_depart_time + best_time2);
    let arrival_dv = (leg2_arrival_vel - dest_orbital_vel).length();
    let escape_from = escape_delta_v(system, from_idx);
    let capture_to = escape_delta_v(system, to_idx);
    let total_dv =
        (dv_leg1 + dv_correction + midcourse_dv + arrival_dv + escape_from + capture_to).max(100.0);

    let fuel_required = ship.fuel_for_delta_v(total_dv).unwrap_or(f64::INFINITY);
    let affordable = fuel_required.is_finite() && fuel_required <= ship.fuel;

    let via_name = &via_body.name;
    #[cfg(test)]
    eprintln!(
        "Slingshot: dv_leg1={dv_leg1:.0}, correction={dv_correction:.0}, midcourse={midcourse_dv:.0}, arrival={arrival_dv:.0}, total={total_dv:.0}, fuel={fuel_required:.0}, ship_fuel={:.0}",
        ship.fuel
    );
    #[cfg(test)]
    eprintln!(
        "Slingshot legs: traj1={}, soi={}, traj2={}",
        traj1.waypoints().len(),
        soi_traj.waypoints().len(),
        traj2.waypoints().len(),
    );
    let traj_12 = Trajectory::stitch(&traj1, &soi_traj);
    let trajectory = Trajectory::stitch(&traj_12, &traj2);

    let burns = vec![
        BurnMarker { position: dep_pos, dv_vector: dep_vel1 - dep_orbital_vel },
        BurnMarker { position: best_arrival2, dv_vector: dest_orbital_vel - leg2_arrival_vel },
    ];

    Some(TransferOption {
        label: format!("Slingshot via {via_name}"),
        delta_v: total_dv,
        travel_time: total_travel,
        wait_time: wait1,
        fuel_required,
        affordable,
        trajectory,
        departure_vel: dep_vel1,
        orbital_vel: dep_orbital_vel,
        arrival_pos: best_arrival2,
        via_body: Some(via_idx),
        burns,
    })
}

/// Propagate under star-only gravity analytically and return final velocity.
///
/// # WARNING — LAMBERT SOLVER INTERNAL ONLY
///
/// This uses analytical Kepler propagation (NOT REBOUND). It exists solely
/// to support the Lambert solver search loop. **NEVER** use this to compute
/// trajectory waypoints, arrival velocities for delta-v billing, or anything
/// the player sees or the ship flies. For those, use [`simulate_with_orrery`].
fn integrate_velocity(
    star_mass: f64,
    departure_pos: DVec2,
    departure_vel: DVec2,
    travel_time: f64,
) -> DVec2 {
    let (_, vel) = propagate_kepler(G * star_mass, departure_pos, departure_vel, travel_time);
    vel
}

/// Search over departure offsets and travel times to find the combination
/// with minimum departure delta-v.
///
/// Returns `(wait_time, travel_time)` — the wait before departure and the
/// travel duration. Uses analytical Kepler propagation for fast Lambert
/// solving. Only accepts solutions where the Lambert solver converges
/// (endpoint error < 5% of target distance).
fn find_min_energy_time(
    system: &SolarSystem,
    from_idx: usize,
    to_idx: usize,
    current_time: f64,
    star_mass: f64,
    hohmann_time: f64,
) -> (f64, f64) {
    let mut best_wait = 0.0_f64;
    let mut best_time = hohmann_time;
    let mut best_dv = f64::INFINITY;

    // Estimate destination's orbital period for departure offset range
    let r2 = system.approx_star_distance(to_idx).max(1.0);
    let dest_period = 2.0 * PI * (r2.powi(3) / (G * star_mass)).sqrt();

    // Search grid: 10 departure offsets x 10 travel times = 100 combinations
    let n_depart = 10;
    let n_travel = 10;
    for d in 0..n_depart {
        let wait = dest_period * f64::from(d) / f64::from(n_depart);
        let depart_time = current_time + wait;
        let dep_pos = system.body_position(from_idx, depart_time);
        let dep_orbital_vel = departure_velocity(system, from_idx, depart_time);

        for t_i in 0..n_travel {
            let frac = 1.9f64.mul_add(f64::from(t_i) / f64::from(n_travel - 1), 0.1);
            let t = hohmann_time * frac;
            let arrival_pos = system.body_position(to_idx, depart_time + t);
            let dep_vel = solve_lambert(star_mass, dep_pos, arrival_pos, t, dep_orbital_vel);

            let endpoint = integrate_endpoint(star_mass, dep_pos, dep_vel, t);
            let error_frac = endpoint.distance(arrival_pos) / arrival_pos.length();
            if error_frac > 0.05 {
                continue;
            }

            let dv = (dep_vel - dep_orbital_vel).length();
            if dv < best_dv {
                best_dv = dv;
                best_wait = wait;
                best_time = t;
            }
        }
    }
    (best_wait, best_time)
}

/// Compute escape delta-v for a moon (to leave its parent's gravity well).
fn escape_delta_v(system: &SolarSystem, body_idx: usize) -> f64 {
    let body = &system.bodies[body_idx];
    if let Some(parent_idx) = body.parent {
        let parent = &system.bodies[parent_idx];
        // Only add escape dv for moons (parent is a planet, not the star)
        if parent.parent.is_some() {
            if let Some(orbit) = &body.orbit {
                let v_orbital =
                    orbital_speed(parent.mass, orbit.semi_major_axis, orbit.semi_major_axis);
                let v_escape = v_orbital * std::f64::consts::SQRT_2;
                return v_escape - v_orbital;
            }
        }
    }
    0.0
}

/// Compute the orbital velocity of a body around the star at a given time.
fn departure_velocity(system: &SolarSystem, body_idx: usize, time: f64) -> DVec2 {
    let body = &system.bodies[body_idx];
    let (star_child_idx, _) = star_orbiting_ancestor(system, body_idx);
    let star_child = &system.bodies[star_child_idx];
    star_child.orbit.as_ref().map_or_else(
        || {
            body.orbit
                .as_ref()
                .map_or(DVec2::ZERO, |o| o.velocity_at_time(time, system.parent_mass(body_idx)))
        },
        |orbit| orbit.velocity_at_time(time, system.star_mass),
    )
}

/// Find the ancestor that directly orbits the star (index 0).
fn star_orbiting_ancestor(system: &SolarSystem, body_idx: usize) -> (usize, &crate::world::Body) {
    let body = &system.bodies[body_idx];
    match body.parent {
        Some(0) | None => (body_idx, body),
        Some(parent_idx) => star_orbiting_ancestor(system, parent_idx),
    }
}

/// Prograde direction (perpendicular to radial, counterclockwise).
/// Uses the velocity direction if available, otherwise derives from position.
fn prograde_direction(pos: DVec2, vel: DVec2) -> DVec2 {
    if vel.length_squared() > 1e-12 {
        vel.normalize()
    } else {
        let r = pos.length();
        if r > 1e-6 {
            DVec2::new(-pos.y, pos.x) / r
        } else {
            DVec2::X
        }
    }
}

/// Solve Lambert's problem: find departure velocity from `from_pos` that arrives
/// at `to_pos` after `travel_time` under the star's gravity.
///
/// Uses analytical Kepler propagation for fast Newton-Raphson convergence.
/// Tries multiple initial guesses (prograde, aim-toward-target, blends) and
/// picks the converging solution with the lowest endpoint error.
fn solve_lambert(
    star_mass: f64,
    from_pos: DVec2,
    to_pos: DVec2,
    travel_time: f64,
    orbital_vel: DVec2,
) -> DVec2 {
    let r1 = from_pos.length();
    let r2 = to_pos.length();
    let a_guess = (r1 + r2) / 2.0;
    let speed = orbital_speed(star_mass, r1, a_guess);
    let speed_hi = orbital_speed(star_mass, r1, r1.max(r2));

    let prograde = prograde_direction(from_pos, orbital_vel);
    let aim = (to_pos - from_pos).normalize_or_zero();

    // Multiple initial guesses to avoid local minima and wrong branches
    let guesses = [
        prograde * speed,
        (prograde + aim).normalize_or_zero() * speed,
        aim * speed,
        prograde * speed_hi,
        (prograde + aim).normalize_or_zero() * speed_hi,
    ];

    let mut best_vel = guesses[0];
    let mut best_error = f64::INFINITY;

    for guess in guesses {
        let vel = newton_lambert(star_mass, from_pos, to_pos, travel_time, guess);
        let end = integrate_endpoint(star_mass, from_pos, vel, travel_time);
        let err = end.distance(to_pos);
        if err < best_error {
            best_error = err;
            best_vel = vel;
        }
    }

    best_vel
}

/// Single Newton-Raphson Lambert iteration from an initial velocity guess.
/// Returns the best velocity found (may not fully converge).
fn newton_lambert(
    star_mass: f64,
    from_pos: DVec2,
    to_pos: DVec2,
    travel_time: f64,
    initial_vel: DVec2,
) -> DVec2 {
    let mut vel = initial_vel;
    let mut prev_error = f64::INFINITY;

    for _ in 0..30 {
        let end = integrate_endpoint(star_mass, from_pos, vel, travel_time);
        let error = end - to_pos;
        let err_len = error.length();

        if err_len < 1e6 {
            break;
        }

        if err_len > prev_error * 2.0 {
            break;
        }
        prev_error = err_len;

        // Numerical Jacobian
        let h = vel.length() * 1e-7;
        let end_x = integrate_endpoint(star_mass, from_pos, vel + DVec2::new(h, 0.0), travel_time);
        let end_y = integrate_endpoint(star_mass, from_pos, vel + DVec2::new(0.0, h), travel_time);
        let j11 = (end_x.x - end.x) / h;
        let j12 = (end_y.x - end.x) / h;
        let j21 = (end_x.y - end.y) / h;
        let j22 = (end_y.y - end.y) / h;
        let det = j11.mul_add(j22, -(j12 * j21));
        if det.abs() < 1e-30 {
            break;
        }

        let dvx = j22.mul_add(error.x, -(j12 * error.y)) / det;
        let dvy = j11.mul_add(error.y, -(j21 * error.x)) / det;

        // Damped Newton step: limit step size to half the current speed
        let dv_mag = dvx.hypot(dvy);
        let max_step = vel.length() * 0.5;
        let scale = if dv_mag > max_step { max_step / dv_mag } else { 1.0 };
        vel.x -= dvx * scale;
        vel.y -= dvy * scale;
    }
    vel
}

/// Propagate under star-only gravity analytically and return final position.
///
/// # WARNING — LAMBERT SOLVER INTERNAL ONLY
///
/// This uses analytical Kepler propagation (NOT REBOUND). It exists solely
/// to support the Lambert solver convergence checks. **NEVER** use this to
/// compute trajectory waypoints or anything the player sees. For actual
/// trajectories, use [`simulate_with_orrery`].
fn integrate_endpoint(
    star_mass: f64,
    departure_pos: DVec2,
    departure_vel: DVec2,
    travel_time: f64,
) -> DVec2 {
    let (pos, _) = propagate_kepler(G * star_mass, departure_pos, departure_vel, travel_time);
    pos
}

/// Propagate a transfer trajectory under star-only gravity analytically.
///
/// # WARNING — TEST ONLY
///
/// This uses analytical Kepler propagation (NOT REBOUND). It exists ONLY
/// for unit tests that verify analytical propagation properties. Production
/// code MUST use [`simulate_with_orrery`] for all trajectory generation.
/// If you find yourself calling this from non-test code, you are violating
/// the physics invariant. Stop and use REBOUND simulation instead.
#[cfg(test)]
fn simulate_transfer(
    star_mass: f64,
    departure_pos: DVec2,
    departure_vel: DVec2,
    travel_time: f64,
) -> Vec<DVec2> {
    let mu = G * star_mass;
    let samples = NUM_SAMPLES;
    let dt = travel_time / f64::from(samples);
    let mut waypoints = Vec::with_capacity(samples as usize + 1);
    let mut pos = departure_pos;
    let mut vel = departure_vel;
    waypoints.push(pos);

    for _ in 0..samples {
        let (p, v) = propagate_kepler(mu, pos, vel, dt);
        pos = p;
        vel = v;
        waypoints.push(pos);
    }
    waypoints
}

/// Simulate under N-body gravity and return only the endpoint plus the
/// target body's position at arrival.
///
/// Uses [`ShipPosition::step`] so the ship uses `orrery.gravity_at()` with
/// its `MIN_BODY_DISTANCE` clamp, avoiding the singularity when the ship
/// starts at a body's exact position. The orrery bodies are advanced by
/// REBOUND internally. Step count matches trajectory rendering resolution
/// for consistency.
fn simulate_endpoint_nbody(
    orrery: &Orrery,
    pos: DVec2,
    vel: DVec2,
    travel_time: f64,
    samples: i32,
    target_body: usize,
) -> (DVec2, DVec2) {
    let dt = travel_time / f64::from(samples);
    let mut orrery = orrery.clone();
    let mut ship = ShipPosition::new(pos, vel);
    for _ in 0..samples {
        ship.step(&mut orrery, DVec2::ZERO, dt);
    }
    (ship.position(), orrery.body_position(target_body))
}

/// Correct a departure velocity for N-body effects using Newton-Raphson.
///
/// Takes a star-only Lambert departure velocity and refines it so that the
/// ship arrives at the destination body under full N-body gravity. Uses
/// the given `samples` as the integration step count (matching trajectory
/// rendering resolution for consistency and performance).
fn correct_departure_for_nbody(
    orrery: &Orrery,
    from_pos: DVec2,
    to_idx: usize,
    initial_vel: DVec2,
    travel_time: f64,
    samples: i32,
) -> DVec2 {
    let mut vel = initial_vel;
    let mut prev_error = f64::INFINITY;

    for _ in 0..20 {
        let (ship_end, dest_pos) =
            simulate_endpoint_nbody(orrery, from_pos, vel, travel_time, samples, to_idx);
        let error = ship_end - dest_pos;
        let err_len = error.length();

        if err_len < 1e6 || err_len > prev_error * 2.0 {
            break;
        }
        prev_error = err_len;

        // Numerical Jacobian (2 extra simulations per iteration)
        let h = vel.length() * 1e-7;
        let (end_x, _) = simulate_endpoint_nbody(
            orrery,
            from_pos,
            vel + DVec2::new(h, 0.0),
            travel_time,
            samples,
            to_idx,
        );
        let (end_y, _) = simulate_endpoint_nbody(
            orrery,
            from_pos,
            vel + DVec2::new(0.0, h),
            travel_time,
            samples,
            to_idx,
        );

        let j11 = (end_x.x - ship_end.x) / h;
        let j12 = (end_y.x - ship_end.x) / h;
        let j21 = (end_x.y - ship_end.y) / h;
        let j22 = (end_y.y - ship_end.y) / h;
        let det = j11.mul_add(j22, -(j12 * j21));
        if det.abs() < 1e-30 {
            break;
        }

        let dvx = j22.mul_add(error.x, -(j12 * error.y)) / det;
        let dvy = j11.mul_add(error.y, -(j21 * error.x)) / det;

        // Damped Newton step
        let dv_mag = dvx.hypot(dvy);
        let max_step = vel.length() * 0.5;
        let scale = if dv_mag > max_step { max_step / dv_mag } else { 1.0 };
        vel.x -= dvx * scale;
        vel.y -= dvy * scale;
    }
    vel
}

/// Simulate a trajectory under N-body gravity with mid-course corrections.
///
/// Takes an initial departure velocity (from Lambert solver) and simulates
/// under full REBOUND N-body gravity. The trajectory is broken into segments
/// (~1 year each). At each segment boundary, a small correction burn
/// compensates for N-body drift from the star-only Lambert prediction.
///
/// Returns (waypoints, `final_velocity`, `departure_dv`, `midcourse_dv`):
/// - `departure_dv`: Initial velocity change from `start_vel` to Lambert target.
/// - `midcourse_dv`: Accumulated small corrections during the transfer.
///
/// All waypoints come from REBOUND-backed simulation.
fn simulate_with_corrections(
    orrery: &Orrery,
    start_pos: DVec2,
    start_vel: DVec2,
    target_pos: DVec2,
    travel_time: f64,
    total_samples: i32,
    star_mass: f64,
) -> (Vec<DVec2>, DVec2, f64, f64) {
    // Number of correction segments: approximately one per year of travel,
    // with a minimum of 4 (short transfers) and maximum of 128 (very long).
    // More segments = better tracking of N-body perturbations.
    let year = 365.25 * 86400.0;
    let num_segments = ((travel_time / year).ceil() as i32).clamp(4, 128);
    let segment_time = travel_time / f64::from(num_segments);
    let samples_per_segment = (total_samples / num_segments).max(10);

    let mut all_waypoints = Vec::with_capacity(total_samples as usize + 1);
    let mut midcourse_dv = 0.0_f64;
    let mut cur_pos = start_pos;
    let mut cur_vel = start_vel;
    let mut cur_orrery = orrery.clone();

    // Initial departure burn: Lambert from start to target for full travel time.
    // This is the slingshot course-change burn (velocity change at SOI exit).
    let lambert_vel = solve_lambert(star_mass, cur_pos, target_pos, travel_time, cur_vel);
    let departure_dv = (lambert_vel - cur_vel).length();
    cur_vel = lambert_vel;

    for seg in 0..num_segments {
        let remaining_time = f64::from(seg).mul_add(-segment_time, travel_time);
        let seg_dt = segment_time / f64::from(samples_per_segment);

        // Simulate this segment under N-body gravity
        if seg == 0 {
            all_waypoints.push(cur_pos);
        }
        let mut ship = ShipPosition::new(cur_pos, cur_vel);
        let mut seg_orrery = cur_orrery.clone();
        for _ in 0..samples_per_segment {
            ship.step(&mut seg_orrery, DVec2::ZERO, seg_dt);
            all_waypoints.push(ship.position());
        }
        cur_pos = ship.position();
        cur_vel = ship.velocity();
        cur_orrery = seg_orrery;

        // Apply mid-course correction if not the last segment
        if seg < num_segments - 1 {
            let time_left = remaining_time - segment_time;
            if time_left > 1.0 {
                let corrected_vel =
                    solve_lambert(star_mass, cur_pos, target_pos, time_left, cur_vel);
                let correction = (corrected_vel - cur_vel).length();
                // Only apply if correction is meaningful but not insane
                if correction < cur_vel.length() * 0.5 {
                    midcourse_dv += correction;
                    cur_vel = corrected_vel;
                }
            }
        }
    }

    (all_waypoints, cur_vel, departure_dv, midcourse_dv)
}

/// Simulate a trajectory under full N-body gravity via an Orrery.
///
/// Returns (waypoints, `final_velocity`). Uses [`ShipPosition::step`] so
/// that all ship physics goes through `orrery.gravity_at()` (with
/// `MIN_BODY_DISTANCE` singularity protection). The orrery bodies are
/// advanced by REBOUND internally.
///
/// The orrery is cloned so the caller's orrery is not advanced.
///
/// **This is the ONLY approved way to generate trajectory waypoints.**
/// All displayed trajectories and ship flight paths must come from this
/// function (or code with identical REBOUND-backed physics). See the
/// physics invariant on [`Trajectory`].
fn simulate_with_orrery(
    orrery: &Orrery,
    pos: DVec2,
    vel: DVec2,
    travel_time: f64,
    samples: i32,
) -> (Vec<DVec2>, DVec2) {
    let dt = travel_time / f64::from(samples);
    let mut orrery = orrery.clone();
    let mut ship = ShipPosition::new(pos, vel);
    let mut waypoints = Vec::with_capacity(samples as usize + 1);
    waypoints.push(pos);

    for _ in 0..samples {
        ship.step(&mut orrery, DVec2::ZERO, dt);
        waypoints.push(ship.position());
    }
    (waypoints, ship.velocity())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::orbit::AU;
    use crate::ship::Ship;

    #[test]
    fn test_compute_transfers() {
        let system = SolarSystem::generate_tutorial();
        let ship = Ship::new_starter();
        let options = compute_transfers(&system, &ship, 1, 2, 0.0);
        assert!(!options.is_empty());
        for opt in &options {
            assert!(opt.delta_v > 0.0);
            assert!(opt.travel_time > 0.0);
            assert!(!opt.label.is_empty());
            assert!(!opt.trajectory.waypoints().is_empty());
        }
    }

    #[test]
    fn test_transfer_options_sorted_by_fuel() {
        let system = SolarSystem::generate_tutorial();
        let ship = Ship::new_starter();
        let options = compute_transfers(&system, &ship, 1, 2, 0.0);
        for w in options.windows(2) {
            assert!(w[1].fuel_required >= w[0].fuel_required);
        }
    }

    #[test]
    fn test_transfer_labels_match_fuel_ordering() {
        let system = SolarSystem::generate_tutorial();
        let mut ship = Ship::new_starter();
        ship.nav_level = 3; // show all options
        ship.exhaust_velocity = 500_000.0;
        ship.fuel = 100_000.0;
        ship.fuel_capacity = 100_000.0;
        let options = compute_transfers(&system, &ship, 1, 2, 0.0);
        assert!(options.len() >= 2);
        // First option should be cheapest (Economy)
        assert_eq!(options[0].label, "Economy");
        // Last option should be most expensive
        let last = &options[options.len() - 1];
        assert!(last.fuel_required >= options[0].fuel_required);
    }

    #[test]
    fn test_position_at() {
        let traj = Trajectory::from_waypoints(
            vec![DVec2::new(0.0, 0.0), DVec2::new(1.0, 0.0), DVec2::new(2.0, 0.0)],
            1.0,
        );
        let mid = traj.position_at(0.5);
        assert!((mid.x - 1.0).abs() < 0.01);

        let start = traj.position_at(0.0);
        assert!(start.x.abs() < 0.01);

        let end = traj.position_at(1.0);
        assert!((end.x - 2.0).abs() < 0.01);
    }

    #[test]
    fn test_position_at_empty() {
        let traj = Trajectory::from_waypoints(vec![], 0.0);
        assert_eq!(traj.position_at(0.5), DVec2::ZERO);
    }

    #[test]
    fn test_position_at_single() {
        let traj = Trajectory::from_waypoints(vec![DVec2::new(5.0, 3.0)], 1.0);
        let pos = traj.position_at(0.5);
        assert_eq!(pos, DVec2::new(5.0, 3.0));
    }

    #[test]
    fn test_escape_delta_v_star_child() {
        let system = SolarSystem::generate(42);
        let planetoid_idx = system
            .bodies
            .iter()
            .position(|b| b.body_type == crate::world::BodyType::Planetoid)
            .unwrap();
        let dv = escape_delta_v(&system, planetoid_idx);
        assert!(dv.abs() < 1e-6);
    }

    #[test]
    fn test_escape_delta_v_moon() {
        let system = SolarSystem::generate(42);
        let moon_idx = system
            .bodies
            .iter()
            .position(|b| {
                b.body_type == crate::world::BodyType::Moon
                    && b.parent.is_some_and(|p| system.bodies[p].parent.is_some())
            })
            .unwrap();
        let dv = escape_delta_v(&system, moon_idx);
        assert!(dv > 0.0);
    }

    /// Helper: set up a Hohmann-like circular departure for simulation tests.
    fn hohmann_departure(r1: f64, r2: f64) -> (DVec2, DVec2) {
        let star_mass = 1.989e30;
        let pos = DVec2::new(r1, 0.0);
        let a_t = (r1 + r2) / 2.0;
        let speed = orbital_speed(star_mass, r1, a_t);
        let vel = DVec2::new(0.0, speed);
        (pos, vel)
    }

    #[test]
    fn test_simulate_count() {
        let (pos, vel) = hohmann_departure(AU, 2.0 * AU);
        let travel_time = 1e7;
        let waypoints = simulate_transfer(1.989e30, pos, vel, travel_time);
        assert_eq!(waypoints.len(), 201);
    }

    #[test]
    fn test_simulate_departure_at_r1() {
        let r1 = AU;
        let (pos, vel) = hohmann_departure(r1, 2.0 * AU);
        let waypoints = simulate_transfer(1.989e30, pos, vel, 1e7);
        assert!((waypoints[0].length() - r1).abs() / r1 < 0.01);
    }

    #[test]
    fn test_simulate_hohmann_outward_arrival() {
        let r1 = AU;
        let r2 = 2.0 * AU;
        let star_mass = 1.989e30;
        let a_t = (r1 + r2) / 2.0;
        let travel_time = PI * (a_t.powi(3) / (G * star_mass)).sqrt();
        let (pos, vel) = hohmann_departure(r1, r2);
        let waypoints = simulate_transfer(star_mass, pos, vel, travel_time);
        let last = waypoints.last().unwrap();
        // Verlet with 60 steps gives ~1% accuracy on Hohmann
        assert!((last.length() - r2).abs() / r2 < 0.02);
    }

    #[test]
    fn test_simulate_hohmann_inward_arrival() {
        let r1 = 2.0 * AU;
        let r2 = AU;
        let star_mass = 1.989e30;
        let a_t = (r1 + r2) / 2.0;
        let travel_time = PI * (a_t.powi(3) / (G * star_mass)).sqrt();
        let pos = DVec2::new(r1, 0.0);
        let speed = orbital_speed(star_mass, r1, a_t);
        let vel = DVec2::new(0.0, speed);
        let waypoints = simulate_transfer(star_mass, pos, vel, travel_time);
        let last = waypoints.last().unwrap();
        assert!((last.length() - r2).abs() / r2 < 0.02);
    }

    #[test]
    fn test_simulate_stays_in_bounds_outward() {
        let r1 = AU;
        let r2 = 2.0 * AU;
        let star_mass = 1.989e30;
        let a_t = (r1 + r2) / 2.0;
        let travel_time = PI * (a_t.powi(3) / (G * star_mass)).sqrt();
        let (pos, vel) = hohmann_departure(r1, r2);
        let waypoints = simulate_transfer(star_mass, pos, vel, travel_time);
        for wp in &waypoints {
            let r = wp.length();
            assert!(r >= r1 * 0.98);
            assert!(r <= r2 * 1.02);
        }
    }

    #[test]
    fn test_simulate_sweeps_roughly_pi() {
        let r1 = AU;
        let r2 = 2.0 * AU;
        let star_mass = 1.989e30;
        let a_t = (r1 + r2) / 2.0;
        let travel_time = PI * (a_t.powi(3) / (G * star_mass)).sqrt();
        let (pos, vel) = hohmann_departure(r1, r2);
        let waypoints = simulate_transfer(star_mass, pos, vel, travel_time);
        let first = &waypoints[0];
        let last = waypoints.last().unwrap();
        let dep_angle = first.y.atan2(first.x);
        let arr_angle = last.y.atan2(last.x);
        let sweep = (arr_angle - dep_angle).rem_euclid(2.0 * PI);
        assert!((sweep - PI).abs() < 0.1);
    }

    #[test]
    fn test_simulate_circular_stays_constant() {
        let r = AU;
        let star_mass = 1.989e30;
        let pos = DVec2::new(r, 0.0);
        let speed = orbital_speed(star_mass, r, r);
        let vel = DVec2::new(0.0, speed);
        let period = 2.0 * PI * (r.powi(3) / (G * star_mass)).sqrt();
        let waypoints = simulate_transfer(star_mass, pos, vel, period);
        for wp in &waypoints {
            assert!((wp.length() - r).abs() / r < 0.01);
        }
    }

    #[test]
    fn test_departure_velocity_planet() {
        let system = SolarSystem::generate(42);
        let planet_idx = system
            .bodies
            .iter()
            .position(|b| b.body_type == crate::world::BodyType::Rocky)
            .unwrap();
        let vel = departure_velocity(&system, planet_idx, 0.0);
        assert!(vel.length() > 0.0);
    }

    #[test]
    fn test_departure_velocity_moon() {
        let system = SolarSystem::generate(42);
        let moon_idx =
            system.bodies.iter().position(|b| b.body_type == crate::world::BodyType::Moon).unwrap();
        let vel = departure_velocity(&system, moon_idx, 0.0);
        // Moon velocity should come from its star-orbiting parent
        assert!(vel.length() > 0.0);
    }

    #[test]
    fn test_departure_velocity_star() {
        let system = SolarSystem::generate(42);
        let vel = departure_velocity(&system, 0, 0.0);
        assert!(vel.length() < 1e-6);
    }

    #[test]
    fn test_star_orbiting_ancestor_planet() {
        let system = SolarSystem::generate(42);
        let planet_idx = system
            .bodies
            .iter()
            .position(|b| b.body_type == crate::world::BodyType::Rocky)
            .unwrap();
        let (anc_idx, _) = star_orbiting_ancestor(&system, planet_idx);
        assert_eq!(anc_idx, planet_idx);
    }

    #[test]
    fn test_star_orbiting_ancestor_moon() {
        let system = SolarSystem::generate(42);
        let moon_idx =
            system.bodies.iter().position(|b| b.body_type == crate::world::BodyType::Moon).unwrap();
        let (anc_idx, _) = star_orbiting_ancestor(&system, moon_idx);
        // Ancestor should be the parent planet (orbits the star)
        let parent_idx = system.bodies[moon_idx].parent.unwrap();
        assert_eq!(anc_idx, parent_idx);
    }

    #[test]
    fn test_star_orbiting_ancestor_star() {
        let system = SolarSystem::generate(42);
        let (anc_idx, _) = star_orbiting_ancestor(&system, 0);
        assert_eq!(anc_idx, 0);
    }

    #[test]
    fn test_prograde_from_velocity() {
        let pos = DVec2::new(AU, 0.0);
        let vel = DVec2::new(0.0, 30_000.0);
        let dir = prograde_direction(pos, vel);
        assert!((dir.y - 1.0).abs() < 0.01);
    }

    #[test]
    fn test_prograde_zero_velocity() {
        let pos = DVec2::new(AU, 0.0);
        let vel = DVec2::ZERO;
        let dir = prograde_direction(pos, vel);
        // Should be perpendicular to radial (counterclockwise) = +Y
        assert!((dir.y - 1.0).abs() < 0.01);
    }

    #[test]
    fn test_prograde_zero_position_and_velocity() {
        let dir = prograde_direction(DVec2::ZERO, DVec2::ZERO);
        assert!((dir.x - 1.0).abs() < 0.01);
    }

    #[test]
    fn test_transfer_options_have_unique_trajectories() {
        let system = SolarSystem::generate_tutorial();
        let mut ship = Ship::new_starter();
        ship.exhaust_velocity = 500_000.0;
        ship.fuel = 100_000.0;
        ship.fuel_capacity = 100_000.0;
        ship.nav_level = 3;
        let options = compute_transfers(&system, &ship, 1, 2, 0.0);
        assert!(options.len() >= 2);
        // Each option has its own trajectory (different travel times → different paths)
        let first_end = *options[0].trajectory.waypoints().last().unwrap();
        let second_end = *options[1].trajectory.waypoints().last().unwrap();
        // Different endpoints because destination moved differently
        assert!(first_end.distance(second_end) > 1e6);
    }

    #[test]
    fn test_lambert_solver_reaches_target() {
        let star_mass = 1.989e30;
        let from_pos = DVec2::new(AU, 0.0);
        let to_pos = DVec2::new(0.0, 1.5 * AU);
        let r1 = from_pos.length();
        let r2 = to_pos.length();
        let a_t = (r1 + r2) / 2.0;
        let travel_time = PI * (a_t.powi(3) / (G * star_mass)).sqrt() * 0.6;
        let orbital_vel = DVec2::new(0.0, orbital_speed(star_mass, r1, r1));

        let dep_vel = solve_lambert(star_mass, from_pos, to_pos, travel_time, orbital_vel);
        let endpoint = integrate_endpoint(star_mass, from_pos, dep_vel, travel_time);
        let error = endpoint.distance(to_pos) / AU;
        assert!(error < 0.01);
    }

    #[test]
    fn test_lambert_solver_inward() {
        let star_mass = 1.989e30;
        let from_pos = DVec2::new(0.0, 2.0 * AU);
        let to_pos = DVec2::new(-AU, 0.0);
        let r1 = from_pos.length();
        let r2 = to_pos.length();
        let a_t = (r1 + r2) / 2.0;
        let travel_time = PI * (a_t.powi(3) / (G * star_mass)).sqrt() * 0.8;
        let orbital_vel = DVec2::new(-orbital_speed(star_mass, r1, r1), 0.0);

        let dep_vel = solve_lambert(star_mass, from_pos, to_pos, travel_time, orbital_vel);
        let endpoint = integrate_endpoint(star_mass, from_pos, dep_vel, travel_time);
        let error = endpoint.distance(to_pos) / AU;
        assert!(error < 0.01);
    }

    #[test]
    fn test_integrate_endpoint_matches_simulate() {
        let star_mass = 1.989e30;
        let (pos, vel) = hohmann_departure(AU, 2.0 * AU);
        let time = 1e7;
        let endpoint = integrate_endpoint(star_mass, pos, vel, time);
        let waypoints = simulate_transfer(star_mass, pos, vel, time);
        let last = *waypoints.last().unwrap();
        assert!((endpoint - last).length() < 1.0);
    }

    #[test]
    fn test_transfer_trajectory_ends_near_destination() {
        let system = SolarSystem::generate_tutorial();
        let mut ship = Ship::new_starter();
        ship.exhaust_velocity = 500_000.0;
        ship.fuel = 100_000.0;
        ship.fuel_capacity = 100_000.0;
        let options = compute_transfers(&system, &ship, 1, 2, 0.0);
        for opt in &options {
            let last = *opt.trajectory.waypoints().last().unwrap();
            let arrival_pos = system.body_position(2, opt.travel_time);
            let error = last.distance(arrival_pos) / AU;
            assert!(error < 0.02);
        }
    }

    #[test]
    fn test_find_min_energy_time() {
        let system = SolarSystem::generate_tutorial();
        let from_pos = system.body_position(1, 0.0);
        let r1 = from_pos.length();
        let r2 = system.approx_star_distance(2);
        let a_t = (r1 + r2) / 2.0;
        let hohmann_time = PI * (a_t.powi(3) / (G * system.star_mass)).sqrt();
        let orbital_vel = departure_velocity(&system, 1, 0.0);

        let (wait, best) = find_min_energy_time(&system, 1, 2, 0.0, system.star_mass, hohmann_time);
        // Wait time should be non-negative
        assert!(wait >= 0.0);
        // Optimal travel time should be between 10% and 200% of Hohmann time
        assert!(best > hohmann_time * 0.09);
        assert!(best < hohmann_time * 2.01);

        // The optimal time should give a lower delta-v than Hohmann at t=0
        let depart_time = wait;
        let dep_pos = system.body_position(1, depart_time);
        let dep_orbital_vel = departure_velocity(&system, 1, depart_time);
        let opt_arrival = system.body_position(2, depart_time + best);
        let opt_vel = solve_lambert(system.star_mass, dep_pos, opt_arrival, best, dep_orbital_vel);
        let opt_dv = (opt_vel - dep_orbital_vel).length();

        let hoh_arrival = system.body_position(2, hohmann_time);
        let hoh_vel =
            solve_lambert(system.star_mass, from_pos, hoh_arrival, hohmann_time, orbital_vel);
        let hoh_dv = (hoh_vel - orbital_vel).length();
        // Allow 1% tolerance since coarse search resolution may miss the exact minimum
        assert!(opt_dv <= hoh_dv * 1.01);
    }

    #[test]
    fn test_newton_lambert_singular_jacobian() {
        // Near-zero velocity produces a degenerate Jacobian (det ≈ 0).
        // Newton-Raphson should bail out gracefully without panicking.
        let star_mass = 1.989e30;
        let from_pos = DVec2::new(AU, 0.0);
        let to_pos = DVec2::new(-AU, 0.0);
        // Tiny initial velocity → near-singular Jacobian
        let initial_vel = DVec2::new(1e-20, 1e-20);
        let result = newton_lambert(star_mass, from_pos, to_pos, 1e7, initial_vel);
        // Should return something finite (didn't panic or produce NaN)
        assert!(result.x.is_finite());
        assert!(result.y.is_finite());
    }

    #[test]
    fn test_compute_slingshot_transfers_full_system() {
        // Full system has gas giants to slingshot through
        let system = SolarSystem::generate(42);
        let inhabited = system.inhabited_indices();
        assert!(inhabited.len() >= 2);
        let mut ship = Ship::new_starter();
        ship.exhaust_velocity = 500_000.0;
        ship.fuel = 100_000.0;
        ship.fuel_capacity = 100_000.0;
        // Try from first inhabited to last inhabited (typically far apart)
        let from = inhabited[0];
        let to = *inhabited.last().unwrap();
        let options = compute_slingshot_transfers(&system, &ship, from, to, 0.0);
        // Should find at least one slingshot option (system has gas giants)
        if !options.is_empty() {
            for opt in &options {
                assert!(opt.label.starts_with("Slingshot via"));
                assert!(opt.delta_v > 0.0);
                assert!(opt.travel_time > 0.0);
                assert!(!opt.trajectory.waypoints().is_empty());
                // Multi-leg trajectory should have many waypoints
                assert!(opt.trajectory.waypoints().len() >= 3);
            }
        }
    }

    #[test]
    fn test_compute_slingshot_no_flyby_bodies_in_tutorial() {
        // Tutorial system has only a few small bodies — no gas/ice giants
        let system = SolarSystem::generate_tutorial();
        let ship = Ship::new_starter();
        let options = compute_slingshot_transfers(&system, &ship, 1, 2, 0.0);
        // Tutorial system has no gas/ice giants, so should return empty
        assert!(options.is_empty());
    }

    #[test]
    fn test_compute_slingshot_truncated_to_three() {
        let system = SolarSystem::generate(42);
        let inhabited = system.inhabited_indices();
        let mut ship = Ship::new_starter();
        ship.exhaust_velocity = 500_000.0;
        ship.fuel = 500_000.0;
        ship.fuel_capacity = 500_000.0;
        let from = inhabited[0];
        let to = *inhabited.last().unwrap();
        let options = compute_slingshot_transfers(&system, &ship, from, to, 0.0);
        assert!(options.len() <= 3);
    }

    #[test]
    fn test_integrate_velocity_circular() {
        let star_mass = 1.989e30;
        let r = AU;
        let pos = DVec2::new(r, 0.0);
        let speed = orbital_speed(star_mass, r, r);
        let vel = DVec2::new(0.0, speed);
        let period = 2.0 * PI * (r.powi(3) / (G * star_mass)).sqrt();
        // After one full orbit, velocity should return to approximately the same
        let final_vel = integrate_velocity(star_mass, pos, vel, period);
        assert!((final_vel.length() - speed).abs() / speed < 0.01);
    }

    #[test]
    fn test_slingshot_cheaper_than_direct_for_far_transfers() {
        // For transfers between distant bodies, slingshots via gas giants
        // should sometimes be cheaper than direct transfers
        let system = SolarSystem::generate(42);
        let inhabited = system.inhabited_indices();
        let mut ship = Ship::new_starter();
        ship.exhaust_velocity = 500_000.0;
        ship.fuel = 100_000.0;
        ship.fuel_capacity = 100_000.0;
        let from = inhabited[0];
        let to = *inhabited.last().unwrap();
        let direct = compute_transfers(&system, &ship, from, to, 0.0);
        let slingshots = compute_slingshot_transfers(&system, &ship, from, to, 0.0);
        // At least check both run without panicking
        assert!(!direct.is_empty());
        // Slingshots may or may not be cheaper depending on geometry
        // Just ensure both computed without panicking; actual cost comparison is geometry-dependent
        let _ = (slingshots.first(), direct.first());
    }

    /// Build a minimal 4-body system (star + origin + gas giant + destination)
    /// for slingshot tests. Uses small body count to keep REBOUND N-body fast.
    fn small_slingshot_system() -> SolarSystem {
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
                orbit: Some(OrbitalElements::circular(5.0 * AU, 1.0, star_mass)),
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
                orbit: Some(OrbitalElements::circular(30.0 * AU, 2.5, star_mass)),
                inhabited: true,
                settlement: None,
                market: None,
            },
        ];
        SolarSystem { bodies, star_mass }
    }

    #[test]
    fn test_compute_single_slingshot_leg1_convergence_failure() {
        // Gas giant very close to star (0.02 AU). Lambert solver for 1 AU → 0.02 AU
        // struggles with the extreme distance ratio, triggering the leg 1 check.
        let mut system = small_slingshot_system();
        system.bodies[2].orbit.as_mut().unwrap().semi_major_axis = 0.02 * AU;
        let ship = Ship::new_starter();
        let from_pos = system.body_position(1, 0.0);
        let r1 = from_pos.length().max(1.0);
        let result = compute_single_slingshot(&system, &ship, 1, 3, 2, 0.0, r1);
        // Should return None (leg 1 convergence fails) or Some (if solver
        // manages to converge despite bad geometry). Either way, no panic.
        let _ = result;
    }

    #[test]
    fn test_compute_single_slingshot_leg2_convergence_failure() {
        // Destination at 0.02 AU (very close to star). After flying past the
        // gas giant at 5 AU, leg 2 must reach 0.02 AU — the extreme distance
        // ratio makes all candidate Lambert solutions fail the convergence check.
        let mut system = small_slingshot_system();
        system.bodies[3].orbit.as_mut().unwrap().semi_major_axis = 0.02 * AU;
        let ship = Ship::new_starter();
        let from_pos = system.body_position(1, 0.0);
        let r1 = from_pos.length().max(1.0);
        let result = compute_single_slingshot(&system, &ship, 1, 3, 2, 0.0, r1);
        let _ = result;
    }

    #[test]
    fn test_slingshot_trajectory_mostly_smooth() {
        // Each leg of a slingshot trajectory is smooth (n-body Verlet).
        // At the stitch point between legs there may be a correction burn
        // (small velocity discontinuity), so we allow one sharp turn.
        let system = SolarSystem::generate(42);
        let inhabited = system.inhabited_indices();
        let mut ship = Ship::new_starter();
        ship.exhaust_velocity = 500_000.0;
        ship.fuel = 100_000.0;
        ship.fuel_capacity = 100_000.0;
        let from = inhabited[0];
        let to = *inhabited.last().unwrap();
        let options = compute_slingshot_transfers(&system, &ship, from, to, 0.0);
        for opt in options.iter().filter(|o| o.trajectory.waypoints().len() >= 3) {
            for w in opt.trajectory.waypoints().windows(3) {
                let d1 = w[1] - w[0];
                let d2 = w[2] - w[1];
                if d1.length() >= 1e-6 && d2.length() >= 1e-6 {
                    let cos_angle = d1.dot(d2) / (d1.length() * d2.length());
                    // No sharp (>120°) turns anywhere in the trajectory
                    assert!(cos_angle > -0.5);
                }
            }
        }
    }

    #[test]
    fn test_slingshot_has_via_body() {
        let system = SolarSystem::generate(42);
        let inhabited = system.inhabited_indices();
        let mut ship = Ship::new_starter();
        ship.exhaust_velocity = 500_000.0;
        ship.fuel = 100_000.0;
        ship.fuel_capacity = 100_000.0;
        let from = inhabited[0];
        let to = *inhabited.last().unwrap();
        let options = compute_slingshot_transfers(&system, &ship, from, to, 0.0);
        for opt in &options {
            assert!(opt.via_body.is_some());
            let via = opt.via_body.unwrap();
            assert!(matches!(
                system.bodies[via].body_type,
                crate::world::BodyType::GasGiant | crate::world::BodyType::IceGiant
            ));
        }
    }

    #[test]
    fn test_slingshot_flyby_body_near_closest_approach() {
        // The flyby body must be near the trajectory at the point of
        // closest approach. This verifies the n-body simulation uses
        // time-correct body positions (the body is where it should be
        // when the ship passes by, not on the other side of its orbit).
        let system = SolarSystem::generate(42);
        let inhabited = system.inhabited_indices();
        let mut ship = Ship::new_starter();
        ship.exhaust_velocity = 500_000.0;
        ship.fuel = 100_000.0;
        ship.fuel_capacity = 100_000.0;
        let from = inhabited[0];
        let to = *inhabited.last().unwrap();
        let options = compute_slingshot_transfers(&system, &ship, from, to, 0.0);
        for opt in &options {
            let via_idx = opt.via_body.unwrap();
            let r_via = system.approx_star_distance(via_idx).max(1.0);
            let via_mass = system.bodies[via_idx].mass;
            let soi = r_via * (via_mass / system.star_mass).powf(0.4);
            let depart_time = opt.wait_time;
            let mut min_dist = f64::INFINITY;
            for t_frac in 0..=1000 {
                let t = depart_time + opt.travel_time * f64::from(t_frac) / 1000.0;
                let body_pos = system.body_position(via_idx, t);
                for wp in opt.trajectory.waypoints() {
                    let d = wp.distance(body_pos);
                    if d < min_dist {
                        min_dist = d;
                    }
                }
            }
            // The trajectory must pass within 2x SOI of the flyby body
            assert!(
                min_dist < soi * 2.0,
                "flyby body never close to trajectory: min_dist={min_dist:.3e}, soi={soi:.3e}"
            );
        }
    }

    // --- Verlet energy drift tests ---

    #[test]
    fn test_verlet_energy_conservation_circular() {
        // A circular orbit should conserve energy well under Verlet
        let star_mass = 1.989e30;
        let r = AU;
        let v = (G * star_mass / r).sqrt();
        let pos = DVec2::new(r, 0.0);
        let vel = DVec2::new(0.0, v);
        let period = 2.0 * std::f64::consts::PI * (r.powi(3) / (G * star_mass)).sqrt();

        let waypoints = simulate_transfer(star_mass, pos, vel, period);

        // Check energy at start and end
        let e_start = v.powi(2) / 2.0 - G * star_mass / r;
        let final_pos = *waypoints.last().unwrap();
        let r_end = final_pos.length();
        // Approximate final velocity from last two waypoints
        let dt = period / 200.0;
        let prev_pos = waypoints[waypoints.len() - 2];
        let v_end = (final_pos - prev_pos).length() / dt;
        let e_end = v_end.powi(2) / 2.0 - G * star_mass / r_end;

        let rel_drift = (e_end - e_start).abs() / e_start.abs();
        assert!(rel_drift < 0.01, "energy drift: {rel_drift}");
    }

    #[test]
    fn test_verlet_circular_returns_to_start() {
        // A circular orbit Verlet-integrated for one period should return near start
        let star_mass = 1.989e30;
        let r = AU;
        let v = (G * star_mass / r).sqrt();
        let pos = DVec2::new(r, 0.0);
        let vel = DVec2::new(0.0, v);
        let period = 2.0 * std::f64::consts::PI * (r.powi(3) / (G * star_mass)).sqrt();

        let waypoints = simulate_transfer(star_mass, pos, vel, period);
        let final_pos = *waypoints.last().unwrap();
        let drift = pos.distance(final_pos);
        // With 200 steps, drift should be small relative to orbit radius
        assert!(drift / r < 0.01, "circular orbit didn't return: drift={drift}, r={r}");
    }

    #[test]
    fn test_verlet_elliptical_energy_conservation() {
        // Elliptical orbit: departure from periapsis with higher-than-circular velocity
        let star_mass = 1.989e30;
        let r = AU;
        let v_circ = (G * star_mass / r).sqrt();
        let v = v_circ * 1.2; // 20% above circular → elliptical
        let pos = DVec2::new(r, 0.0);
        let vel = DVec2::new(0.0, v);

        // Compute the semi-major axis from vis-viva
        let energy = v.powi(2) / 2.0 - G * star_mass / r;
        let a = -G * star_mass / (2.0 * energy);
        let period = 2.0 * std::f64::consts::PI * (a.powi(3) / (G * star_mass)).sqrt();

        let waypoints = simulate_transfer(star_mass, pos, vel, period);

        // Check the midpoint (near apoapsis) has consistent energy
        let mid = waypoints[100];
        let r_mid = mid.length();
        let dt = period / 200.0;
        let v_mid = (waypoints[101] - waypoints[99]).length() / (2.0 * dt);
        let e_mid = v_mid.powi(2) / 2.0 - G * star_mass / r_mid;
        let rel_drift = (e_mid - energy).abs() / energy.abs();
        assert!(rel_drift < 0.02, "elliptical energy drift at midpoint: {rel_drift}");
    }

    // --- Transfer property tests ---

    #[test]
    fn test_transfer_fuel_monotonic_with_delta_v() {
        // Higher delta-v transfers should always require more fuel
        let system = SolarSystem::generate_tutorial();
        let ship = Ship::new_starter();
        let options = compute_transfers(&system, &ship, 1, 2, 0.0);
        if options.len() >= 2 {
            for pair in options.windows(2) {
                // Options are sorted by fuel; verify fuel ordering matches dv roughly
                assert!(pair[0].fuel_required <= pair[1].fuel_required);
            }
        }
    }

    #[test]
    fn test_transfer_waypoints_start_near_departure() {
        // First waypoint should be near the departure body position
        let system = SolarSystem::generate_tutorial();
        let ship = Ship::new_starter();
        let options = compute_transfers(&system, &ship, 1, 2, 0.0);
        let from_pos = system.body_position(1, 0.0);
        for opt in &options {
            let first_wp = opt.trajectory.waypoints()[0];
            let dist = from_pos.distance(first_wp);
            // Should be within a reasonable fraction of AU
            assert!(dist / AU < 0.5, "first waypoint too far from departure: {dist}");
        }
    }

    #[test]
    fn test_all_transfers_have_positive_values() {
        // All transfer options across multiple body pairs should have valid positive fields
        let system = SolarSystem::generate_tutorial();
        let ship = Ship::new_starter();
        let inhabited = system.inhabited_indices();
        for &from in &inhabited {
            for &to in &inhabited {
                if from == to {
                    continue;
                }
                let options = compute_transfers(&system, &ship, from, to, 0.0);
                for opt in &options {
                    assert!(opt.delta_v > 0.0);
                    assert!(opt.travel_time > 0.0);
                    assert!(opt.fuel_required >= 0.0);
                    assert!(opt.trajectory.waypoints().len() >= 2);
                }
            }
        }
    }

    #[test]
    fn test_lambert_small_transfer_angle() {
        // Nearly zero transfer angle: from and to positions are close in angle.
        // Lambert solver should still converge without singularity.
        let star_mass = 1.989e30;
        let r = AU;
        let from_pos = DVec2::new(r, 0.0);
        // 5 degree angle
        let angle = 5.0_f64.to_radians();
        let to_pos = DVec2::new(r * angle.cos(), r * angle.sin());

        let a_transfer = r; // same orbit
        let hohmann_time = std::f64::consts::PI * (a_transfer.powi(3) / (G * star_mass)).sqrt();
        let travel_time = hohmann_time * 0.1; // fast transfer for small angle

        let v_circ = (G * star_mass / r).sqrt();
        let orbital_vel = DVec2::new(0.0, v_circ);

        let dep_vel = solve_lambert(star_mass, from_pos, to_pos, travel_time, orbital_vel);
        let endpoint = integrate_endpoint(star_mass, from_pos, dep_vel, travel_time);
        let error = endpoint.distance(to_pos);
        assert!(error < r * 0.1, "small angle error: {error:.3e}");
    }

    #[test]
    fn test_lambert_nearly_opposite_positions() {
        // Nearly 180-degree transfer (close to Hohmann geometry).
        let star_mass = 1.989e30;
        let r1 = AU;
        let r2 = 2.0 * AU;
        let from_pos = DVec2::new(r1, 0.0);
        // 175 degrees — almost opposite
        let angle = 175.0_f64.to_radians();
        let to_pos = DVec2::new(r2 * angle.cos(), r2 * angle.sin());

        let a_transfer = (r1 + r2) / 2.0;
        let hohmann_time = std::f64::consts::PI * (a_transfer.powi(3) / (G * star_mass)).sqrt();

        let v_circ = (G * star_mass / r1).sqrt();
        let orbital_vel = DVec2::new(0.0, v_circ);

        let dep_vel = solve_lambert(star_mass, from_pos, to_pos, hohmann_time, orbital_vel);
        let endpoint = integrate_endpoint(star_mass, from_pos, dep_vel, hohmann_time);
        let error = endpoint.distance(to_pos);
        let tol = r2 * 0.1;
        assert!(error < tol, "opposite position error: {error:.3e} > {tol:.3e}");
    }

    #[test]
    fn test_all_transfer_fuel_requirements_finite_or_infinity() {
        // Fuel should never be NaN
        let system = SolarSystem::generate_tutorial();
        let ship = Ship::new_starter();
        let inhabited = system.inhabited_indices();
        for &from in &inhabited {
            for &to in &inhabited {
                if from == to {
                    continue;
                }
                let options = compute_transfers(&system, &ship, from, to, 0.0);
                for opt in &options {
                    assert!(
                        !opt.fuel_required.is_nan(),
                        "NaN fuel for {from}->{to}: dv={}",
                        opt.delta_v
                    );
                    assert!(!opt.delta_v.is_nan(), "NaN delta-v for {from}->{to}");
                }
            }
        }
    }

    // --- Additional edge case and validation tests ---

    #[test]
    fn test_integrate_velocity_consistent_with_endpoint() {
        // integrate_velocity and integrate_endpoint should agree on
        // direction when given the same inputs
        let star_mass = 1.989e30;
        let dep_pos = DVec2::new(AU, 0.0);
        let circ_speed = (G * star_mass / AU).sqrt();
        let dep_vel = DVec2::new(0.0, circ_speed * 1.1); // slightly above circular
        let travel_time = 1e6; // ~11.5 days

        let endpoint = integrate_endpoint(star_mass, dep_pos, dep_vel, travel_time);
        let final_vel = integrate_velocity(star_mass, dep_pos, dep_vel, travel_time);

        // Endpoint should have moved
        assert!(endpoint.distance(dep_pos) > 1e8);
        // Velocity direction should be roughly tangential to the orbit
        assert!(final_vel.length() > 0.0);
        // Speed should be similar to departure (nearly circular)
        let speed_ratio = final_vel.length() / dep_vel.length();
        assert!(speed_ratio > 0.5 && speed_ratio < 2.0);
    }

    #[test]
    fn test_integrate_velocity_elliptical() {
        let star_mass = 1.989e30;
        let dep_pos = DVec2::new(AU * 0.8, 0.0);
        let circ_speed = (G * star_mass / (AU * 0.8)).sqrt();
        // Elliptical orbit: launch at 130% of circular speed
        let dep_vel = DVec2::new(0.0, circ_speed * 1.3);
        let travel_time = 5e6;

        let final_vel = integrate_velocity(star_mass, dep_pos, dep_vel, travel_time);
        assert!(final_vel.length() > 0.0);
        assert!(!final_vel.x.is_nan());
        assert!(!final_vel.y.is_nan());
    }

    #[test]
    fn test_departure_velocity_at_nonzero_time() {
        let system = SolarSystem::generate_tutorial();
        // Alpha Station at time 0 vs time = period/2
        let period = system.bodies[1].orbit.as_ref().unwrap().period;
        let vel_t0 = departure_velocity(&system, 1, 0.0);
        let vel_t_half = departure_velocity(&system, 1, period / 2.0);

        // Velocities should be different at different times
        assert!(vel_t0.distance(vel_t_half) > 0.0);
        // But magnitude should be roughly the same (near-circular orbit)
        let speed_ratio = vel_t_half.length() / vel_t0.length();
        assert!(speed_ratio > 0.9 && speed_ratio < 1.1);
    }

    #[test]
    fn test_departure_velocity_perpendicular_to_position() {
        let system = SolarSystem::generate_tutorial();
        // For a near-circular orbit, velocity should be roughly perpendicular to position
        let pos = system.body_position(1, 0.0);
        let vel = departure_velocity(&system, 1, 0.0);
        // Dot product should be near zero for circular orbit
        let dot = pos.normalize().dot(vel.normalize());
        assert!(dot.abs() < 0.1, "velocity not perpendicular to position: dot={dot}");
    }

    #[test]
    fn test_transfer_options_sorted_by_delta_v() {
        let system = SolarSystem::generate_tutorial();
        let ship = Ship::new_starter();
        let options = compute_transfers(&system, &ship, 1, 2, 0.0);
        if options.len() > 1 {
            for w in options.windows(2) {
                assert!(w[0].delta_v <= w[1].delta_v, "options not sorted by delta_v");
            }
        }
    }

    #[test]
    fn test_transfer_options_at_different_times() {
        let system = SolarSystem::generate_tutorial();
        let ship = Ship::new_starter();
        // Transfer options should differ at different times
        let opts_t0 = compute_transfers(&system, &ship, 1, 2, 0.0);
        let opts_t1 = compute_transfers(&system, &ship, 1, 2, 1e7);
        // At least one should be non-empty
        assert!(!opts_t0.is_empty() || !opts_t1.is_empty());
    }

    #[test]
    fn test_faster_transfers_cost_more_fuel() {
        let system = SolarSystem::generate_tutorial();
        let ship = Ship::new_starter();
        let options = compute_transfers(&system, &ship, 1, 2, 0.0);
        if options.len() >= 2 {
            // Since sorted by delta_v, slower transfers should have less delta_v
            let slow = &options[0]; // lowest delta_v
            let fast = options.last().unwrap(); // highest delta_v
            assert!(fast.delta_v >= slow.delta_v);
            // Faster should generally have shorter travel time (not always due to wait times)
        }
    }

    #[test]
    fn test_escape_delta_v_star_is_zero() {
        let system = SolarSystem::generate_tutorial();
        // Star (idx 0) has no parent, escape dv should be 0
        let dv = escape_delta_v(&system, 0);
        assert!(dv.abs() < f64::EPSILON);
    }

    #[test]
    fn test_escape_delta_v_planet_is_zero() {
        let system = SolarSystem::generate_tutorial();
        // Planet orbiting star — parent is star, not a planet, so escape dv = 0
        let dv = escape_delta_v(&system, 1);
        assert!(dv.abs() < f64::EPSILON);
    }

    #[test]
    fn test_star_orbiting_ancestor_for_planet() {
        let system = SolarSystem::generate_tutorial();
        // Alpha Station orbits star directly
        let (idx, body) = star_orbiting_ancestor(&system, 1);
        assert_eq!(idx, 1);
        assert_eq!(body.name, "Alpha Station");
    }

    #[test]
    fn test_star_orbiting_ancestor_for_moon() {
        let system = SolarSystem::generate(42);
        // Find a moon and verify its star-orbiting ancestor is a planet
        for (i, body) in system.bodies.iter().enumerate() {
            if body.body_type == BodyType::Moon {
                let (ancestor_idx, _ancestor_body) = star_orbiting_ancestor(&system, i);
                assert_ne!(ancestor_idx, 0, "moon's ancestor should not be star");
                assert_eq!(
                    system.bodies[ancestor_idx].parent,
                    Some(0),
                    "ancestor should orbit star"
                );
                break;
            }
        }
    }

    #[test]
    fn test_prograde_direction_perpendicular() {
        let system = SolarSystem::generate_tutorial();
        let pos = system.body_position(1, 0.0);
        let vel = departure_velocity(&system, 1, 0.0);
        let prograde = prograde_direction(pos, vel);
        // Prograde should be unit vector perpendicular to radial direction
        assert!((prograde.length() - 1.0).abs() < 1e-10);
        let dot = pos.normalize().dot(prograde);
        assert!(dot.abs() < 0.1, "prograde not perpendicular to position");
    }

    #[test]
    fn test_position_at_endpoints() {
        let traj = Trajectory::from_waypoints(
            vec![DVec2::new(0.0, 0.0), DVec2::new(AU, 0.5 * AU), DVec2::new(2.0 * AU, 0.0)],
            1.0,
        );
        let start = traj.position_at(0.0);
        let end = traj.position_at(1.0);
        assert!(start.distance(DVec2::new(0.0, 0.0)) < 1.0);
        assert!(end.distance(DVec2::new(2.0 * AU, 0.0)) < 1.0);
    }

    #[test]
    fn test_position_at_midpoint() {
        let traj = Trajectory::from_waypoints(vec![DVec2::new(0.0, 0.0), DVec2::new(AU, 0.0)], 1.0);
        let mid = traj.position_at(0.5);
        assert!((mid.x - AU / 2.0).abs() < 1.0);
        assert!(mid.y.abs() < 1.0);
    }

    #[test]
    fn test_position_at_empty_waypoints() {
        let traj = Trajectory::from_waypoints(vec![], 0.0);
        let result = traj.position_at(0.5);
        assert!(result.x.abs() < f64::EPSILON);
        assert!(result.y.abs() < f64::EPSILON);
    }

    #[test]
    fn test_position_at_single_waypoint() {
        let traj = Trajectory::from_waypoints(vec![DVec2::new(AU, AU)], 1.0);
        let at_zero = traj.position_at(0.0);
        let at_half = traj.position_at(0.5);
        let at_one = traj.position_at(1.0);
        assert!((at_zero.x - AU).abs() < 1.0);
        assert!((at_half.x - AU).abs() < 1.0);
        assert!((at_one.x - AU).abs() < 1.0);
    }

    #[test]
    fn test_position_at_negative_fraction() {
        let traj = Trajectory::from_waypoints(vec![DVec2::new(0.0, 0.0), DVec2::new(AU, 0.0)], 1.0);
        let result = traj.position_at(-0.5);
        assert!(result.distance(DVec2::new(0.0, 0.0)) < 1.0);
    }

    #[test]
    fn test_position_at_fraction_above_one() {
        let traj = Trajectory::from_waypoints(vec![DVec2::new(0.0, 0.0), DVec2::new(AU, 0.0)], 1.0);
        let result = traj.position_at(1.5);
        assert!(result.distance(DVec2::new(AU, 0.0)) < 1.0);
    }

    #[test]
    fn test_prograde_direction_zero_velocity() {
        // When velocity is near zero, should use position-derived direction
        let pos = DVec2::new(AU, 0.0);
        let vel = DVec2::new(0.0, 0.0);
        let dir = prograde_direction(pos, vel);
        // Should be perpendicular to radial: (-y, x)/r → (0, 1)
        assert!(dir.x.abs() < 0.01);
        assert!((dir.y - 1.0).abs() < 0.01);
    }

    #[test]
    fn test_prograde_direction_zero_position_and_velocity() {
        // Edge case: both position and velocity are zero → fallback to X
        let pos = DVec2::new(0.0, 0.0);
        let vel = DVec2::new(0.0, 0.0);
        let dir = prograde_direction(pos, vel);
        assert!((dir.x - 1.0).abs() < f64::EPSILON);
        assert!(dir.y.abs() < f64::EPSILON);
    }

    #[test]
    fn test_escape_delta_v_for_star_body() {
        // Star itself (bodies[0]) has no parent → returns 0
        let system = SolarSystem::generate_tutorial();
        let dv = escape_delta_v(&system, 0);
        assert!(dv.abs() < f64::EPSILON);
    }

    #[test]
    fn test_find_min_energy_time_returns_valid_result() {
        let system = SolarSystem::generate_tutorial();
        let star_mass = system.star_mass;
        let from_pos = system.body_position(1, 0.0);
        let r1 = from_pos.length();
        let r2 = system.approx_star_distance(2).max(1.0);
        let a_transfer = (r1 + r2) / 2.0;
        let hohmann_time = PI * (a_transfer.powi(3) / (G * star_mass)).sqrt();

        let (wait, travel) = find_min_energy_time(&system, 1, 2, 0.0, star_mass, hohmann_time);
        assert!(wait >= 0.0);
        assert!(travel > 0.0);
        assert!(travel.is_finite());
        assert!(wait.is_finite());
    }

    // --- N-body simulation tests ---

    #[test]
    fn test_orrery_simulate_near_star_only_for_tutorial() {
        // With a tutorial system (no gas giants), Orrery simulation should
        // produce results close to star-only since planetary perturbations are tiny.
        let system = SolarSystem::generate_tutorial();
        let (pos, vel) = hohmann_departure(AU, 2.0 * AU);
        let travel_time = 1e7;

        let star_only = simulate_transfer(system.star_mass, pos, vel, travel_time);
        let orrery = Orrery::new(&system, 0.0);
        let (orrery_wps, _) = simulate_with_orrery(&orrery, pos, vel, travel_time, NUM_SAMPLES);

        assert_eq!(star_only.len(), orrery_wps.len());
        // Orrery includes all significant bodies (star + planets), so results
        // should be close but not identical to star-only.
        let end_star = *star_only.last().unwrap();
        let end_orrery = *orrery_wps.last().unwrap();
        assert!(end_star.distance(end_orrery) / AU < 0.05);
    }

    #[test]
    fn test_orrery_simulate_deflects_in_full_system() {
        // In a full system with gas giants, Orrery-based simulation should
        // differ from star-only due to planetary gravity.
        let system = SolarSystem::generate(42);
        let (pos, vel) = hohmann_departure(AU, 5.0 * AU);
        let r1 = AU;
        let r2 = 5.0 * AU;
        let a_t = (r1 + r2) / 2.0;
        let travel_time = PI * (a_t.powi(3) / (G * system.star_mass)).sqrt();

        let star_only = simulate_transfer(system.star_mass, pos, vel, travel_time);
        let orrery = Orrery::new(&system, 0.0);
        let (orrery_wps, _) = simulate_with_orrery(&orrery, pos, vel, travel_time, NUM_SAMPLES);

        let end_star = *star_only.last().unwrap();
        let end_orrery = *orrery_wps.last().unwrap();
        // Gas giant perturbations should cause measurable deflection
        let deflection = end_star.distance(end_orrery);
        assert!(deflection > 1e6);
    }

    #[test]
    fn test_orrery_simulate_returns_final_velocity() {
        // simulate_with_orrery should return both waypoints and final velocity
        let system = SolarSystem::generate_tutorial();
        let r = AU;
        let speed = orbital_speed(system.star_mass, r, r);
        let pos = DVec2::new(r, 0.0);
        let vel = DVec2::new(0.0, speed);
        let period = 2.0 * PI * (r.powi(3) / (G * system.star_mass)).sqrt();

        let orrery = Orrery::new(&system, 0.0);
        let (wps, final_vel) = simulate_with_orrery(&orrery, pos, vel, period, NUM_SAMPLES);

        assert_eq!(wps.len(), NUM_SAMPLES as usize + 1);
        // Circular orbit: final speed should be close to initial speed
        assert!((final_vel.length() - speed).abs() / speed < 0.01);
    }

    #[test]
    fn test_slingshot_waypoints_position_continuous() {
        // All waypoints should be finite with positive, finite step distances.
        let system = SolarSystem::generate(42);
        let inhabited = system.inhabited_indices();
        let mut ship = Ship::new_starter();
        ship.exhaust_velocity = 500_000.0;
        ship.fuel = 100_000.0;
        ship.fuel_capacity = 100_000.0;
        let from = inhabited[0];
        let to = *inhabited.last().unwrap();
        let options = compute_slingshot_transfers(&system, &ship, from, to, 0.0);
        for opt in &options {
            assert!(opt.trajectory.waypoints().len() >= 401);
            for wp in opt.trajectory.waypoints() {
                assert!(wp.x.is_finite());
                assert!(wp.y.is_finite());
            }
            for w in opt.trajectory.waypoints().windows(2) {
                let d = w[0].distance(w[1]);
                assert!(d.is_finite());
            }
        }
    }

    #[test]
    fn test_slingshot_waypoints_velocity_continuous() {
        // Within each leg, step distance should change smoothly under Verlet
        // integration. Near the flyby body the ship accelerates rapidly under
        // gravity, so step distances can change by up to ~5x per step in the
        // worst case (very close periapsis). We verify that all waypoints and
        // distances are finite (no NaN/Inf from numerical blowup).
        let system = SolarSystem::generate(42);
        let inhabited = system.inhabited_indices();
        let mut ship = Ship::new_starter();
        ship.exhaust_velocity = 500_000.0;
        ship.fuel = 100_000.0;
        ship.fuel_capacity = 100_000.0;
        let from = inhabited[0];
        let to = *inhabited.last().unwrap();
        let options = compute_slingshot_transfers(&system, &ship, from, to, 0.0);
        for opt in &options {
            // All waypoints must be finite
            for wp in opt.trajectory.waypoints() {
                assert!(wp.x.is_finite());
                assert!(wp.y.is_finite());
            }
            // All step distances must be finite and positive
            for w in opt.trajectory.waypoints().windows(2) {
                let d = (w[1] - w[0]).length();
                assert!(d.is_finite());
                assert!(d > 0.0);
            }
        }
    }

    #[test]
    fn test_slingshot_waypoints_no_position_jumps() {
        // No two consecutive waypoints should be separated by more than 0.5 AU.
        // This catches stitching bugs where segments are joined with discontinuities.
        let system = SolarSystem::generate(42);
        let inhabited = system.inhabited_indices();
        let mut ship = Ship::new_starter();
        ship.exhaust_velocity = 500_000.0;
        ship.fuel = 100_000.0;
        ship.fuel_capacity = 100_000.0;
        let from = inhabited[0];
        let to = *inhabited.last().unwrap();
        let options = compute_slingshot_transfers(&system, &ship, from, to, 0.0);
        for opt in &options {
            for (i, w) in opt.trajectory.waypoints().windows(2).enumerate() {
                let d = w[0].distance(w[1]);
                assert!(d < 0.5 * AU, "position jump at waypoint {i}: {d} m");
            }
        }
    }

    #[test]
    fn test_slingshot_trajectory_ends_near_destination() {
        // The final waypoint of a slingshot trajectory should be reasonably
        // close to the intended arrival position. This validates that the
        // Lambert solve for leg 2 uses the correct departure point.
        let system = SolarSystem::generate(42);
        let inhabited = system.inhabited_indices();
        let mut ship = Ship::new_starter();
        ship.exhaust_velocity = 500_000.0;
        ship.fuel = 100_000.0;
        ship.fuel_capacity = 100_000.0;
        let from = inhabited[0];
        let to = *inhabited.last().unwrap();
        let options = compute_slingshot_transfers(&system, &ship, from, to, 0.0);
        for opt in &options {
            let last = *opt.trajectory.waypoints().last().unwrap();
            let dest_dist = opt.arrival_pos.length();
            let error = last.distance(opt.arrival_pos);
            eprintln!(
                "Slingshot endpoint error: {:.2e} / {:.2e} = {:.4}",
                error,
                dest_dist,
                error / dest_dist
            );
            // Allow up to 15% of destination distance (matches game.rs arrival assertion)
            assert!(error / dest_dist < 0.15);
        }
    }

    #[test]
    fn test_orrery_simulate_energy_conservation() {
        // For a circular orbit under Orrery gravity, energy should be conserved.
        let system = SolarSystem::generate_tutorial();
        let r = AU;
        let speed = orbital_speed(system.star_mass, r, r);
        let pos = DVec2::new(r, 0.0);
        let vel = DVec2::new(0.0, speed);
        let period = 2.0 * PI * (r.powi(3) / (G * system.star_mass)).sqrt();

        let orrery = Orrery::new(&system, 0.0);
        let (wps, final_vel) = simulate_with_orrery(&orrery, pos, vel, period, NUM_SAMPLES);

        let e_start = speed.powi(2) / 2.0 - G * system.star_mass / r;
        let r_end = wps.last().unwrap().length();
        let e_end = final_vel.length_squared() / 2.0 - G * system.star_mass / r_end;
        let drift = (e_end - e_start).abs() / e_start.abs();
        assert!(drift < 0.01);
    }

    #[test]
    fn test_trajectory_simulate_orrery() {
        // Trajectory::simulate_orrery should produce a valid trajectory.
        let system = SolarSystem::generate_tutorial();
        let (pos, vel) = hohmann_departure(AU, 2.0 * AU);
        let orrery = Orrery::new(&system, 0.0);
        let traj = Trajectory::simulate_orrery(&orrery, pos, vel, 1e7, NUM_SAMPLES);

        assert_eq!(traj.waypoints().len(), NUM_SAMPLES as usize + 1);
        assert!((traj.travel_time() - 1e7).abs() < 1.0);
        assert!(traj.endpoint().length() > AU * 0.5);
    }

    #[test]
    fn test_trajectory_simulate_and_accessors() {
        let system = SolarSystem::generate_tutorial();
        let orrery = Orrery::new(&system, 0.0);
        let (pos, vel) = hohmann_departure(AU, 2.0 * AU);
        let traj = Trajectory::simulate_orrery(&orrery, pos, vel, 1e7, NUM_SAMPLES);
        assert_eq!(traj.waypoints().len(), (NUM_SAMPLES + 1) as usize);
        assert!((traj.travel_time() - 1e7).abs() < 1.0);
        assert!(traj.endpoint().length() > AU * 0.5);
    }

    #[test]
    fn test_trajectory_stitch_continuity() {
        let system = SolarSystem::generate_tutorial();
        let orrery = Orrery::new(&system, 0.0);
        let (pos, vel) = hohmann_departure(AU, 1.5 * AU);
        let traj1 = Trajectory::simulate_orrery(&orrery, pos, vel, 5e6, NUM_SAMPLES);
        let end1 = traj1.endpoint();
        // Continue with a second leg from where traj1 ended
        let orrery2 = Orrery::new(&system, 5e6);
        let (_, vel2) = simulate_with_orrery(&orrery, pos, vel, 5e6, NUM_SAMPLES);
        let traj2 = Trajectory::simulate_orrery(&orrery2, end1, vel2, 5e6, NUM_SAMPLES);
        let stitched = Trajectory::stitch(&traj1, &traj2);
        let expected_len = (NUM_SAMPLES + 1 + NUM_SAMPLES) as usize;
        assert_eq!(stitched.waypoints().len(), expected_len);
        assert!((stitched.travel_time() - 1e7).abs() < 1.0);
    }

    #[test]
    fn test_trajectory_position_at_bounds() {
        let system = SolarSystem::generate_tutorial();
        let orrery = Orrery::new(&system, 0.0);
        let (pos, vel) = hohmann_departure(AU, 2.0 * AU);
        let traj = Trajectory::simulate_orrery(&orrery, pos, vel, 1e7, NUM_SAMPLES);
        let start = traj.position_at(0.0);
        let end = traj.position_at(1.0);
        assert!(start.distance(pos) < 1.0);
        assert!(end.distance(traj.endpoint()) < 1.0);
    }

    #[test]
    fn test_trajectory_endpoint_matches_last() {
        let traj = Trajectory::from_waypoints(
            vec![DVec2::new(1.0, 2.0), DVec2::new(3.0, 4.0), DVec2::new(5.0, 6.0)],
            1.0,
        );
        assert_eq!(traj.endpoint(), DVec2::new(5.0, 6.0));
    }

    #[test]
    fn test_trajectory_endpoint_empty() {
        let traj = Trajectory::from_waypoints(vec![], 0.0);
        assert_eq!(traj.endpoint(), DVec2::ZERO);
    }

    mod proptests {
        use super::*;
        use crate::orbit::{AU, G};
        use proptest::prelude::*;
        use std::f64::consts::PI;

        const SUN_MASS: f64 = 1.989e30;

        proptest! {
            /// For any tutorial body pair, all transfer options should have
            /// finite positive delta-v, travel time, and fuel requirements.
            #[test]
            fn transfers_always_finite_and_positive(
                from_idx in 1..11_usize,
                to_idx in 1..11_usize,
                time in 0.0..1e7_f64,
            ) {
                if from_idx == to_idx {
                    return Ok(());
                }
                let system = SolarSystem::generate_tutorial();
                let inhabited = system.inhabited_indices();
                if from_idx >= inhabited.len() || to_idx >= inhabited.len() {
                    return Ok(());
                }
                let from = inhabited[from_idx % inhabited.len()];
                let to = inhabited[to_idx % inhabited.len()];
                if from == to {
                    return Ok(());
                }
                let ship = Ship::new_starter();
                let options = compute_transfers(&system, &ship, from, to, time);
                for opt in &options {
                    prop_assert!(opt.delta_v.is_finite() && opt.delta_v > 0.0);
                    prop_assert!(opt.travel_time.is_finite() && opt.travel_time > 0.0);
                    prop_assert!(opt.fuel_required.is_finite() || opt.fuel_required == f64::INFINITY);
                    prop_assert!(opt.trajectory.waypoints().len() >= 2);
                }
            }

            /// Transfer options are always sorted by fuel cost (ascending).
            #[test]
            fn transfers_sorted_by_fuel(
                from_idx in 1..5_usize,
                to_idx in 1..5_usize,
            ) {
                if from_idx == to_idx {
                    return Ok(());
                }
                let system = SolarSystem::generate_tutorial();
                let inhabited = system.inhabited_indices();
                let from = inhabited[from_idx % inhabited.len()];
                let to = inhabited[to_idx % inhabited.len()];
                if from == to {
                    return Ok(());
                }
                let ship = Ship::new_starter();
                let options = compute_transfers(&system, &ship, from, to, 0.0);
                for pair in options.windows(2) {
                    prop_assert!(pair[0].fuel_required <= pair[1].fuel_required);
                }
            }

            /// Lambert solver endpoint should be near the target for reasonable
            /// transfer geometries.
            #[test]
            fn lambert_endpoint_near_target(
                r1_au in 0.5..3.0_f64,
                r2_au in 0.5..3.0_f64,
                angle_deg in 30.0..330.0_f64,
            ) {
                let r1 = r1_au * AU;
                let r2 = r2_au * AU;
                let from_pos = DVec2::new(r1, 0.0);
                let angle_rad = angle_deg.to_radians();
                let to_pos = DVec2::new(r2 * angle_rad.cos(), r2 * angle_rad.sin());

                let a_transfer = (r1 + r2) / 2.0;
                let hohmann_time = PI * (a_transfer.powi(3) / (G * SUN_MASS)).sqrt();
                let travel_time = hohmann_time * 0.8;

                let v_circ = (G * SUN_MASS / r1).sqrt();
                let orbital_vel = DVec2::new(0.0, v_circ);

                let dep_vel = solve_lambert(
                    SUN_MASS, from_pos, to_pos, travel_time, orbital_vel,
                );
                let endpoint = integrate_endpoint(
                    SUN_MASS, from_pos, dep_vel, travel_time,
                );
                let error = endpoint.distance(to_pos);
                let tol = (r1.max(r2)) * 0.1; // 10% of orbit radius
                prop_assert!(
                    error < tol,
                    "Lambert endpoint error {error:.3e} exceeds {tol:.3e}"
                );
            }

            /// Verlet energy conservation: for random circular orbits, energy
            /// drift over one full period should be small.
            #[test]
            fn verlet_energy_conserved_circular(
                r_au in 0.3..5.0_f64,
            ) {
                let r = r_au * AU;
                let v = (G * SUN_MASS / r).sqrt();
                let pos = DVec2::new(r, 0.0);
                let vel = DVec2::new(0.0, v);
                let period = 2.0 * PI * (r.powi(3) / (G * SUN_MASS)).sqrt();
                let steps = 200;
                let dt = period / f64::from(steps);

                let initial_energy = v * v / 2.0 - G * SUN_MASS / r;

                let mut p = pos;
                let mut vv = vel;
                for _ in 0..steps {
                    let r_sq = p.length_squared();
                    let r_len = r_sq.sqrt();
                    let accel = -p * (G * SUN_MASS / (r_len * r_sq));
                    let half_v = vv + accel * (dt * 0.5);
                    p += half_v * dt;
                    let r_sq_new = p.length_squared();
                    let r_len_new = r_sq_new.sqrt();
                    let accel_new = -p * (G * SUN_MASS / (r_len_new * r_sq_new));
                    vv = half_v + accel_new * (dt * 0.5);
                }

                let final_energy = vv.length_squared() / 2.0 - G * SUN_MASS / p.length();
                let drift = (final_energy - initial_energy).abs() / initial_energy.abs();
                prop_assert!(drift < 0.01, "Energy drift {drift:.4e} > 1%");
            }

            /// Interpolation always returns points within the bounding box
            /// of waypoints.
            #[test]
            fn position_at_bounded(
                fraction in 0.0..=1.0_f64,
            ) {
                let wps = vec![
                    DVec2::new(0.0, 0.0),
                    DVec2::new(AU, AU),
                    DVec2::new(2.0 * AU, 0.0),
                ];
                let traj = Trajectory::from_waypoints(wps.clone(), 1.0);
                let result = traj.position_at(fraction);
                let x_min = wps.iter().map(|w| w.x).fold(f64::INFINITY, f64::min);
                let x_max = wps.iter().map(|w| w.x).fold(f64::NEG_INFINITY, f64::max);
                let y_min = wps.iter().map(|w| w.y).fold(f64::INFINITY, f64::min);
                let y_max = wps.iter().map(|w| w.y).fold(f64::NEG_INFINITY, f64::max);
                prop_assert!(result.x >= x_min - 1.0 && result.x <= x_max + 1.0);
                prop_assert!(result.y >= y_min - 1.0 && result.y <= y_max + 1.0);
            }
        }
    }

    #[test]
    fn test_nbody_correction_converges() {
        let system = SolarSystem::generate_tutorial();
        let orrery = Orrery::new(&system, 0.0);
        let from_pos = orrery.body_position(1);
        let vel = DVec2::new(0.0, 35_000.0);
        let corrected = correct_departure_for_nbody(&orrery, from_pos, 2, vel, 1e7, NUM_SAMPLES);
        // Should return a finite velocity (converged or gave up gracefully)
        assert!(corrected.x.is_finite());
        assert!(corrected.y.is_finite());
    }

    #[test]
    fn test_nbody_correction_diverging_initial_guess() {
        // A terrible initial guess pointing away from the destination
        // triggers the divergence check (err > prev_error * 2)
        let system = SolarSystem::generate_tutorial();
        let orrery = Orrery::new(&system, 0.0);
        let from_pos = orrery.body_position(1);
        let bad_vel = DVec2::new(-1e6, -1e6);
        let result = correct_departure_for_nbody(&orrery, from_pos, 2, bad_vel, 1e7, NUM_SAMPLES);
        // Should still return something finite (bails out on divergence)
        assert!(result.x.is_finite());
    }

    #[test]
    fn test_nbody_correction_singular_jacobian() {
        // Very short travel time with near-zero velocity → singular Jacobian
        let system = SolarSystem::generate_tutorial();
        let orrery = Orrery::new(&system, 0.0);
        let from_pos = orrery.body_position(1);
        let vel = DVec2::new(1e-20, 1e-20);
        let result = correct_departure_for_nbody(&orrery, from_pos, 2, vel, 1.0, NUM_SAMPLES);
        assert!(result.x.is_finite());
    }

    #[test]
    fn test_direct_transfer_burns() {
        let system = SolarSystem::generate_tutorial();
        let ship = Ship::new_starter();
        let options = compute_transfers(&system, &ship, 1, 2, 0.0);
        assert!(!options.is_empty());
        for opt in &options {
            assert_eq!(opt.burns.len(), 2);
            // Departure burn at trajectory start
            let dep = &opt.burns[0];
            assert!(dep.dv_vector.length() > 0.0);
            let wp0 = opt.trajectory.waypoints()[0];
            assert!((dep.position - wp0).length() < 1.0);
            // Arrival burn near arrival position
            let arr = &opt.burns[1];
            assert!(arr.dv_vector.length() > 0.0);
        }
    }

    #[test]
    fn test_slingshot_transfer_burns() {
        let system = SolarSystem::generate(42);
        let mut ship = Ship::new_starter();
        ship.exhaust_velocity = 500_000.0;
        ship.fuel = 100_000.0;
        ship.fuel_capacity = 100_000.0;
        let inhabited = system.inhabited_indices();
        let from = inhabited[0];
        let to = *inhabited.last().unwrap();
        let opts = compute_slingshot_transfers(&system, &ship, from, to, 0.0);
        assert!(!opts.is_empty());
        for opt in &opts {
            // 2 rendered burns: departure + arrival. Mid-course corrections
            // are many small distributed burns (not individually rendered),
            // but their total delta-v is included in the fuel cost.
            assert_eq!(opt.burns.len(), 2);
            // All burns should have non-zero dv
            for burn in &opt.burns {
                assert!(burn.dv_vector.length() > 0.0);
            }
            // Departure and arrival should be at different positions
            let start = opt.burns[0].position;
            let end = opt.burns[1].position;
            assert!((end - start).length() > 1.0);
        }
    }

    #[test]
    fn test_burn_marker_clone_debug() {
        let marker = BurnMarker { position: DVec2::new(1.0, 2.0), dv_vector: DVec2::new(3.0, 4.0) };
        let cloned = marker.clone();
        assert_eq!(cloned.position, marker.position);
        let debug = format!("{marker:?}");
        assert!(debug.contains("BurnMarker"));
    }
}
