use crate::economy::SettlementType;
use glam::DVec2;

use crate::orbit::{OrbitalElements, AU};

const STAR_MASS: f64 = 1.989e30;
const GAS_GIANT_MASS: f64 = 1.898e27;
const ICE_GIANT_MASS: f64 = 8.681e25;

#[allow(missing_docs)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BodyType {
    Star,
    GasGiant,
    IceGiant,
    Rocky,
    Moon,
    Planetoid,
}

#[allow(missing_docs)]
impl BodyType {
    pub const fn render_radius(self) -> f64 {
        match self {
            Self::Star => 7e8,
            Self::GasGiant => 7e7,
            Self::IceGiant => 2.5e7,
            Self::Rocky => 6e6,
            Self::Moon => 1.5e6,
            Self::Planetoid => 4e5,
        }
    }

    pub const fn color(self) -> [f32; 3] {
        match self {
            Self::Star => [1.0, 0.9, 0.4],
            Self::GasGiant => [0.9, 0.5, 0.2],
            Self::IceGiant => [0.3, 0.6, 0.9],
            Self::Rocky => [0.6, 0.5, 0.4],
            Self::Moon => [0.7, 0.7, 0.7],
            Self::Planetoid => [0.5, 0.5, 0.5],
        }
    }
}

#[derive(Clone, Debug)]
pub struct Body {
    pub name: String,
    pub mass: f64,
    pub radius: f64,
    pub body_type: BodyType,
    pub parent: Option<usize>,
    pub orbit: Option<OrbitalElements>,
    pub inhabited: bool,
    pub settlement: Option<SettlementType>,
}

#[derive(Clone)]
pub struct SolarSystem {
    pub bodies: Vec<Body>,
    pub star_mass: f64,
}

impl SolarSystem {
    /// Get absolute position of a body at a given time (seconds).
    pub fn body_position(&self, idx: usize, time: f64) -> DVec2 {
        let body = &self.bodies[idx];
        let orbital_pos = body.orbit.as_ref().map_or(DVec2::ZERO, |o| o.position_at_time(time));
        let parent_pos = body.parent.map_or(DVec2::ZERO, |p| self.body_position(p, time));
        parent_pos + orbital_pos
    }

    /// Get the mass of a body's gravitational parent (for orbit calculations).
    pub fn parent_mass(&self, idx: usize) -> f64 {
        self.bodies[idx].parent.map_or(0.0, |p| self.bodies[p].mass)
    }

    /// Get indices of all inhabited bodies.
    pub fn inhabited_indices(&self) -> Vec<usize> {
        self.bodies.iter().enumerate().filter(|(_, b)| b.inhabited).map(|(i, _)| i).collect()
    }

    /// Approximate distance between two bodies' orbits around the star.
    /// For moons, uses the parent planet's orbital radius.
    pub fn approx_star_distance(&self, idx: usize) -> f64 {
        let body = &self.bodies[idx];
        match body.body_type {
            BodyType::Star => 0.0,
            BodyType::Moon => {
                // Use parent's distance from star
                body.parent.map_or(0.0, |p| self.approx_star_distance(p))
            }
            _ => body.orbit.as_ref().map_or(0.0, |o| o.semi_major_axis),
        }
    }

    /// Find the first inhabited body (used for starting location).
    pub fn first_inhabited(&self) -> Option<usize> {
        self.bodies.iter().position(|b| b.inhabited)
    }

    /// Generate a simplified tutorial solar system with 4 bodies.
    pub fn generate_tutorial() -> Self {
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
            },
            // Alpha Station — 0.8 AU
            Body {
                name: "Alpha Station".to_string(),
                mass: 5.972e24,
                radius: 6e6,
                body_type: BodyType::Rocky,
                parent: Some(0),
                orbit: Some(OrbitalElements::new(AU * 0.8, 0.02, 0.0, 0.0, STAR_MASS)),
                inhabited: true,
                settlement: Some(SettlementType::IceHarvester),
            },
            // Beta Colony — 1.5 AU
            Body {
                name: "Beta Colony".to_string(),
                mass: 5.972e24 * 1.2,
                radius: 6e6 * 1.1,
                body_type: BodyType::Rocky,
                parent: Some(0),
                orbit: Some(OrbitalElements::new(AU * 1.5, 0.02, 0.0, 1.033, STAR_MASS)),
                inhabited: true,
                settlement: Some(SettlementType::Colony),
            },
            // Gamma Hub — 3.0 AU
            Body {
                name: "Gamma Hub".to_string(),
                mass: 5.972e24 * 0.8,
                radius: 6e6 * 0.9,
                body_type: BodyType::Rocky,
                parent: Some(0),
                orbit: Some(OrbitalElements::new(AU * 3.0, 0.02, 0.0, 1.558, STAR_MASS)),
                inhabited: true,
                settlement: Some(SettlementType::TechHub),
            },
        ];

        Self { bodies, star_mass: STAR_MASS }
    }

    /// Small system with all body types for integration tests.
    ///
    /// 7 bodies: Star, Rocky (with Moon), `GasGiant` (with Moon), `IceGiant`, Planetoid.
    /// Provides moons-with-parent-that-has-parent for ancestor tests and
    /// massive bodies for N-body deflection tests.
    pub fn generate_test_system() -> Self {
        let rocky_mass = 5.972e24;
        let moon_mass = 7.35e22;
        let bodies = vec![
            // 0: Star
            Body {
                name: "Sol".to_string(),
                mass: STAR_MASS,
                radius: 7e8,
                body_type: BodyType::Star,
                parent: None,
                orbit: None,
                inhabited: false,
                settlement: None,
            },
            // 1: Rocky planet at 1.0 AU
            Body {
                name: "Terra".to_string(),
                mass: rocky_mass,
                radius: 6e6,
                body_type: BodyType::Rocky,
                parent: Some(0),
                orbit: Some(OrbitalElements::new(AU, 0.02, 0.0, 0.0, STAR_MASS)),
                inhabited: true,
                settlement: Some(SettlementType::Colony),
            },
            // 2: Moon of Terra
            Body {
                name: "Terra-I".to_string(),
                mass: moon_mass,
                radius: 1.5e6,
                body_type: BodyType::Moon,
                parent: Some(1),
                orbit: Some(OrbitalElements::new(3e8, 0.02, 0.0, 0.0, rocky_mass)),
                inhabited: true,
                settlement: Some(SettlementType::TechHub),
            },
            // 3: Gas giant at 5.0 AU
            Body {
                name: "Jove".to_string(),
                mass: GAS_GIANT_MASS,
                radius: 7e7,
                body_type: BodyType::GasGiant,
                parent: Some(0),
                orbit: Some(OrbitalElements::new(AU * 5.0, 0.03, 0.0, 1.0, STAR_MASS)),
                inhabited: false,
                settlement: None,
            },
            // 4: Moon of Jove
            Body {
                name: "Jove-I".to_string(),
                mass: moon_mass * 0.5,
                radius: 1.5e6 * 0.8,
                body_type: BodyType::Moon,
                parent: Some(3),
                orbit: Some(OrbitalElements::new(4e8, 0.01, 0.0, 0.0, GAS_GIANT_MASS)),
                inhabited: true,
                settlement: Some(SettlementType::MiningOutpost),
            },
            // 5: Ice giant at 15.0 AU
            Body {
                name: "Frostheim".to_string(),
                mass: ICE_GIANT_MASS,
                radius: 2.5e7,
                body_type: BodyType::IceGiant,
                parent: Some(0),
                orbit: Some(OrbitalElements::new(AU * 15.0, 0.02, 0.0, 2.5, STAR_MASS)),
                inhabited: false,
                settlement: None,
            },
            // 6: Planetoid at 3.0 AU
            Body {
                name: "Ceres".to_string(),
                mass: 1e18,
                radius: 4e5,
                body_type: BodyType::Planetoid,
                parent: Some(0),
                orbit: Some(OrbitalElements::new(AU * 3.0, 0.1, 0.0, 3.0, STAR_MASS)),
                inhabited: true,
                settlement: Some(SettlementType::IceHarvester),
            },
        ];

        Self { bodies, star_mass: STAR_MASS }
    }
}

#[cfg(test)]
#[allow(clippy::float_cmp)]
mod tests {
    use super::*;

    #[test]
    fn test_body_type_colors() {
        for bt in [
            BodyType::Star,
            BodyType::GasGiant,
            BodyType::IceGiant,
            BodyType::Rocky,
            BodyType::Moon,
            BodyType::Planetoid,
        ] {
            let c = bt.color();
            assert!(c[0] >= 0.0 && c[0] <= 1.0);
            assert!(c[1] >= 0.0 && c[1] <= 1.0);
            assert!(c[2] >= 0.0 && c[2] <= 1.0);
        }
    }

    #[test]
    fn test_generate_tutorial() {
        let system = SolarSystem::generate_tutorial();
        assert_eq!(system.bodies.len(), 4);
        assert_eq!(system.bodies[0].body_type, BodyType::Star);
        assert_eq!(system.bodies[0].name, "Sol");
    }

    #[test]
    fn test_tutorial_bodies_inhabited() {
        let system = SolarSystem::generate_tutorial();
        for i in 1..4 {
            assert!(system.bodies[i].inhabited);
            assert!(system.bodies[i].settlement.is_some());
        }
    }

    #[test]
    fn test_tutorial_first_inhabited() {
        let system = SolarSystem::generate_tutorial();
        let first = system.first_inhabited();
        assert!(first.is_some());
        assert_eq!(first.unwrap(), 1);
    }

    #[test]
    fn test_tutorial_positions_valid() {
        let system = SolarSystem::generate_tutorial();
        for i in 1..4 {
            let pos = system.body_position(i, 0.0);
            assert!(pos.length() > 0.0);
        }
    }

    #[test]
    fn test_tutorial_inhabited_indices() {
        let system = SolarSystem::generate_tutorial();
        let inhabited = system.inhabited_indices();
        assert_eq!(inhabited.len(), 3);
    }

    #[test]
    fn test_render_radius_positive() {
        for bt in [
            BodyType::Star,
            BodyType::GasGiant,
            BodyType::IceGiant,
            BodyType::Rocky,
            BodyType::Moon,
            BodyType::Planetoid,
        ] {
            assert!(bt.render_radius() > 0.0);
        }
    }

    #[test]
    fn test_approx_star_distance_units_are_meters() {
        let system = SolarSystem::generate_tutorial();
        let dist = system.approx_star_distance(1);
        let expected_meters = 0.8 * AU;
        let relative_err = (dist - expected_meters).abs() / expected_meters;
        assert!(relative_err < 0.01);
    }

    #[test]
    fn test_body_position_changes_with_time() {
        let system = SolarSystem::generate_tutorial();
        let period = system.bodies[1].orbit.as_ref().unwrap().period;
        let pos_t0 = system.body_position(1, 0.0);
        let pos_t1 = system.body_position(1, period / 4.0);
        assert!(pos_t0.distance(pos_t1) > 0.0);
    }

    #[test]
    fn test_render_radius_ordering() {
        assert!(BodyType::Star.render_radius() > BodyType::GasGiant.render_radius());
        assert!(BodyType::GasGiant.render_radius() > BodyType::IceGiant.render_radius());
        assert!(BodyType::IceGiant.render_radius() > BodyType::Rocky.render_radius());
        assert!(BodyType::Rocky.render_radius() > BodyType::Moon.render_radius());
        assert!(BodyType::Moon.render_radius() > BodyType::Planetoid.render_radius());
    }

    #[test]
    fn test_tutorial_settlement_types() {
        let system = SolarSystem::generate_tutorial();
        assert_eq!(system.bodies[1].settlement, Some(SettlementType::IceHarvester));
        assert_eq!(system.bodies[2].settlement, Some(SettlementType::Colony));
        assert_eq!(system.bodies[3].settlement, Some(SettlementType::TechHub));
    }

    #[test]
    fn test_tutorial_body_names() {
        let system = SolarSystem::generate_tutorial();
        assert_eq!(system.bodies[1].name, "Alpha Station");
        assert_eq!(system.bodies[2].name, "Beta Colony");
        assert_eq!(system.bodies[3].name, "Gamma Hub");
    }

    #[test]
    fn test_parent_mass_tutorial() {
        let system = SolarSystem::generate_tutorial();
        assert_eq!(system.parent_mass(0), 0.0);
        assert!(system.parent_mass(1) > 0.0);
    }

    #[test]
    fn test_approx_star_distance_star_is_zero() {
        let system = SolarSystem::generate_tutorial();
        assert_eq!(system.approx_star_distance(0), 0.0);
    }

    #[test]
    fn test_generate_test_system() {
        let system = SolarSystem::generate_test_system();
        assert_eq!(system.bodies.len(), 7);
        assert_eq!(system.bodies[0].body_type, BodyType::Star);
        assert_eq!(system.bodies[1].body_type, BodyType::Rocky);
        assert_eq!(system.bodies[2].body_type, BodyType::Moon);
        assert_eq!(system.bodies[3].body_type, BodyType::GasGiant);
        assert_eq!(system.bodies[4].body_type, BodyType::Moon);
        assert_eq!(system.bodies[5].body_type, BodyType::IceGiant);
        assert_eq!(system.bodies[6].body_type, BodyType::Planetoid);
    }

    #[test]
    fn test_test_system_inhabited() {
        let system = SolarSystem::generate_test_system();
        let inhabited = system.inhabited_indices();
        assert_eq!(inhabited.len(), 4);
    }

    #[test]
    fn test_test_system_moon_has_parent_with_parent() {
        let system = SolarSystem::generate_test_system();
        // Moon (body 2) has parent Rocky (body 1) which has parent Star (body 0)
        let moon = &system.bodies[2];
        assert_eq!(moon.body_type, BodyType::Moon);
        let parent_idx = moon.parent.unwrap();
        assert!(system.bodies[parent_idx].parent.is_some());
    }

    #[test]
    fn test_approx_star_distance_moon() {
        let system = SolarSystem::generate_test_system();
        // Moon distance should equal parent's distance from star
        let moon_dist = system.approx_star_distance(2);
        let parent_dist = system.approx_star_distance(1);
        assert!((moon_dist - parent_dist).abs() < 1.0);
    }
}
