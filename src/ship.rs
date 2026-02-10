use crate::economy::Resource;

#[derive(Clone, Debug)]
pub struct CargoItem {
    pub resource: Resource,
    pub amount_kg: f64,
}

/// Optional module that can be installed in a ship's module slot.
#[allow(missing_docs)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModuleType {
    PassengerBerth,
    Cryopod,
    MiningRig,
    Radar,
    Radio,
    RadiationShield,
    SmugglerHold,
}

pub const ALL_MODULE_TYPES: &[ModuleType] = &[
    ModuleType::PassengerBerth,
    ModuleType::Cryopod,
    ModuleType::MiningRig,
    ModuleType::Radar,
    ModuleType::Radio,
    ModuleType::RadiationShield,
    ModuleType::SmugglerHold,
];

#[allow(missing_docs)]
impl ModuleType {
    pub const fn name(self) -> &'static str {
        match self {
            Self::PassengerBerth => "Passenger Berth",
            Self::Cryopod => "Cryopod",
            Self::MiningRig => "Mining Rig",
            Self::Radar => "Radar",
            Self::Radio => "Radio",
            Self::RadiationShield => "Radiation Shield",
            Self::SmugglerHold => "Smuggler's Hold",
        }
    }

    pub const fn max_level(self) -> u32 {
        match self {
            Self::PassengerBerth
            | Self::Cryopod
            | Self::MiningRig
            | Self::Radar
            | Self::Radio
            | Self::RadiationShield => 3,
            Self::SmugglerHold => 2,
        }
    }

    pub const fn mass(self, level: u32) -> f64 {
        if level == 0 || level > self.max_level() {
            return 0.0;
        }
        match self {
            Self::PassengerBerth => [200.0, 500.0, 1000.0][level as usize - 1],
            Self::Cryopod => [300.0, 600.0, 1200.0][level as usize - 1],
            Self::MiningRig => [400.0, 800.0, 1500.0][level as usize - 1],
            Self::Radar => [50.0, 100.0, 200.0][level as usize - 1],
            Self::Radio => [30.0, 60.0, 120.0][level as usize - 1],
            Self::RadiationShield => [500.0, 1000.0, 2000.0][level as usize - 1],
            Self::SmugglerHold => [100.0, 250.0][level as usize - 1],
        }
    }

    pub const fn cost(self, level: u32) -> f64 {
        if level == 0 || level > self.max_level() {
            return 0.0;
        }
        match self {
            Self::PassengerBerth => [8_000.0, 25_000.0, 80_000.0][level as usize - 1],
            Self::Cryopod => [15_000.0, 50_000.0, 150_000.0][level as usize - 1],
            Self::MiningRig => [12_000.0, 40_000.0, 120_000.0][level as usize - 1],
            Self::Radar => [5_000.0, 15_000.0, 50_000.0][level as usize - 1],
            Self::Radio => [3_000.0, 10_000.0, 35_000.0][level as usize - 1],
            Self::RadiationShield => [20_000.0, 60_000.0, 200_000.0][level as usize - 1],
            Self::SmugglerHold => [10_000.0, 30_000.0][level as usize - 1],
        }
    }

    pub fn description(self, level: u32) -> String {
        match self {
            Self::PassengerBerth => {
                let cap = passenger_capacity(level);
                format!("{cap} passenger berths")
            }
            Self::Cryopod => {
                let pct = cryo_aging_factor(level) * 100.0;
                format!("Reduces aging to {pct:.0}% during transit")
            }
            Self::MiningRig => {
                let rate = mining_yield(level);
                format!("Mining yield: {rate:.0} kg/day")
            }
            Self::Radar => {
                let range = radar_range(level);
                format!("Scan range: {range:.1} AU")
            }
            Self::Radio => {
                let range = radio_range(level);
                format!("Receive prices within {range:.1} AU")
            }
            Self::RadiationShield => {
                let min = min_solar_distance(level);
                format!("Safe to {min:.2} AU from star")
            }
            Self::SmugglerHold => {
                let pct = smuggle_detection_reduction(level) * 100.0;
                format!("Detection reduced by {pct:.0}%")
            }
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "passenger_berth" => Some(Self::PassengerBerth),
            "cryopod" => Some(Self::Cryopod),
            "mining_rig" => Some(Self::MiningRig),
            "radar" => Some(Self::Radar),
            "radio" => Some(Self::Radio),
            "radiation_shield" => Some(Self::RadiationShield),
            "smuggler_hold" => Some(Self::SmugglerHold),
            _ => None,
        }
    }

    pub const fn save_name(self) -> &'static str {
        match self {
            Self::PassengerBerth => "passenger_berth",
            Self::Cryopod => "cryopod",
            Self::MiningRig => "mining_rig",
            Self::Radar => "radar",
            Self::Radio => "radio",
            Self::RadiationShield => "radiation_shield",
            Self::SmugglerHold => "smuggler_hold",
        }
    }
}

/// An installed module on a ship.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstalledModule {
    pub module_type: ModuleType,
    pub level: u32,
}

/// Passenger capacity by berth level.
pub const fn passenger_capacity(level: u32) -> u32 {
    match level {
        1 => 2,
        2 => 6,
        3 => 15,
        _ => 0,
    }
}

/// Aging factor during transit with cryopod level (1.0 = normal aging).
pub const fn cryo_aging_factor(level: u32) -> f64 {
    match level {
        1 => 0.5,
        2 => 0.2,
        3 => 0.05,
        _ => 1.0,
    }
}

/// Mining yield in kg per game-day by rig level.
pub const fn mining_yield(level: u32) -> f64 {
    match level {
        1 => 50.0,
        2 => 150.0,
        3 => 400.0,
        _ => 0.0,
    }
}

/// Radar scan range in AU by level.
pub const fn radar_range(level: u32) -> f64 {
    match level {
        1 => 1.0,
        2 => 3.0,
        3 => 8.0,
        _ => 0.0,
    }
}

/// Radio price broadcast receive range in AU by level.
pub const fn radio_range(level: u32) -> f64 {
    match level {
        1 => 2.0,
        2 => 5.0,
        3 => 15.0,
        _ => 0.0,
    }
}

/// Minimum safe solar distance in AU by radiation shield level.
pub const fn min_solar_distance(level: u32) -> f64 {
    match level {
        1 => 0.5,
        2 => 0.3,
        3 => 0.1,
        _ => 0.8,
    }
}

/// Smuggle detection reduction factor by hold level.
pub const fn smuggle_detection_reduction(level: u32) -> f64 {
    match level {
        1 => 0.3,
        2 => 0.6,
        _ => 0.0,
    }
}

/// Ship class defines base stats and module slot count.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(missing_docs)]
pub enum ShipClass {
    Shuttle,
    Freighter,
    Courier,
    Explorer,
    Hauler,
    Liner,
}

pub const ALL_SHIP_CLASSES: &[ShipClass] = &[
    ShipClass::Shuttle,
    ShipClass::Freighter,
    ShipClass::Courier,
    ShipClass::Explorer,
    ShipClass::Hauler,
    ShipClass::Liner,
];

#[allow(missing_docs)]
impl ShipClass {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Shuttle => "Shuttle",
            Self::Freighter => "Freighter",
            Self::Courier => "Courier",
            Self::Explorer => "Explorer",
            Self::Hauler => "Hauler",
            Self::Liner => "Liner",
        }
    }

    /// Base purchase price for a new ship of this class.
    pub const fn base_price(self) -> f64 {
        match self {
            Self::Shuttle => 25_000.0,
            Self::Freighter => 80_000.0,
            Self::Courier => 60_000.0,
            Self::Explorer => 120_000.0,
            Self::Hauler => 150_000.0,
            Self::Liner => 200_000.0,
        }
    }

    pub const fn base_dry_mass(self) -> f64 {
        match self {
            Self::Shuttle => 5_000.0,
            Self::Freighter => 10_000.0,
            Self::Courier => 4_000.0,
            Self::Explorer => 7_000.0,
            Self::Hauler => 15_000.0,
            Self::Liner => 12_000.0,
        }
    }

    pub const fn module_slots(self) -> u32 {
        match self {
            Self::Shuttle | Self::Courier => 2,
            Self::Freighter | Self::Hauler => 3,
            Self::Explorer => 4,
            Self::Liner => 5,
        }
    }

    pub fn description(self) -> String {
        format!(
            "{}: {:.0}t base, {} module slots, {:.0} cr",
            self.name(),
            self.base_dry_mass() / 1000.0,
            self.module_slots(),
            self.base_price()
        )
    }

    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "shuttle" => Some(Self::Shuttle),
            "freighter" => Some(Self::Freighter),
            "courier" => Some(Self::Courier),
            "explorer" => Some(Self::Explorer),
            "hauler" => Some(Self::Hauler),
            "liner" => Some(Self::Liner),
            _ => None,
        }
    }

    pub const fn save_name(self) -> &'static str {
        match self {
            Self::Shuttle => "shuttle",
            Self::Freighter => "freighter",
            Self::Courier => "courier",
            Self::Explorer => "explorer",
            Self::Hauler => "hauler",
            Self::Liner => "liner",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Ship {
    pub name: String,
    pub ship_class: ShipClass,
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
    pub modules: Vec<InstalledModule>,
}

impl Ship {
    pub fn new_starter() -> Self {
        Self {
            name: "Rustbucket".to_string(),
            ship_class: ShipClass::Shuttle,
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
            modules: Vec::new(),
        }
    }

    /// Create a new ship of the given class with default level-1 systems.
    pub fn new_class(class: ShipClass) -> Self {
        Self {
            name: class.name().to_string(),
            ship_class: class,
            dry_mass: class.base_dry_mass(),
            fuel: fuel_capacity(1),
            fuel_capacity: fuel_capacity(1),
            cargo: Vec::new(),
            cargo_capacity: cargo_capacity(1),
            exhaust_velocity: engine_ve(1),
            credits: 0.0,
            engine_level: 1,
            fuel_tank_level: 1,
            cargo_level: 1,
            nav_level: 1,
            modules: Vec::new(),
        }
    }

    /// Resale value of the ship (50% of total investment).
    pub fn resale_value(&self) -> f64 {
        let base = self.ship_class.base_price();
        let module_value: f64 = self.modules.iter().map(|m| m.module_type.cost(m.level)).sum();
        (base + module_value) * 0.5
    }

    /// Number of module slots available (total - installed).
    pub fn free_module_slots(&self) -> u32 {
        let total = self.ship_class.module_slots();
        let used = self.modules.len() as u32;
        total.saturating_sub(used)
    }

    /// Get the level of an installed module, or 0 if not installed.
    pub fn module_level(&self, module_type: ModuleType) -> u32 {
        self.modules.iter().find(|m| m.module_type == module_type).map_or(0, |m| m.level)
    }

    /// Install or upgrade a module. Returns false if no slots or at max level.
    pub fn install_module(&mut self, module_type: ModuleType, level: u32) -> bool {
        if level == 0 || level > module_type.max_level() {
            return false;
        }
        if let Some(existing) = self.modules.iter_mut().find(|m| m.module_type == module_type) {
            existing.level = level;
        } else {
            if self.free_module_slots() == 0 {
                return false;
            }
            self.modules.push(InstalledModule { module_type, level });
        }
        self.dry_mass = self.base_dry_mass_with_modules();
        true
    }

    /// Remove a module. Returns false if not installed.
    pub fn remove_module(&mut self, module_type: ModuleType) -> bool {
        let before = self.modules.len();
        self.modules.retain(|m| m.module_type != module_type);
        if self.modules.len() < before {
            self.dry_mass = self.base_dry_mass_with_modules();
            true
        } else {
            false
        }
    }

    /// Compute dry mass from ship class base + installed module masses.
    fn base_dry_mass_with_modules(&self) -> f64 {
        let module_mass: f64 = self.modules.iter().map(|m| m.module_type.mass(m.level)).sum();
        self.ship_class.base_dry_mass() + module_mass
    }

    /// Passenger capacity from installed berths.
    pub fn passenger_capacity(&self) -> u32 {
        passenger_capacity(self.module_level(ModuleType::PassengerBerth))
    }

    /// Cryo aging factor (1.0 = normal, lower = slower aging).
    pub fn cryo_factor(&self) -> f64 {
        cryo_aging_factor(self.module_level(ModuleType::Cryopod))
    }

    /// Whether this ship can mine at uninhabited bodies.
    pub fn can_mine(&self) -> bool {
        self.module_level(ModuleType::MiningRig) > 0
    }

    /// Mining yield in kg/day.
    pub fn mining_yield_per_day(&self) -> f64 {
        mining_yield(self.module_level(ModuleType::MiningRig))
    }

    /// Radar scan range in AU.
    pub fn radar_range(&self) -> f64 {
        radar_range(self.module_level(ModuleType::Radar))
    }

    /// Radio receive range in AU.
    pub fn radio_range(&self) -> f64 {
        radio_range(self.module_level(ModuleType::Radio))
    }

    /// Minimum safe distance from the star in AU.
    pub fn min_solar_distance(&self) -> f64 {
        min_solar_distance(self.module_level(ModuleType::RadiationShield))
    }

    /// Smuggle detection reduction factor.
    pub fn smuggle_reduction(&self) -> f64 {
        smuggle_detection_reduction(self.module_level(ModuleType::SmugglerHold))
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

    /// Total value of all cargo based on base prices.
    pub fn cargo_value(&self) -> f64 {
        self.cargo.iter().map(|c| c.amount_kg * c.resource.base_price()).sum()
    }

    /// Estimated ship value (base dry mass * 10 + upgrade costs).
    pub fn ship_value(&self) -> f64 {
        self.ship_class.base_dry_mass() * 10.0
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
        if level == 0 || level > self.max_level() {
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

/// Public accessor for engine exhaust velocity at a given level.
pub const fn engine_ve_pub(level: u32) -> f64 {
    engine_ve(level)
}

/// Public accessor for fuel capacity at a given level.
pub const fn fuel_capacity_pub(level: u32) -> f64 {
    fuel_capacity(level)
}

/// Public accessor for cargo capacity at a given level.
pub const fn cargo_capacity_pub(level: u32) -> f64 {
    cargo_capacity(level)
}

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

    // --- Module system tests ---

    #[test]
    fn test_module_type_names() {
        for &mt in ALL_MODULE_TYPES {
            assert!(!mt.name().is_empty());
            assert!(mt.max_level() >= 2);
            let desc = mt.description(1);
            assert!(!desc.is_empty());
        }
    }

    #[test]
    fn test_module_type_save_roundtrip() {
        for &mt in ALL_MODULE_TYPES {
            let name = mt.save_name();
            assert_eq!(ModuleType::from_name(name), Some(mt));
        }
        assert_eq!(ModuleType::from_name("nonexistent"), None);
    }

    #[test]
    fn test_module_type_mass_and_cost() {
        for &mt in ALL_MODULE_TYPES {
            for level in 1..=mt.max_level() {
                assert!(mt.mass(level) > 0.0);
                assert!(mt.cost(level) > 0.0);
            }
        }
    }

    #[test]
    fn test_install_module() {
        let mut ship = Ship::new_starter();
        assert_eq!(ship.free_module_slots(), 2);
        assert!(ship.install_module(ModuleType::Radar, 1));
        assert_eq!(ship.module_level(ModuleType::Radar), 1);
        assert_eq!(ship.free_module_slots(), 1);
        assert!(ship.dry_mass > ShipClass::Shuttle.base_dry_mass());
    }

    #[test]
    fn test_install_module_upgrade_in_place() {
        let mut ship = Ship::new_starter();
        assert!(ship.install_module(ModuleType::Radar, 1));
        assert!(ship.install_module(ModuleType::Radar, 2));
        assert_eq!(ship.module_level(ModuleType::Radar), 2);
        assert_eq!(ship.free_module_slots(), 1); // no extra slot used
    }

    #[test]
    fn test_install_module_no_slots() {
        let mut ship = Ship::new_starter(); // Shuttle = 2 slots
        assert!(ship.install_module(ModuleType::Radar, 1));
        assert!(ship.install_module(ModuleType::Radio, 1));
        assert!(!ship.install_module(ModuleType::Cryopod, 1)); // no slots
        assert_eq!(ship.module_level(ModuleType::Cryopod), 0);
    }

    #[test]
    fn test_install_module_invalid_level() {
        let mut ship = Ship::new_starter();
        assert!(!ship.install_module(ModuleType::Radar, 0));
        assert!(!ship.install_module(ModuleType::Radar, 99));
    }

    #[test]
    fn test_remove_module() {
        let mut ship = Ship::new_starter();
        ship.install_module(ModuleType::Radar, 1);
        assert!(ship.remove_module(ModuleType::Radar));
        assert_eq!(ship.module_level(ModuleType::Radar), 0);
        assert_eq!(ship.free_module_slots(), 2);
    }

    #[test]
    fn test_remove_nonexistent_module() {
        let mut ship = Ship::new_starter();
        assert!(!ship.remove_module(ModuleType::Radar));
    }

    #[test]
    fn test_module_query_methods() {
        let mut ship = Ship::new_starter();
        // Defaults (no modules)
        assert_eq!(ship.passenger_capacity(), 0);
        assert_eq!(ship.cryo_factor(), 1.0);
        assert!(!ship.can_mine());
        assert_eq!(ship.mining_yield_per_day(), 0.0);
        assert_eq!(ship.radar_range(), 0.0);
        assert_eq!(ship.radio_range(), 0.0);
        assert_eq!(ship.min_solar_distance(), 0.8);
        assert_eq!(ship.smuggle_reduction(), 0.0);

        // With modules installed (use Explorer for more slots)
        ship.ship_class = ShipClass::Explorer; // 4 slots
        ship.install_module(ModuleType::PassengerBerth, 2);
        ship.install_module(ModuleType::Cryopod, 1);
        ship.install_module(ModuleType::MiningRig, 1);
        ship.install_module(ModuleType::RadiationShield, 3);

        assert_eq!(ship.passenger_capacity(), 6);
        assert_eq!(ship.cryo_factor(), 0.5);
        assert!(ship.can_mine());
        assert_eq!(ship.mining_yield_per_day(), 50.0);
        assert_eq!(ship.min_solar_distance(), 0.1);
    }

    #[test]
    fn test_module_level_functions() {
        assert_eq!(passenger_capacity(0), 0);
        assert_eq!(passenger_capacity(1), 2);
        assert_eq!(passenger_capacity(2), 6);
        assert_eq!(passenger_capacity(3), 15);
        assert_eq!(cryo_aging_factor(0), 1.0);
        assert_eq!(cryo_aging_factor(1), 0.5);
        assert_eq!(cryo_aging_factor(2), 0.2);
        assert_eq!(cryo_aging_factor(3), 0.05);
        assert_eq!(mining_yield(0), 0.0);
        assert_eq!(mining_yield(1), 50.0);
        assert_eq!(radar_range(0), 0.0);
        assert_eq!(radar_range(1), 1.0);
        assert_eq!(radio_range(0), 0.0);
        assert_eq!(radio_range(1), 2.0);
        assert_eq!(min_solar_distance(0), 0.8);
        assert_eq!(min_solar_distance(1), 0.5);
        assert_eq!(min_solar_distance(4), 0.8);
        assert_eq!(smuggle_detection_reduction(0), 0.0);
        assert_eq!(smuggle_detection_reduction(1), 0.3);
        assert_eq!(smuggle_detection_reduction(2), 0.6);
    }

    // --- Ship class tests ---

    #[test]
    fn test_ship_class_names() {
        for &sc in ALL_SHIP_CLASSES {
            assert!(!sc.name().is_empty());
            assert!(sc.base_price() > 0.0);
            assert!(sc.base_dry_mass() > 0.0);
            assert!(sc.module_slots() >= 2);
            let desc = sc.description();
            assert!(!desc.is_empty());
        }
    }

    #[test]
    fn test_ship_class_save_roundtrip() {
        for &sc in ALL_SHIP_CLASSES {
            let name = sc.save_name();
            assert_eq!(ShipClass::from_name(name), Some(sc));
        }
        assert_eq!(ShipClass::from_name("nonexistent"), None);
    }

    #[test]
    fn test_new_class() {
        let ship = Ship::new_class(ShipClass::Explorer);
        assert_eq!(ship.ship_class, ShipClass::Explorer);
        assert_eq!(ship.dry_mass, ShipClass::Explorer.base_dry_mass());
        assert_eq!(ship.engine_level, 1);
        assert!(ship.modules.is_empty());
    }

    #[test]
    fn test_resale_value() {
        let mut ship = Ship::new_class(ShipClass::Shuttle);
        let base_resale = ship.resale_value();
        assert_eq!(base_resale, ShipClass::Shuttle.base_price() * 0.5);

        ship.install_module(ModuleType::Radar, 1);
        let with_module = ship.resale_value();
        assert!(with_module > base_resale);
    }

    #[test]
    fn test_starter_has_ship_class() {
        let ship = Ship::new_starter();
        assert_eq!(ship.ship_class, ShipClass::Shuttle);
        assert!(ship.modules.is_empty());
    }

    #[test]
    fn test_module_descriptions_all_levels() {
        for &mt in ALL_MODULE_TYPES {
            for level in 1..=mt.max_level() {
                let desc = mt.description(level);
                assert!(!desc.is_empty());
            }
        }
    }

    #[test]
    fn test_cargo_value_empty() {
        let ship = Ship::new_starter();
        assert!((ship.cargo_value() - 0.0).abs() < f64::EPSILON);
    }

    #[test]
    fn test_cargo_value_single_resource() {
        let mut ship = Ship::new_starter();
        ship.add_cargo(Resource::Water, 100.0);
        // Water base_price = 5.0, so 100.0 * 5.0 = 500.0
        let expected = 100.0_f64.mul_add(Resource::Water.base_price(), 0.0);
        assert!((ship.cargo_value() - expected).abs() < f64::EPSILON);
    }

    #[test]
    fn test_cargo_value_multiple_resources() {
        let mut ship = Ship::new_starter();
        ship.add_cargo(Resource::Water, 50.0);
        ship.add_cargo(Resource::Data, 10.0);
        // Water: 50.0 * 5.0 = 250.0, Data: 10.0 * 120.0 = 1200.0
        let expected =
            50.0_f64.mul_add(Resource::Water.base_price(), 10.0 * Resource::Data.base_price());
        assert!((ship.cargo_value() - expected).abs() < f64::EPSILON);
    }

    #[test]
    fn test_ship_value_shuttle() {
        let ship = Ship::new_starter();
        // Shuttle base_dry_mass = 5000.0, so ship_value = 50_000.0
        let expected = ShipClass::Shuttle.base_dry_mass() * 10.0;
        assert!((ship.ship_value() - expected).abs() < f64::EPSILON);
    }

    #[test]
    fn test_ship_value_all_classes() {
        for &sc in ALL_SHIP_CLASSES {
            let ship = Ship::new_class(sc);
            let expected = sc.base_dry_mass() * 10.0;
            assert!((ship.ship_value() - expected).abs() < f64::EPSILON);
        }
    }

    #[test]
    fn test_pub_accessors_match_private() {
        for level in 1..=5 {
            assert_eq!(engine_ve_pub(level), engine_ve(level));
        }
        for level in 1..=4 {
            assert_eq!(fuel_capacity_pub(level), fuel_capacity(level));
            assert_eq!(cargo_capacity_pub(level), cargo_capacity(level));
        }
    }

    // --- Tsiolkovsky regression tests with known values ---

    #[test]
    fn test_tsiolkovsky_known_value_1() {
        // payload=1000 kg, ve=50000 m/s, dv=10000 m/s
        // mass_ratio = exp(10000/50000) = exp(0.2) ≈ 1.2214
        // fuel = 1000 * (1.2214 - 1) ≈ 221.4 kg
        let mut ship = Ship::new_starter();
        ship.cargo = vec![]; // clear cargo
        ship.dry_mass = 1000.0;
        ship.fuel_capacity = 10_000.0;
        ship.exhaust_velocity = 50_000.0;
        let fuel = ship.fuel_for_delta_v(10_000.0).unwrap();
        let expected = 1000.0 * 0.2_f64.exp_m1();
        assert!((fuel - expected).abs() < 0.01, "fuel={fuel}, expected={expected}");
    }

    #[test]
    fn test_tsiolkovsky_known_value_2() {
        // payload=5000 kg, ve=120000 m/s, dv=30000 m/s
        // mass_ratio = exp(30000/120000) = exp(0.25) ≈ 1.2840
        // fuel = 5000 * (1.2840 - 1) ≈ 1420.1 kg
        let mut ship = Ship::new_starter();
        ship.cargo = vec![];
        ship.dry_mass = 5000.0;
        ship.fuel_capacity = 100_000.0;
        ship.exhaust_velocity = 120_000.0;
        let fuel = ship.fuel_for_delta_v(30_000.0).unwrap();
        let expected = 5000.0 * 0.25_f64.exp_m1();
        assert!((fuel - expected).abs() < 0.1, "fuel={fuel}, expected={expected}");
    }

    #[test]
    fn test_tsiolkovsky_zero_delta_v() {
        let ship = Ship::new_starter();
        let fuel = ship.fuel_for_delta_v(0.0).unwrap();
        assert!(fuel.abs() < f64::EPSILON, "zero dv should need zero fuel");
    }

    #[test]
    fn test_tsiolkovsky_mass_conservation() {
        // fuel_needed + payload should equal m0 (initial mass)
        let mut ship = Ship::new_starter();
        ship.cargo = vec![];
        ship.dry_mass = 2000.0;
        ship.fuel_capacity = 50_000.0;
        ship.exhaust_velocity = 80_000.0;
        let dv = 15_000.0;
        let fuel = ship.fuel_for_delta_v(dv).unwrap();
        let payload = ship.dry_mass;
        let m0 = payload + fuel;
        // Verify: dv = ve * ln(m0/payload)
        let computed_dv = ship.exhaust_velocity * (m0 / payload).ln();
        assert!((computed_dv - dv).abs() < 1e-6, "dv roundtrip: {computed_dv} vs {dv}");
    }

    // --- Level-0 boundary tests (regression: underflow in mass/cost/cost_for_level) ---

    #[test]
    fn test_module_mass_level_zero() {
        for &mt in ALL_MODULE_TYPES {
            assert_eq!(mt.mass(0), 0.0);
        }
    }

    #[test]
    fn test_module_cost_level_zero() {
        for &mt in ALL_MODULE_TYPES {
            assert_eq!(mt.cost(0), 0.0);
        }
    }

    #[test]
    fn test_module_mass_level_above_max() {
        for &mt in ALL_MODULE_TYPES {
            assert_eq!(mt.mass(mt.max_level() + 1), 0.0);
            assert_eq!(mt.mass(99), 0.0);
        }
    }

    #[test]
    fn test_module_cost_level_above_max() {
        for &mt in ALL_MODULE_TYPES {
            assert_eq!(mt.cost(mt.max_level() + 1), 0.0);
            assert_eq!(mt.cost(99), 0.0);
        }
    }

    #[test]
    fn test_upgrade_cost_for_level_zero() {
        for &u in ALL_UPGRADES {
            assert!(u.cost_for_level(0).is_none());
        }
    }

    #[test]
    fn test_module_mass_increases_with_level() {
        for &mt in ALL_MODULE_TYPES {
            let max = mt.max_level();
            for level in 2..=max {
                assert!(mt.mass(level) >= mt.mass(level - 1));
            }
        }
    }

    #[test]
    fn test_module_cost_increases_with_level() {
        for &mt in ALL_MODULE_TYPES {
            let max = mt.max_level();
            for level in 2..=max {
                assert!(mt.cost(level) >= mt.cost(level - 1));
            }
        }
    }

    #[test]
    fn test_upgrade_cost_increases_with_level() {
        for &u in ALL_UPGRADES {
            let max = u.max_level();
            for level in 2..=max {
                let c_prev = u.cost_for_level(level - 1).unwrap();
                let c_curr = u.cost_for_level(level).unwrap();
                assert!(c_curr >= c_prev);
            }
        }
    }

    #[test]
    fn test_upgrade_description_all_levels() {
        for &u in ALL_UPGRADES {
            for level in 1..=u.max_level() {
                let desc = u.description(level);
                assert!(!desc.is_empty());
            }
        }
    }
}

#[cfg(test)]
mod proptests {
    use super::*;
    use proptest::prelude::*;

    fn make_ship(dry_mass: f64, ve: f64, fuel_cap: f64) -> Ship {
        let mut ship = Ship::new_starter();
        ship.cargo = vec![];
        ship.dry_mass = dry_mass;
        ship.exhaust_velocity = ve;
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
            if let Some(fuel) = ship.fuel_for_delta_v(dv) {
                prop_assert!(fuel >= 0.0, "negative fuel: {fuel}");
            }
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
            let f1 = ship.fuel_for_delta_v(dv1).unwrap();
            let f2 = ship.fuel_for_delta_v(dv2).unwrap();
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
            let f1 = ship1.fuel_for_delta_v(dv).unwrap();
            let f2 = ship2.fuel_for_delta_v(dv).unwrap();
            prop_assert!(f2 < f1, "higher ve should need less fuel: ve={ve1}->{ve2}, fuel={f1}->{f2}");
        }

        #[test]
        fn mass_conservation_roundtrip(
            dv in 100.0_f64..50_000.0,
            dry_mass in 500.0_f64..20_000.0,
            ve in 20_000.0_f64..300_000.0,
        ) {
            let ship = make_ship(dry_mass, ve, 1e9);
            let fuel = ship.fuel_for_delta_v(dv).unwrap();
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
            let fuel = ship.fuel_for_delta_v(0.0).unwrap();
            prop_assert!(fuel.abs() < f64::EPSILON, "zero dv gave fuel={fuel}");
        }
    }
}
