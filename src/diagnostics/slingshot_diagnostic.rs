//! Diagnostic binary for investigating slingshot trajectory issues.
//!
//! Mirrors `compute_single_slingshot()` step by step, logging detailed data
//! about orrery positions, trajectory waypoints, turning angles, and body
//! distances at each phase.
use std::f64::consts::PI;

use gravity_game::test_support::{
    build_system_from_params, compute_single_slingshot, departure_velocity, find_min_energy_time,
    integrate_endpoint, load_slingshot_params, orrery_body_position_at, simulate_with_orrery,
    solve_lambert, Orrery, AU, G,
};

const fn leg_label(idx: usize, leg1_count: usize, soi_end: usize) -> &'static str {
    if idx < leg1_count {
        "leg1"
    } else if idx < soi_end {
        "SOI"
    } else {
        "leg2"
    }
}

fn main() {
    let params = load_slingshot_params();
    let (system, ship) = build_system_from_params(&params);

    let from_idx = 1; // Kepler Station
    let to_idx = 3; // Frontier Post
    let via_idx = 2; // Jove
    let current_time = 0.0;

    println!("=== SLINGSHOT DIAGNOSTIC ===\n");
    println!("System: {} bodies", system.bodies.len());
    for (i, b) in system.bodies.iter().enumerate() {
        let pos = system.body_position(i, current_time);
        println!(
            "  [{i}] {} ({:?}): pos=({:.4}, {:.4}) AU, mass={:.3e} kg",
            b.name,
            b.body_type,
            pos.x / AU,
            pos.y / AU,
            b.mass
        );
    }
    println!();

    // Ship info
    println!("Ship: fuel={:.0} kg, exhaust_vel={:.0} m/s", ship.fuel, ship.exhaust_velocity);
    println!();

    // --- Step 1: Find optimal leg 1 timing (same as compute_single_slingshot) ---
    let via_body = &system.bodies[via_idx];
    let from_pos_t0 = system.body_position(from_idx, current_time);
    let r1 = from_pos_t0.length().max(1.0);
    let r_via = system.approx_star_distance(via_idx).max(1.0);

    let a1 = (r1 + r_via) / 2.0;
    let hohmann1 = PI * (a1.powi(3) / (G * system.star_mass)).sqrt();
    let (wait1, time1) =
        find_min_energy_time(&system, from_idx, via_idx, current_time, system.star_mass, hohmann1);

    let depart_time = current_time + wait1;
    let dep_pos = system.body_position(from_idx, depart_time);
    let dep_orbital_vel = departure_velocity(&system, from_idx, depart_time);
    let flyby_arrival_time = depart_time + time1;

    println!("=== SECTION 1: SCENARIO GEOMETRY ===\n");
    println!("wait_time = {:.2} days", wait1 / 86400.0);
    println!("time1 (leg 1) = {:.2} days", time1 / 86400.0);
    println!("depart_time = {:.2} days", depart_time / 86400.0);
    println!("flyby_arrival_time = {:.2} days", flyby_arrival_time / 86400.0);
    println!();

    // Jove positions at different times
    let jove_at_current = system.body_position(via_idx, current_time);
    let jove_at_depart = system.body_position(via_idx, depart_time);
    let jove_at_flyby_kepler = system.body_position(via_idx, flyby_arrival_time);

    println!(
        "Jove (Kepler) at current_time: ({:.4}, {:.4}) AU",
        jove_at_current.x / AU,
        jove_at_current.y / AU
    );
    println!(
        "Jove (Kepler) at depart_time:  ({:.4}, {:.4}) AU",
        jove_at_depart.x / AU,
        jove_at_depart.y / AU
    );
    println!(
        "Jove (Kepler) at flyby_time:   ({:.4}, {:.4}) AU",
        jove_at_flyby_kepler.x / AU,
        jove_at_flyby_kepler.y / AU
    );

    // Jove from orrery (N-body) at flyby time
    let orrery_leg1 = Orrery::new(&system, depart_time);
    let jove_at_flyby_orrery = orrery_body_position_at(&orrery_leg1, via_idx, time1);
    println!(
        "Jove (N-body from leg1 orrery) at flyby_time: ({:.4}, {:.4}) AU",
        jove_at_flyby_orrery.x / AU,
        jove_at_flyby_orrery.y / AU
    );

    let kepler_vs_nbody_flyby = jove_at_flyby_kepler.distance(jove_at_flyby_orrery);
    println!(
        "Kepler vs N-body Jove at flyby_time: {:.6} AU = {:.3e} m",
        kepler_vs_nbody_flyby / AU,
        kepler_vs_nbody_flyby
    );

    // Angular offsets
    let angle_current = jove_at_current.y.atan2(jove_at_current.x);
    let angle_flyby = jove_at_flyby_kepler.y.atan2(jove_at_flyby_kepler.x);
    let angular_offset = ((angle_flyby - angle_current).rem_euclid(2.0 * PI)).to_degrees();
    println!("Angular offset current→flyby: {angular_offset:.1} degrees");

    // SOI
    let soi = r_via * (via_body.mass / system.star_mass).powf(0.4);
    println!("\nJove SOI = {:.4} AU = {:.3e} m", soi / AU, soi);
    println!();

    // --- Step 2: Leg 1 simulation ---
    println!("=== LEG 1 SIMULATION ===\n");

    let samples1 = ((time1 / 5e5).ceil() as i32).max(200);
    let flyby_pos = orrery_body_position_at(&orrery_leg1, via_idx, time1);
    let dep_vel1 = solve_lambert(system.star_mass, dep_pos, flyby_pos, time1, dep_orbital_vel);

    // Check leg 1 convergence
    let end1 = integrate_endpoint(system.star_mass, dep_pos, dep_vel1, time1);
    let leg1_error = end1.distance(flyby_pos) / flyby_pos.length();
    println!("Leg 1 Lambert convergence: error={leg1_error:.6} (threshold 0.05)");
    assert!(leg1_error <= 0.05, "Leg 1 Lambert did NOT converge");

    let (traj1_wps, leg1_arrival_vel) =
        simulate_with_orrery(&orrery_leg1, dep_pos, dep_vel1, time1, samples1);
    let leg1_endpoint = *traj1_wps.last().unwrap();
    println!("Leg 1: {} waypoints", traj1_wps.len());
    println!("Leg 1 endpoint: ({:.4}, {:.4}) AU", leg1_endpoint.x / AU, leg1_endpoint.y / AU);
    println!("Leg 1 arrival vel: ({:.1}, {:.1}) m/s", leg1_arrival_vel.x, leg1_arrival_vel.y);

    // Distance from leg 1 endpoint to Jove
    let leg1_end_to_jove = leg1_endpoint.distance(flyby_pos);
    println!(
        "Leg 1 endpoint to Jove: {:.4} AU = {:.2}x SOI",
        leg1_end_to_jove / AU,
        leg1_end_to_jove / soi
    );

    // Flyby proximity check (same as compute_single_slingshot)
    let mut min_flyby_dist = f64::INFINITY;
    let mut min_flyby_wp_idx = 0;
    let step_dt = time1 / (traj1_wps.len() - 1) as f64;
    let mut check_orrery = orrery_leg1.clone();
    for (wi, wp) in traj1_wps.iter().enumerate() {
        let body_pos = check_orrery.body_position(via_idx);
        let d = wp.distance(body_pos);
        if d < min_flyby_dist {
            min_flyby_dist = d;
            min_flyby_wp_idx = wi;
        }
        if wi < traj1_wps.len() - 1 {
            check_orrery.step(step_dt);
        }
    }
    println!(
        "Closest approach in leg 1: waypoint {min_flyby_wp_idx}, distance={:.4} AU = {:.2}x SOI",
        min_flyby_dist / AU,
        min_flyby_dist / soi
    );
    println!();

    // --- Step 3: SOI transit ---
    println!("=== SOI TRANSIT ===\n");

    let soi_speed = leg1_arrival_vel.length().max(1.0);
    let soi_time = 3.0 * soi / soi_speed;
    let soi_samples = ((soi_time / 5e5).ceil() as i32).max(200);
    let orrery_soi = Orrery::new(&system, flyby_arrival_time);

    // H1 check: Jove position from leg1 orrery vs fresh SOI orrery
    let jove_leg1_orrery = orrery_body_position_at(&orrery_leg1, via_idx, time1);
    let jove_soi_orrery = orrery_soi.body_position(via_idx);
    let orrery_drift_at_flyby = jove_leg1_orrery.distance(jove_soi_orrery);
    println!("=== H1: ORRERY CONSISTENCY CHECK AT FLYBY TIME ===");
    println!(
        "Jove from leg1 orrery (stepped): ({:.6}, {:.6}) AU",
        jove_leg1_orrery.x / AU,
        jove_leg1_orrery.y / AU
    );
    println!(
        "Jove from SOI orrery (fresh):    ({:.6}, {:.6}) AU",
        jove_soi_orrery.x / AU,
        jove_soi_orrery.y / AU
    );
    println!(
        "Orrery drift at flyby: {:.6} AU = {:.3e} m = {:.4}x SOI",
        orrery_drift_at_flyby / AU,
        orrery_drift_at_flyby,
        orrery_drift_at_flyby / soi
    );
    println!();

    let (soi_wps, soi_exit_vel) =
        simulate_with_orrery(&orrery_soi, leg1_endpoint, leg1_arrival_vel, soi_time, soi_samples);
    let soi_exit_pos = *soi_wps.last().unwrap();

    println!("SOI transit: {} waypoints, {:.2} days", soi_wps.len(), soi_time / 86400.0);
    println!("SOI exit pos: ({:.4}, {:.4}) AU", soi_exit_pos.x / AU, soi_exit_pos.y / AU);
    println!("SOI exit vel: ({:.1}, {:.1}) m/s", soi_exit_vel.x, soi_exit_vel.y);
    println!();

    // --- Step 4: Leg 2 ---
    println!("=== LEG 2 ===\n");

    let r2 = system.approx_star_distance(to_idx).max(1.0);
    let a2 = (r_via + r2) / 2.0;
    let hohmann2 = PI * (a2.powi(3) / (G * system.star_mass)).sqrt();
    let leg2_depart_time = flyby_arrival_time + soi_time;

    // Search for best leg 2 travel time
    let mut best_dv2 = f64::INFINITY;
    let mut best_time2 = hohmann2;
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
            best_converged = true;
        }
    }

    assert!(best_converged, "Leg 2 Lambert search did NOT converge");

    println!("best_time2 = {:.2} days", best_time2 / 86400.0);
    println!("dv_correction (SOI exit → leg 2) = {best_dv2:.1} m/s");

    // H3 check: direction change at stitch point
    let soi_exit_dir = soi_exit_vel.normalize();
    let best_arrival2 = system.body_position(to_idx, leg2_depart_time + best_time2);
    let leg2_lambert =
        solve_lambert(system.star_mass, soi_exit_pos, best_arrival2, best_time2, soi_exit_vel);
    let leg2_dir = leg2_lambert.normalize();
    let stitch_angle_rad = soi_exit_dir.dot(leg2_dir).clamp(-1.0, 1.0).acos();
    let stitch_angle_deg = stitch_angle_rad.to_degrees();
    println!("\n=== H3: STITCH DIRECTION CHECK ===");
    println!("SOI exit velocity direction: ({:.4}, {:.4})", soi_exit_dir.x, soi_exit_dir.y);
    println!("Leg 2 departure direction:   ({:.4}, {:.4})", leg2_dir.x, leg2_dir.y);
    println!("Direction change at SOI→leg2 stitch: {stitch_angle_deg:.1} degrees");
    println!("dv_correction magnitude: {:.1} m/s", (leg2_lambert - soi_exit_vel).length());
    let orbital_vel_at_soi = (G * system.star_mass / soi_exit_pos.length()).sqrt();
    println!(
        "As fraction of orbital velocity: {:.1}%",
        (leg2_lambert - soi_exit_vel).length() / orbital_vel_at_soi * 100.0
    );
    println!();

    // Orrery drift at leg2 depart time
    let orrery_leg2 = Orrery::new(&system, leg2_depart_time);
    let jove_soi_exit = orrery_body_position_at(&orrery_soi, via_idx, soi_time);
    let jove_leg2_orrery = orrery_leg2.body_position(via_idx);
    let orrery_drift_at_soi_exit = jove_soi_exit.distance(jove_leg2_orrery);
    println!("=== H1: ORRERY CONSISTENCY CHECK AT SOI EXIT ===");
    println!(
        "Jove from SOI orrery (stepped):  ({:.6}, {:.6}) AU",
        jove_soi_exit.x / AU,
        jove_soi_exit.y / AU
    );
    println!(
        "Jove from leg2 orrery (fresh):   ({:.6}, {:.6}) AU",
        jove_leg2_orrery.x / AU,
        jove_leg2_orrery.y / AU
    );
    println!(
        "Orrery drift at SOI exit: {:.6} AU = {:.3e} m = {:.4}x SOI",
        orrery_drift_at_soi_exit / AU,
        orrery_drift_at_soi_exit,
        orrery_drift_at_soi_exit / soi
    );
    println!();

    // --- Now get the full stitched trajectory from compute_single_slingshot ---
    println!("=== SECTION 2: FULL TRAJECTORY ANALYSIS ===\n");

    let option =
        compute_single_slingshot(&system, &ship, from_idx, to_idx, via_idx, current_time, r1)
            .expect("compute_single_slingshot returned None");

    let wps = option.trajectory.waypoints();
    let total_travel = option.travel_time;
    println!("Total trajectory: {} waypoints, {:.2} days", wps.len(), total_travel / 86400.0);
    println!("Total delta-v: {:.1} m/s", option.delta_v);
    println!("Fuel required: {:.0} kg (affordable: {})", option.fuel_required, option.affordable);
    println!();

    // Determine leg boundaries
    let leg1_count = traj1_wps.len();
    let soi_count = soi_wps.len();
    let leg2_count = wps.len() - (leg1_count + soi_count - 2); // -2 for stitch overlaps
    println!("Leg 1: {leg1_count} waypoints");
    println!("SOI transit: {soi_count} waypoints");
    println!("Leg 2: ~{leg2_count} waypoints");
    println!();

    // Walk all waypoints and compute turning angles + Jove distances.
    // IMPORTANT: waypoints from different legs have different time densities.
    // Leg 1: leg1_count waypoints over time1
    // SOI: soi_count waypoints over soi_time
    // Leg 2: remaining waypoints over best_time2
    // Stitch removes first waypoint of each subsequent leg.
    println!("=== WAYPOINT ANALYSIS ===\n");

    let mut max_turn_angle = 0.0_f64;
    let mut max_turn_idx = 0_usize;
    let mut min_jove_dist = f64::INFINITY;
    let mut min_jove_dist_idx = 0_usize;

    // Per-leg time step computation
    let leg1_dt = time1 / (leg1_count - 1) as f64;
    let soi_end_wp = leg1_count + soi_count - 1; // exclusive end
    let soi_dt = soi_time / (soi_count - 1) as f64;
    let leg2_start_wp = soi_end_wp; // first leg2 wp (stitch removes overlap)
    let leg2_wp_count = wps.len() - leg2_start_wp;
    let leg2_dt =
        if leg2_wp_count > 1 { best_time2 / (leg2_wp_count - 1) as f64 } else { best_time2 };

    // Step an orrery in lockstep with waypoints for time-correct body positions
    let mut wp_orrery = Orrery::new(&system, depart_time);
    let mut jove_positions: Vec<glam::DVec2> = Vec::with_capacity(wps.len());
    let mut wp_times: Vec<f64> = Vec::with_capacity(wps.len());

    for (i, wp) in wps.iter().enumerate() {
        let jove_pos = wp_orrery.body_position(via_idx);
        jove_positions.push(jove_pos);
        wp_times.push(wp_orrery.time() - depart_time);
        let dist_to_jove = wp.distance(jove_pos);

        if dist_to_jove < min_jove_dist {
            min_jove_dist = dist_to_jove;
            min_jove_dist_idx = i;
        }

        // Turning angle (for i > 0 and i < len-1)
        if i > 0 && i < wps.len() - 1 {
            let v1 = wps[i] - wps[i - 1];
            let v2 = wps[i + 1] - wps[i];
            let dot = v1.normalize().dot(v2.normalize()).clamp(-1.0, 1.0);
            let angle = dot.acos().to_degrees();
            if angle > max_turn_angle {
                max_turn_angle = angle;
                max_turn_idx = i;
            }
        }

        // Step orrery with per-leg dt
        if i < wps.len() - 1 {
            let dt = if i < leg1_count - 1 {
                leg1_dt
            } else if i < soi_end_wp - 1 {
                soi_dt
            } else {
                leg2_dt
            };
            wp_orrery.step(dt);
        }
    }

    println!("=== SECTION 3: SHARPEST TURN ANALYSIS ===\n");

    let turn_leg = leg_label(max_turn_idx, leg1_count, soi_end_wp);

    let turn_time = wp_times[max_turn_idx];
    let turn_jove_pos = jove_positions[max_turn_idx];
    let turn_wp = wps[max_turn_idx];
    let dist_turn_to_jove_correct = turn_wp.distance(turn_jove_pos);

    // Jove at rendering time (current_time)
    let jove_render = system.body_position(via_idx, current_time);
    let dist_turn_to_jove_render = turn_wp.distance(jove_render);

    println!(
        "Sharpest turn: waypoint {max_turn_idx} ({turn_leg}), angle={max_turn_angle:.1} degrees"
    );
    println!("  at time {:.2} days after departure", turn_time / 86400.0);
    println!("  turn position: ({:.4}, {:.4}) AU", turn_wp.x / AU, turn_wp.y / AU);
    println!(
        "  Jove at correct time: ({:.4}, {:.4}) AU",
        turn_jove_pos.x / AU,
        turn_jove_pos.y / AU
    );
    println!(
        "  distance to Jove (correct time): {:.4} AU = {:.2}x SOI",
        dist_turn_to_jove_correct / AU,
        dist_turn_to_jove_correct / soi
    );
    println!(
        "  distance to Jove (render time):  {:.4} AU = {:.2}x SOI",
        dist_turn_to_jove_render / AU,
        dist_turn_to_jove_render / soi
    );
    println!(
        "  ratio (render/correct): {:.2}x",
        dist_turn_to_jove_render / dist_turn_to_jove_correct.max(1.0)
    );
    println!();

    // Closest approach
    let close_jove_pos = jove_positions[min_jove_dist_idx];
    let close_wp = wps[min_jove_dist_idx];
    let close_leg = leg_label(min_jove_dist_idx, leg1_count, soi_end_wp);
    println!(
        "Closest approach: waypoint {min_jove_dist_idx} ({close_leg}), distance={:.4} AU = {:.2}x SOI",
        min_jove_dist / AU,
        min_jove_dist / soi
    );
    println!("  ship pos: ({:.4}, {:.4}) AU", close_wp.x / AU, close_wp.y / AU);
    println!("  Jove pos: ({:.4}, {:.4}) AU", close_jove_pos.x / AU, close_jove_pos.y / AU);

    println!(
        "\n  Turn wp {max_turn_idx} ({turn_leg}) vs closest approach wp {min_jove_dist_idx} ({close_leg}), same={}",
        max_turn_idx == min_jove_dist_idx
    );
    println!();

    // --- Summary ---
    println!("=== HYPOTHESIS SUMMARY ===\n");

    println!("H1 (Orrery re-creation drift):");
    println!(
        "  At flyby time: drift = {:.6} AU = {:.4}x SOI",
        orrery_drift_at_flyby / AU,
        orrery_drift_at_flyby / soi
    );
    println!(
        "  At SOI exit:   drift = {:.6} AU = {:.4}x SOI",
        orrery_drift_at_soi_exit / AU,
        orrery_drift_at_soi_exit / soi
    );
    println!(
        "  Verdict: drift {:.4}x SOI at flyby, {:.4}x SOI at exit (threshold 0.01)",
        orrery_drift_at_flyby / soi,
        orrery_drift_at_soi_exit / soi
    );
    println!();

    println!("H2 (Turn near Jove at correct time):");
    println!(
        "  Sharpest turn distance to Jove: {:.4} AU = {:.2}x SOI",
        dist_turn_to_jove_correct / AU,
        dist_turn_to_jove_correct / soi
    );
    println!(
        "  Verdict: turn is {:.2}x SOI from Jove (threshold 2.0)",
        dist_turn_to_jove_correct / soi
    );
    println!();

    println!("H3 (Stitch direction change):");
    println!("  SOI→leg2 direction change: {stitch_angle_deg:.1} degrees");
    println!("  dv_correction: {best_dv2:.1} m/s");
    println!("  Verdict: {stitch_angle_deg:.1} degree change (threshold 10.0)");
    println!();

    // === ROOT CAUSE: Time-sync mismatch from non-uniform waypoint density ===
    println!("=== ROOT CAUSE: WAYPOINT TIME DESYNC ===\n");
    let n = wps.len() - 1;
    let uniform_dt = total_travel / n as f64;
    println!("Ship interpolation assumes uniform: {:.2} days/waypoint", uniform_dt / 86400.0);
    println!("Actual per-leg dt:");
    println!(
        "  Leg 1: {:.2} days/waypoint ({leg1_count} wps / {:.2} days)",
        leg1_dt / 86400.0,
        time1 / 86400.0
    );
    println!(
        "  SOI:   {:.2} days/waypoint ({soi_count} wps / {:.2} days)",
        soi_dt / 86400.0,
        soi_time / 86400.0
    );
    println!(
        "  Leg 2: {:.2} days/waypoint ({leg2_wp_count} wps / {:.2} days)",
        leg2_dt / 86400.0,
        best_time2 / 86400.0
    );
    println!();

    // At flyby time, where does uniform interpolation place the ship?
    let flyby_frac = time1 / total_travel;
    let flyby_uniform_idx = flyby_frac * n as f64;
    println!("At flyby time ({:.2} days):", time1 / 86400.0);
    println!("  Uniform interpolation places ship at waypoint {flyby_uniform_idx:.1} (in leg 1)");
    println!("  Actual flyby is at waypoint {} (end of leg 1)", leg1_count - 1);
    println!("  Ship is {} waypoints behind!", (leg1_count - 1) as f64 - flyby_uniform_idx);
    println!();

    // When does uniform interpolation reach the flyby waypoint?
    let flyby_wp_frac = (leg1_count - 1) as f64 / n as f64;
    let flyby_wp_time = flyby_wp_frac * total_travel;
    println!(
        "Ship reaches flyby waypoint {} at elapsed={:.2} days",
        leg1_count - 1,
        flyby_wp_time / 86400.0
    );
    println!("  But actual flyby time is {:.2} days", time1 / 86400.0);
    println!(
        "  Orrery is {:.2} days ahead of where ship's waypoint says it should be!",
        (flyby_wp_time - time1) / 86400.0
    );
    println!("  Jove has moved {:.1} degrees past the flyby position", {
        let jove_at_flyby = system.body_position(via_idx, depart_time + time1);
        let jove_at_wp_time = system.body_position(via_idx, depart_time + flyby_wp_time);
        let a1 = jove_at_flyby.y.atan2(jove_at_flyby.x);
        let a2 = jove_at_wp_time.y.atan2(jove_at_wp_time.x);
        ((a2 - a1).rem_euclid(2.0 * PI)).to_degrees()
    });
    println!();
    println!("CONCLUSION: ship_position() assumes uniform time-per-waypoint, but");
    println!("stitched trajectories have wildly different densities per leg.");
    println!("The ship and orrery are desynchronized by hundreds of days.");
    println!();

    // Top 10 sharpest turns
    println!("=== TOP 10 SHARPEST TURNS ===\n");
    let mut turns: Vec<(usize, f64)> = Vec::new();
    for i in 1..wps.len() - 1 {
        let v1 = wps[i] - wps[i - 1];
        let v2 = wps[i + 1] - wps[i];
        let dot = v1.normalize().dot(v2.normalize()).clamp(-1.0, 1.0);
        let angle = dot.acos().to_degrees();
        turns.push((i, angle));
    }
    turns.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));

    for (rank, &(idx, angle)) in turns.iter().take(10).enumerate() {
        let wp = wps[idx];
        let jove = jove_positions[idx];
        let dist = wp.distance(jove);
        let leg = leg_label(idx, leg1_count, soi_end_wp);
        println!(
            "  #{}: wp {} ({leg}), angle={:.1}deg, dist_to_jove={:.4} AU = {:.2}x SOI",
            rank + 1,
            idx,
            angle,
            dist / AU,
            dist / soi
        );
    }
}
