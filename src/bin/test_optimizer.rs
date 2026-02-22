//! Test harness for the burn optimizer.
//!
//! Runs the L-BFGS optimizer on the basic scenario with lambda escalation
//! (matching the actual game behavior) and logs detailed per-iteration
//! behavior to stdout.

use gravity_game::test_support::{
    lambert_initial_guess, lbfgs_optimize, optimizer_objective, params_to_plan_and_sim,
    project_burn_params, pursuit_cleanup_dv, CancelToken, EphemerisCache, Ship, ShipConfig,
    SolarSystem, PURSUIT_ACCEL,
};

const AU: f64 = 1.496e11;

/// Exponential decoding scales (must match `burn_optimizer.rs`).
const DV_SCALE: f64 = 5_000.0;
const TIME_SCALE: f64 = 259.0 * 86400.0;
const MAG_EXP_SCALE: f64 = DV_SCALE / std::f64::consts::E;
const WAIT_EXP_SCALE: f64 = TIME_SCALE / std::f64::consts::E;
const DELAY_EXP_SCALE: f64 = TIME_SCALE / std::f64::consts::E;

/// Decode exponential parameter to physical value.
fn exp_decode(x: f64, scale: f64) -> f64 {
    scale * x.clamp(-20.0, 20.0).exp()
}

fn main() {
    // Build the basic scenario
    let system = build_basic_system();
    let ship = Ship::new_from_config(&ShipConfig {
        fuel_fraction: 1.0,
        engine_level: 2,
        fuel_tank_level: 1,
    });

    let from_idx = 1; // Inner Station
    let to_idx = 2; // Outer Station
    let t_dep = 0.0;

    // Precompute ephemeris
    let t_horizon = 86_400.0 * 365.0 * 5.0;
    let cache = EphemerisCache::precompute(&system, 0.0, t_horizon, 3600.0);

    let from_pos = cache.body_position_at(from_idx, t_dep);
    let (_, from_vel) = cache.body_state_at(from_idx, t_dep);

    let accel = PURSUIT_ACCEL.min(ship.max_acceleration());
    let prop_dt = 600.0; // match game's prop_dt (not explore_dt)

    println!("=== Optimizer Test Harness (L-BFGS + Exp Encoding) ===");
    println!("From: body {} at ({:.3e}, {:.3e})", from_idx, from_pos.x, from_pos.y);
    println!("To: body {to_idx}");
    println!("Ship max_dv: {:.0} m/s", ship.max_delta_v());
    println!("Accel: {accel:.2} m/s^2");
    println!();

    let n_burns = 2_usize;

    // Lambert initial guess
    let mut params =
        lambert_initial_guess(system.star_mass, from_pos, from_vel, to_idx, t_dep, &cache)
            .expect("Lambert initial guess should succeed");

    println!("Lambert initial (exp-encoded): {params:?}");
    let decode = |p: &[f64]| {
        format!(
            "delay={:.0}s burn1=({:.2}rad,{:.0}m/s) wait1={:.0}s burn2=({:.2}rad,{:.0}m/s) wait2={:.0}s",
            exp_decode(p[0], DELAY_EXP_SCALE),
            p[1],
            exp_decode(p[2], MAG_EXP_SCALE),
            exp_decode(p[3], WAIT_EXP_SCALE),
            p[4],
            exp_decode(p[5], MAG_EXP_SCALE),
            exp_decode(p[6], WAIT_EXP_SCALE),
        )
    };
    println!("  = {}", decode(&params));
    println!();

    // Lambda escalation loop (like the actual optimizer)
    let mut lambda = 1.0_f64;
    let mut prev_finishing_dv = f64::INFINITY;
    let cancel = CancelToken::new_for_test();
    loop {
        let current_lambda = lambda;
        let cost = optimizer_objective(
            &params,
            n_burns,
            current_lambda,
            &cache,
            &system,
            from_pos,
            from_vel,
            to_idx,
            t_dep,
            prop_dt,
            accel,
        );
        println!("--- Lambda = {lambda:.2}  start_cost={cost:.0} ---");

        let mut objective = |p: &[f64]| -> f64 {
            optimizer_objective(
                p,
                n_burns,
                current_lambda,
                &cache,
                &system,
                from_pos,
                from_vel,
                to_idx,
                t_dep,
                prop_dt,
                accel,
            )
        };

        let (optimized, final_cost) = lbfgs_optimize(
            &params,
            10, // max iterations per lambda round — stay brief to avoid over-reducing burns
            &mut objective,
            &|p: &mut [f64]| project_burn_params(p, n_burns),
            &|_: &mut [f64], _: &[f64]| {},
            &cancel,
            &mut |iter, cost, _improvement, alpha, p| {
                println!("  iter={iter:3} cost={cost:12.2} alpha={alpha:.2e} {}", decode(p));
            },
        );

        // Compute finishing burn
        let (plan, end_pos, end_vel, _) =
            params_to_plan_and_sim(&optimized, n_burns, &cache, from_pos, from_vel, t_dep, prop_dt);
        let t_arr = t_dep + plan.total_time;
        let target_pos = cache.body_position_at(to_idx, t_arr);
        let target_vel = cache.body_state_at(to_idx, t_arr).1;
        let (pos_dv, vel_dv, flight_time) =
            pursuit_cleanup_dv(end_pos, end_vel, target_pos, target_vel, accel);

        let total_dv = plan.total_dv() + pos_dv + vel_dv;
        let fuel = ship.fuel_for_delta_v(total_dv);
        let finishing_dv = pos_dv + vel_dv;
        println!(
            "  RESULT: cost={final_cost:.0} burn_dv={:.0} finishing_dv={finishing_dv:.1} \
             (pos={pos_dv:.1} vel={vel_dv:.1}) flight={:.1}d fuel={:.0}kg total_dv={:.0}",
            plan.total_dv(),
            (plan.total_time + flight_time) / 86400.0,
            fuel,
            total_dv,
        );

        params = optimized;

        // Check convergence — at prop_dt=600, finishing_dv < 5.0 is excellent
        if finishing_dv < 5.0 {
            // Compare with what build_solution/forward_sim would compute
            use gravity_game::test_support::Ship as Ship2;
            let (fs_end_pos, fs_end_vel, _, fs_burn_fuel) =
                gravity_game::test_support::forward_sim(&plan, &cache, &ship, from_pos, from_vel, t_dep, prop_dt);
            let fs_dist = end_pos.distance(fs_end_pos);
            let fs_vel_diff = (end_vel - fs_end_vel).length();
            let (fs_pos_dv, fs_vel_dv, fs_flight) =
                pursuit_cleanup_dv(fs_end_pos, fs_end_vel, target_pos, target_vel, accel);
            println!(
                "\n  DIAGNOSTIC (forward_sim vs params_to_plan_and_sim):");
            println!(
                "    pos_diff={fs_dist:.1}m vel_diff={fs_vel_diff:.2}m/s");
            println!(
                "    forward_sim finishing: pos_dv={fs_pos_dv:.1} vel_dv={fs_vel_dv:.1} flight={fs_flight:.1}s");
            println!(
                "    forward_sim burn_fuel={fs_burn_fuel:.0}kg + finish_fuel={:.0}kg = {:.0}kg total",
                ship.fuel_for_delta_v(fs_pos_dv + fs_vel_dv),
                fs_burn_fuel + ship.fuel_for_delta_v(fs_pos_dv + fs_vel_dv));
            println!("\nCONVERGED at lambda={lambda:.2}!");
            break;
        }

        // Stop if finishing_dv is not improving (optimizer is stuck)
        if finishing_dv >= prev_finishing_dv * 0.99 {
            println!("\nSTAGNATED at lambda={lambda:.2} (finishing_dv={finishing_dv:.1}, no improvement)");
            break;
        }
        prev_finishing_dv = finishing_dv;

        // Double lambda while far from target, then switch to linear
        if finishing_dv > 100.0 {
            lambda *= 2.0;
        } else {
            lambda += 0.5;
        }
        if lambda > 200.0 {
            println!("\nStopped at lambda={lambda:.2} (limit reached)");
            break;
        }
    }
}

fn build_basic_system() -> SolarSystem {
    use gravity_game::test_support::SettlementType;
    use gravity_game::test_support::{Body, BodyType, OrbitalElements};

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
            orbit: Some(OrbitalElements::circular(1.5 * AU, std::f64::consts::PI, star_mass)),
            inhabited: true,
            settlement: Some(SettlementType::TechHub),
        },
    ];

    SolarSystem { bodies, star_mass }
}
