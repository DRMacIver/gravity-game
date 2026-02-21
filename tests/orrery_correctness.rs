//! Slow correctness tests for the `Orrery` N-body integrator.
//!
//! These tests use `SolarSystem::generate_test_system()` which creates a
//! 7-body system with all body types (Star, Rocky, Moon, `GasGiant`, `IceGiant`, Planetoid).

use gravity_game::test_support::*;

#[test]
fn test_new_from_test_system() {
    let system = SolarSystem::generate_test_system();
    let orrery = Orrery::new(&system, 0.0);
    assert_eq!(orrery.body_count(), system.bodies.len());
}

#[test]
fn test_system_significant_count() {
    let system = SolarSystem::generate_test_system();
    let orrery = Orrery::new(&system, 0.0);
    let expected = system.bodies.iter().filter(|b| is_significant(b.body_type, b.parent)).count();
    assert_eq!(orrery.significant_count(), expected);
    // Star + Rocky + GasGiant + IceGiant = 4 significant bodies
    assert_eq!(expected, 4);
}

#[test]
fn test_passive_body_follows_parent() {
    let system = SolarSystem::generate_test_system();
    let mut orrery = Orrery::new(&system, 0.0);

    let moon_idx = system.bodies.iter().position(|b| b.body_type == BodyType::Moon).unwrap();
    let parent_idx = system.bodies[moon_idx].parent.unwrap();

    let parent_pos_0 = orrery.body_position(parent_idx);
    let moon_pos_0 = orrery.body_position(moon_idx);
    let sep_0 = parent_pos_0.distance(moon_pos_0);

    for _ in 0..100 {
        orrery.step(3600.0);
    }

    let parent_pos_1 = orrery.body_position(parent_idx);
    let moon_pos_1 = orrery.body_position(moon_idx);
    let sep_1 = parent_pos_1.distance(moon_pos_1);

    let sma = system.bodies[moon_idx].orbit.as_ref().unwrap().semi_major_axis;
    assert!(sep_0 < sma * 2.0);
    assert!(sep_1 < sma * 2.0);
    assert!(parent_pos_0.distance(parent_pos_1) > 1e6);
}

#[test]
fn test_gravity_at_is_finite() {
    let system = SolarSystem::generate_test_system();
    let orrery = Orrery::new(&system, 0.0);
    for i in 0..system.bodies.len() {
        let pos = orrery.body_position(i);
        let g = orrery.gravity_at(pos);
        assert!(g.x.is_finite());
        assert!(g.y.is_finite());
    }
}
