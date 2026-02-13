//! Investigation tests for slingshot trajectory correctness.
//!
//! These tests document and verify properties of the slingshot trajectory
//! computation, exposing bugs as failing assertions.
use std::f64::consts::PI;

use gravity_game::test_support::{
    build_system_from_params, compute_single_slingshot, departure_velocity, find_min_energy_time,
    load_slingshot_params, orrery_body_position_at, simulate_with_orrery, solve_lambert,
    sphere_of_influence, Orrery, ScenarioParams, AU, G,
};

/// Helper: compute per-waypoint time steps for a stitched 3-leg trajectory.
///
/// Returns a vector of absolute times (seconds after departure) for each
/// waypoint, accounting for different time densities in each leg.
fn waypoint_times(
    leg1_count: usize,
    soi_count: usize,
    total_wps: usize,
    time1: f64,
    soi_time: f64,
    time2: f64,
) -> Vec<f64> {
    let soi_end = leg1_count + soi_count - 1;
    let leg2_count = total_wps - soi_end;
    let leg1_dt = time1 / (leg1_count - 1) as f64;
    let soi_dt = soi_time / (soi_count - 1) as f64;
    let leg2_dt = if leg2_count > 1 { time2 / (leg2_count - 1) as f64 } else { time2 };

    let mut wp_times = Vec::with_capacity(total_wps);
    for i in 0..total_wps {
        let t = if i < leg1_count {
            leg1_dt * i as f64
        } else if i < soi_end {
            let soi_idx = i - leg1_count + 1; // +1 because stitch removes overlap
            time1 + soi_dt * soi_idx as f64
        } else {
            let leg2_idx = i - soi_end + 1;
            time1 + soi_time + leg2_dt * leg2_idx as f64
        };
        wp_times.push(t);
    }
    wp_times
}

/// Compute a slingshot transfer and return all intermediate data needed
/// for analysis (trajectory, leg counts, timing, SOI).
struct SlingshotResult {
    wps: Vec<glam::DVec2>,
    leg1_count: usize,
    soi_count: usize,
    time1: f64,
    soi_time: f64,
    time2: f64,
    depart_time: f64,
    soi: f64,
    via_idx: usize,
}

fn compute_slingshot_with_details(params: &ScenarioParams) -> Option<SlingshotResult> {
    let (system, ship) = build_system_from_params(params);
    let from_idx = 1;
    let to_idx = 3;
    let via_idx = 2;
    let current_time = 0.0;

    let via_body = &system.bodies[via_idx];
    let from_pos = system.body_position(from_idx, current_time);
    let r1 = from_pos.length().max(1.0);
    let r_via = system.approx_star_distance(via_idx).max(1.0);
    let soi = sphere_of_influence(r_via, via_body.mass, system.star_mass);

    // Leg 1 timing
    let a1 = (r1 + r_via) / 2.0;
    let hohmann1 = PI * (a1.powi(3) / (G * system.star_mass)).sqrt();
    let (wait1, time1) =
        find_min_energy_time(&system, from_idx, via_idx, current_time, system.star_mass, hohmann1);
    let depart_time = current_time + wait1;
    let dep_pos = system.body_position(from_idx, depart_time);
    let dep_orbital_vel = departure_velocity(&system, from_idx, depart_time);
    let flyby_arrival_time = depart_time + time1;

    // Leg 1 simulation
    let samples1 = ((time1 / 5e5).ceil() as i32).max(200);
    let orrery_leg1 = Orrery::new(&system, depart_time);
    let flyby_pos = orrery_body_position_at(&orrery_leg1, via_idx, time1);
    let dep_vel1 = solve_lambert(system.star_mass, dep_pos, flyby_pos, time1, dep_orbital_vel);
    let (traj1_wps, leg1_arrival_vel) =
        simulate_with_orrery(&orrery_leg1, dep_pos, dep_vel1, time1, samples1);
    let leg1_endpoint = *traj1_wps.last().unwrap();
    let leg1_count = traj1_wps.len();

    // SOI transit
    let soi_speed = leg1_arrival_vel.length().max(1.0);
    let soi_time = 3.0 * soi / soi_speed;
    let soi_samples = ((soi_time / 5e5).ceil() as i32).max(200);
    let orrery_soi = Orrery::new(&system, flyby_arrival_time);
    let (soi_wps, soi_exit_vel) =
        simulate_with_orrery(&orrery_soi, leg1_endpoint, leg1_arrival_vel, soi_time, soi_samples);
    let soi_exit_pos = *soi_wps.last().unwrap();
    let soi_count = soi_wps.len();

    // Leg 2 search
    let r2 = system.approx_star_distance(to_idx).max(1.0);
    let a2 = (r_via + r2) / 2.0;
    let hohmann2 = PI * (a2.powi(3) / (G * system.star_mass)).sqrt();
    let leg2_depart_time = flyby_arrival_time + soi_time;

    let mut best_dv2 = f64::INFINITY;
    let mut best_time2 = hohmann2;
    let mut best_converged = false;

    for i in 0..15 {
        let frac = 1.8_f64.mul_add(f64::from(i) / 14.0, 0.2);
        let t2 = hohmann2 * frac;
        let arrival_pos = system.body_position(to_idx, leg2_depart_time + t2);
        let vel2 = solve_lambert(system.star_mass, soi_exit_pos, arrival_pos, t2, soi_exit_vel);
        let end2 = gravity_game::test_support::integrate_endpoint(
            system.star_mass,
            soi_exit_pos,
            vel2,
            t2,
        );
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

    if !best_converged {
        return None;
    }

    // Get the full stitched trajectory from compute_single_slingshot
    let option =
        compute_single_slingshot(&system, &ship, from_idx, to_idx, via_idx, current_time, r1)?;

    Some(SlingshotResult {
        wps: option.trajectory.waypoints().to_vec(),
        leg1_count,
        soi_count,
        time1,
        soi_time,
        time2: best_time2,
        depart_time,
        soi,
        via_idx,
    })
}

/// Test 1: The sharpest trajectory turn must be near the flyby body (at the
/// correct time). This verifies the physics is correct — the trajectory
/// curves where Jove actually is, not somewhere else.
#[test]
fn test_slingshot_turn_near_flyby_body() {
    let params = load_slingshot_params();
    let result = compute_slingshot_with_details(&params).expect("slingshot should compute");
    let (system, _) = build_system_from_params(&params);

    let times = waypoint_times(
        result.leg1_count,
        result.soi_count,
        result.wps.len(),
        result.time1,
        result.soi_time,
        result.time2,
    );

    // Step an orrery in lockstep to get time-correct Jove positions
    let mut orrery = Orrery::new(&system, result.depart_time);
    let mut max_turn_angle = 0.0_f64;
    let mut max_turn_idx = 0_usize;
    let mut min_jove_dist = f64::INFINITY;
    let mut min_jove_dist_idx = 0_usize;
    let mut prev_time = 0.0_f64;

    for (i, wp) in result.wps.iter().enumerate() {
        // Advance orrery to this waypoint's time
        let dt = times[i] - prev_time;
        if dt > 0.0 {
            orrery.step(dt);
        }
        prev_time = times[i];

        let jove_pos = orrery.body_position(result.via_idx);
        let dist = wp.distance(jove_pos);
        if dist < min_jove_dist {
            min_jove_dist = dist;
            min_jove_dist_idx = i;
        }

        if i > 0 && i < result.wps.len() - 1 {
            let v1 = result.wps[i] - result.wps[i - 1];
            let v2 = result.wps[i + 1] - result.wps[i];
            let dot = v1.normalize().dot(v2.normalize()).clamp(-1.0, 1.0);
            let angle = dot.acos().to_degrees();
            if angle > max_turn_angle {
                max_turn_angle = angle;
                max_turn_idx = i;
            }
        }
    }

    // The sharpest turn should be within 2x SOI of Jove at the correct time
    // (physics correctness check)
    let turn_wp = result.wps[max_turn_idx];
    let turn_time = times[max_turn_idx];
    let jove_at_turn = orrery_body_position_at(
        &Orrery::new(&system, result.depart_time),
        result.via_idx,
        turn_time,
    );
    let dist_turn_to_jove = turn_wp.distance(jove_at_turn);

    eprintln!(
        "Sharpest turn: wp {max_turn_idx}, angle={max_turn_angle:.1}deg, dist={:.4} AU = {:.2}x SOI",
        dist_turn_to_jove / AU,
        dist_turn_to_jove / result.soi
    );
    eprintln!(
        "Closest approach: wp {min_jove_dist_idx}, dist={:.4} AU = {:.2}x SOI",
        min_jove_dist / AU,
        min_jove_dist / result.soi
    );

    assert!(
        dist_turn_to_jove / result.soi < 2.0,
        "Sharpest turn at {:.2}x SOI from Jove — physics bug",
        dist_turn_to_jove / result.soi
    );
}

/// Test 2: Quantify Keplerian vs N-body divergence for Jove over
/// slingshot-scale timespans (~1 year). A fresh Orrery from Keplerian
/// elements may place bodies at slightly different positions than an
/// orrery that was stepped forward via N-body.
#[test]
fn test_orrery_keplerian_vs_nbody_divergence_at_slingshot_scale() {
    let params = load_slingshot_params();
    let (system, _) = build_system_from_params(&params);
    let via_idx = 2; // Jove

    // Create orrery at t=0, step forward by ~1 year
    let forward_time = 365.25 * 86400.0;
    let mut orrery = Orrery::new(&system, 0.0);
    let step: f64 = 3600.0;
    let steps = (forward_time / step).ceil() as u64;
    for _ in 0..steps {
        orrery.step(step);
    }
    let jove_nbody = orrery.body_position(via_idx);

    // Create fresh orrery from Keplerian at the same time
    let fresh = Orrery::new(&system, forward_time);
    let jove_keplerian = fresh.body_position(via_idx);

    let divergence = jove_nbody.distance(jove_keplerian);
    let r_via = system.approx_star_distance(via_idx).max(1.0);
    let soi = sphere_of_influence(r_via, system.bodies[via_idx].mass, system.star_mass);

    eprintln!(
        "After {:.0} days: N-body vs Keplerian divergence = {:.6} AU = {:.4}x SOI",
        forward_time / 86400.0,
        divergence / AU,
        divergence / soi
    );

    // Document the divergence — it exists but should be small relative to SOI
    // (If > 0.5 SOI, orrery re-creation is a significant source of error)
    assert!(divergence / soi < 0.5, "Orrery divergence {:.4}x SOI is too large", divergence / soi);
}

/// Test 3: Verify that trajectory direction is continuous at stitch points
/// (leg1→SOI and SOI→leg2). Large direction changes at stitch points
/// indicate a "silent burn" that isn't marked in the trajectory.
#[test]
fn test_slingshot_stitch_direction_continuity() {
    let params = load_slingshot_params();
    let result = compute_slingshot_with_details(&params).expect("slingshot should compute");

    // Check direction change at each waypoint, focusing on stitch boundaries
    let leg1_soi_boundary = result.leg1_count - 1;
    let soi_leg2_boundary = result.leg1_count + result.soi_count - 2;

    let mut max_angle_at_stitch = 0.0_f64;
    let mut stitch_label = "";

    for boundary in [leg1_soi_boundary, soi_leg2_boundary] {
        if boundary > 0 && boundary < result.wps.len() - 1 {
            let v1 = result.wps[boundary] - result.wps[boundary - 1];
            let v2 = result.wps[boundary + 1] - result.wps[boundary];
            let dot = v1.normalize().dot(v2.normalize()).clamp(-1.0, 1.0);
            let angle = dot.acos().to_degrees();
            eprintln!("Stitch at wp {boundary}: direction change = {angle:.1} degrees");
            if angle > max_angle_at_stitch {
                max_angle_at_stitch = angle;
                stitch_label =
                    if boundary == leg1_soi_boundary { "leg1->SOI" } else { "SOI->leg2" };
            }
        }
    }

    eprintln!("Max stitch direction change: {max_angle_at_stitch:.1} degrees at {stitch_label}");

    // Direction changes > 30 degrees at stitch points indicate a problem.
    // The SOI exit → leg 2 stitch can have a course correction, but it
    // should be modest. Very large angles suggest the legs aren't connected
    // physically.
    assert!(
        max_angle_at_stitch < 30.0,
        "Direction change {max_angle_at_stitch:.1} degrees at {stitch_label} is too large"
    );
}

/// Test 4: Compare Jove's position from a game orrery (stepped from
/// departure) vs the trajectory's time-correct position at several
/// points during the flight. Quantifies the rendering mismatch.
#[test]
fn test_slingshot_game_orrery_vs_trajectory_orrery() {
    let params = load_slingshot_params();
    let result = compute_slingshot_with_details(&params).expect("slingshot should compute");
    let (system, _) = build_system_from_params(&params);

    let times = waypoint_times(
        result.leg1_count,
        result.soi_count,
        result.wps.len(),
        result.time1,
        result.soi_time,
        result.time2,
    );

    // "Rendering orrery" — fresh from Keplerian at current_time (0.0),
    // how game.rs would display bodies
    let render_orrery = Orrery::new(&system, 0.0);

    // Check at 25%, 50%, 75% of trajectory
    let total_time = result.time1 + result.soi_time + result.time2;
    for &frac in &[0.25, 0.50, 0.75] {
        let target_time = total_time * frac;
        // Find the waypoint closest to this time
        let wp_idx = times.iter().position(|&t| t >= target_time).unwrap_or(times.len() - 1);
        let wp = result.wps[wp_idx];

        // Jove from trajectory orrery (time-correct)
        let jove_correct = orrery_body_position_at(
            &Orrery::new(&system, result.depart_time),
            result.via_idx,
            times[wp_idx],
        );

        // Jove from render orrery (at current_time = 0)
        let jove_render = render_orrery.body_position(result.via_idx);

        let drift = jove_correct.distance(jove_render);
        eprintln!(
            "At {:.0}% (wp {wp_idx}, t={:.0} days): Jove drift = {:.4} AU = {:.2}x SOI, ship-to-Jove(correct) = {:.4} AU",
            frac * 100.0,
            times[wp_idx] / 86400.0,
            drift / AU,
            drift / result.soi,
            wp.distance(jove_correct) / AU
        );

        // The rendering drift is expected to be large because the trajectory
        // spans years. This test documents the magnitude rather than asserting
        // it's small (it won't be — that's the bug we're investigating).
    }

    // The rendering mismatch at leg1 flyby time is the key visual bug.
    // Jove moves ~100 degrees in its orbit during the wait+travel time.
    let flyby_wp_idx = result.leg1_count - 1;
    let jove_at_flyby = orrery_body_position_at(
        &Orrery::new(&system, result.depart_time),
        result.via_idx,
        times[flyby_wp_idx],
    );
    let jove_at_render = render_orrery.body_position(result.via_idx);
    let flyby_drift = jove_at_flyby.distance(jove_at_render);

    eprintln!(
        "At flyby (wp {flyby_wp_idx}): Jove drift = {:.4} AU = {:.2}x SOI",
        flyby_drift / AU,
        flyby_drift / result.soi
    );
    // The drift is the root cause of the visual bug: Jove appears far from
    // where the trajectory curves because the renderer shows Jove at
    // current_time, not at the trajectory's flyby time.
    assert!(flyby_drift / AU > 0.1, "Expected significant rendering drift at flyby time");
}

/// Test 5: Parametric test over multiple orbital geometries. For each
/// configuration that produces a valid slingshot, verify the sharpest
/// turn coincides with the closest approach to the flyby body.
#[test]
fn test_random_slingshot_geometries() {
    let base = load_slingshot_params();
    let anomalies = [0.0, 0.5, 1.0, 1.5, 2.0, 2.5, 3.0, 3.5, 4.0, 4.5, 5.0, 5.5];

    let mut tested = 0;
    let mut passed = 0;

    for &jove_anomaly in &anomalies {
        let params = ScenarioParams { jove_anomaly, ..base.clone() };
        let Some(result) = compute_slingshot_with_details(&params) else {
            continue;
        };
        tested += 1;

        let (system, _) = build_system_from_params(&params);
        let times = waypoint_times(
            result.leg1_count,
            result.soi_count,
            result.wps.len(),
            result.time1,
            result.soi_time,
            result.time2,
        );

        // Step orrery for time-correct body positions
        let mut orrery = Orrery::new(&system, result.depart_time);
        let mut max_turn_angle = 0.0_f64;
        let mut max_turn_idx = 0_usize;
        let mut min_jove_dist = f64::INFINITY;
        let mut min_jove_dist_idx = 0_usize;
        let mut prev_time = 0.0_f64;

        for (i, wp) in result.wps.iter().enumerate() {
            let dt = times[i] - prev_time;
            if dt > 0.0 {
                orrery.step(dt);
            }
            prev_time = times[i];

            let jove_pos = orrery.body_position(result.via_idx);
            let dist = wp.distance(jove_pos);
            if dist < min_jove_dist {
                min_jove_dist = dist;
                min_jove_dist_idx = i;
            }

            if i > 0 && i < result.wps.len() - 1 {
                let v1 = result.wps[i] - result.wps[i - 1];
                let v2 = result.wps[i + 1] - result.wps[i];
                let dot = v1.normalize().dot(v2.normalize()).clamp(-1.0, 1.0);
                let angle = dot.acos().to_degrees();
                if angle > max_turn_angle {
                    max_turn_angle = angle;
                    max_turn_idx = i;
                }
            }
        }

        // Sharpest turn should be near Jove at the correct time.
        // The SOI exit stitch point (wp ~400) is up to 3x SOI from Jove,
        // so we use 5x SOI as the threshold. The turn can be either at
        // the closest approach (deep in SOI) or at the SOI exit stitch
        // (course correction to aim at destination).
        let turn_wp = result.wps[max_turn_idx];
        let turn_time = times[max_turn_idx];
        let jove_at_turn = orrery_body_position_at(
            &Orrery::new(&system, result.depart_time),
            result.via_idx,
            turn_time,
        );
        let dist_turn_to_jove = turn_wp.distance(jove_at_turn);
        let turn_near_flyby = dist_turn_to_jove / result.soi < 5.0;

        eprintln!(
            "anomaly={jove_anomaly:.1}: turn_wp={max_turn_idx}, angle={max_turn_angle:.1}deg, \
             turn_dist={:.2}x SOI, closest={min_jove_dist_idx} at {:.2}x SOI {}",
            dist_turn_to_jove / result.soi,
            min_jove_dist / result.soi,
            if turn_near_flyby { "OK" } else { "MISMATCH" }
        );

        if turn_near_flyby {
            passed += 1;
        }
    }

    eprintln!("{passed}/{tested} geometries passed (turn near flyby)");
    assert!(tested > 0, "No slingshot geometries converged");
    // At least half should pass (some geometries may have weak flybys)
    assert!(passed * 2 >= tested, "Only {passed}/{tested} geometries have turn near flyby");
}
