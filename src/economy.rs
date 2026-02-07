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
    #[allow(clippy::match_same_arms)]
    pub const fn base_price(self) -> f64 {
        match self {
            Self::Water => 2.0,
            Self::Hydrogen => 3.0,
            Self::IronOre => 5.0,
            Self::RareMetals => 60.0,
            Self::Silicates => 3.0,
            Self::Carbon => 8.0,
            Self::Metals => 15.0,
            Self::Polymers => 20.0,
            Self::Electronics => 100.0,
            Self::Machinery => 50.0,
            Self::Pharmaceuticals => 250.0,
            Self::LuxuryGoods => 180.0,
            Self::Organics => 12.0,
            Self::Data => 500.0,
        }
    }
}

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
}

#[derive(Clone, Debug)]
pub struct MarketEntry {
    pub resource: Resource,
    pub buy_price: f64,
    pub sell_price: f64,
}

#[derive(Clone, Debug)]
pub struct Market {
    pub entries: Vec<MarketEntry>,
}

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
                let buy_price = base * modifier;
                let sell_price = buy_price * rng.gen_range(0.75, 0.85);
                MarketEntry { resource, buy_price, sell_price }
            })
            .collect();

        Self { entries }
    }

    pub fn buy_price(&self, resource: Resource) -> Option<f64> {
        self.entries.iter().find(|e| e.resource == resource).map(|e| e.buy_price)
    }

    pub fn sell_price(&self, resource: Resource) -> Option<f64> {
        self.entries.iter().find(|e| e.resource == resource).map(|e| e.sell_price)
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
            assert!(entry.buy_price > 0.0);
            assert!(entry.sell_price > 0.0);
            assert!(entry.sell_price < entry.buy_price);
        }
    }

    #[test]
    fn test_producer_prices_lower() {
        let mut rng = Rng::new(42);
        let market = Market::generate(SettlementType::MiningOutpost, &mut rng);
        let iron_buy = market.buy_price(Resource::IronOre).unwrap();
        let iron_base = Resource::IronOre.base_price();
        assert!(iron_buy < iron_base, "producer should have lower prices");
    }

    #[test]
    fn test_consumer_prices_higher() {
        let mut rng = Rng::new(42);
        let market = Market::generate(SettlementType::MiningOutpost, &mut rng);
        let water_buy = market.buy_price(Resource::Water).unwrap();
        let water_base = Resource::Water.base_price();
        assert!(
            water_buy > water_base,
            "consumer should have higher prices: {water_buy} vs base {water_base}"
        );
    }

    #[test]
    fn test_market_lookup() {
        let mut rng = Rng::new(42);
        let market = Market::generate(SettlementType::TradeStation, &mut rng);
        assert!(market.buy_price(Resource::Water).is_some());
        assert!(market.sell_price(Resource::Data).is_some());
    }

    #[test]
    fn test_all_settlements_count() {
        assert_eq!(ALL_SETTLEMENTS.len(), 10);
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
}
