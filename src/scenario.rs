use crate::economy::{EconomyConfig, Market, SettlementType};
use crate::game::{Camera, Game, GameConfig};
use crate::orbit::{OrbitalElements, AU};
use crate::rng::Rng;
use crate::ship::ShipConfig;
use crate::world::{Body, BodyType, SolarSystem, WorldConfig};

/// A playtest scenario with a hand-crafted game state.
#[allow(missing_docs)]
pub struct Scenario {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub build: fn() -> Game,
}

/// Return all available scenarios.
pub fn scenarios() -> Vec<Scenario> {
    vec![Scenario {
        id: "slingshot",
        name: "Slingshot Demo",
        description: "3-planet system: use a gas giant flyby to reach the outer frontier. \
                       Direct transfer requires too much fuel — you must slingshot via Jove.",
        build: build_slingshot_scenario,
    }]
}

/// Star mass matching the standard system.
const STAR_MASS: f64 = 1.989e30;

/// Build the slingshot demo scenario.
///
/// Three bodies plus star (params optimised via grid search over
/// `slingshot_score`; see `optimize_slingshot` test):
/// - Kepler Station at 1.0 AU, anomaly 0 (start, inhabited)
/// - Jove at 2.0 AU, anomaly 3.77 rad (Jupiter, flyby target)
/// - Frontier Post at 50.0 AU, anomaly 0.0 rad (destination, inhabited)
///
/// With engine level 2 (`v_e` = 80 km/s), fuel tank level 1 (2 000 kg
/// capacity), and fuel fraction 0.5 (1 000 kg loaded), no direct
/// transfer is affordable, while the slingshot via Jove costs ~970 kg.
fn build_slingshot_scenario() -> Game {
    let mut rng = Rng::new(999);

    let bodies = vec![
        // Star
        Body {
            name: "Sol".to_string(),
            mass: STAR_MASS,
            radius: 7e8,
            body_type: BodyType::Star,
            parent: None,
            orbit: None,
            inhabited: false,
            settlement: None,
            market: None,
        },
        // Kepler Station — 1.0 AU circular, inhabited
        Body {
            name: "Kepler Station".to_string(),
            mass: 6e24,
            radius: 6e6,
            body_type: BodyType::Rocky,
            parent: Some(0),
            orbit: Some(OrbitalElements::circular(AU, 0.0, STAR_MASS)),
            inhabited: true,
            settlement: Some(SettlementType::Colony),
            market: Some(Market::generate(SettlementType::Colony, &mut rng)),
        },
        // Jove — 2.0 AU circular, super-Jupiter gas giant (flyby target)
        Body {
            name: "Jove".to_string(),
            mass: 1.898e28,
            radius: 7e7,
            body_type: BodyType::GasGiant,
            parent: Some(0),
            orbit: Some(OrbitalElements::circular(2.0 * AU, 3.77, STAR_MASS)),
            inhabited: false,
            settlement: None,
            market: None,
        },
        // Frontier Post — 50.0 AU circular, inhabited
        Body {
            name: "Frontier Post".to_string(),
            mass: 6e24,
            radius: 6e6,
            body_type: BodyType::Rocky,
            parent: Some(0),
            orbit: Some(OrbitalElements::circular(50.0 * AU, 0.0, STAR_MASS)),
            inhabited: true,
            settlement: Some(SettlementType::TechHub),
            market: Some(Market::generate(SettlementType::TechHub, &mut rng)),
        },
    ];

    let system = SolarSystem { bodies, star_mass: STAR_MASS };

    // Ship config: moderate engine + partially loaded fuel → slingshot required.
    // Under N-body physics with mid-course corrections, the direct transfer
    // to 50 AU needs ~1 223 kg of fuel, exceeding the 1 200 kg on board,
    // while the slingshot (including mid-course corrections) costs ~1 167 kg.
    let ship_config = ShipConfig {
        starting_credits: 50_000.0,
        fuel_fraction: 0.6,
        engine_level: 2,
        fuel_tank_level: 1,
        cargo_level: 1,
        nav_level: 3,
    };

    let config = GameConfig {
        seed: 999,
        world: WorldConfig::default(),
        ship: ship_config,
        economy: EconomyConfig::default(),
    };

    let mut game = Game::new_scenario(config, system);

    // Wider zoom for the system (50 AU extent)
    game.camera = Camera::new();
    game.camera.zoom = AU * 55.0 / 600.0;
    game.camera.target_zoom = game.camera.zoom;

    game
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ship::Ship;
    use crate::transfer::{compute_slingshot_transfers, compute_transfers};
    use crate::world::BodyType;

    /// Build a 4-body system and ship from a parameter vector.
    ///
    /// Params: `[jove_dist_au, frontier_dist_au, jove_anomaly, frontier_anomaly, jove_mass_mult]`
    fn build_system_from_params(params: &[f64]) -> (SolarSystem, Ship) {
        let mut rng = Rng::new(999);

        let bodies = vec![
            Body {
                name: "Sol".to_string(),
                mass: STAR_MASS,
                radius: 7e8,
                body_type: BodyType::Star,
                parent: None,
                orbit: None,
                inhabited: false,
                settlement: None,
                market: None,
            },
            Body {
                name: "Kepler Station".to_string(),
                mass: 6e24,
                radius: 6e6,
                body_type: BodyType::Rocky,
                parent: Some(0),
                orbit: Some(OrbitalElements::circular(AU, 0.0, STAR_MASS)),
                inhabited: true,
                settlement: Some(SettlementType::Colony),
                market: Some(Market::generate(SettlementType::Colony, &mut rng)),
            },
            Body {
                name: "Jove".to_string(),
                mass: 1.898e27 * params[4],
                radius: 7e7,
                body_type: BodyType::GasGiant,
                parent: Some(0),
                orbit: Some(OrbitalElements::circular(params[0] * AU, params[2], STAR_MASS)),
                inhabited: false,
                settlement: None,
                market: None,
            },
            Body {
                name: "Frontier Post".to_string(),
                mass: 6e24,
                radius: 6e6,
                body_type: BodyType::Rocky,
                parent: Some(0),
                orbit: Some(OrbitalElements::circular(params[1] * AU, params[3], STAR_MASS)),
                inhabited: true,
                settlement: Some(SettlementType::TechHub),
                market: Some(Market::generate(SettlementType::TechHub, &mut rng)),
            },
        ];

        let system = SolarSystem { bodies, star_mass: STAR_MASS };
        let ship = Ship::new_from_config(&ShipConfig {
            starting_credits: 50_000.0,
            fuel_fraction: 0.6,
            engine_level: 2,
            fuel_tank_level: 1,
            cargo_level: 1,
            nav_level: 3,
        });

        (system, ship)
    }

    /// Score a parameter vector: higher = slingshot more advantageous.
    ///
    /// Returns `direct_fuel / slingshot_fuel` (capped when either is infinite).
    fn slingshot_score(params: &[f64]) -> f64 {
        let (system, ship) = build_system_from_params(params);
        let direct = compute_transfers(&system, &ship, 1, 3, 0.0);
        let slingshots = compute_slingshot_transfers(&system, &ship, 1, 3, 0.0);

        let sling_fuel = slingshots.first().map_or(f64::INFINITY, |o| o.fuel_required);
        let direct_fuel = direct.first().map_or(f64::INFINITY, |o| o.fuel_required);

        let effective_direct = direct_fuel.min(ship.fuel * 10.0);
        effective_direct / sling_fuel.max(1.0)
    }

    /// Generic gradient ascent using forward finite-difference gradients.
    ///
    /// Tracks best-ever params/score to handle overshooting.
    fn gradient_ascent(
        initial: &[f64],
        bounds: &[(f64, f64)],
        score_fn: &dyn Fn(&[f64]) -> f64,
        learning_rate: f64,
        eps: f64,
        max_steps: usize,
    ) -> (Vec<f64>, f64) {
        let n = initial.len();
        let mut params = initial.to_vec();
        let mut best_params = params.clone();
        let mut best_score = f64::NEG_INFINITY;

        for _ in 0..max_steps {
            let base_score = score_fn(&params);
            if base_score > best_score {
                best_score = base_score;
                best_params.clone_from(&params);
            }

            let mut grad = vec![0.0; n];
            for i in 0..n {
                let mut perturbed = params.clone();
                perturbed[i] = (params[i] + eps).clamp(bounds[i].0, bounds[i].1);
                let delta = perturbed[i] - params[i];
                grad[i] = (score_fn(&perturbed) - base_score) / delta.max(eps);
            }

            for i in 0..n {
                params[i] = learning_rate.mul_add(grad[i], params[i]);
                params[i] = params[i].clamp(bounds[i].0, bounds[i].1);
            }
        }

        (best_params, best_score)
    }

    #[test]
    fn test_all_scenarios_build() {
        for scenario in scenarios() {
            let game = (scenario.build)();
            assert!(game.docked_at.is_some());
            assert!(!game.system.bodies.is_empty());
            assert!(!game.system.inhabited_indices().is_empty());
        }
    }

    #[test]
    fn test_slingshot_scenario_geometry() {
        let game = build_slingshot_scenario();
        // 4 bodies: star + 3
        assert_eq!(game.system.bodies.len(), 4);
        // Check body types
        assert_eq!(game.system.bodies[0].body_type, BodyType::Star);
        assert_eq!(game.system.bodies[1].body_type, BodyType::Rocky);
        assert_eq!(game.system.bodies[2].body_type, BodyType::GasGiant);
        assert_eq!(game.system.bodies[3].body_type, BodyType::Rocky);
        // Check inhabited status
        assert!(game.system.bodies[1].inhabited);
        assert!(!game.system.bodies[2].inhabited);
        assert!(game.system.bodies[3].inhabited);
        // Check approximate orbital radii
        let r1 = game.system.approx_star_distance(1) / AU;
        let r2 = game.system.approx_star_distance(2) / AU;
        let r3 = game.system.approx_star_distance(3) / AU;
        assert!((r1 - 1.0).abs() < 0.1);
        assert!((r2 - 2.0).abs() < 0.1);
        assert!((r3 - 50.0).abs() < 0.1);
    }

    #[test]
    fn test_slingshot_scenario_has_slingshot_option() {
        let game = build_slingshot_scenario();
        // Gas giant at index 2 should be a valid flyby body
        assert_eq!(game.system.bodies[2].body_type, BodyType::GasGiant);
        assert!(game.system.bodies[2].orbit.is_some());
        let options = compute_slingshot_transfers(&game.system, &game.ship, 1, 3, 0.0);
        // Should find at least one slingshot option via Jove
        assert!(!options.is_empty());
        assert!(options[0].label.contains("Jove"));
    }

    #[test]
    fn test_slingshot_scenario_has_direct_option() {
        let game = build_slingshot_scenario();
        let options = compute_transfers(&game.system, &game.ship, 1, 3, 0.0);
        assert!(!options.is_empty());
    }

    #[test]
    fn test_slingshot_scenario_select_destination_includes_slingshots() {
        // This is the actual game flow test: build the scenario, select
        // Frontier Post as destination, and verify the resulting transfer
        // options include a slingshot via Jove (not just direct transfers).
        let mut game = build_slingshot_scenario();
        assert_eq!(game.docked_at, Some(1)); // Docked at Kepler Station
        assert!(matches!(game.state, crate::game::GameState::Docked));

        // Select Frontier Post (index 3) as destination
        game.select_destination(3);

        // Should now be in TransferSelect state
        if let crate::game::GameState::TransferSelect { options, .. } = &game.state {
            // Verify at least one option mentions "Jove" (slingshot)
            let has_slingshot = options.iter().any(|o| o.label.contains("Jove"));
            assert!(has_slingshot);
            // The slingshot should have via_body set to Jove (index 2)
            let slingshot = options.iter().find(|o| o.label.contains("Jove")).unwrap();
            assert_eq!(slingshot.via_body, Some(2));

            // Slingshot should be the cheapest option (rank 0)
            let jove_rank = options.iter().position(|o| o.label.contains("Jove")).unwrap();
            assert_eq!(jove_rank, 0);

            // Verify the slingshot waypoints actually pass near Jove.
            // Check against time-correct Jove positions using SOI-based tolerance.
            let r_via = game.system.approx_star_distance(2).max(1.0);
            let jove_mass = game.system.bodies[2].mass;
            let soi = r_via * (jove_mass / game.system.star_mass).powf(0.4);
            let depart_time = slingshot.wait_time;
            let travel_time = slingshot.travel_time;
            let mut min_dist = f64::INFINITY;
            // Sample Jove positions across the transfer and check against
            // all waypoints. This avoids time-mapping issues between the
            // waypoint array and the total travel time.
            for t_frac in 0..=1000 {
                let t = depart_time + travel_time * f64::from(t_frac) / 1000.0;
                let jove_pos = game.system.body_position(2, t);
                for wp in slingshot.trajectory.waypoints() {
                    let d = wp.distance(jove_pos);
                    if d < min_dist {
                        min_dist = d;
                    }
                }
            }
            assert!(min_dist < soi * 2.0);
        } else {
            unreachable!()
        }
    }

    #[test]
    fn test_scenario_count() {
        let all = scenarios();
        assert!(!all.is_empty());
        // Each scenario has non-empty fields
        for s in &all {
            assert!(!s.id.is_empty());
            assert!(!s.name.is_empty());
            assert!(!s.description.is_empty());
        }
    }

    #[test]
    fn test_gradient_ascent_quadratic() {
        // Maximize f(x) = 10 - (x-3)^2, optimal at x=3 with score=10
        let score_fn = |params: &[f64]| (params[0] - 3.0).mul_add(-(params[0] - 3.0), 10.0);
        let (best, best_score) = gradient_ascent(&[0.0], &[(0.0, 6.0)], &score_fn, 0.5, 0.01, 100);
        assert!((best[0] - 3.0).abs() < 0.1);
        assert!(best_score > 9.9);
    }

    #[test]
    fn test_slingshot_score_returns_finite() {
        // Use a 10× Jupiter mass at 2 AU to ensure the gravity assist is
        // strong enough for the slingshot to produce finite fuel cost.
        let score = slingshot_score(&[2.0, 50.0, 3.77, 0.0, 10.0]);
        assert!(score.is_finite());
        assert!(score > 0.0);
    }

    #[test]
    fn test_slingshot_is_cheapest() {
        let game = build_slingshot_scenario();
        let direct = compute_transfers(&game.system, &game.ship, 1, 3, 0.0);
        let slingshots = compute_slingshot_transfers(&game.system, &game.ship, 1, 3, 0.0);
        let cheapest_direct = direct.first().unwrap();
        let cheapest_slingshot = slingshots.first().unwrap();
        // Direct must exceed fuel on board (slingshot is the only viable option)
        assert!(!cheapest_direct.affordable);
        // Slingshot must be affordable and use far less fuel
        assert!(cheapest_slingshot.affordable);
        assert!(cheapest_slingshot.fuel_required < game.ship.fuel);
    }

    /// End-to-end gameplay test: build scenario, select destination, launch
    /// the slingshot transfer, advance to completion, and verify arrival.
    /// This catches the bug where the trajectory appears valid but the ship
    /// ends up nowhere near its destination.
    #[test]
    fn test_slingshot_scenario_full_playthrough() {
        let mut game = build_slingshot_scenario();
        assert_eq!(game.docked_at, Some(1));

        // Select Frontier Post as destination
        game.select_destination(3);

        // Find and select the slingshot option
        let sling_idx =
            if let crate::game::GameState::TransferSelect { ref options, .. } = game.state {
                let idx = options.iter().position(|o| o.label.contains("Jove")).unwrap();
                assert!(options[idx].affordable);
                idx
            } else {
                unreachable!()
            };
        if let crate::game::GameState::TransferSelect { ref mut selected, .. } = game.state {
            *selected = sling_idx;
        }

        // Launch the transfer
        game.launch_transfer();
        assert!(matches!(game.state, crate::game::GameState::InTransit { .. }));

        // Simulate the full transit — the arrival assertion in update()
        // will panic if the ship's physics don't reach the destination.
        let travel_time = match &game.state {
            crate::game::GameState::InTransit { ref transfer, .. } => transfer.travel_time,
            _ => unreachable!(),
        };
        game.time_warp = travel_time;
        game.update(1.001);

        assert!(matches!(game.state, crate::game::GameState::Docked));
        assert_eq!(game.docked_at, Some(3));
    }
}
