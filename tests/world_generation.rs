//! Slow correctness tests for world/solar system generation.
//!
//! These tests use `SolarSystem::generate(seed)` which creates ~300 bodies
//! and multi-seed loops. Too expensive for the coverage test suite.

#![allow(clippy::float_cmp)]

use gravity_game::test_support::*;
use std::collections::HashSet;

// --- Single-seed generation tests ---

#[test]
fn test_generate_system() {
    let system = SolarSystem::generate(42);
    assert!(system.bodies.len() > 50);
}

#[test]
fn test_star_is_first() {
    let system = SolarSystem::generate(42);
    assert_eq!(system.bodies[0].body_type, BodyType::Star);
    assert_eq!(system.bodies[0].name, "Sol");
}

#[test]
fn test_inhabited_count() {
    let system = SolarSystem::generate(42);
    let inhabited = system.inhabited_indices();
    assert!(inhabited.len() > 40);
}

#[test]
fn test_body_position_star() {
    let system = SolarSystem::generate(42);
    let pos = system.body_position(0, 0.0);
    assert_eq!(pos, glam::DVec2::ZERO);
}

#[test]
fn test_body_position_planet() {
    let system = SolarSystem::generate(42);
    let planet_idx = system.bodies.iter().position(|b| b.body_type == BodyType::Rocky).unwrap();
    let pos = system.body_position(planet_idx, 0.0);
    assert!(pos.length() > 0.0);
}

#[test]
fn test_body_position_moon() {
    let system = SolarSystem::generate(42);
    let moon_idx = system.bodies.iter().position(|b| b.body_type == BodyType::Moon).unwrap();
    let pos = system.body_position(moon_idx, 0.0);
    assert!(pos.length() > 0.0);
}

#[test]
fn test_parent_mass() {
    let system = SolarSystem::generate(42);
    assert_eq!(system.parent_mass(0), 0.0);
    let planet_idx = system.bodies.iter().position(|b| b.body_type == BodyType::Rocky).unwrap();
    assert!((system.parent_mass(planet_idx) - 1.989e30).abs() < 1.0);
}

#[test]
fn test_first_inhabited() {
    let system = SolarSystem::generate(42);
    let first = system.first_inhabited();
    assert!(first.is_some());
    assert!(system.bodies[first.unwrap()].inhabited);
}

#[test]
fn test_inhabited_have_markets() {
    let system = SolarSystem::generate(42);
    for &idx in &system.inhabited_indices() {
        let body = &system.bodies[idx];
        assert!(body.settlement.is_some());
        assert!(body.market.is_some());
    }
}

#[test]
fn test_approx_star_distance() {
    let system = SolarSystem::generate(42);
    assert_eq!(system.approx_star_distance(0), 0.0);
    let planet_idx = system.bodies.iter().position(|b| b.body_type == BodyType::Rocky).unwrap();
    let dist = system.approx_star_distance(planet_idx);
    assert!(dist > 0.3 * AU);
    assert!(dist < 2.0 * AU);
}

#[test]
fn test_approx_star_distance_moon() {
    let system = SolarSystem::generate(42);
    let moon_idx = system.bodies.iter().position(|b| b.body_type == BodyType::Moon).unwrap();
    let dist = system.approx_star_distance(moon_idx);
    assert!(dist > 0.0);
}

#[test]
fn test_deterministic_generation() {
    let a = SolarSystem::generate(42);
    let b = SolarSystem::generate(42);
    assert_eq!(a.bodies.len(), b.bodies.len());
    for (ba, bb) in a.bodies.iter().zip(b.bodies.iter()) {
        assert_eq!(ba.name, bb.name);
        assert_eq!(ba.inhabited, bb.inhabited);
    }
}

// --- Multi-seed tests ---

#[test]
fn test_multi_seed_inhabited_count() {
    for seed in 0..50_u64 {
        let system = SolarSystem::generate(seed);
        let inhabited = system.inhabited_indices();
        assert!(inhabited.len() >= 10);
    }
}

#[test]
fn test_multi_seed_all_have_markets() {
    for seed in [0, 1, 7, 42, 100, 999] {
        let system = SolarSystem::generate(seed);
        for &idx in &system.inhabited_indices() {
            assert!(system.bodies[idx].market.is_some());
        }
    }
}

#[test]
fn test_multi_seed_settlement_diversity() {
    let mut seen = HashSet::new();
    for seed in 0..20_u64 {
        let system = SolarSystem::generate(seed);
        for body in &system.bodies {
            if let Some(s) = body.settlement {
                seen.insert(s.name());
            }
        }
    }
    assert_eq!(seen.len(), ALL_SETTLEMENTS.len());
}

#[test]
fn test_multi_seed_star_first() {
    for seed in 0..20_u64 {
        let system = SolarSystem::generate(seed);
        assert_eq!(system.bodies[0].body_type, BodyType::Star);
    }
}

#[test]
fn test_multi_seed_no_duplicate_names() {
    for seed in [0, 42, 123, 999] {
        let system = SolarSystem::generate(seed);
        let mut names: Vec<&str> = system.bodies.iter().map(|b| b.name.as_str()).collect();
        let total = names.len();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), total);
    }
}

#[test]
fn test_multi_seed_buy_sell_spread() {
    for seed in [0, 7, 42, 100] {
        let system = SolarSystem::generate(seed);
        for body in &system.bodies {
            if let Some(market) = &body.market {
                for entry in &market.entries {
                    assert!(entry.buy_price() >= entry.sell_price());
                }
            }
        }
    }
}

// --- Structural invariant tests ---

#[test]
fn test_orbital_hierarchy_valid() {
    for seed in [0, 42, 100, 500, 999] {
        let system = SolarSystem::generate(seed);
        let star = &system.bodies[0];
        assert!(star.parent.is_none());
        assert!(star.orbit.is_none());
        assert_eq!(star.body_type, BodyType::Star);
        assert_eq!(system.star_mass, star.mass);

        for body in system.bodies.iter().skip(1) {
            let parent_idx = body.parent.expect("non-star body must have parent");
            assert!(parent_idx < system.bodies.len());
            assert!(body.orbit.is_some());

            if body.body_type == BodyType::Moon {
                let parent_type = system.bodies[parent_idx].body_type;
                assert!(matches!(
                    parent_type,
                    BodyType::Rocky | BodyType::GasGiant | BodyType::IceGiant
                ));
            }

            if matches!(
                body.body_type,
                BodyType::Rocky | BodyType::GasGiant | BodyType::IceGiant | BodyType::Planetoid
            ) {
                assert_eq!(parent_idx, 0);
            }
        }
    }
}

#[test]
fn test_uninhabited_have_no_market() {
    let system = SolarSystem::generate(42);
    for body in &system.bodies {
        if !body.inhabited {
            assert!(body.settlement.is_none());
            assert!(body.market.is_none());
        }
    }
}

#[test]
fn test_mass_and_radius_positive() {
    let system = SolarSystem::generate(42);
    for body in &system.bodies {
        assert!(body.mass > 0.0);
        assert!(body.radius > 0.0);
    }
}

#[test]
fn test_approx_star_distance_moon_equals_parent() {
    let system = SolarSystem::generate(42);
    for (i, body) in system.bodies.iter().enumerate() {
        if body.body_type == BodyType::Moon {
            let moon_dist = system.approx_star_distance(i);
            let parent_dist = system.approx_star_distance(body.parent.unwrap());
            assert_eq!(moon_dist, parent_dist);
        }
    }
}

#[test]
fn test_body_position_moon_includes_parent() {
    let system = SolarSystem::generate(42);
    let moon_idx = system.bodies.iter().position(|b| b.body_type == BodyType::Moon).unwrap();
    let parent_idx = system.bodies[moon_idx].parent.unwrap();
    let parent_pos = system.body_position(parent_idx, 0.0);
    let moon_pos = system.body_position(moon_idx, 0.0);
    let separation = parent_pos.distance(moon_pos);
    let moon_sma = system.bodies[moon_idx].orbit.as_ref().unwrap().semi_major_axis;
    assert!(separation < moon_sma * 2.0);
}

#[test]
fn test_parent_mass_equals_parent_body_mass() {
    let system = SolarSystem::generate(42);
    for (i, body) in system.bodies.iter().enumerate() {
        if let Some(p) = body.parent {
            assert_eq!(system.parent_mass(i), system.bodies[p].mass);
        } else {
            assert_eq!(system.parent_mass(i), 0.0);
        }
    }
}

#[test]
fn test_inhabited_indices_consistency() {
    let system = SolarSystem::generate(42);
    let indices = system.inhabited_indices();
    for &idx in &indices {
        assert!(system.bodies[idx].inhabited);
    }
    let manual_count = system.bodies.iter().filter(|b| b.inhabited).count();
    assert_eq!(indices.len(), manual_count);
    let mut sorted = indices.clone();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(sorted.len(), indices.len());
}

#[test]
fn test_first_inhabited_is_first() {
    let system = SolarSystem::generate(42);
    let first = system.first_inhabited().unwrap();
    for i in 0..first {
        assert!(!system.bodies[i].inhabited);
    }
    assert!(system.bodies[first].inhabited);
}

#[test]
fn test_orbital_distance_ranges() {
    let system = SolarSystem::generate(42);
    for body in &system.bodies {
        if let Some(orbit) = &body.orbit {
            let dist_au = orbit.semi_major_axis / AU;
            match body.body_type {
                BodyType::Rocky => {
                    if body.parent == Some(0) {
                        assert!((0.3..=2.0).contains(&dist_au));
                    }
                }
                BodyType::GasGiant => {
                    assert!((4.0..=15.0).contains(&dist_au));
                }
                BodyType::IceGiant => {
                    assert!((13.0..=30.0).contains(&dist_au));
                }
                _ => {}
            }
        }
    }
}

#[test]
fn test_gas_ice_giants_uninhabited() {
    for seed in [0, 42, 100] {
        let system = SolarSystem::generate(seed);
        for body in &system.bodies {
            if matches!(body.body_type, BodyType::GasGiant | BodyType::IceGiant) {
                assert!(!body.inhabited);
            }
        }
    }
}

// --- Proptest tests ---

mod proptests {
    use gravity_game::test_support::*;
    use proptest::prelude::*;

    proptest! {
        #[test]
        fn generated_system_valid(seed in 0_u64..1000) {
            let system = SolarSystem::generate(seed);
            let inhabited = system.inhabited_indices();
            prop_assert!(inhabited.len() >= 5);
            prop_assert!(system.bodies[0].body_type == BodyType::Star);
            prop_assert!(system.first_inhabited().is_some());
        }

        #[test]
        fn all_inhabited_have_markets(seed in 0_u64..200) {
            let system = SolarSystem::generate(seed);
            for &idx in &system.inhabited_indices() {
                prop_assert!(system.bodies[idx].market.is_some());
            }
        }

        #[test]
        fn all_orbits_have_positive_period(seed in 0_u64..100) {
            let system = SolarSystem::generate(seed);
            for body in &system.bodies {
                if let Some(orbit) = &body.orbit {
                    prop_assert!(orbit.period > 0.0 && orbit.period.is_finite());
                    prop_assert!(orbit.semi_major_axis > 0.0);
                    prop_assert!((0.0..1.0).contains(&orbit.eccentricity));
                }
            }
        }
    }
}
