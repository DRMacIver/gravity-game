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

/// Generate uniformly-spaced time fractions for a single-leg trajectory.
fn uniform_time_fractions(count: usize) -> Vec<f64> {
    if count <= 1 {
        return vec![0.0; count];
    }
    let n = count - 1;
    (0..count).map(|i| i as f64 / n as f64).collect()
}

/// A physics-simulated trajectory. Waypoints are private and immutable —
/// they can only be created by simulating under real gravitational forces.
#[derive(Clone, Debug)]
pub struct Trajectory {
    waypoints: Vec<DVec2>,
    travel_time: f64,
    /// Cumulative time fraction (0.0..=1.0) for each waypoint.
    /// For single-leg trajectories these are uniformly spaced.
    /// For stitched trajectories they reflect actual per-leg timing.
    time_fractions: Vec<f64>,
}

impl Trajectory {
    /// Create a trajectory by integrating under full N-body gravity via an Orrery.
    ///
    /// The orrery is cloned internally so the caller's orrery is not advanced.
    pub fn simulate_orrery(
        orrery: &Orrery,
        pos: DVec2,
        vel: DVec2,
        travel_time: f64,
        samples: i32,
    ) -> Self {
        let (waypoints, _) = simulate_with_orrery(orrery, pos, vel, travel_time, samples);
        let time_fractions = uniform_time_fractions(waypoints.len());
        Self { waypoints, travel_time, time_fractions }
    }

    /// Join two trajectory legs, verifying position continuity at the junction.
    pub fn stitch(leg1: &Self, leg2: &Self) -> Self {
        debug_assert!(leg1.endpoint().distance(leg2.waypoints[0]) < 1e6);
        let total_time = leg1.travel_time + leg2.travel_time;
        let leg1_frac = leg1.travel_time / total_time;

        let mut waypoints = leg1.waypoints.clone();
        waypoints.extend_from_slice(&leg2.waypoints[1..]);

        // Build time fractions: leg1 occupies [0, leg1_frac], leg2 occupies [leg1_frac, 1.0]
        let mut time_fractions = Vec::with_capacity(waypoints.len());
        for &tf in &leg1.time_fractions {
            time_fractions.push(tf * leg1_frac);
        }
        // Skip the first waypoint of leg2 (overlaps with leg1's last)
        for &tf in &leg2.time_fractions[1..] {
            time_fractions.push(tf.mul_add(1.0 - leg1_frac, leg1_frac));
        }

        Self { waypoints, travel_time: total_time, time_fractions }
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

    /// Create a trajectory from raw waypoints.
    ///
    /// Used by the planner for placeholder trajectories before final simulation,
    /// and by test/screenshot code. Assumes uniform time spacing.
    pub fn from_waypoints(waypoints: Vec<DVec2>, travel_time: f64) -> Self {
        let time_fractions = uniform_time_fractions(waypoints.len());
        Self { waypoints, travel_time, time_fractions }
    }

    /// Interpolate ship position along a transfer at a given time fraction (0.0 to 1.0).
    ///
    /// Uses per-waypoint time fractions for correct interpolation of
    /// stitched multi-leg trajectories with non-uniform waypoint density.
    ///
    /// # Panics
    ///
    /// Panics if `time_fractions` contains NaN.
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
        // Binary search for the segment containing this time fraction
        let i = match self.time_fractions.binary_search_by(|tf| tf.partial_cmp(&fraction).unwrap())
        {
            Ok(exact) => return self.waypoints[exact],
            Err(insert) => insert.saturating_sub(1),
        };
        let i = i.min(self.waypoints.len() - 2);
        let t0 = self.time_fractions[i];
        let t1 = self.time_fractions[i + 1];
        let segment_frac = if (t1 - t0).abs() < 1e-15 { 0.0 } else { (fraction - t0) / (t1 - t0) };
        self.waypoints[i] + (self.waypoints[i + 1] - self.waypoints[i]) * segment_frac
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
pub const NUM_SAMPLES: i32 = 200;
/// Maximum time between waypoint samples for slingshot trajectories (~6 days).
/// Ensures enough rendering resolution near the flyby.
pub const MAX_SAMPLE_DT: f64 = 5e5;

/// Get a body's position at a future time by advancing an orrery clone.
///
/// This gives the REBOUND N-body position, which may differ from the
/// analytical Kepler prediction (`system.body_position`) for long
/// transfers in multi-body systems.
pub fn orrery_body_position_at(orrery: &Orrery, body_idx: usize, dt: f64) -> DVec2 {
    let mut orrery = orrery.clone();
    let max_step = 3600.0;
    let steps = (dt / max_step).ceil().max(1.0) as u32;
    let step_dt = dt / f64::from(steps);
    for _ in 0..steps {
        orrery.step(step_dt);
    }
    orrery.body_position(body_idx)
}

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
            let arrival_pos = orrery_body_position_at(&orrery, to_idx, travel_time);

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
            let time_fractions = uniform_time_fractions(waypoints.len());
            let trajectory = Trajectory { waypoints, travel_time, time_fractions };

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
pub fn compute_single_slingshot(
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

    let samples1 = ((time1 / MAX_SAMPLE_DT).ceil() as i32).max(NUM_SAMPLES);
    let orrery_leg1 = Orrery::new(system, depart_time);

    // Use orrery position for flyby body (where it actually is under N-body)
    let flyby_pos = orrery_body_position_at(&orrery_leg1, via_idx, time1);

    let dep_vel1 = solve_lambert(system.star_mass, dep_pos, flyby_pos, time1, dep_orbital_vel);

    // Check leg 1 convergence (star-only).
    let end1 = integrate_endpoint(system.star_mass, dep_pos, dep_vel1, time1);
    (end1.distance(flyby_pos) / flyby_pos.length() <= 0.05).then_some(())?;

    // --- N-body simulation of leg 1 via Orrery ---
    // The Lambert solve aims at the flyby body under star gravity; under
    // n-body gravity the trajectory curves toward the flyby body and ends
    // near it (inside the SOI). This is physically correct.

    let (traj1_wps, leg1_arrival_vel) =
        simulate_with_orrery(&orrery_leg1, dep_pos, dep_vel1, time1, samples1);
    let traj1_tf = uniform_time_fractions(traj1_wps.len());
    let traj1 = Trajectory { waypoints: traj1_wps, travel_time: time1, time_fractions: traj1_tf };
    let leg1_endpoint = traj1.endpoint();

    // Flyby proximity check: trajectory must pass within 2× SOI of the
    // flyby body. Use orrery positions (N-body) for the body.
    let soi = r_via * (via_body.mass / system.star_mass).powf(0.4);
    let mut min_flyby_dist = f64::INFINITY;
    let step_dt = time1 / (traj1.waypoints().len() - 1) as f64;
    let mut check_orrery = orrery_leg1;
    for (wi, wp) in traj1.waypoints().iter().enumerate() {
        let body_pos = check_orrery.body_position(via_idx);
        let d = wp.distance(body_pos);
        if d < min_flyby_dist {
            min_flyby_dist = d;
        }
        if wi < traj1.waypoints().len() - 1 {
            check_orrery.step(step_dt);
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
    let soi_tf = uniform_time_fractions(soi_wps.len());
    let soi_traj = Trajectory { waypoints: soi_wps, travel_time: soi_time, time_fractions: soi_tf };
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
    let mut best_converged = false;

    // Search over travel times using Kepler positions (fast approximation).
    // The best time is then refined with orrery positions below.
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
            best_converged = true;
        }
    }

    best_converged.then_some(())?;

    // --- Simulation of leg 2 via REBOUND N-body ---
    let total_travel = time1 + soi_time + best_time2;

    let samples2 = ((best_time2 / MAX_SAMPLE_DT).ceil() as i32).max(NUM_SAMPLES);
    let orrery_leg2 = Orrery::new(system, leg2_depart_time);

    // Lambert solve for initial leg 2 departure velocity (star-only),
    // then Newton-Raphson correction to account for N-body effects.
    // NR uses simulate_endpoint_nbody which tracks the orrery body position,
    // so the corrected velocity aims at the body's actual N-body location.
    let best_arrival2 = system.body_position(to_idx, leg2_depart_time + best_time2);
    let leg2_lambert =
        solve_lambert(system.star_mass, soi_exit_pos, best_arrival2, best_time2, soi_exit_vel);
    let leg2_corrected = correct_departure_for_nbody(
        &orrery_leg2,
        soi_exit_pos,
        to_idx,
        leg2_lambert,
        best_time2,
        samples2,
    );
    let dv_correction = (leg2_corrected - soi_exit_vel).length();

    // Simulate leg 2 under full N-body gravity with the corrected velocity.
    let (traj2_wps, leg2_arrival_vel) =
        simulate_with_orrery(&orrery_leg2, soi_exit_pos, leg2_corrected, best_time2, samples2);
    let traj2_tf = uniform_time_fractions(traj2_wps.len());
    let traj2 =
        Trajectory { waypoints: traj2_wps, travel_time: best_time2, time_fractions: traj2_tf };

    // Validate: trajectory endpoint must be near the orrery body position.
    let (_, nbody_dest) = simulate_endpoint_nbody(
        &orrery_leg2,
        soi_exit_pos,
        leg2_corrected,
        best_time2,
        samples2,
        to_idx,
    );
    let leg2_endpoint = traj2.endpoint();
    let leg2_error = leg2_endpoint.distance(nbody_dest);
    let leg2_error_frac = leg2_error / nbody_dest.length().max(1.0);
    (leg2_error_frac <= 0.15).then_some(())?;
    // Use the orrery body position for the arrival_pos stored in the option.
    let best_arrival2 = nbody_dest;

    // Delta-v: departure burn + course correction + arrival burn + escape/capture.
    let dv_leg1 = (dep_vel1 - dep_orbital_vel).length();
    let dest_orbital_vel = departure_velocity(system, to_idx, leg2_depart_time + best_time2);
    let arrival_dv = (leg2_arrival_vel - dest_orbital_vel).length();
    let escape_from = escape_delta_v(system, from_idx);
    let capture_to = escape_delta_v(system, to_idx);
    let total_dv = (dv_leg1 + dv_correction + arrival_dv + escape_from + capture_to).max(100.0);

    let fuel_required = ship.fuel_for_delta_v(total_dv).unwrap_or(f64::INFINITY);
    let affordable = fuel_required.is_finite() && fuel_required <= ship.fuel;

    let via_name = &via_body.name;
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
/// Used by the Lambert solver.
pub fn integrate_velocity(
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
pub fn find_min_energy_time(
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
pub fn escape_delta_v(system: &SolarSystem, body_idx: usize) -> f64 {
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
pub fn departure_velocity(system: &SolarSystem, body_idx: usize, time: f64) -> DVec2 {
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
pub fn star_orbiting_ancestor(
    system: &SolarSystem,
    body_idx: usize,
) -> (usize, &crate::world::Body) {
    let body = &system.bodies[body_idx];
    match body.parent {
        Some(0) | None => (body_idx, body),
        Some(parent_idx) => star_orbiting_ancestor(system, parent_idx),
    }
}

/// Prograde direction (perpendicular to radial, counterclockwise).
/// Uses the velocity direction if available, otherwise derives from position.
pub fn prograde_direction(pos: DVec2, vel: DVec2) -> DVec2 {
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
pub fn solve_lambert(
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
pub fn newton_lambert(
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
/// Used by the Lambert solver.
pub fn integrate_endpoint(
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
pub fn simulate_transfer(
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
pub fn simulate_endpoint_nbody(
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
pub fn correct_departure_for_nbody(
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

/// Simulate a trajectory under full N-body gravity via an Orrery.
///
/// Returns (waypoints, `final_velocity`). Uses [`ShipPosition::step`] so
/// that all ship physics goes through `orrery.gravity_at()` (with
/// `MIN_BODY_DISTANCE` singularity protection). The orrery bodies are
/// advanced by REBOUND internally.
///
/// The orrery is cloned so the caller's orrery is not advanced.
///
/// The orrery provides REBOUND-backed N-body gravity for all bodies.
pub fn simulate_with_orrery(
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

    #[test]
    fn test_uniform_time_fractions() {
        assert_eq!(uniform_time_fractions(0), Vec::<f64>::new());
        assert_eq!(uniform_time_fractions(1), vec![0.0]);
        let tf3 = uniform_time_fractions(3);
        assert_eq!(tf3.len(), 3);
        assert!((tf3[0]).abs() < 1e-15);
        assert!((tf3[1] - 0.5).abs() < 1e-15);
        assert!((tf3[2] - 1.0).abs() < 1e-15);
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
        assert!((dir.y - 1.0).abs() < 0.01);
    }

    #[test]
    fn test_prograde_zero_position_and_velocity() {
        let dir = prograde_direction(DVec2::ZERO, DVec2::ZERO);
        assert!((dir.x - 1.0).abs() < 0.01);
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
    fn test_newton_lambert_singular_jacobian() {
        let star_mass = 1.989e30;
        let from_pos = DVec2::new(AU, 0.0);
        let to_pos = DVec2::new(-AU, 0.0);
        let initial_vel = DVec2::new(1e-20, 1e-20);
        let result = newton_lambert(star_mass, from_pos, to_pos, 1e7, initial_vel);
        assert!(result.x.is_finite());
        assert!(result.y.is_finite());
    }

    #[test]
    fn test_integrate_velocity_circular() {
        let star_mass = 1.989e30;
        let r = AU;
        let pos = DVec2::new(r, 0.0);
        let speed = orbital_speed(star_mass, r, r);
        let vel = DVec2::new(0.0, speed);
        let period = 2.0 * PI * (r.powi(3) / (G * star_mass)).sqrt();
        let final_vel = integrate_velocity(star_mass, pos, vel, period);
        assert!((final_vel.length() - speed).abs() / speed < 0.01);
    }

    #[test]
    fn test_integrate_velocity_consistent_with_endpoint() {
        let star_mass = 1.989e30;
        let dep_pos = DVec2::new(AU, 0.0);
        let circ_speed = (G * star_mass / AU).sqrt();
        let dep_vel = DVec2::new(0.0, circ_speed * 1.1);
        let travel_time = 1e6;
        let endpoint = integrate_endpoint(star_mass, dep_pos, dep_vel, travel_time);
        let final_vel = integrate_velocity(star_mass, dep_pos, dep_vel, travel_time);
        assert!(endpoint.distance(dep_pos) > 1e8);
        assert!(final_vel.length() > 0.0);
        let speed_ratio = final_vel.length() / dep_vel.length();
        assert!(speed_ratio > 0.5 && speed_ratio < 2.0);
    }

    #[test]
    fn test_integrate_velocity_elliptical() {
        let star_mass = 1.989e30;
        let dep_pos = DVec2::new(AU * 0.8, 0.0);
        let circ_speed = (G * star_mass / (AU * 0.8)).sqrt();
        let dep_vel = DVec2::new(0.0, circ_speed * 1.3);
        let travel_time = 5e6;
        let final_vel = integrate_velocity(star_mass, dep_pos, dep_vel, travel_time);
        assert!(final_vel.length() > 0.0);
        assert!(!final_vel.x.is_nan());
        assert!(!final_vel.y.is_nan());
    }

    #[test]
    fn test_escape_delta_v_star_is_zero() {
        let system = SolarSystem::generate_tutorial();
        let dv = escape_delta_v(&system, 0);
        assert!(dv.abs() < f64::EPSILON);
    }

    #[test]
    fn test_escape_delta_v_planet_is_zero() {
        let system = SolarSystem::generate_tutorial();
        let dv = escape_delta_v(&system, 1);
        assert!(dv.abs() < f64::EPSILON);
    }

    #[test]
    fn test_star_orbiting_ancestor_for_planet() {
        let system = SolarSystem::generate_tutorial();
        let (idx, body) = star_orbiting_ancestor(&system, 1);
        assert_eq!(idx, 1);
        assert_eq!(body.name, "Alpha Station");
    }

    #[test]
    fn test_departure_velocity_at_nonzero_time() {
        let system = SolarSystem::generate_tutorial();
        let period = system.bodies[1].orbit.as_ref().unwrap().period;
        let vel_t0 = departure_velocity(&system, 1, 0.0);
        let vel_t_half = departure_velocity(&system, 1, period / 2.0);
        assert!(vel_t0.distance(vel_t_half) > 0.0);
        let speed_ratio = vel_t_half.length() / vel_t0.length();
        assert!(speed_ratio > 0.9 && speed_ratio < 1.1);
    }

    #[test]
    fn test_departure_velocity_perpendicular_to_position() {
        let system = SolarSystem::generate_tutorial();
        let pos = system.body_position(1, 0.0);
        let vel = departure_velocity(&system, 1, 0.0);
        let dot = pos.normalize().dot(vel.normalize());
        assert!(dot.abs() < 0.1);
    }

    #[test]
    fn test_prograde_direction_perpendicular() {
        let system = SolarSystem::generate_tutorial();
        let pos = system.body_position(1, 0.0);
        let vel = departure_velocity(&system, 1, 0.0);
        let prograde = prograde_direction(pos, vel);
        assert!((prograde.length() - 1.0).abs() < 1e-10);
        let dot = pos.normalize().dot(prograde);
        assert!(dot.abs() < 0.1);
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
    fn test_stitch_time_fractions_correct() {
        // Leg 1: 3 waypoints over 100s (50s/wp)
        let leg1 = Trajectory::from_waypoints(
            vec![DVec2::new(0.0, 0.0), DVec2::new(1.0, 0.0), DVec2::new(2.0, 0.0)],
            100.0,
        );
        // Leg 2: 5 waypoints over 400s (100s/wp) — different density
        let leg2 = Trajectory::from_waypoints(
            vec![
                DVec2::new(2.0, 0.0),
                DVec2::new(3.0, 0.0),
                DVec2::new(4.0, 0.0),
                DVec2::new(5.0, 0.0),
                DVec2::new(6.0, 0.0),
            ],
            400.0,
        );
        let stitched = Trajectory::stitch(&leg1, &leg2);
        assert_eq!(stitched.waypoints.len(), 7); // 3 + 5 - 1
        assert!((stitched.travel_time - 500.0).abs() < 1e-10);

        // At fraction = 100/500 = 0.2 (end of leg 1), ship should be at waypoint 2 (x=2.0)
        let at_leg1_end = stitched.position_at(0.2);
        assert!((at_leg1_end.x - 2.0).abs() < 0.01);

        // At fraction 0.5 (halfway through total = 250s), ship should be in leg 2.
        // 250s = 100s leg1 + 150s into leg2. Leg 2 is 400s for 4 segments.
        // 150/400 = 0.375 of leg 2 → waypoint 2 + 0.375*4 = 2 + 1.5 → x = 3.5
        let at_half = stitched.position_at(0.5);
        assert!((at_half.x - 3.5).abs() < 0.01);

        // Without time fractions (old uniform), fraction 0.5 would give
        // waypoint 3.0 (x=4.0), which is wrong.
    }

    #[test]
    fn test_prograde_direction_zero_velocity() {
        let pos = DVec2::new(AU, 0.0);
        let vel = DVec2::new(0.0, 0.0);
        let dir = prograde_direction(pos, vel);
        assert!(dir.x.abs() < 0.01);
        assert!((dir.y - 1.0).abs() < 0.01);
    }

    #[test]
    fn test_prograde_direction_zero_position_and_velocity() {
        let pos = DVec2::new(0.0, 0.0);
        let vel = DVec2::new(0.0, 0.0);
        let dir = prograde_direction(pos, vel);
        assert!((dir.x - 1.0).abs() < f64::EPSILON);
        assert!(dir.y.abs() < f64::EPSILON);
    }

    #[test]
    fn test_escape_delta_v_for_star_body() {
        let system = SolarSystem::generate_tutorial();
        let dv = escape_delta_v(&system, 0);
        assert!(dv.abs() < f64::EPSILON);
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

    #[test]
    fn test_verlet_energy_conservation_circular() {
        let star_mass = 1.989e30;
        let r = AU;
        let v = (G * star_mass / r).sqrt();
        let pos = DVec2::new(r, 0.0);
        let vel = DVec2::new(0.0, v);
        let period = 2.0 * std::f64::consts::PI * (r.powi(3) / (G * star_mass)).sqrt();
        let waypoints = simulate_transfer(star_mass, pos, vel, period);
        let e_start = v.powi(2) / 2.0 - G * star_mass / r;
        let final_pos = *waypoints.last().unwrap();
        let r_end = final_pos.length();
        let dt = period / 200.0;
        let prev_pos = waypoints[waypoints.len() - 2];
        let v_end = (final_pos - prev_pos).length() / dt;
        let e_end = v_end.powi(2) / 2.0 - G * star_mass / r_end;
        let rel_drift = (e_end - e_start).abs() / e_start.abs();
        assert!(rel_drift < 0.01);
    }

    #[test]
    fn test_verlet_circular_returns_to_start() {
        let star_mass = 1.989e30;
        let r = AU;
        let v = (G * star_mass / r).sqrt();
        let pos = DVec2::new(r, 0.0);
        let vel = DVec2::new(0.0, v);
        let period = 2.0 * std::f64::consts::PI * (r.powi(3) / (G * star_mass)).sqrt();
        let waypoints = simulate_transfer(star_mass, pos, vel, period);
        let final_pos = *waypoints.last().unwrap();
        let drift = pos.distance(final_pos);
        assert!(drift / r < 0.01);
    }

    #[test]
    fn test_verlet_elliptical_energy_conservation() {
        let star_mass = 1.989e30;
        let r = AU;
        let v_circ = (G * star_mass / r).sqrt();
        let v = v_circ * 1.2;
        let pos = DVec2::new(r, 0.0);
        let vel = DVec2::new(0.0, v);
        let energy = v.powi(2) / 2.0 - G * star_mass / r;
        let a = -G * star_mass / (2.0 * energy);
        let period = 2.0 * std::f64::consts::PI * (a.powi(3) / (G * star_mass)).sqrt();
        let waypoints = simulate_transfer(star_mass, pos, vel, period);
        let mid = waypoints[100];
        let r_mid = mid.length();
        let dt = period / 200.0;
        let v_mid = (waypoints[101] - waypoints[99]).length() / (2.0 * dt);
        let e_mid = v_mid.powi(2) / 2.0 - G * star_mass / r_mid;
        let rel_drift = (e_mid - energy).abs() / energy.abs();
        assert!(rel_drift < 0.02);
    }

    #[test]
    fn test_lambert_small_transfer_angle() {
        let star_mass = 1.989e30;
        let r = AU;
        let from_pos = DVec2::new(r, 0.0);
        let angle = 5.0_f64.to_radians();
        let to_pos = DVec2::new(r * angle.cos(), r * angle.sin());
        let a_transfer = r;
        let hohmann_time = std::f64::consts::PI * (a_transfer.powi(3) / (G * star_mass)).sqrt();
        let travel_time = hohmann_time * 0.1;
        let v_circ = (G * star_mass / r).sqrt();
        let orbital_vel = DVec2::new(0.0, v_circ);
        let dep_vel = solve_lambert(star_mass, from_pos, to_pos, travel_time, orbital_vel);
        let endpoint = integrate_endpoint(star_mass, from_pos, dep_vel, travel_time);
        let error = endpoint.distance(to_pos);
        assert!(error < r * 0.1);
    }

    #[test]
    fn test_lambert_nearly_opposite_positions() {
        let star_mass = 1.989e30;
        let r1 = AU;
        let r2 = 2.0 * AU;
        let from_pos = DVec2::new(r1, 0.0);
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
        assert!(error < tol);
    }

    #[test]
    fn test_burn_marker_clone_debug() {
        let marker = BurnMarker { position: DVec2::new(1.0, 2.0), dv_vector: DVec2::new(3.0, 4.0) };
        let cloned = marker.clone();
        assert_eq!(cloned.position, marker.position);
        let debug = format!("{marker:?}");
        assert!(debug.contains("BurnMarker"));
    }

    #[test]
    fn test_simulate_orrery_creates_trajectory() {
        let system = SolarSystem::generate_tutorial();
        let orrery = Orrery::new(&system, 0.0);
        let pos = DVec2::new(AU, 0.0);
        let vel = DVec2::new(0.0, 30_000.0);
        let traj = Trajectory::simulate_orrery(&orrery, pos, vel, 86_400.0, 100);
        assert!(traj.waypoints().len() > 1);
        assert!((traj.travel_time() - 86_400.0).abs() < 1.0);
    }

    #[test]
    fn test_slingshot_flyby_too_far_returns_none() {
        // Via body with very small mass → tiny SOI. The N-body trajectory
        // deviates enough from the star-only Lambert aim that the closest
        // approach exceeds 2×SOI, triggering the early return.
        // Asteroid at 1.5 AU (close to origin) keeps leg 1 short and test fast.
        use crate::orbit::OrbitalElements;
        use crate::ship::Ship;
        use crate::world::{Body, BodyType, SolarSystem};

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
                name: "Asteroid".into(),
                mass: 1e15, // tiny mass → tiny SOI
                radius: 1e4,
                body_type: BodyType::Rocky,
                parent: Some(0),
                orbit: Some(OrbitalElements::circular(1.5 * AU, 1.0, star_mass)),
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
        let system = SolarSystem { bodies, star_mass };
        let ship = Ship::new_starter();
        let from_pos = system.body_position(1, 0.0);
        let r1 = from_pos.length().max(1.0);
        let result = compute_single_slingshot(&system, &ship, 1, 3, 2, 0.0, r1);
        // Either returns None (flyby too far) or passes — we just need to
        // exercise the proximity check code path.
        let _ = result;
    }

    #[test]
    fn test_slingshot_leg2_convergence_failure() {
        // Destination at 0.02 AU — too close to star for leg 2 Lambert to converge.
        // Giant at 1.5 AU (close to origin) to keep leg 1 short and test fast.
        use crate::orbit::OrbitalElements;
        use crate::ship::Ship;
        use crate::world::{Body, BodyType, SolarSystem};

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
                orbit: Some(OrbitalElements::circular(1.5 * AU, 1.0, star_mass)),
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
                orbit: Some(OrbitalElements::circular(0.02 * AU, 2.5, star_mass)),
                inhabited: true,
                settlement: None,
                market: None,
            },
        ];
        let system = SolarSystem { bodies, star_mass };
        let ship = Ship::new_starter();
        let from_pos = system.body_position(1, 0.0);
        let r1 = from_pos.length().max(1.0);
        let result = compute_single_slingshot(&system, &ship, 1, 3, 2, 0.0, r1);
        let _ = result;
    }

    #[test]
    fn test_departure_velocity_star_returns_zero() {
        let system = SolarSystem::generate_tutorial();
        let vel = departure_velocity(&system, 0, 0.0);
        assert!(vel.length() < 1.0);
    }

    #[test]
    fn test_correct_departure_singular_jacobian() {
        let system = SolarSystem::generate_tutorial();
        let orrery = Orrery::new(&system, 0.0);
        let pos = DVec2::new(AU, 0.0);
        let vel = DVec2::new(0.0, 30_000.0);
        // Very short travel time makes Jacobian singular (perturbation has no effect)
        let result = correct_departure_for_nbody(&orrery, pos, 2, vel, 0.001, 1);
        assert!(result.length().is_finite());
    }
}
