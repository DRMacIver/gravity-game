/// Configuration for starting ship stats.
#[allow(missing_docs)]
#[derive(Clone, Debug)]
pub struct ShipConfig {
    pub fuel_fraction: f64,
    pub engine_level: u32,
    pub fuel_tank_level: u32,
}

impl Default for ShipConfig {
    fn default() -> Self {
        Self { fuel_fraction: 0.75, engine_level: 1, fuel_tank_level: 1 }
    }
}

#[derive(Clone, Debug)]
pub struct Ship {
    pub name: String,
    pub dry_mass: f64,
    pub fuel: f64,
    pub fuel_capacity: f64,
    pub exhaust_velocity: f64,
    /// Fuel consumption rate at full thrust (kg/s).
    /// Derived: `max_thrust / exhaust_velocity`.
    pub fuel_flow_rate: f64,
}

impl Ship {
    pub fn new_starter() -> Self {
        Self::new_from_config(&ShipConfig::default())
    }

    pub fn new_from_config(config: &ShipConfig) -> Self {
        let fuel_cap = fuel_capacity(config.fuel_tank_level);
        let ve = engine_ve(config.engine_level);
        let thrust = max_thrust(config.engine_level);
        Self {
            name: "Rustbucket".to_string(),
            dry_mass: 5000.0,
            fuel: fuel_cap * config.fuel_fraction,
            fuel_capacity: fuel_cap,
            exhaust_velocity: ve,
            fuel_flow_rate: thrust / ve,
        }
    }

    /// Maximum thrust force in Newtons: `exhaust_velocity * fuel_flow_rate`.
    pub fn max_thrust(&self) -> f64 {
        self.exhaust_velocity * self.fuel_flow_rate
    }

    /// Maximum acceleration (m/s^2). Hardcoded to 2g for all ships.
    pub fn max_acceleration(&self) -> f64 {
        2.0 * 9.806_65
    }

    pub fn total_mass(&self) -> f64 {
        self.dry_mass + self.fuel
    }

    /// Maximum delta-v the ship can produce with all current fuel.
    /// Inverse Tsiolkovsky: `v_e * ln((dry_mass + fuel) / dry_mass)`.
    pub fn max_delta_v(&self) -> f64 {
        self.exhaust_velocity * (self.total_mass() / self.dry_mass).ln()
    }

    /// Fuel required for a given delta-v using the Tsiolkovsky rocket equation.
    /// Always returns a finite value — the rocket equation always has a solution.
    /// The result may exceed fuel capacity for unaffordable maneuvers.
    pub fn fuel_for_delta_v(&self, delta_v: f64) -> f64 {
        let mass_ratio = (delta_v / self.exhaust_velocity).exp();
        let payload = self.dry_mass;
        let required_m0 = payload * mass_ratio;
        required_m0 - payload
    }

    /// Can the ship perform a maneuver with the given delta-v with current fuel?
    pub fn can_afford_delta_v(&self, delta_v: f64) -> bool {
        self.fuel_for_delta_v(delta_v) <= self.fuel
    }

    /// Compute fuel needed for each burn in sequence, accounting for mass reduction.
    /// Each subsequent burn uses a lighter ship. Returns fuel amounts per burn.
    pub fn fuel_per_burn_sequence(&self, burn_dvs: &[f64]) -> Vec<f64> {
        let mut result = Vec::with_capacity(burn_dvs.len());
        let mut remaining_fuel = self.fuel;
        let mut current_mass = self.total_mass();
        for &dv in burn_dvs {
            let mass_ratio = (dv / self.exhaust_velocity).exp();
            let fuel = current_mass * (1.0 - 1.0 / mass_ratio);
            let actual_fuel = fuel.min(remaining_fuel).max(0.0);
            result.push(actual_fuel);
            remaining_fuel -= actual_fuel;
            current_mass -= actual_fuel;
        }
        result
    }

    /// Use fuel for a given delta-v. Returns false if insufficient fuel.
    pub fn burn_fuel(&mut self, delta_v: f64) -> bool {
        let fuel_needed = self.fuel_for_delta_v(delta_v);
        if fuel_needed <= self.fuel {
            self.fuel -= fuel_needed;
            true
        } else {
            false
        }
    }
}

/// Maximum thrust force (Newtons) at a given engine level.
pub const fn max_thrust(level: u32) -> f64 {
    match level {
        2 => 16_000.0,
        3 => 42_000.0,
        4 => 100_000.0,
        5 => 250_000.0,
        _ => 5_000.0,
    }
}

pub const fn engine_ve(level: u32) -> f64 {
    match level {
        2 => 80_000.0,
        3 => 120_000.0,
        4 => 200_000.0,
        5 => 350_000.0,
        _ => 50_000.0,
    }
}

pub const fn fuel_capacity(level: u32) -> f64 {
    match level {
        2 => 5_000.0,
        3 => 10_000.0,
        4 => 25_000.0,
        _ => 2_000.0,
    }
}

pub const fn nav_options(level: u32) -> usize {
    match level {
        2 => 5,
        3 => 7,
        _ => 3,
    }
}

#[cfg(test)]
#[allow(clippy::float_cmp)]
mod tests {
    use super::*;

    #[test]
    fn test_new_starter() {
        let ship = Ship::new_starter();
        assert!(ship.fuel > 0.0);
    }

    #[test]
    fn test_total_mass() {
        let ship = Ship::new_starter();
        let expected = ship.dry_mass + ship.fuel;
        assert!((ship.total_mass() - expected).abs() < 0.01);
    }

    #[test]
    fn test_fuel_for_delta_v() {
        let ship = Ship::new_starter();
        let fuel = ship.fuel_for_delta_v(1000.0);
        assert!(fuel > 0.0);
        assert!(fuel < ship.fuel_capacity);
    }

    #[test]
    fn test_fuel_exceeds_capacity_for_huge_delta_v() {
        let ship = Ship::new_starter();
        let fuel = ship.fuel_for_delta_v(1_000_000.0);
        assert!(fuel > ship.fuel_capacity);
        assert!(fuel.is_finite());
    }

    #[test]
    fn test_can_afford_delta_v() {
        let ship = Ship::new_starter();
        assert!(ship.can_afford_delta_v(1000.0));
        assert!(!ship.can_afford_delta_v(1_000_000.0));
    }

    #[test]
    fn test_burn_fuel() {
        let mut ship = Ship::new_starter();
        let before = ship.fuel;
        assert!(ship.burn_fuel(1000.0));
        assert!(ship.fuel < before);
    }

    #[test]
    fn test_burn_fuel_insufficient() {
        let mut ship = Ship::new_starter();
        ship.fuel = 10.0;
        assert!(!ship.burn_fuel(100_000.0));
    }

    #[test]
    fn test_fuel_per_burn_sequence_two_burns() {
        let mut ship = Ship::new_starter();
        ship.fuel = ship.fuel_capacity;
        let burns = ship.fuel_per_burn_sequence(&[1000.0, 1000.0]);
        assert_eq!(burns.len(), 2);
        assert!(burns[0] > 0.0);
        assert!(burns[1] > 0.0);
        // Second burn should require less fuel (lighter ship)
        assert!(burns[1] < burns[0]);
        // Total should be close to fuel_for_delta_v(2000) but not identical
        // because sequential burns account for mass reduction
        let total: f64 = burns.iter().sum();
        assert!(total > 0.0);
    }

    #[test]
    fn test_fuel_per_burn_sequence_empty() {
        let ship = Ship::new_starter();
        let burns = ship.fuel_per_burn_sequence(&[]);
        assert!(burns.is_empty());
    }

    #[test]
    fn test_fuel_flow_rate_positive_all_levels() {
        for level in 1..=5 {
            let config = ShipConfig { engine_level: level, ..ShipConfig::default() };
            let ship = Ship::new_from_config(&config);
            assert!(ship.fuel_flow_rate > 0.0);
        }
    }

    #[test]
    fn test_max_delta_v_roundtrips_with_fuel_for_delta_v() {
        let ship = Ship::new_starter();
        let max_dv = ship.max_delta_v();
        assert!(max_dv > 0.0);
        let fuel_needed = ship.fuel_for_delta_v(max_dv);
        assert!((fuel_needed - ship.fuel).abs() < 1e-6);
    }

    #[test]
    fn test_max_acceleration_positive() {
        let ship = Ship::new_starter();
        assert!(ship.max_acceleration() > 0.0);
    }

    #[test]
    fn test_max_thrust_method_matches_level_fn() {
        for level in 1..=5 {
            let config = ShipConfig { engine_level: level, ..ShipConfig::default() };
            let ship = Ship::new_from_config(&config);
            let expected = max_thrust(level);
            assert!((ship.max_thrust() - expected).abs() < 0.01);
        }
    }

    #[test]
    fn test_max_acceleration_constant_2g() {
        let ship1 = Ship::new_from_config(&ShipConfig { engine_level: 1, ..ShipConfig::default() });
        let ship5 = Ship::new_from_config(&ShipConfig { engine_level: 5, ..ShipConfig::default() });
        let two_g = 2.0 * 9.806_65;
        assert!((ship1.max_acceleration() - two_g).abs() < 1e-6);
        assert!((ship5.max_acceleration() - two_g).abs() < 1e-6);
    }

    #[test]
    fn test_max_thrust_levels() {
        assert!(max_thrust(2) > max_thrust(1));
        assert!(max_thrust(3) > max_thrust(2));
        assert!(max_thrust(4) > max_thrust(3));
        assert!(max_thrust(5) > max_thrust(4));
    }

    #[test]
    fn test_max_thrust_default() {
        assert_eq!(max_thrust(0), 5_000.0);
        assert_eq!(max_thrust(99), 5_000.0);
    }

    #[test]
    fn test_engine_ve_levels() {
        assert!(engine_ve(2) > engine_ve(1));
        assert!(engine_ve(3) > engine_ve(2));
        assert!(engine_ve(4) > engine_ve(3));
        assert!(engine_ve(5) > engine_ve(4));
    }

    #[test]
    fn test_fuel_capacity_levels() {
        assert!(fuel_capacity(2) > fuel_capacity(1));
        assert!(fuel_capacity(3) > fuel_capacity(2));
        assert!(fuel_capacity(4) > fuel_capacity(3));
    }

    #[test]
    fn test_engine_ve_default() {
        assert_eq!(engine_ve(0), 50_000.0);
        assert_eq!(engine_ve(99), 50_000.0);
    }

    #[test]
    fn test_fuel_capacity_default() {
        assert_eq!(fuel_capacity(0), 2_000.0);
    }

    #[test]
    fn test_nav_options() {
        assert_eq!(nav_options(1), 3);
        assert_eq!(nav_options(2), 5);
        assert_eq!(nav_options(3), 7);
        assert_eq!(nav_options(0), 3);
    }

    #[test]
    fn test_tsiolkovsky_known_value_1() {
        let mut ship = Ship::new_starter();
        ship.dry_mass = 1000.0;
        ship.fuel_capacity = 10_000.0;
        ship.exhaust_velocity = 50_000.0;
        let fuel = ship.fuel_for_delta_v(10_000.0);
        let expected = 1000.0 * 0.2_f64.exp_m1();
        assert!((fuel - expected).abs() < 0.01);
    }

    #[test]
    fn test_tsiolkovsky_known_value_2() {
        let mut ship = Ship::new_starter();
        ship.dry_mass = 5000.0;
        ship.fuel_capacity = 100_000.0;
        ship.exhaust_velocity = 120_000.0;
        let fuel = ship.fuel_for_delta_v(30_000.0);
        let expected = 5000.0 * 0.25_f64.exp_m1();
        assert!((fuel - expected).abs() < 0.1);
    }

    #[test]
    fn test_tsiolkovsky_zero_delta_v() {
        let ship = Ship::new_starter();
        let fuel = ship.fuel_for_delta_v(0.0);
        assert!(fuel.abs() < f64::EPSILON);
    }

    #[test]
    fn test_tsiolkovsky_mass_conservation() {
        let mut ship = Ship::new_starter();
        ship.dry_mass = 2000.0;
        ship.fuel_capacity = 50_000.0;
        ship.exhaust_velocity = 80_000.0;
        let dv = 15_000.0;
        let fuel = ship.fuel_for_delta_v(dv);
        let payload = ship.dry_mass;
        let m0 = payload + fuel;
        let computed_dv = ship.exhaust_velocity * (m0 / payload).ln();
        assert!((computed_dv - dv).abs() < 1e-6);
    }
}

#[cfg(test)]
mod proptests {
    use super::*;
    use proptest::prelude::*;

    fn make_ship(dry_mass: f64, ve: f64, fuel_cap: f64) -> Ship {
        let mut ship = Ship::new_starter();
        ship.dry_mass = dry_mass;
        ship.exhaust_velocity = ve;
        ship.fuel_flow_rate = max_thrust(1) / ve;
        ship.fuel_capacity = fuel_cap;
        ship
    }

    proptest! {
        #[test]
        fn fuel_non_negative(
            dv in 0.0_f64..100_000.0,
            dry_mass in 100.0_f64..50_000.0,
            ve in 10_000.0_f64..500_000.0,
        ) {
            let ship = make_ship(dry_mass, ve, 1e9);
            let fuel = ship.fuel_for_delta_v(dv);
            prop_assert!(fuel >= 0.0, "negative fuel: {fuel}");
        }

        #[test]
        fn fuel_monotonic_in_dv(
            dv1 in 1_000.0_f64..50_000.0,
            dv_extra in 1.0_f64..10_000.0,
            dry_mass in 500.0_f64..10_000.0,
            ve in 30_000.0_f64..200_000.0,
        ) {
            let ship = make_ship(dry_mass, ve, 1e9);
            let dv2 = dv1 + dv_extra;
            let f1 = ship.fuel_for_delta_v(dv1);
            let f2 = ship.fuel_for_delta_v(dv2);
            prop_assert!(f2 > f1, "fuel not monotonic: dv={dv1}->{dv2}, fuel={f1}->{f2}");
        }

        #[test]
        fn higher_ve_less_fuel(
            dv in 5_000.0_f64..30_000.0,
            dry_mass in 500.0_f64..10_000.0,
            ve1 in 30_000.0_f64..100_000.0,
            ve_extra in 1_000.0_f64..100_000.0,
        ) {
            let ve2 = ve1 + ve_extra;
            let ship1 = make_ship(dry_mass, ve1, 1e9);
            let ship2 = make_ship(dry_mass, ve2, 1e9);
            let f1 = ship1.fuel_for_delta_v(dv);
            let f2 = ship2.fuel_for_delta_v(dv);
            prop_assert!(f2 < f1, "higher ve should need less fuel: ve={ve1}->{ve2}, fuel={f1}->{f2}");
        }

        #[test]
        fn mass_conservation_roundtrip(
            dv in 100.0_f64..50_000.0,
            dry_mass in 500.0_f64..20_000.0,
            ve in 20_000.0_f64..300_000.0,
        ) {
            let ship = make_ship(dry_mass, ve, 1e9);
            let fuel = ship.fuel_for_delta_v(dv);
            let m0 = dry_mass + fuel;
            let computed_dv = ve * (m0 / dry_mass).ln();
            prop_assert!((computed_dv - dv).abs() < 1e-6,
                "roundtrip failed: dv={dv}, computed={computed_dv}");
        }

        #[test]
        fn zero_dv_zero_fuel(
            dry_mass in 100.0_f64..50_000.0,
            ve in 10_000.0_f64..500_000.0,
        ) {
            let ship = make_ship(dry_mass, ve, 1e9);
            let fuel = ship.fuel_for_delta_v(0.0);
            prop_assert!(fuel.abs() < f64::EPSILON, "zero dv gave fuel={fuel}");
        }
    }
}
