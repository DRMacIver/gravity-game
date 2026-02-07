use crate::economy::Resource;

#[derive(Clone, Debug)]
pub struct CargoItem {
    pub resource: Resource,
    pub amount_kg: f64,
}

#[derive(Clone, Debug)]
pub struct Ship {
    pub name: String,
    pub dry_mass: f64,
    pub fuel: f64,
    pub fuel_capacity: f64,
    pub cargo: Vec<CargoItem>,
    pub cargo_capacity: f64,
    pub exhaust_velocity: f64,
    pub credits: f64,
    pub engine_level: u32,
    pub fuel_tank_level: u32,
    pub cargo_level: u32,
    pub nav_level: u32,
}

impl Ship {
    pub fn new_starter() -> Self {
        Self {
            name: "Rustbucket".to_string(),
            dry_mass: 5000.0,
            fuel: 1500.0,
            fuel_capacity: 2000.0,
            cargo: Vec::new(),
            cargo_capacity: 1000.0,
            exhaust_velocity: 50_000.0,
            credits: 10_000.0,
            engine_level: 1,
            fuel_tank_level: 1,
            cargo_level: 1,
            nav_level: 1,
        }
    }

    pub fn total_mass(&self) -> f64 {
        self.dry_mass + self.fuel + self.cargo_mass()
    }

    pub fn cargo_mass(&self) -> f64 {
        self.cargo.iter().map(|c| c.amount_kg).sum()
    }

    pub fn cargo_space_remaining(&self) -> f64 {
        self.cargo_capacity - self.cargo_mass()
    }

    /// Fuel required for a given delta-v using the Tsiolkovsky rocket equation.
    /// Returns None if the maneuver is impossible (requires more fuel than capacity).
    pub fn fuel_for_delta_v(&self, delta_v: f64) -> Option<f64> {
        // Tsiolkovsky: delta_v = ve * ln(m0/mf)
        // m0 = total mass at start (with fuel)
        // mf = total mass after burn (less fuel)
        // m0/mf = exp(delta_v/ve)
        // fuel_used = m0 - mf = m0 * (1 - exp(-delta_v/ve))
        let mass_ratio = (delta_v / self.exhaust_velocity).exp();
        // mf = m0 / mass_ratio
        // m0 = mf + fuel_used
        // We know: mf = dry_mass + cargo (the mass after burning all relevant fuel)
        let payload = self.dry_mass + self.cargo_mass();
        let required_m0 = payload * mass_ratio;
        let fuel_needed = required_m0 - payload;
        if fuel_needed > self.fuel_capacity {
            None
        } else {
            Some(fuel_needed)
        }
    }

    /// Can the ship perform a maneuver with the given delta-v with current fuel?
    pub fn can_afford_delta_v(&self, delta_v: f64) -> bool {
        self.fuel_for_delta_v(delta_v).is_some_and(|f| f <= self.fuel)
    }

    /// Use fuel for a given delta-v. Returns false if insufficient fuel.
    pub fn burn_fuel(&mut self, delta_v: f64) -> bool {
        if let Some(fuel_needed) = self.fuel_for_delta_v(delta_v) {
            if fuel_needed <= self.fuel {
                self.fuel -= fuel_needed;
                return true;
            }
        }
        false
    }

    pub fn add_cargo(&mut self, resource: Resource, amount_kg: f64) -> bool {
        if amount_kg > self.cargo_space_remaining() {
            return false;
        }
        if let Some(item) = self.cargo.iter_mut().find(|c| c.resource == resource) {
            item.amount_kg += amount_kg;
        } else {
            self.cargo.push(CargoItem { resource, amount_kg });
        }
        true
    }

    pub fn remove_cargo(&mut self, resource: Resource, amount_kg: f64) -> bool {
        if let Some(item) = self.cargo.iter_mut().find(|c| c.resource == resource) {
            if item.amount_kg >= amount_kg - 0.001 {
                item.amount_kg -= amount_kg;
                if item.amount_kg < 0.01 {
                    self.cargo.retain(|c| c.resource != resource || c.amount_kg >= 0.01);
                }
                return true;
            }
        }
        false
    }

    pub fn cargo_amount(&self, resource: Resource) -> f64 {
        self.cargo.iter().find(|c| c.resource == resource).map_or(0.0, |c| c.amount_kg)
    }

    /// Get the cost of the next upgrade for a given system.
    pub fn upgrade_cost(&self, upgrade: UpgradeType) -> Option<f64> {
        let level = match upgrade {
            UpgradeType::Engine => self.engine_level,
            UpgradeType::FuelTank => self.fuel_tank_level,
            UpgradeType::CargoHold => self.cargo_level,
            UpgradeType::Navigation => self.nav_level,
        };
        upgrade.cost_for_level(level + 1)
    }

    /// Apply an upgrade. Returns false if max level or insufficient credits.
    pub fn apply_upgrade(&mut self, upgrade: UpgradeType) -> bool {
        let Some(cost) = self.upgrade_cost(upgrade) else {
            return false;
        };
        if self.credits < cost {
            return false;
        }
        self.credits -= cost;
        match upgrade {
            UpgradeType::Engine => {
                self.engine_level += 1;
                self.exhaust_velocity = engine_ve(self.engine_level);
            }
            UpgradeType::FuelTank => {
                self.fuel_tank_level += 1;
                self.fuel_capacity = fuel_capacity(self.fuel_tank_level);
            }
            UpgradeType::CargoHold => {
                self.cargo_level += 1;
                self.cargo_capacity = cargo_capacity(self.cargo_level);
            }
            UpgradeType::Navigation => {
                self.nav_level += 1;
            }
        }
        true
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(missing_docs)]
pub enum UpgradeType {
    Engine,
    FuelTank,
    CargoHold,
    Navigation,
}

#[allow(missing_docs)]
impl UpgradeType {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Engine => "Engine",
            Self::FuelTank => "Fuel Tanks",
            Self::CargoHold => "Cargo Hold",
            Self::Navigation => "Navigation",
        }
    }

    #[allow(clippy::match_same_arms)]
    pub const fn max_level(self) -> u32 {
        match self {
            Self::Engine => 5,
            Self::FuelTank => 4,
            Self::CargoHold => 4,
            Self::Navigation => 3,
        }
    }

    pub fn cost_for_level(self, level: u32) -> Option<f64> {
        if level > self.max_level() {
            return None;
        }
        let costs = match self {
            Self::Engine => &[0.0, 50_000.0, 150_000.0, 500_000.0, 1_200_000.0][..],
            Self::FuelTank => &[0.0, 30_000.0, 100_000.0, 300_000.0][..],
            Self::CargoHold => &[0.0, 40_000.0, 120_000.0, 400_000.0][..],
            Self::Navigation => &[0.0, 20_000.0, 80_000.0][..],
        };
        costs.get(level as usize - 1).copied()
    }

    pub fn description(self, level: u32) -> String {
        match self {
            Self::Engine => format!("Exhaust velocity: {:.0} km/s", engine_ve(level) / 1000.0),
            Self::FuelTank => format!("Capacity: {:.0} kg", fuel_capacity(level)),
            Self::CargoHold => format!("Capacity: {:.0} kg", cargo_capacity(level)),
            Self::Navigation => {
                let opts = nav_options(level);
                format!("{opts} transfer options")
            }
        }
    }
}

pub const ALL_UPGRADES: &[UpgradeType] =
    &[UpgradeType::Engine, UpgradeType::FuelTank, UpgradeType::CargoHold, UpgradeType::Navigation];

const fn engine_ve(level: u32) -> f64 {
    match level {
        2 => 80_000.0,
        3 => 120_000.0,
        4 => 200_000.0,
        5 => 350_000.0,
        _ => 50_000.0,
    }
}

const fn fuel_capacity(level: u32) -> f64 {
    match level {
        2 => 5_000.0,
        3 => 10_000.0,
        4 => 25_000.0,
        _ => 2_000.0,
    }
}

const fn cargo_capacity(level: u32) -> f64 {
    match level {
        2 => 3_000.0,
        3 => 8_000.0,
        4 => 20_000.0,
        _ => 1_000.0,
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
        assert_eq!(ship.engine_level, 1);
        assert!(ship.fuel > 0.0);
        assert!(ship.credits > 0.0);
    }

    #[test]
    fn test_total_mass() {
        let mut ship = Ship::new_starter();
        let base = ship.total_mass();
        ship.add_cargo(Resource::Water, 100.0);
        assert!((ship.total_mass() - base - 100.0).abs() < 0.01);
    }

    #[test]
    fn test_cargo_operations() {
        let mut ship = Ship::new_starter();
        assert!(ship.add_cargo(Resource::Water, 500.0));
        assert_eq!(ship.cargo_amount(Resource::Water), 500.0);
        assert!(ship.remove_cargo(Resource::Water, 200.0));
        assert!((ship.cargo_amount(Resource::Water) - 300.0).abs() < 0.01);
    }

    #[test]
    fn test_cargo_capacity_limit() {
        let mut ship = Ship::new_starter();
        assert!(!ship.add_cargo(Resource::Water, 2000.0));
    }

    #[test]
    fn test_remove_nonexistent_cargo() {
        let mut ship = Ship::new_starter();
        assert!(!ship.remove_cargo(Resource::Data, 100.0));
    }

    #[test]
    fn test_fuel_for_delta_v() {
        let ship = Ship::new_starter();
        let fuel = ship.fuel_for_delta_v(1000.0);
        assert!(fuel.is_some());
        assert!(fuel.unwrap() > 0.0);
        assert!(fuel.unwrap() < ship.fuel_capacity);
    }

    #[test]
    fn test_fuel_impossible_delta_v() {
        let ship = Ship::new_starter();
        // Extremely high delta-v should be impossible
        let fuel = ship.fuel_for_delta_v(1_000_000.0);
        assert!(fuel.is_none());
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
    fn test_upgrade_engine() {
        let mut ship = Ship::new_starter();
        ship.credits = 1_000_000.0;
        let old_ve = ship.exhaust_velocity;
        assert!(ship.apply_upgrade(UpgradeType::Engine));
        assert!(ship.exhaust_velocity > old_ve);
        assert_eq!(ship.engine_level, 2);
    }

    #[test]
    fn test_upgrade_insufficient_credits() {
        let mut ship = Ship::new_starter();
        ship.credits = 0.0;
        assert!(!ship.apply_upgrade(UpgradeType::Engine));
    }

    #[test]
    fn test_upgrade_max_level() {
        let mut ship = Ship::new_starter();
        ship.credits = 100_000_000.0;
        ship.engine_level = 5;
        assert!(!ship.apply_upgrade(UpgradeType::Engine));
    }

    #[test]
    fn test_upgrade_cost() {
        let ship = Ship::new_starter();
        let cost = ship.upgrade_cost(UpgradeType::Engine);
        assert!(cost.is_some());
        assert!(cost.unwrap() > 0.0);
    }

    #[test]
    fn test_upgrade_descriptions() {
        for &u in ALL_UPGRADES {
            let desc = u.description(1);
            assert!(!desc.is_empty());
        }
    }

    #[test]
    fn test_upgrade_names() {
        for &u in ALL_UPGRADES {
            assert!(!u.name().is_empty());
        }
    }

    #[test]
    fn test_upgrade_cost_for_level() {
        for &u in ALL_UPGRADES {
            assert!(u.cost_for_level(1).is_some());
            assert!(u.cost_for_level(u.max_level() + 1).is_none());
        }
    }

    #[test]
    fn test_nav_options() {
        assert_eq!(nav_options(1), 3);
        assert_eq!(nav_options(2), 5);
        assert_eq!(nav_options(3), 7);
        assert_eq!(nav_options(0), 3);
    }

    #[test]
    fn test_cargo_space_remaining() {
        let mut ship = Ship::new_starter();
        assert!((ship.cargo_space_remaining() - 1000.0).abs() < 0.01);
        ship.add_cargo(Resource::Water, 400.0);
        assert!((ship.cargo_space_remaining() - 600.0).abs() < 0.01);
    }

    #[test]
    fn test_remove_cargo_cleans_up() {
        let mut ship = Ship::new_starter();
        ship.add_cargo(Resource::Water, 100.0);
        ship.remove_cargo(Resource::Water, 100.0);
        assert!(ship.cargo_amount(Resource::Water) < 0.01);
        assert!(ship.cargo.is_empty());
    }

    #[test]
    fn test_add_cargo_stacks() {
        let mut ship = Ship::new_starter();
        ship.add_cargo(Resource::Water, 100.0);
        ship.add_cargo(Resource::Water, 200.0);
        assert!((ship.cargo_amount(Resource::Water) - 300.0).abs() < 0.01);
        assert_eq!(ship.cargo.len(), 1);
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
    fn test_cargo_capacity_levels() {
        assert!(cargo_capacity(2) > cargo_capacity(1));
        assert!(cargo_capacity(3) > cargo_capacity(2));
        assert!(cargo_capacity(4) > cargo_capacity(3));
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
    fn test_cargo_capacity_default() {
        assert_eq!(cargo_capacity(0), 1_000.0);
    }

    #[test]
    fn test_upgrade_fuel_tanks() {
        let mut ship = Ship::new_starter();
        ship.credits = 1_000_000.0;
        let old_cap = ship.fuel_capacity;
        assert!(ship.apply_upgrade(UpgradeType::FuelTank));
        assert!(ship.fuel_capacity > old_cap);
    }

    #[test]
    fn test_upgrade_cargo() {
        let mut ship = Ship::new_starter();
        ship.credits = 1_000_000.0;
        let old_cap = ship.cargo_capacity;
        assert!(ship.apply_upgrade(UpgradeType::CargoHold));
        assert!(ship.cargo_capacity > old_cap);
    }

    #[test]
    fn test_upgrade_nav() {
        let mut ship = Ship::new_starter();
        ship.credits = 1_000_000.0;
        assert!(ship.apply_upgrade(UpgradeType::Navigation));
        assert_eq!(ship.nav_level, 2);
    }
}
