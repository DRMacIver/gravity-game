use std::f64::consts::PI;

use crate::economy::{EconomyConfig, Market, SettlementType, ALL_SETTLEMENTS};
use glam::DVec2;

use crate::orbit::{OrbitalElements, AU};
use crate::rng::Rng;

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
    pub market: Option<Market>,
}

/// Configuration for solar system generation.
#[derive(Clone, Debug)]
pub struct WorldConfig {
    /// Multiplier for all zone body counts (default 1.0).
    pub system_scale: f64,
    /// Multiplier for each zone's inhabited probability (default 1.0).
    pub inhabited_density: f64,
    /// Range for inner rocky planet count (exclusive upper bound).
    pub inner_planets: (usize, usize),
    /// Range for asteroid belt body count (exclusive upper bound).
    pub asteroid_belt_size: (usize, usize),
    /// Range for gas giant count (exclusive upper bound).
    pub gas_giants: (usize, usize),
    /// Range for ice giant count (exclusive upper bound).
    pub ice_giants: (usize, usize),
    /// Range for outer belt body count (exclusive upper bound).
    pub outer_belt_size: (usize, usize),
    /// Maximum AU for outer belt distance.
    pub outer_extent_au: f64,
}

impl Default for WorldConfig {
    fn default() -> Self {
        Self {
            system_scale: 1.0,
            inhabited_density: 1.0,
            inner_planets: (2, 4),
            asteroid_belt_size: (35, 50),
            gas_giants: (2, 4),
            ice_giants: (1, 3),
            outer_belt_size: (15, 25),
            outer_extent_au: 50.0,
        }
    }
}

pub fn scale_count(count: usize, scale: f64) -> usize {
    ((count as f64) * scale).round().max(0.0) as usize
}

pub struct SolarSystem {
    pub bodies: Vec<Body>,
    pub star_mass: f64,
}

impl SolarSystem {
    pub fn generate(seed: u64) -> Self {
        Self::generate_with_config(seed, &WorldConfig::default(), &EconomyConfig::default())
    }

    pub fn generate_with_config(seed: u64, config: &WorldConfig, economy: &EconomyConfig) -> Self {
        use std::collections::HashSet;
        let mut rng = Rng::new(seed);
        let mut bodies = Vec::with_capacity(500);
        let mut used_names: HashSet<String> = HashSet::new();

        // Star
        used_names.insert("Sol".to_string());
        bodies.push(Body {
            name: "Sol".to_string(),
            mass: STAR_MASS,
            radius: 7e8,
            body_type: BodyType::Star,
            parent: None,
            orbit: None,
            inhabited: false,
            settlement: None,
            market: None,
        });

        // Inner rocky planets (0.4 - 1.8 AU)
        let raw_inner = rng.gen_usize(config.inner_planets.0, config.inner_planets.1);
        let inner_count = scale_count(raw_inner, config.system_scale);
        for i in 0..inner_count {
            let dist =
                AU * rng.gen_range(0.4f64.mul_add(i as f64, 0.4), 0.4f64.mul_add(i as f64, 0.7));
            let planet_idx = bodies.len();
            let name = unique_planet_name(&mut rng, &mut used_names);
            bodies.push(Body {
                name,
                mass: 5.972e24 * rng.gen_range(0.3, 2.0),
                radius: 6e6 * rng.gen_range(0.5, 1.5),
                body_type: BodyType::Rocky,
                parent: Some(0),
                orbit: Some(OrbitalElements::new(
                    dist,
                    rng.gen_range(0.01, 0.08),
                    rng.gen_range(0.0, 2.0 * PI),
                    rng.gen_range(0.0, 2.0 * PI),
                    STAR_MASS,
                )),
                inhabited: false,
                settlement: None,
                market: None,
            });

            // Moons for rocky planets (0-2)
            let moon_count = rng.gen_usize(0, 3);
            for j in 0..moon_count {
                let moon_dist = 3e8 * rng.gen_range(1.0 + j as f64, 2.0 + j as f64);
                let parent_mass = bodies[planet_idx].mass;
                let inhabited = rng.gen_bool(0.6 * config.inhabited_density);
                let settlement = if inhabited { Some(*rng.pick(ALL_SETTLEMENTS)) } else { None };
                let market = settlement.map(|s| Market::generate_with_config(s, &mut rng, economy));
                bodies.push(Body {
                    name: format!("{}-{}", bodies[planet_idx].name, roman(j + 1)),
                    mass: 7.35e22 * rng.gen_range(0.1, 1.5),
                    radius: 1.5e6 * rng.gen_range(0.3, 1.2),
                    body_type: BodyType::Moon,
                    parent: Some(planet_idx),
                    orbit: Some(OrbitalElements::new(
                        moon_dist,
                        rng.gen_range(0.0, 0.05),
                        rng.gen_range(0.0, 2.0 * PI),
                        rng.gen_range(0.0, 2.0 * PI),
                        parent_mass,
                    )),
                    inhabited,
                    settlement,
                    market,
                });
            }
        }

        // Asteroid belt (2.2 - 3.5 AU)
        let raw_asteroid = rng.gen_usize(config.asteroid_belt_size.0, config.asteroid_belt_size.1);
        let asteroid_count = scale_count(raw_asteroid, config.system_scale);
        for _ in 0..asteroid_count {
            let dist = AU * rng.gen_range(2.2, 3.5);
            let inhabited = rng.gen_bool(0.85 * config.inhabited_density);
            let settlement = if inhabited { Some(*rng.pick(ALL_SETTLEMENTS)) } else { None };
            let market = settlement.map(|s| Market::generate_with_config(s, &mut rng, economy));
            bodies.push(Body {
                name: unique_name(&mut rng, &mut used_names),
                mass: 1e18 * rng.gen_range(0.1, 100.0),
                radius: 4e5 * rng.gen_range(0.2, 3.0),
                body_type: BodyType::Planetoid,
                parent: Some(0),
                orbit: Some(OrbitalElements::new(
                    dist,
                    rng.gen_range(0.02, 0.25),
                    rng.gen_range(0.0, 2.0 * PI),
                    rng.gen_range(0.0, 2.0 * PI),
                    STAR_MASS,
                )),
                inhabited,
                settlement,
                market,
            });
        }

        // Gas giants (4.5 - 12 AU)
        let raw_giant = rng.gen_usize(config.gas_giants.0, config.gas_giants.1);
        let giant_count = scale_count(raw_giant, config.system_scale);
        for i in 0..giant_count {
            let dist =
                AU * rng.gen_range(2.5f64.mul_add(i as f64, 4.5), 2.5f64.mul_add(i as f64, 6.0));
            let planet_idx = bodies.len();
            let planet_mass = GAS_GIANT_MASS * rng.gen_range(0.3, 3.0);
            let name = unique_planet_name(&mut rng, &mut used_names);
            bodies.push(Body {
                name,
                mass: planet_mass,
                radius: 7e7 * rng.gen_range(0.7, 1.3),
                body_type: BodyType::GasGiant,
                parent: Some(0),
                orbit: Some(OrbitalElements::new(
                    dist,
                    rng.gen_range(0.01, 0.06),
                    rng.gen_range(0.0, 2.0 * PI),
                    rng.gen_range(0.0, 2.0 * PI),
                    STAR_MASS,
                )),
                inhabited: false,
                settlement: None,
                market: None,
            });

            // Gas giant moons (10-25)
            let moon_count = rng.gen_usize(5, 13);
            for j in 0..moon_count {
                let moon_dist = 4e8
                    * rng.gen_range(0.8f64.mul_add(j as f64, 1.0), 0.8f64.mul_add(j as f64, 1.8));
                let inhabited = rng.gen_bool(0.7 * config.inhabited_density);
                let settlement = if inhabited { Some(*rng.pick(ALL_SETTLEMENTS)) } else { None };
                let market = settlement.map(|s| Market::generate_with_config(s, &mut rng, economy));
                let moon_name = format!("{}-{}", bodies[planet_idx].name, roman(j + 1));
                used_names.insert(moon_name.clone());
                bodies.push(Body {
                    name: moon_name,
                    mass: 7.35e22 * rng.gen_range(0.05, 2.0),
                    radius: 1.5e6 * rng.gen_range(0.2, 1.5),
                    body_type: BodyType::Moon,
                    parent: Some(planet_idx),
                    orbit: Some(OrbitalElements::new(
                        moon_dist,
                        rng.gen_range(0.0, 0.05),
                        rng.gen_range(0.0, 2.0 * PI),
                        rng.gen_range(0.0, 2.0 * PI),
                        planet_mass,
                    )),
                    inhabited,
                    settlement,
                    market,
                });
            }
        }

        // Ice giants (14 - 25 AU)
        let raw_ice = rng.gen_usize(config.ice_giants.0, config.ice_giants.1);
        let ice_count = scale_count(raw_ice, config.system_scale);
        for i in 0..ice_count {
            let dist =
                AU * rng.gen_range(5.0f64.mul_add(i as f64, 14.0), 5.0f64.mul_add(i as f64, 18.0));
            let planet_idx = bodies.len();
            let planet_mass = ICE_GIANT_MASS * rng.gen_range(0.5, 2.0);
            let name = unique_planet_name(&mut rng, &mut used_names);
            bodies.push(Body {
                name,
                mass: planet_mass,
                radius: 2.5e7 * rng.gen_range(0.8, 1.2),
                body_type: BodyType::IceGiant,
                parent: Some(0),
                orbit: Some(OrbitalElements::new(
                    dist,
                    rng.gen_range(0.01, 0.05),
                    rng.gen_range(0.0, 2.0 * PI),
                    rng.gen_range(0.0, 2.0 * PI),
                    STAR_MASS,
                )),
                inhabited: false,
                settlement: None,
                market: None,
            });

            // Ice giant moons (5-15)
            let moon_count = rng.gen_usize(3, 9);
            for j in 0..moon_count {
                let moon_dist = 3e8
                    * rng.gen_range(0.7f64.mul_add(j as f64, 1.0), 0.7f64.mul_add(j as f64, 1.6));
                let inhabited = rng.gen_bool(0.6 * config.inhabited_density);
                let settlement = if inhabited { Some(*rng.pick(ALL_SETTLEMENTS)) } else { None };
                let market = settlement.map(|s| Market::generate_with_config(s, &mut rng, economy));
                let moon_name = format!("{}-{}", bodies[planet_idx].name, roman(j + 1));
                used_names.insert(moon_name.clone());
                bodies.push(Body {
                    name: moon_name,
                    mass: 7.35e22 * rng.gen_range(0.05, 1.5),
                    radius: 1.5e6 * rng.gen_range(0.2, 1.0),
                    body_type: BodyType::Moon,
                    parent: Some(planet_idx),
                    orbit: Some(OrbitalElements::new(
                        moon_dist,
                        rng.gen_range(0.0, 0.05),
                        rng.gen_range(0.0, 2.0 * PI),
                        rng.gen_range(0.0, 2.0 * PI),
                        planet_mass,
                    )),
                    inhabited,
                    settlement,
                    market,
                });
            }
        }

        // Outer belt / TNOs (30 - outer_extent AU)
        let raw_outer = rng.gen_usize(config.outer_belt_size.0, config.outer_belt_size.1);
        let outer_count = scale_count(raw_outer, config.system_scale);
        for _ in 0..outer_count {
            let dist = AU * rng.gen_range(30.0, config.outer_extent_au);
            let inhabited = rng.gen_bool(0.7 * config.inhabited_density);
            let settlement = if inhabited { Some(*rng.pick(ALL_SETTLEMENTS)) } else { None };
            let market = settlement.map(|s| Market::generate_with_config(s, &mut rng, economy));
            bodies.push(Body {
                name: unique_name(&mut rng, &mut used_names),
                mass: 1e18 * rng.gen_range(0.1, 50.0),
                radius: 4e5 * rng.gen_range(0.3, 2.0),
                body_type: BodyType::Planetoid,
                parent: Some(0),
                orbit: Some(OrbitalElements::new(
                    dist,
                    rng.gen_range(0.02, 0.3),
                    rng.gen_range(0.0, 2.0 * PI),
                    rng.gen_range(0.0, 2.0 * PI),
                    STAR_MASS,
                )),
                inhabited,
                settlement,
                market,
            });
        }

        Self { bodies, star_mass: STAR_MASS }
    }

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
        let mut rng = Rng::new(100);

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
            // Alpha Station — 0.8 AU, Ice Harvester (produces Water, cheap to buy)
            Body {
                name: "Alpha Station".to_string(),
                mass: 5.972e24,
                radius: 6e6,
                body_type: BodyType::Rocky,
                parent: Some(0),
                orbit: Some(OrbitalElements::new(AU * 0.8, 0.02, 0.0, 0.0, STAR_MASS)),
                inhabited: true,
                settlement: Some(SettlementType::IceHarvester),
                market: Some(Market::generate(SettlementType::IceHarvester, &mut rng)),
            },
            // Beta Colony — 1.5 AU, Colony (consumes Water, expensive to sell)
            // Positioned so that a near-Hohmann transfer from Alpha at t=0 is feasible.
            // Ideal start angle ≈ 59° for a 225-day Hohmann from 0.8→1.5 AU.
            Body {
                name: "Beta Colony".to_string(),
                mass: 5.972e24 * 1.2,
                radius: 6e6 * 1.1,
                body_type: BodyType::Rocky,
                parent: Some(0),
                orbit: Some(OrbitalElements::new(AU * 1.5, 0.02, 0.0, 1.033, STAR_MASS)),
                inhabited: true,
                settlement: Some(SettlementType::Colony),
                market: Some(Market::generate(SettlementType::Colony, &mut rng)),
            },
            // Gamma Hub — 3.0 AU, Tech Hub
            // Positioned for a near-Hohmann from Alpha at t=0.
            // Ideal start angle ≈ 89° for a 478-day Hohmann from 0.8→3.0 AU.
            Body {
                name: "Gamma Hub".to_string(),
                mass: 5.972e24 * 0.8,
                radius: 6e6 * 0.9,
                body_type: BodyType::Rocky,
                parent: Some(0),
                orbit: Some(OrbitalElements::new(AU * 3.0, 0.02, 0.0, 1.558, STAR_MASS)),
                inhabited: true,
                settlement: Some(SettlementType::TechHub),
                market: Some(Market::generate(SettlementType::TechHub, &mut rng)),
            },
        ];

        Self { bodies, star_mass: STAR_MASS }
    }
}

pub const SYLLABLES: &[&str] = &[
    "al", "an", "ar", "as", "ax", "el", "en", "er", "es", "il", "in", "ir", "is", "ol", "on", "or",
    "os", "ul", "un", "ba", "be", "bi", "bo", "ca", "ce", "ci", "co", "da", "de", "di", "do", "fa",
    "fe", "fi", "fo", "ga", "ge", "gi", "go", "ha", "he", "hi", "ho", "ka", "ke", "ki", "ko", "la",
    "le", "li", "lo", "ma", "me", "mi", "mo", "na", "ne", "ni", "no", "pa", "pe", "pi", "po", "ra",
    "re", "ri", "ro", "sa", "se", "si", "so", "ta", "te", "ti", "to", "va", "ve", "vi", "vo", "xa",
    "xe", "xi", "za", "ze", "zi", "zo", "tha", "pho", "tra", "sta", "gra", "pri",
];

pub const PLANET_PREFIXES: &[&str] = &[
    "Jupo", "Sata", "Nepu", "Ura", "Cero", "Venu", "Mera", "Plu", "Eri", "Hau", "Make", "Sedo",
    "Orcu", "Varo", "Ixo", "Quao", "Gon", "Thera", "Axi", "Pala",
];

pub const PLANET_SUFFIXES: &[&str] = &[
    "ter", "nus", "rne", "ton", "res", "lia", "nis", "tus", "ra", "ron", "cia", "dor", "phis",
    "mus", "via", "nix", "ber", "dan", "sis", "pho",
];

pub fn pick_str<'a>(rng: &mut Rng, items: &[&'a str]) -> &'a str {
    items[rng.gen_usize(0, items.len())]
}

pub fn generate_name(rng: &mut Rng) -> String {
    let count = rng.gen_usize(2, 4);
    let mut name = String::new();
    for _ in 0..count {
        name.push_str(pick_str(rng, SYLLABLES));
    }
    let mut chars = name.chars();
    chars.next().map_or_else(String::new, |c| {
        let upper: String = c.to_uppercase().collect();
        upper + chars.as_str()
    })
}

pub fn generate_planet_name(rng: &mut Rng) -> String {
    let prefix = pick_str(rng, PLANET_PREFIXES);
    let suffix = pick_str(rng, PLANET_SUFFIXES);
    format!("{prefix}{suffix}")
}

#[allow(clippy::implicit_hasher)]
pub fn unique_name(rng: &mut Rng, used: &mut std::collections::HashSet<String>) -> String {
    loop {
        let n = generate_name(rng);
        if used.insert(n.clone()) {
            return n;
        }
    }
}

#[allow(clippy::implicit_hasher)]
pub fn unique_planet_name(rng: &mut Rng, used: &mut std::collections::HashSet<String>) -> String {
    loop {
        let n = generate_planet_name(rng);
        if used.insert(n.clone()) {
            return n;
        }
    }
}

pub const fn roman(n: usize) -> &'static str {
    match n {
        1 => "I",
        2 => "II",
        3 => "III",
        4 => "IV",
        5 => "V",
        6 => "VI",
        7 => "VII",
        8 => "VIII",
        9 => "IX",
        10 => "X",
        11 => "XI",
        12 => "XII",
        13 => "XIII",
        14 => "XIV",
        15 => "XV",
        16 => "XVI",
        17 => "XVII",
        18 => "XVIII",
        19 => "XIX",
        20 => "XX",
        21 => "XXI",
        22 => "XXII",
        23 => "XXIII",
        24 => "XXIV",
        25 => "XXV",
        _ => "?",
    }
}

#[cfg(test)]
#[allow(clippy::float_cmp)]
mod tests {
    use super::*;

    #[test]
    fn test_generate_name_nonempty() {
        let mut rng = Rng::new(42);
        for _ in 0..100 {
            let name = generate_name(&mut rng);
            assert!(!name.is_empty());
            assert!(name.chars().next().unwrap().is_uppercase());
        }
    }

    #[test]
    fn test_generate_planet_name() {
        let mut rng = Rng::new(42);
        for _ in 0..20 {
            let name = generate_planet_name(&mut rng);
            assert!(name.len() >= 4);
        }
    }

    #[test]
    fn test_roman_numerals() {
        assert_eq!(roman(1), "I");
        assert_eq!(roman(4), "IV");
        assert_eq!(roman(10), "X");
        assert_eq!(roman(12), "XII");
        assert_eq!(roman(13), "XIII");
        assert_eq!(roman(14), "XIV");
        assert_eq!(roman(15), "XV");
        assert_eq!(roman(16), "XVI");
        assert_eq!(roman(17), "XVII");
        assert_eq!(roman(18), "XVIII");
        assert_eq!(roman(19), "XIX");
        assert_eq!(roman(20), "XX");
        assert_eq!(roman(21), "XXI");
        assert_eq!(roman(22), "XXII");
        assert_eq!(roman(23), "XXIII");
        assert_eq!(roman(24), "XXIV");
        assert_eq!(roman(25), "XXV");
        assert_eq!(roman(26), "?");
    }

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
            assert!(system.bodies[i].market.is_some());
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
    fn test_unique_name_no_collisions() {
        let mut rng = Rng::new(42);
        let mut used = std::collections::HashSet::new();
        for _ in 0..200 {
            let name = unique_name(&mut rng, &mut used);
            assert!(!name.is_empty());
            assert!(name.chars().next().unwrap().is_uppercase());
        }
        assert_eq!(used.len(), 200);
    }

    #[test]
    fn test_unique_planet_name_no_collisions() {
        let mut rng = Rng::new(42);
        let mut used = std::collections::HashSet::new();
        for _ in 0..50 {
            let name = unique_planet_name(&mut rng, &mut used);
            assert!(!name.is_empty());
        }
        assert_eq!(used.len(), 50);
    }

    #[test]
    fn test_generate_name_deterministic() {
        let mut a = Rng::new(42);
        let mut b = Rng::new(42);
        for _ in 0..50 {
            assert_eq!(generate_name(&mut a), generate_name(&mut b));
        }
    }

    #[test]
    fn test_generate_planet_name_composition() {
        let mut rng = Rng::new(42);
        for _ in 0..100 {
            let name = generate_planet_name(&mut rng);
            let has_prefix = PLANET_PREFIXES.iter().any(|p| name.starts_with(p));
            let has_suffix = PLANET_SUFFIXES.iter().any(|s| name.ends_with(s));
            assert!(has_prefix);
            assert!(has_suffix);
        }
    }

    #[test]
    fn test_roman_boundary_cases() {
        assert_eq!(roman(0), "?");
        assert_eq!(roman(1), "I");
        assert_eq!(roman(25), "XXV");
        assert_eq!(roman(26), "?");
        assert_eq!(roman(100), "?");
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
    fn test_pick_str_returns_from_array() {
        let mut rng = Rng::new(42);
        for _ in 0..100 {
            let s = pick_str(&mut rng, SYLLABLES);
            assert!(SYLLABLES.contains(&s));
        }
    }

    #[test]
    fn test_generate_covers_wrapper() {
        let system = SolarSystem::generate(42);
        assert!(!system.bodies.is_empty());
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
}
