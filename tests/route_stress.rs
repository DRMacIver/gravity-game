//! Stress tests for multi-hop routes in perturbed systems.
//!
//! These tests use proptest to generate random sequences of transfers
//! and check that the arrival assertion never fires. Each test builds
//! a real scenario and flies the ship through multiple legs.

use gravity_game::test_support::*;
use proptest::prelude::*;

/// Simulate a complete transit by running `update()` once with high time warp.
fn fly_to_arrival(game: &mut Game) {
    let GameState::InTransit { ref transfer, elapsed, .. } = game.state else {
        panic!("fly_to_arrival called but not in transit");
    };
    // Account for wait time (negative elapsed) + actual travel
    let total = transfer.travel_time - elapsed;
    game.time_warp = total;
    game.update(1.001);
    assert!(matches!(game.state, GameState::Docked), "ship did not arrive after update");
}

/// Pick a random affordable transfer option and launch it.
/// Returns false if no affordable option exists.
fn try_launch_random(game: &mut Game, option_idx: usize) -> bool {
    let GameState::TransferSelect { ref options, .. } = game.state else {
        return false;
    };
    let affordable: Vec<usize> =
        options.iter().enumerate().filter(|(_, o)| o.affordable).map(|(i, _)| i).collect();
    if affordable.is_empty() {
        game.cancel_transfer();
        return false;
    }
    let idx = affordable[option_idx % affordable.len()];
    if let GameState::TransferSelect { ref mut selected, .. } = game.state {
        *selected = idx;
    }
    game.launch_transfer();
    matches!(game.state, GameState::InTransit { .. })
}

/// Wait some game time while docked (paused doesn't advance game time,
/// so we temporarily unpause and update).
fn wait_time(game: &mut Game, seconds: f64) {
    if seconds <= 0.0 {
        return;
    }
    let was_paused = game.paused;
    game.paused = false;
    let old_warp = game.time_warp;
    game.time_warp = seconds;
    game.update(1.0);
    game.time_warp = old_warp;
    game.paused = was_paused;
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(20))]

    /// Random multi-hop route through Triple Giants.
    ///
    /// Strategy: start at a random inhabited body, pick random destinations,
    /// wait random amounts of time, and fly random affordable transfers.
    #[test]
    #[ignore = "slow: ~2min per case, Triple Giants N-body physics"]
    fn triple_giants_random_route(
        // Which inhabited body to start at (0-2 maps to indices 4-6)
        start_offset in 0_usize..3,
        // Sequence of (wait_days, dest_offset, option_pick) for up to 3 legs
        leg0_wait in 0.0_f64..365.0,
        leg0_dest in 0_usize..2,
        leg0_opt in 0_usize..10,
        leg1_wait in 0.0_f64..365.0,
        leg1_dest in 0_usize..2,
        leg1_opt in 0_usize..10,
        leg2_wait in 0.0_f64..365.0,
        leg2_dest in 0_usize..2,
        leg2_opt in 0_usize..10,
    ) {
        let mut game = build_triple_giants_scenario();
        let inhabited = game.system.inhabited_indices();
        prop_assert!(inhabited.len() >= 3);

        // Dock at a random starting body
        let start_body = inhabited[start_offset % inhabited.len()];
        game.docked_at = Some(start_body);

        let legs = [
            (leg0_wait, leg0_dest, leg0_opt),
            (leg1_wait, leg1_dest, leg1_opt),
            (leg2_wait, leg2_dest, leg2_opt),
        ];

        for (i, &(wait_days, dest_offset, opt_pick)) in legs.iter().enumerate() {
            let current = game.docked_at.unwrap();

            // Wait some time
            wait_time(&mut game, wait_days * 86_400.0);

            // Pick a destination different from current
            let others: Vec<usize> = inhabited.iter()
                .copied()
                .filter(|&b| b != current)
                .collect();
            if others.is_empty() {
                break;
            }
            let dest = others[dest_offset % others.len()];

            eprintln!(
                "Leg {i}: time={:.2}y, {} -> {}, wait={:.0}d",
                game.time / 86_400.0 / 365.25,
                game.system.bodies[current].name,
                game.system.bodies[dest].name,
                wait_days,
            );

            // Compute transfers
            game.select_destination(dest);

            if !matches!(game.state, GameState::TransferSelect { .. }) {
                eprintln!("  No transfers available, stopping");
                break;
            }

            // Log available options
            if let GameState::TransferSelect { ref options, .. } = game.state {
                for (j, opt) in options.iter().enumerate() {
                    eprintln!(
                        "  Option {j}: {} dv={:.0} fuel={:.0} affordable={} via={:?}",
                        opt.label, opt.delta_v, opt.fuel_required, opt.affordable, opt.via_bodies
                    );
                }
            }

            // Try to launch
            if !try_launch_random(&mut game, opt_pick) {
                eprintln!("  No affordable option, stopping");
                break;
            }

            // Fly to arrival — this is where the assertion lives
            fly_to_arrival(&mut game);

            eprintln!(
                "  Arrived at {} with {:.0}/{:.0} fuel",
                game.system.bodies[dest].name,
                game.ship.fuel,
                game.ship.fuel_capacity,
            );

            // Refuel happens automatically on arrival
        }
    }
}

/// Concrete regression test: start at body 4, wait 0 days, fly to body 5.
/// This is the simplest possible route in Triple Giants.
#[test]
#[ignore = "slow: Triple Giants N-body physics"]
fn triple_giants_simple_hop() {
    let mut game = build_triple_giants_scenario();
    let inhabited = game.system.inhabited_indices();
    assert!(inhabited.len() >= 3);

    let from = inhabited[0];
    let to = inhabited[1];
    assert_eq!(game.docked_at, Some(from));

    game.select_destination(to);
    assert!(matches!(game.state, GameState::TransferSelect { .. }));

    if let GameState::TransferSelect { ref options, .. } = game.state {
        let affordable = options.iter().any(|o| o.affordable);
        assert!(affordable, "no affordable option from {from} to {to}");
    }

    try_launch_random(&mut game, 0);
    fly_to_arrival(&mut game);
    assert_eq!(game.docked_at, Some(to));
}

/// Concrete regression test: round trip after waiting.
/// Go from body 4 to body 6, wait 100 days, return to body 4.
#[test]
#[ignore = "slow: Triple Giants N-body physics"]
fn triple_giants_round_trip_with_wait() {
    let mut game = build_triple_giants_scenario();
    let inhabited = game.system.inhabited_indices();
    let from = inhabited[0];
    let to = inhabited[2];

    // First leg
    game.select_destination(to);
    assert!(matches!(game.state, GameState::TransferSelect { .. }));
    assert!(try_launch_random(&mut game, 0));
    fly_to_arrival(&mut game);
    assert_eq!(game.docked_at, Some(to));

    // Wait 100 days
    wait_time(&mut game, 100.0 * 86_400.0);

    // Return leg
    game.select_destination(from);
    if matches!(game.state, GameState::TransferSelect { .. }) && try_launch_random(&mut game, 0) {
        fly_to_arrival(&mut game);
        assert_eq!(game.docked_at, Some(from));
    }
}
