use crate::rng::Rng;

#[allow(missing_docs)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Resource {
    Water,
    Hydrogen,
    IronOre,
    RareMetals,
    Silicates,
    Carbon,
    Metals,
    Polymers,
    Electronics,
    Machinery,
    Pharmaceuticals,
    LuxuryGoods,
    Organics,
    Data,
}

pub const ALL_RESOURCES: &[Resource] = &[
    Resource::Water,
    Resource::Hydrogen,
    Resource::IronOre,
    Resource::RareMetals,
    Resource::Silicates,
    Resource::Carbon,
    Resource::Metals,
    Resource::Polymers,
    Resource::Electronics,
    Resource::Machinery,
    Resource::Pharmaceuticals,
    Resource::LuxuryGoods,
    Resource::Organics,
    Resource::Data,
];

#[allow(missing_docs)]
impl Resource {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Water => "Water",
            Self::Hydrogen => "Hydrogen",
            Self::IronOre => "Iron Ore",
            Self::RareMetals => "Rare Metals",
            Self::Silicates => "Silicates",
            Self::Carbon => "Carbon",
            Self::Metals => "Metals",
            Self::Polymers => "Polymers",
            Self::Electronics => "Electronics",
            Self::Machinery => "Machinery",
            Self::Pharmaceuticals => "Pharmaceuticals",
            Self::LuxuryGoods => "Luxury Goods",
            Self::Organics => "Organics",
            Self::Data => "Data",
        }
    }

    /// Parse a resource from its name string.
    pub fn from_name(name: &str) -> Option<Self> {
        ALL_RESOURCES.iter().find(|r| r.name() == name).copied()
    }

    /// Base price in credits per kg.
    ///
    /// Prices are compressed to a ~24x spread (5–120 cr/kg) so that no
    /// single resource dominates late-game profits.  Bulk commodities
    /// are cheap, processed goods moderate, and high-tech expensive.
    #[allow(clippy::match_same_arms)]
    pub const fn base_price(self) -> f64 {
        match self {
            // Bulk commodities — cheap, high volume
            Self::Water => 5.0,
            Self::Hydrogen => 6.0,
            Self::Silicates => 7.0,
            // Raw materials
            Self::Carbon => 12.0,
            Self::IronOre => 14.0,
            Self::Organics => 16.0,
            // Processed goods
            Self::Polymers => 25.0,
            Self::Metals => 30.0,
            // Advanced goods
            Self::Machinery => 45.0,
            Self::RareMetals => 55.0,
            // High-tech
            Self::Electronics => 70.0,
            Self::LuxuryGoods => 85.0,
            Self::Pharmaceuticals => 95.0,
            Self::Data => 120.0,
        }
    }
}

#[allow(missing_docs)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettlementType {
    MiningOutpost,
    IceHarvester,
    AgriDome,
    Refinery,
    TechHub,
    Factory,
    BioLab,
    TradeStation,
    Colony,
    ResearchStation,
}

pub const ALL_SETTLEMENTS: &[SettlementType] = &[
    SettlementType::MiningOutpost,
    SettlementType::IceHarvester,
    SettlementType::AgriDome,
    SettlementType::Refinery,
    SettlementType::TechHub,
    SettlementType::Factory,
    SettlementType::BioLab,
    SettlementType::TradeStation,
    SettlementType::Colony,
    SettlementType::ResearchStation,
];

#[allow(missing_docs)]
impl SettlementType {
    pub const fn name(self) -> &'static str {
        match self {
            Self::MiningOutpost => "Mining Outpost",
            Self::IceHarvester => "Ice Harvester",
            Self::AgriDome => "Agri-Dome",
            Self::Refinery => "Refinery",
            Self::TechHub => "Tech Hub",
            Self::Factory => "Factory",
            Self::BioLab => "Bio Lab",
            Self::TradeStation => "Trade Station",
            Self::Colony => "Colony",
            Self::ResearchStation => "Research Station",
        }
    }

    pub const fn produces(self) -> &'static [Resource] {
        match self {
            Self::MiningOutpost => &[Resource::IronOre, Resource::RareMetals, Resource::Silicates],
            Self::IceHarvester => &[Resource::Water, Resource::Hydrogen],
            Self::AgriDome => &[Resource::Organics, Resource::Carbon],
            Self::Refinery => &[Resource::Metals, Resource::Polymers],
            Self::TechHub => &[Resource::Electronics, Resource::Data],
            Self::Factory => &[Resource::Machinery],
            Self::BioLab => &[Resource::Pharmaceuticals],
            Self::TradeStation => &[],
            Self::Colony => &[Resource::LuxuryGoods],
            Self::ResearchStation => &[Resource::Data],
        }
    }

    /// Whether this settlement type sells ships.
    ///
    /// Only advanced settlements with shipyard capacity can sell ships.
    pub const fn sells_ships(self) -> bool {
        matches!(self, Self::TradeStation | Self::Factory | Self::TechHub)
    }

    /// Ship classes available for purchase at this settlement type.
    pub const fn available_ships(self) -> &'static [crate::ship::ShipClass] {
        use crate::ship::ShipClass;
        match self {
            Self::TradeStation => &[
                ShipClass::Shuttle,
                ShipClass::Freighter,
                ShipClass::Courier,
                ShipClass::Explorer,
                ShipClass::Hauler,
                ShipClass::Liner,
            ],
            Self::Factory => &[ShipClass::Shuttle, ShipClass::Freighter, ShipClass::Hauler],
            Self::TechHub => &[ShipClass::Courier, ShipClass::Explorer, ShipClass::Liner],
            _ => &[],
        }
    }

    /// Whether this settlement can service a given upgrade type.
    ///
    /// Not all settlements have the facilities for every upgrade.
    pub const fn can_upgrade(self, upgrade: crate::ship::UpgradeType) -> bool {
        use crate::ship::UpgradeType;
        match upgrade {
            // Engines require a Factory (manufacturing) or TechHub (R&D).
            UpgradeType::Engine => matches!(self, Self::Factory | Self::TechHub),
            // Fuel tanks can be expanded at most industrial settlements.
            UpgradeType::FuelTank => matches!(
                self,
                Self::Factory | Self::Refinery | Self::TradeStation | Self::MiningOutpost
            ),
            // Cargo holds need structural work — factories, refineries, trade stations.
            UpgradeType::CargoHold => {
                matches!(self, Self::Factory | Self::Refinery | Self::TradeStation)
            }
            // Navigation upgrades require electronics expertise.
            UpgradeType::Navigation => {
                matches!(self, Self::TechHub | Self::ResearchStation | Self::TradeStation)
            }
        }
    }

    /// Whether this settlement can install or upgrade modules.
    pub const fn can_install_modules(self) -> bool {
        matches!(self, Self::Factory | Self::TechHub | Self::TradeStation | Self::ResearchStation)
    }

    /// Smuggling fine chance at this settlement type (0.0-1.0).
    /// Frontier/trade settlements are lax; research/military are strict.
    pub const fn smuggle_fine_chance(self) -> f64 {
        match self {
            Self::MiningOutpost | Self::IceHarvester | Self::AgriDome => 0.10,
            Self::TradeStation | Self::Colony => 0.15,
            Self::Refinery | Self::Factory => 0.20,
            Self::TechHub | Self::BioLab | Self::ResearchStation => 0.30,
        }
    }

    #[allow(clippy::match_same_arms)]
    pub const fn consumes(self) -> &'static [Resource] {
        match self {
            Self::MiningOutpost => &[Resource::Water, Resource::Machinery],
            Self::IceHarvester => &[Resource::Electronics, Resource::Machinery],
            Self::AgriDome => &[Resource::Water, Resource::Machinery],
            Self::Refinery => &[Resource::IronOre, Resource::Silicates, Resource::Carbon],
            Self::TechHub => &[Resource::Metals, Resource::RareMetals],
            Self::Factory => &[Resource::Metals, Resource::Electronics],
            Self::BioLab => &[Resource::Organics, Resource::Electronics],
            Self::TradeStation => &[],
            Self::Colony => &[
                Resource::Water,
                Resource::Organics,
                Resource::Electronics,
                Resource::Pharmaceuticals,
            ],
            Self::ResearchStation => &[Resource::Electronics, Resource::Machinery],
        }
    }

    /// Processing recipes available at this settlement type.
    pub fn processing_recipes(self) -> &'static [ProcessingRecipe] {
        match self {
            Self::Refinery => &REFINERY_RECIPES,
            Self::Factory => &FACTORY_RECIPES,
            Self::TechHub => &TECH_HUB_RECIPES,
            Self::BioLab => &BIO_LAB_RECIPES,
            Self::ResearchStation => &RESEARCH_RECIPES,
            _ => &[],
        }
    }
}

static REFINERY_RECIPES: [ProcessingRecipe; 2] = [
    ProcessingRecipe {
        input: Resource::IronOre,
        input_ratio: 2.0,
        output: Resource::Metals,
        cost_per_kg: 5.0,
    },
    ProcessingRecipe {
        input: Resource::Carbon,
        input_ratio: 2.0,
        output: Resource::Polymers,
        cost_per_kg: 4.0,
    },
];
static FACTORY_RECIPES: [ProcessingRecipe; 1] = [ProcessingRecipe {
    input: Resource::Metals,
    input_ratio: 1.5,
    output: Resource::Machinery,
    cost_per_kg: 8.0,
}];
static TECH_HUB_RECIPES: [ProcessingRecipe; 1] = [ProcessingRecipe {
    input: Resource::RareMetals,
    input_ratio: 1.0,
    output: Resource::Electronics,
    cost_per_kg: 12.0,
}];
static BIO_LAB_RECIPES: [ProcessingRecipe; 1] = [ProcessingRecipe {
    input: Resource::Organics,
    input_ratio: 3.0,
    output: Resource::Pharmaceuticals,
    cost_per_kg: 15.0,
}];
static RESEARCH_RECIPES: [ProcessingRecipe; 1] = [ProcessingRecipe {
    input: Resource::Electronics,
    input_ratio: 2.0,
    output: Resource::Data,
    cost_per_kg: 20.0,
}];

/// A recipe for converting one resource into another at a processing station.
#[derive(Clone, Copy, Debug)]
pub struct ProcessingRecipe {
    /// Input resource consumed.
    pub input: Resource,
    /// Kg of input needed per kg of output.
    pub input_ratio: f64,
    /// Output resource produced.
    pub output: Resource,
    /// Processing fee per kg of output (credits).
    pub cost_per_kg: f64,
}

#[derive(Clone, Debug)]
pub struct MarketEntry {
    pub resource: Resource,
    pub base_buy: f64,
    pub base_sell: f64,
    pub supply: f64,
    pub production: f64,
    pub consumption: f64,
}

/// Reference supply level for price pressure calculation.
const REFERENCE_SUPPLY: f64 = 1000.0;

impl MarketEntry {
    /// Effective buy price adjusted by supply/demand pressure.
    pub fn buy_price(&self) -> f64 {
        self.base_buy * self.price_multiplier()
    }

    /// Effective sell price adjusted by supply/demand pressure.
    pub fn sell_price(&self) -> f64 {
        self.base_sell * self.price_multiplier()
    }

    fn price_multiplier(&self) -> f64 {
        let demand = self.consumption;
        let pressure = ((demand - self.supply) / REFERENCE_SUPPLY).clamp(-0.5, 2.0);
        1.0 + pressure
    }
}

#[allow(missing_docs)]
#[derive(Clone, Debug)]
pub struct Market {
    pub entries: Vec<MarketEntry>,
}

#[allow(missing_docs)]
impl Market {
    pub fn generate(settlement: SettlementType, rng: &mut Rng) -> Self {
        let produces = settlement.produces();
        let consumes = settlement.consumes();

        let entries = ALL_RESOURCES
            .iter()
            .map(|&resource| {
                let base = resource.base_price();
                let modifier = if produces.contains(&resource) {
                    rng.gen_range(0.4, 0.7)
                } else if consumes.contains(&resource) {
                    rng.gen_range(1.3, 1.8)
                } else {
                    rng.gen_range(0.85, 1.15)
                };
                let base_buy = base * modifier;
                let base_sell = base_buy * rng.gen_range(0.75, 0.85);

                // Initial supply: producers start high, consumers start low
                let (supply, production, consumption) = if produces.contains(&resource) {
                    (800.0, rng.gen_range(0.5, 2.0), rng.gen_range(0.1, 0.3))
                } else if consumes.contains(&resource) {
                    (200.0, rng.gen_range(0.05, 0.2), rng.gen_range(0.5, 2.0))
                } else {
                    (500.0, rng.gen_range(0.1, 0.4), rng.gen_range(0.1, 0.4))
                };

                MarketEntry { resource, base_buy, base_sell, supply, production, consumption }
            })
            .collect();

        Self { entries }
    }

    pub fn buy_price(&self, resource: Resource) -> Option<f64> {
        self.entries.iter().find(|e| e.resource == resource).map(MarketEntry::buy_price)
    }

    pub fn sell_price(&self, resource: Resource) -> Option<f64> {
        self.entries.iter().find(|e| e.resource == resource).map(MarketEntry::sell_price)
    }

    /// Tick supply levels based on production and consumption rates.
    pub fn update(&mut self, dt: f64) {
        for entry in &mut self.entries {
            entry.supply += (entry.production - entry.consumption) * dt;
            entry.supply = entry.supply.clamp(0.0, 5000.0);
        }
    }

    /// Decrease supply when player buys (goods leave the market).
    pub fn player_bought(&mut self, resource: Resource, amount: f64) {
        if let Some(entry) = self.entries.iter_mut().find(|e| e.resource == resource) {
            entry.supply = (entry.supply - amount).max(0.0);
        }
    }

    /// Increase supply when player sells (goods enter the market).
    pub fn player_sold(&mut self, resource: Resource, amount: f64) {
        if let Some(entry) = self.entries.iter_mut().find(|e| e.resource == resource) {
            entry.supply = (entry.supply + amount).min(5000.0);
        }
    }
}

/// Find the best sell price for a resource at another body in the system.
/// Returns `(body_index, sell_price)` or `None` if no other market exists.
pub fn best_sell_elsewhere(
    resource: Resource,
    current_body: usize,
    system: &crate::world::SolarSystem,
) -> Option<(usize, f64)> {
    let mut best: Option<(usize, f64)> = None;
    for (i, body) in system.bodies.iter().enumerate() {
        if i == current_body {
            continue;
        }
        if let Some(market) = &body.market {
            if let Some(price) = market.sell_price(resource) {
                if best.is_none() || price > best.unwrap().1 {
                    best = Some((i, price));
                }
            }
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_resource_names() {
        for &r in ALL_RESOURCES {
            assert!(!r.name().is_empty());
        }
    }

    #[test]
    fn test_base_prices_positive() {
        for &r in ALL_RESOURCES {
            assert!(r.base_price() > 0.0);
        }
    }

    #[test]
    fn test_all_resources_count() {
        assert_eq!(ALL_RESOURCES.len(), 14);
    }

    #[test]
    fn test_settlement_names() {
        for &s in ALL_SETTLEMENTS {
            assert!(!s.name().is_empty());
        }
    }

    #[test]
    fn test_market_generation() {
        let mut rng = Rng::new(42);
        let market = Market::generate(SettlementType::MiningOutpost, &mut rng);
        assert_eq!(market.entries.len(), ALL_RESOURCES.len());

        for entry in &market.entries {
            assert!(entry.buy_price() > 0.0);
            assert!(entry.sell_price() > 0.0);
            assert!(entry.sell_price() < entry.buy_price());
        }
    }

    #[test]
    fn test_producer_prices_lower() {
        let mut rng = Rng::new(42);
        let market = Market::generate(SettlementType::MiningOutpost, &mut rng);
        let iron_buy = market.buy_price(Resource::IronOre).unwrap();
        let iron_base = Resource::IronOre.base_price();
        // Producers start with high supply, so effective price should be lower
        assert!(iron_buy < iron_base * 1.1);
    }

    #[test]
    fn test_consumer_prices_higher() {
        let mut rng = Rng::new(42);
        let market = Market::generate(SettlementType::MiningOutpost, &mut rng);
        let water_buy = market.buy_price(Resource::Water).unwrap();
        let water_base = Resource::Water.base_price();
        assert!(water_buy > water_base * 0.5);
    }

    #[test]
    fn test_market_lookup() {
        let mut rng = Rng::new(42);
        let market = Market::generate(SettlementType::TradeStation, &mut rng);
        assert!(market.buy_price(Resource::Water).is_some());
        assert!(market.sell_price(Resource::Data).is_some());
    }

    #[test]
    fn test_market_update() {
        let mut rng = Rng::new(42);
        let mut market = Market::generate(SettlementType::MiningOutpost, &mut rng);
        let before = market.entries[0].supply;
        market.update(100.0);
        // Supply should change based on production - consumption
        assert!((market.entries[0].supply - before).abs() > 0.01);
    }

    #[test]
    fn test_market_player_bought() {
        let mut rng = Rng::new(42);
        let mut market = Market::generate(SettlementType::MiningOutpost, &mut rng);
        let before = market.entries[0].supply;
        market.player_bought(market.entries[0].resource, 50.0);
        assert!(market.entries[0].supply < before);
    }

    #[test]
    fn test_market_player_sold() {
        let mut rng = Rng::new(42);
        let mut market = Market::generate(SettlementType::MiningOutpost, &mut rng);
        let before = market.entries[0].supply;
        market.player_sold(market.entries[0].resource, 50.0);
        assert!(market.entries[0].supply > before);
    }

    #[test]
    fn test_supply_clamp() {
        let mut rng = Rng::new(42);
        let mut market = Market::generate(SettlementType::MiningOutpost, &mut rng);
        market.player_bought(Resource::Water, 100_000.0);
        assert!(market.entries.iter().all(|e| e.supply >= 0.0));
        market.player_sold(Resource::Water, 100_000.0);
        assert!(market.entries.iter().all(|e| e.supply <= 5000.0));
    }

    #[test]
    fn test_price_pressure() {
        let mut entry = MarketEntry {
            resource: Resource::Water,
            base_buy: 10.0,
            base_sell: 8.0,
            supply: 0.0,
            production: 0.0,
            consumption: 1000.0,
        };
        // High demand, no supply → prices should be higher
        let high_price = entry.buy_price();
        entry.supply = 2000.0;
        entry.consumption = 0.0;
        // High supply, no demand → prices should be lower
        let low_price = entry.buy_price();
        assert!(high_price > low_price);
    }

    #[test]
    fn test_all_settlements_count() {
        assert_eq!(ALL_SETTLEMENTS.len(), 10);
    }

    #[test]
    fn test_processing_recipes_exist() {
        use SettlementType::*;
        assert_eq!(Refinery.processing_recipes().len(), 2);
        assert_eq!(Factory.processing_recipes().len(), 1);
        assert_eq!(TechHub.processing_recipes().len(), 1);
        assert_eq!(BioLab.processing_recipes().len(), 1);
        assert_eq!(ResearchStation.processing_recipes().len(), 1);
        // No processing at these types
        assert!(MiningOutpost.processing_recipes().is_empty());
        assert!(IceHarvester.processing_recipes().is_empty());
        assert!(AgriDome.processing_recipes().is_empty());
        assert!(TradeStation.processing_recipes().is_empty());
        assert!(Colony.processing_recipes().is_empty());
    }

    #[test]
    fn test_processing_recipe_values() {
        let refinery = SettlementType::Refinery.processing_recipes();
        // IronOre → Metals
        assert_eq!(refinery[0].input, Resource::IronOre);
        assert_eq!(refinery[0].output, Resource::Metals);
        assert!(refinery[0].input_ratio > 1.0); // Takes more input than output
        assert!(refinery[0].cost_per_kg > 0.0);
    }

    #[test]
    fn test_smuggle_fine_chance_range() {
        for &s in ALL_SETTLEMENTS {
            let chance = s.smuggle_fine_chance();
            assert!(chance >= 0.0);
            assert!(chance <= 1.0);
        }
    }

    #[test]
    fn test_resource_from_name() {
        for &r in ALL_RESOURCES {
            let parsed = Resource::from_name(r.name());
            assert_eq!(parsed, Some(r));
        }
        assert_eq!(Resource::from_name("Nonexistent"), None);
    }

    #[test]
    fn test_produces_consumes_no_overlap() {
        for &s in ALL_SETTLEMENTS {
            let consumes = s.consumes();
            for &p in s.produces() {
                assert!(!consumes.contains(&p));
            }
        }
    }

    #[test]
    fn test_best_sell_elsewhere() {
        let system = crate::world::SolarSystem::generate_tutorial();
        let inhabited = system.inhabited_indices();
        let result = best_sell_elsewhere(Resource::Water, inhabited[0], &system);
        assert!(result.is_some());
        let (idx, price) = result.unwrap();
        assert_ne!(idx, inhabited[0]);
        assert!(price > 0.0);
    }

    #[test]
    fn test_best_sell_elsewhere_excludes_current() {
        let system = crate::world::SolarSystem::generate_tutorial();
        let inhabited = system.inhabited_indices();
        let result = best_sell_elsewhere(Resource::Water, inhabited[0], &system);
        if let Some((idx, _)) = result {
            assert_ne!(idx, inhabited[0]);
        }
    }

    #[test]
    fn test_sells_ships() {
        assert!(SettlementType::TradeStation.sells_ships());
        assert!(SettlementType::Factory.sells_ships());
        assert!(SettlementType::TechHub.sells_ships());
        assert!(!SettlementType::MiningOutpost.sells_ships());
        assert!(!SettlementType::Colony.sells_ships());
        assert!(!SettlementType::AgriDome.sells_ships());
        assert!(!SettlementType::IceHarvester.sells_ships());
        assert!(!SettlementType::Refinery.sells_ships());
        assert!(!SettlementType::BioLab.sells_ships());
        assert!(!SettlementType::ResearchStation.sells_ships());
    }

    #[test]
    fn test_available_ships() {
        let ts = SettlementType::TradeStation.available_ships();
        assert_eq!(ts.len(), 6); // All ship classes
        let factory = SettlementType::Factory.available_ships();
        assert_eq!(factory.len(), 3); // Shuttle, Freighter, Hauler
        let tech = SettlementType::TechHub.available_ships();
        assert_eq!(tech.len(), 3); // Courier, Explorer, Liner
        let mine = SettlementType::MiningOutpost.available_ships();
        assert!(mine.is_empty());
    }

    #[test]
    fn test_can_upgrade() {
        use crate::ship::UpgradeType;
        // Factory can do engines and fuel tanks and cargo
        assert!(SettlementType::Factory.can_upgrade(UpgradeType::Engine));
        assert!(SettlementType::Factory.can_upgrade(UpgradeType::FuelTank));
        assert!(SettlementType::Factory.can_upgrade(UpgradeType::CargoHold));
        assert!(!SettlementType::Factory.can_upgrade(UpgradeType::Navigation));
        // TechHub can do engines and navigation
        assert!(SettlementType::TechHub.can_upgrade(UpgradeType::Engine));
        assert!(SettlementType::TechHub.can_upgrade(UpgradeType::Navigation));
        assert!(!SettlementType::TechHub.can_upgrade(UpgradeType::FuelTank));
        // ResearchStation: navigation only
        assert!(SettlementType::ResearchStation.can_upgrade(UpgradeType::Navigation));
        assert!(!SettlementType::ResearchStation.can_upgrade(UpgradeType::Engine));
        // Colony can't do any upgrades
        assert!(!SettlementType::Colony.can_upgrade(UpgradeType::Engine));
        assert!(!SettlementType::Colony.can_upgrade(UpgradeType::FuelTank));
        assert!(!SettlementType::Colony.can_upgrade(UpgradeType::CargoHold));
        assert!(!SettlementType::Colony.can_upgrade(UpgradeType::Navigation));
    }

    #[test]
    fn test_can_install_modules() {
        assert!(SettlementType::Factory.can_install_modules());
        assert!(SettlementType::TechHub.can_install_modules());
        assert!(SettlementType::TradeStation.can_install_modules());
        assert!(SettlementType::ResearchStation.can_install_modules());
        assert!(!SettlementType::Colony.can_install_modules());
        assert!(!SettlementType::MiningOutpost.can_install_modules());
        assert!(!SettlementType::AgriDome.can_install_modules());
        assert!(!SettlementType::IceHarvester.can_install_modules());
        assert!(!SettlementType::Refinery.can_install_modules());
        assert!(!SettlementType::BioLab.can_install_modules());
    }

    // --- Price multiplier boundary and monotonicity tests ---

    #[test]
    fn test_price_multiplier_bounds() {
        // Multiplier = 1 + clamp((consumption - supply) / 1000, -0.5, 2.0)
        // So bounds are [0.5, 3.0]
        let entry = MarketEntry {
            resource: Resource::Water,
            base_buy: 10.0,
            base_sell: 8.0,
            supply: 0.0,
            production: 0.0,
            consumption: 1e9, // extreme demand
        };
        // Max multiplier = 3.0, so max buy = 30.0
        assert!((entry.buy_price() - 30.0).abs() < f64::EPSILON);

        let entry2 = MarketEntry {
            resource: Resource::Water,
            base_buy: 10.0,
            base_sell: 8.0,
            supply: 1e9, // extreme supply
            production: 0.0,
            consumption: 0.0,
        };
        // Min multiplier = 0.5, so min buy = 5.0
        assert!((entry2.buy_price() - 5.0).abs() < f64::EPSILON);
    }

    #[test]
    fn test_supply_convergence() {
        // After many ticks, supply should stabilize near production/consumption equilibrium
        let mut rng = Rng::new(42);
        let mut market = Market::generate(SettlementType::MiningOutpost, &mut rng);
        // Run for a very long simulated time
        for _ in 0..10_000 {
            market.update(10.0);
        }
        // Supply should be clamped within [0, 5000]
        for entry in &market.entries {
            assert!(entry.supply >= 0.0);
            assert!(entry.supply <= 5000.0);
        }
    }

    #[test]
    fn test_buy_sell_spread_all_settlements() {
        // Buy price must always exceed sell price for every resource at every settlement
        for &settlement in ALL_SETTLEMENTS {
            let mut rng = Rng::new(42);
            let market = Market::generate(settlement, &mut rng);
            for entry in &market.entries {
                assert!(entry.buy_price() >= entry.sell_price());
            }
        }
    }

    #[test]
    fn test_processing_recipes_are_acyclic() {
        // Build a directed graph of resource → resource from all recipes
        let mut edges: std::collections::HashMap<Resource, Vec<Resource>> =
            std::collections::HashMap::new();
        for &settlement in ALL_SETTLEMENTS {
            for recipe in settlement.processing_recipes() {
                edges.entry(recipe.input).or_default().push(recipe.output);
            }
        }
        // Topological sort: repeatedly remove resources with no incoming edges
        let mut remaining: Vec<Resource> = ALL_RESOURCES.to_vec();
        let mut removed = std::collections::HashSet::new();
        loop {
            let before = remaining.len();
            remaining.retain(|&r| {
                // Check if any remaining resource points to r
                let has_incoming = edges.iter().any(|(src, dests)| {
                    !removed.contains(src) && dests.contains(&r) && !removed.contains(&r)
                });
                if has_incoming {
                    true
                } else {
                    removed.insert(r);
                    false
                }
            });
            if remaining.is_empty() {
                break;
            }
            assert_ne!(remaining.len(), before, "cycle in processing recipes");
        }
    }

    #[test]
    fn test_all_recipes_have_valid_ratios_and_costs() {
        for &settlement in ALL_SETTLEMENTS {
            for recipe in settlement.processing_recipes() {
                assert!(recipe.input_ratio > 0.0);
                assert!(recipe.cost_per_kg > 0.0);
                assert_ne!(recipe.input, recipe.output);
            }
        }
    }

    #[test]
    fn test_market_update_extreme_dt() {
        // Market supply should stay clamped even with huge time steps
        let mut rng = Rng::new(42);
        let mut market = Market::generate(SettlementType::TradeStation, &mut rng);
        // Simulate 10 years in one step
        market.update(365.0 * 86_400.0 * 10.0);
        for entry in &market.entries {
            assert!((0.0..=5000.0).contains(&entry.supply));
        }
    }

    #[test]
    fn test_market_update_negative_net_production() {
        // A market with consumption > production should decrease supply
        let mut rng = Rng::new(42);
        let mut market = Market::generate(SettlementType::TradeStation, &mut rng);
        // Set up a resource with high consumption
        if let Some(entry) = market.entries.first_mut() {
            entry.supply = 1000.0;
            entry.production = 0.0;
            entry.consumption = 100.0;
        }
        let before = market.entries[0].supply;
        market.update(1.0);
        assert!(market.entries[0].supply < before);
    }

    #[test]
    fn test_price_multiplier_at_exact_clamp_boundaries() {
        // pressure = (consumption - supply) / 1000, clamped to [-0.5, 2.0]
        // At boundary: supply=500, consumption=0 → pressure = -0.5 → mult = 0.5
        let entry_lower = MarketEntry {
            resource: Resource::Water,
            base_buy: 10.0,
            base_sell: 8.0,
            supply: 500.0,
            production: 0.0,
            consumption: 0.0,
        };
        assert!((entry_lower.buy_price() - 5.0).abs() < f64::EPSILON);

        // At boundary: supply=0, consumption=2000 → pressure = 2.0 → mult = 3.0
        let entry_upper = MarketEntry {
            resource: Resource::Water,
            base_buy: 10.0,
            base_sell: 8.0,
            supply: 0.0,
            production: 0.0,
            consumption: 2000.0,
        };
        assert!((entry_upper.buy_price() - 30.0).abs() < f64::EPSILON);

        // Just inside boundaries — should NOT be clamped
        let entry_inner = MarketEntry {
            resource: Resource::Water,
            base_buy: 10.0,
            base_sell: 8.0,
            supply: 499.0,
            production: 0.0,
            consumption: 0.0,
        };
        // pressure = (0 - 499) / 1000 = -0.499 → mult = 0.501
        assert!((entry_inner.buy_price() - 5.01).abs() < 0.01);
    }

    #[test]
    fn test_price_multiplier_neutral_supply_equals_consumption() {
        // When supply == consumption, pressure = 0, multiplier = 1.0
        let entry = MarketEntry {
            resource: Resource::Water,
            base_buy: 10.0,
            base_sell: 8.0,
            supply: 500.0,
            production: 0.0,
            consumption: 500.0,
        };
        assert!((entry.buy_price() - 10.0).abs() < f64::EPSILON);
    }

    #[test]
    fn test_market_generate_producer_has_high_supply() {
        let mut rng = Rng::new(42);
        let market = Market::generate(SettlementType::IceHarvester, &mut rng);
        // Water is produced by IceHarvester → should start at 800 supply
        let water = market.entries.iter().find(|e| e.resource == Resource::Water).unwrap();
        assert!((water.supply - 800.0).abs() < f64::EPSILON);
        assert!(water.production > water.consumption);
    }

    #[test]
    fn test_market_generate_consumer_has_low_supply() {
        let mut rng = Rng::new(42);
        let market = Market::generate(SettlementType::MiningOutpost, &mut rng);
        // Water is consumed by MiningOutpost → should start at 200 supply
        let water = market.entries.iter().find(|e| e.resource == Resource::Water).unwrap();
        assert!((water.supply - 200.0).abs() < f64::EPSILON);
        assert!(water.consumption > water.production);
    }

    #[test]
    fn test_market_generate_neutral_has_medium_supply() {
        let mut rng = Rng::new(42);
        let market = Market::generate(SettlementType::TradeStation, &mut rng);
        // TradeStation produces and consumes nothing → all resources at 500
        for entry in &market.entries {
            assert!((entry.supply - 500.0).abs() < f64::EPSILON);
        }
    }

    #[test]
    fn test_player_bought_zero_is_noop() {
        let mut rng = Rng::new(42);
        let mut market = Market::generate(SettlementType::TradeStation, &mut rng);
        let before = market.entries[0].supply;
        market.player_bought(market.entries[0].resource, 0.0);
        assert!((market.entries[0].supply - before).abs() < f64::EPSILON);
    }

    #[test]
    fn test_player_sold_zero_is_noop() {
        let mut rng = Rng::new(42);
        let mut market = Market::generate(SettlementType::TradeStation, &mut rng);
        let before = market.entries[0].supply;
        market.player_sold(market.entries[0].resource, 0.0);
        assert!((market.entries[0].supply - before).abs() < f64::EPSILON);
    }

    #[test]
    fn test_resource_names_unique() {
        let mut names = std::collections::HashSet::new();
        for &r in ALL_RESOURCES {
            assert!(names.insert(r.name()), "duplicate name: {}", r.name());
        }
    }

    #[test]
    fn test_base_prices_ordered() {
        // Bulk < raw < processed < advanced < high-tech
        assert!(Resource::Water.base_price() < Resource::Carbon.base_price());
        assert!(Resource::Carbon.base_price() < Resource::Polymers.base_price());
        assert!(Resource::Polymers.base_price() < Resource::Machinery.base_price());
        assert!(Resource::Machinery.base_price() < Resource::Electronics.base_price());
        assert!(Resource::Electronics.base_price() < Resource::Data.base_price());
    }

    #[test]
    fn test_best_sell_elsewhere_returns_highest_price() {
        let system = crate::world::SolarSystem::generate_tutorial();
        let result = best_sell_elsewhere(Resource::Water, 1, &system);
        if let Some((best_idx, best_price)) = result {
            // Verify no other market has higher sell price for Water
            for (i, body) in system.bodies.iter().enumerate() {
                if i == 1 || i == best_idx {
                    continue;
                }
                if let Some(market) = &body.market {
                    if let Some(price) = market.sell_price(Resource::Water) {
                        assert!(
                            price <= best_price,
                            "body {i} has higher price {price} than best {best_price}"
                        );
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod proptests {
    use super::*;
    use proptest::prelude::{prop, prop_assert, proptest, Strategy};

    fn settlement_strategy() -> impl Strategy<Value = SettlementType> {
        prop::sample::select(ALL_SETTLEMENTS.to_vec())
    }

    proptest! {
        #[test]
        fn buy_always_exceeds_sell(
            seed in 0_u64..10_000,
            settlement in settlement_strategy(),
        ) {
            let mut rng = Rng::new(seed);
            let market = Market::generate(settlement, &mut rng);
            for entry in &market.entries {
                prop_assert!(entry.buy_price() >= entry.sell_price(),
                    "buy < sell: {} at {}", entry.resource.name(), settlement.name());
            }
        }

        #[test]
        fn prices_always_positive(
            seed in 0_u64..10_000,
            settlement in settlement_strategy(),
        ) {
            let mut rng = Rng::new(seed);
            let market = Market::generate(settlement, &mut rng);
            for entry in &market.entries {
                prop_assert!(entry.buy_price() > 0.0);
                prop_assert!(entry.sell_price() > 0.0);
            }
        }

        #[test]
        fn supply_stays_bounded_after_update(
            seed in 0_u64..10_000,
            settlement in settlement_strategy(),
            dt in 1.0_f64..1000.0,
            ticks in 1_u32..100,
        ) {
            let mut rng = Rng::new(seed);
            let mut market = Market::generate(settlement, &mut rng);
            for _ in 0..ticks {
                market.update(dt);
            }
            for entry in &market.entries {
                prop_assert!(entry.supply >= 0.0 && entry.supply <= 5000.0,
                    "supply out of bounds: {}", entry.supply);
            }
        }

        #[test]
        fn price_multiplier_monotonic_in_demand(
            supply in 0.0_f64..5000.0,
            consumption1 in 0.0_f64..2000.0,
            consumption_extra in 1.0_f64..1000.0,
        ) {
            let entry1 = MarketEntry {
                resource: Resource::Water,
                base_buy: 10.0,
                base_sell: 8.0,
                supply,
                production: 0.0,
                consumption: consumption1,
            };
            let entry2 = MarketEntry {
                resource: Resource::Water,
                base_buy: 10.0,
                base_sell: 8.0,
                supply,
                production: 0.0,
                consumption: consumption1 + consumption_extra,
            };
            prop_assert!(entry2.buy_price() >= entry1.buy_price(),
                "higher demand didn't raise price");
        }

        #[test]
        fn price_multiplier_bounded(
            supply in 0.0_f64..1e9,
            consumption in 0.0_f64..1e9,
        ) {
            let entry = MarketEntry {
                resource: Resource::Water,
                base_buy: 10.0,
                base_sell: 8.0,
                supply,
                production: 0.0,
                consumption,
            };
            let buy = entry.buy_price();
            // multiplier in [0.5, 3.0] → buy in [5.0, 30.0]
            prop_assert!((5.0 - f64::EPSILON..=30.0 + f64::EPSILON).contains(&buy),
                "buy price out of bounds: {buy}");
        }

        #[test]
        fn player_trade_supply_direction(
            seed in 0_u64..10_000,
            amount in 1.0_f64..500.0,
        ) {
            let mut rng = Rng::new(seed);
            let mut market = Market::generate(SettlementType::TradeStation, &mut rng);
            let before = market.entries[0].supply;
            let resource = market.entries[0].resource;

            market.player_bought(resource, amount);
            let after_buy = market.entries[0].supply;
            prop_assert!(after_buy <= before, "buying didn't decrease supply");

            market.player_sold(resource, amount);
            let after_sell = market.entries[0].supply;
            prop_assert!(after_sell >= after_buy, "selling didn't increase supply");
        }
    }
}
