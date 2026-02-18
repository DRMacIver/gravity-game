use crate::game::{Camera, Game, GameConfig};
use crate::orbit::AU;
use crate::scenario_data::{
    build_basic_from_data, build_jovian_from_data, build_slingshot_from_data,
};
use crate::ship::ShipConfig;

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
    vec![
        Scenario {
            id: "basic",
            name: "Basic Transfer",
            description:
                "Two stations orbiting a star: Inner Station at ~1 AU, Outer Station at ~2 AU. \
                           Practice direct Hohmann-like transfers between them.",
            build: build_basic_scenario,
        },
        Scenario {
            id: "jovian",
            name: "Jovian Gap",
            description:
                "A gas giant orbits between Inner Station (1 AU) and Outer Station (~4 AU). \
                           Its gravity well blocks direct Hohmann transfers \u{2014} plan your route carefully.",
            build: build_jovian_scenario,
        },
        Scenario {
            id: "slingshot",
            name: "Slingshot",
            description:
                "A massive gas giant sits between Kepler Station and distant Frontier Post. \
                           Direct transfer is too expensive \u{2014} use the giant\u{2019}s gravity to sling yourself there.",
            build: build_slingshot_scenario,
        },
    ]
}

/// Standard ship config used by all scenarios: engine 2, tank 1 = 2,000 kg / 80 km/s.
pub const SCENARIO_SHIP: ShipConfig =
    ShipConfig { fuel_fraction: 1.0, engine_level: 2, fuel_tank_level: 1 };

fn scenario_game(seed: u64, system: crate::world::SolarSystem, zoom_au: f64) -> Game {
    let config = GameConfig { seed, ship: SCENARIO_SHIP };
    let mut game = Game::new_scenario(config, system);
    game.camera = Camera::new();
    game.camera.zoom = AU * zoom_au / 600.0;
    game.camera.target_zoom = game.camera.zoom;
    game
}

/// Build the basic two-station scenario.
pub fn build_basic_scenario() -> Game {
    let (system, _ship) = build_basic_from_data();
    scenario_game(994, system, 6.0)
}

/// Build the Jovian Gap scenario.
pub fn build_jovian_scenario() -> Game {
    let (system, _ship) = build_jovian_from_data();
    scenario_game(1337, system, 10.0)
}

/// Build the Slingshot scenario.
pub fn build_slingshot_scenario() -> Game {
    let (system, _ship) = build_slingshot_from_data();
    scenario_game(42, system, 30.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_scenario_count() {
        let all = scenarios();
        assert_eq!(all.len(), 3);
        assert_eq!(all[0].id, "basic");
        assert_eq!(all[1].id, "jovian");
        assert_eq!(all[2].id, "slingshot");
    }

    #[test]
    fn test_basic_scenario_builds() {
        let game = build_basic_scenario();
        assert!(game.docked_at.is_some());
        assert_eq!(game.system.bodies.len(), 3);
        assert_eq!(game.system.inhabited_indices().len(), 2);
    }

    #[test]
    fn test_basic_scenario_full_fuel() {
        let game = build_basic_scenario();
        assert!((game.ship.fuel - game.ship.fuel_capacity).abs() < 1e-6);
    }

    #[test]
    fn test_jovian_scenario_builds() {
        let game = build_jovian_scenario();
        assert!(game.docked_at.is_some());
        assert_eq!(game.system.bodies.len(), 4);
        assert_eq!(game.system.inhabited_indices().len(), 2);
    }

    #[test]
    fn test_jovian_scenario_full_fuel() {
        let game = build_jovian_scenario();
        assert!((game.ship.fuel - game.ship.fuel_capacity).abs() < 1e-6);
    }

    #[test]
    fn test_slingshot_scenario_builds() {
        let game = build_slingshot_scenario();
        assert!(game.docked_at.is_some());
        assert_eq!(game.system.bodies.len(), 4);
        assert_eq!(game.system.inhabited_indices().len(), 2);
    }

    #[test]
    fn test_slingshot_scenario_full_fuel() {
        let game = build_slingshot_scenario();
        assert!((game.ship.fuel - game.ship.fuel_capacity).abs() < 1e-6);
    }
}
