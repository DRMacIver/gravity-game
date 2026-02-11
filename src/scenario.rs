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
/// Three bodies plus star:
/// - Kepler Station at 1.0 AU (start, inhabited)
/// - Jove at 5.0 AU (gas giant, uninhabited flyby target)
/// - Frontier Post at 30.0 AU (destination, inhabited)
///
/// Ship has enough fuel for the slingshot (1→5→30 AU) but NOT direct (1→30 AU).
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
        // Jove — 5.0 AU circular, gas giant (uninhabited flyby target)
        // Positioned so flyby window is near-immediate (< 30 days)
        Body {
            name: "Jove".to_string(),
            mass: 1.898e27,
            radius: 7e7,
            body_type: BodyType::GasGiant,
            parent: Some(0),
            orbit: Some(OrbitalElements::circular(5.0 * AU, 1.2, STAR_MASS)),
            inhabited: false,
            settlement: None,
            market: None,
        },
        // Frontier Post — 30.0 AU circular, inhabited
        Body {
            name: "Frontier Post".to_string(),
            mass: 6e24,
            radius: 6e6,
            body_type: BodyType::Rocky,
            parent: Some(0),
            orbit: Some(OrbitalElements::circular(30.0 * AU, 2.5, STAR_MASS)),
            inhabited: true,
            settlement: Some(SettlementType::TechHub),
            market: Some(Market::generate(SettlementType::TechHub, &mut rng)),
        },
    ];

    let system = SolarSystem { bodies, star_mass: STAR_MASS };

    // Ship config: high fuel, moderate engine — enough for slingshot but not direct
    let ship_config = ShipConfig {
        starting_credits: 50_000.0,
        fuel_fraction: 1.0,
        engine_level: 2,
        fuel_tank_level: 2,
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

    // Wider zoom for the large system (30 AU extent)
    game.camera = Camera::new();
    game.camera.zoom = AU * 35.0 / 600.0;
    game.camera.target_zoom = game.camera.zoom;

    game
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transfer::{compute_slingshot_transfers, compute_transfers};
    use crate::world::BodyType;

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
        assert!((r2 - 5.0).abs() < 0.1);
        assert!((r3 - 30.0).abs() < 0.1);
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

            // Slingshot should be among the cheapest options (top 3)
            let jove_rank = options.iter().position(|o| o.label.contains("Jove")).unwrap();
            assert!(jove_rank < 3);

            // Verify the slingshot waypoints actually pass near Jove.
            // Jove is at ~5 AU from the star. Some waypoints should be within
            // 2 AU of Jove's position.
            let jove_pos = game.system.body_position(2, 0.0);
            let min_dist = slingshot
                .waypoints
                .iter()
                .map(|wp| wp.distance(jove_pos))
                .fold(f64::INFINITY, f64::min);
            assert!(min_dist < 2.0 * AU);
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
}
