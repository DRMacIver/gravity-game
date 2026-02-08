use crate::economy::SettlementType;
use crate::rng::Rng;
use crate::ship::smuggle_detection_reduction;

/// Contraband types available on the black market.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[allow(missing_docs)]
pub enum Contraband {
    Weapons,
    Stimulants,
    CounterfeitGoods,
}

pub const ALL_CONTRABAND: &[Contraband] =
    &[Contraband::Weapons, Contraband::Stimulants, Contraband::CounterfeitGoods];

#[allow(missing_docs)]
impl Contraband {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Weapons => "Weapons",
            Self::Stimulants => "Stimulants",
            Self::CounterfeitGoods => "Counterfeit Goods",
        }
    }

    /// Base price in credits per kg.
    pub const fn base_price(self) -> f64 {
        match self {
            Self::Weapons => 500.0,
            Self::Stimulants => 300.0,
            Self::CounterfeitGoods => 200.0,
        }
    }

    /// Weight per unit in kg.
    pub const fn weight(self) -> f64 {
        match self {
            Self::Weapons => 5.0,
            Self::Stimulants => 0.5,
            Self::CounterfeitGoods => 1.0,
        }
    }
}

/// Player's contraband inventory.
#[derive(Clone, Debug, Default)]
#[allow(missing_docs)]
pub struct ContrabandInventory {
    pub items: Vec<(Contraband, f64)>,
}

#[allow(missing_docs)]
impl ContrabandInventory {
    pub const fn new() -> Self {
        Self { items: Vec::new() }
    }

    /// Add contraband by weight in kg.
    pub fn add(&mut self, contraband: Contraband, amount_kg: f64) {
        if let Some(entry) = self.items.iter_mut().find(|e| e.0 == contraband) {
            entry.1 += amount_kg;
        } else {
            self.items.push((contraband, amount_kg));
        }
    }

    /// Remove contraband by weight. Returns the actual amount removed.
    pub fn remove(&mut self, contraband: Contraband, amount_kg: f64) -> f64 {
        if let Some(entry) = self.items.iter_mut().find(|e| e.0 == contraband) {
            let removed = amount_kg.min(entry.1);
            entry.1 -= removed;
            if entry.1 < 0.01 {
                self.items.retain(|e| e.0 != contraband || e.1 >= 0.01);
            }
            removed
        } else {
            0.0
        }
    }

    /// Get the amount of a specific contraband type in kg.
    pub fn amount(&self, contraband: Contraband) -> f64 {
        self.items.iter().find(|e| e.0 == contraband).map_or(0.0, |e| e.1)
    }

    /// Total weight of all contraband in kg.
    pub fn total_weight(&self) -> f64 {
        self.items.iter().map(|e| e.1).sum()
    }

    /// Whether the inventory is empty.
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Confiscate all contraband. Returns the total value lost.
    pub fn confiscate_all(&mut self) -> f64 {
        let value: f64 = self.items.iter().map(|e| e.1 * e.0.base_price()).sum();
        self.items.clear();
        value
    }
}

/// A single entry in a black market's inventory.
#[derive(Clone, Debug)]
#[allow(missing_docs)]
pub struct BlackMarketEntry {
    pub contraband: Contraband,
    pub buy_price: f64,
    pub sell_price: f64,
    pub stock: f64,
}

/// Black market at a station, with buy/sell prices that vary.
#[derive(Clone, Debug)]
#[allow(missing_docs)]
pub struct BlackMarket {
    pub entries: Vec<BlackMarketEntry>,
}

impl BlackMarket {
    /// Generate a black market with randomized prices and stock.
    pub fn generate(rng: &mut Rng) -> Self {
        let entries = ALL_CONTRABAND
            .iter()
            .map(|&contraband| {
                let base = contraband.base_price();
                let buy_price = base * rng.gen_range(0.8, 1.5);
                let sell_price = base * rng.gen_range(0.5, 0.9);
                let stock = rng.gen_range(10.0, 100.0);
                BlackMarketEntry { contraband, buy_price, sell_price, stock }
            })
            .collect();
        Self { entries }
    }

    /// Get the buy price for a contraband type, if stocked.
    pub fn buy_price(&self, contraband: Contraband) -> Option<f64> {
        self.entries
            .iter()
            .find(|e| e.contraband == contraband && e.stock > 0.01)
            .map(|e| e.buy_price)
    }

    /// Get the sell price for a contraband type.
    pub fn sell_price(&self, contraband: Contraband) -> Option<f64> {
        self.entries.iter().find(|e| e.contraband == contraband).map(|e| e.sell_price)
    }
}

/// Base detection chance when docking at a non-black-market station.
const BASE_DETECTION_CHANCE: f64 = 0.30;

/// Check for contraband detection when docking at a non-black-market station.
/// Returns true if the player is detected.
pub fn check_detection(smuggler_hold_level: u32, rng: &mut Rng) -> bool {
    let reduction = smuggle_detection_reduction(smuggler_hold_level);
    let chance = (BASE_DETECTION_CHANCE - reduction).max(0.0);
    rng.gen_range(0.0, 1.0) < chance
}

/// Whether a settlement type has a black market.
pub const fn has_black_market(settlement: SettlementType) -> bool {
    matches!(settlement, SettlementType::TradeStation | SettlementType::Colony)
}

/// Reputation penalty applied when contraband is detected.
pub const DETECTION_REP_PENALTY: f64 = 15.0;

#[cfg(test)]
#[allow(clippy::float_cmp)]
mod tests {
    use super::*;

    #[test]
    fn test_contraband_names() {
        for &c in ALL_CONTRABAND {
            assert!(!c.name().is_empty());
        }
    }

    #[test]
    fn test_contraband_base_prices() {
        assert!((Contraband::Weapons.base_price() - 500.0).abs() < f64::EPSILON);
        assert!((Contraband::Stimulants.base_price() - 300.0).abs() < f64::EPSILON);
        assert!((Contraband::CounterfeitGoods.base_price() - 200.0).abs() < f64::EPSILON);
    }

    #[test]
    fn test_contraband_weights() {
        assert!((Contraband::Weapons.weight() - 5.0).abs() < f64::EPSILON);
        assert!((Contraband::Stimulants.weight() - 0.5).abs() < f64::EPSILON);
        assert!((Contraband::CounterfeitGoods.weight() - 1.0).abs() < f64::EPSILON);
    }

    #[test]
    fn test_all_contraband_count() {
        assert_eq!(ALL_CONTRABAND.len(), 3);
    }

    // --- ContrabandInventory tests ---

    #[test]
    fn test_inventory_new_empty() {
        let inv = ContrabandInventory::new();
        assert!(inv.is_empty());
        assert!((inv.total_weight()).abs() < f64::EPSILON);
    }

    #[test]
    fn test_inventory_default_empty() {
        let inv = ContrabandInventory::default();
        assert!(inv.is_empty());
    }

    #[test]
    fn test_inventory_add() {
        let mut inv = ContrabandInventory::new();
        inv.add(Contraband::Weapons, 10.0);
        assert!(!inv.is_empty());
        assert!((inv.amount(Contraband::Weapons) - 10.0).abs() < f64::EPSILON);
    }

    #[test]
    fn test_inventory_add_stacks() {
        let mut inv = ContrabandInventory::new();
        inv.add(Contraband::Weapons, 10.0);
        inv.add(Contraband::Weapons, 5.0);
        assert!((inv.amount(Contraband::Weapons) - 15.0).abs() < f64::EPSILON);
        assert_eq!(inv.items.len(), 1);
    }

    #[test]
    fn test_inventory_add_different_types() {
        let mut inv = ContrabandInventory::new();
        inv.add(Contraband::Weapons, 10.0);
        inv.add(Contraband::Stimulants, 5.0);
        assert_eq!(inv.items.len(), 2);
        assert!((inv.amount(Contraband::Weapons) - 10.0).abs() < f64::EPSILON);
        assert!((inv.amount(Contraband::Stimulants) - 5.0).abs() < f64::EPSILON);
    }

    #[test]
    fn test_inventory_amount_missing() {
        let inv = ContrabandInventory::new();
        assert!((inv.amount(Contraband::Weapons)).abs() < f64::EPSILON);
    }

    #[test]
    fn test_inventory_remove() {
        let mut inv = ContrabandInventory::new();
        inv.add(Contraband::Weapons, 10.0);
        let removed = inv.remove(Contraband::Weapons, 3.0);
        assert!((removed - 3.0).abs() < f64::EPSILON);
        assert!((inv.amount(Contraband::Weapons) - 7.0).abs() < f64::EPSILON);
    }

    #[test]
    fn test_inventory_remove_all() {
        let mut inv = ContrabandInventory::new();
        inv.add(Contraband::Weapons, 10.0);
        let removed = inv.remove(Contraband::Weapons, 10.0);
        assert!((removed - 10.0).abs() < f64::EPSILON);
        assert!(inv.is_empty());
    }

    #[test]
    fn test_inventory_remove_more_than_have() {
        let mut inv = ContrabandInventory::new();
        inv.add(Contraband::Weapons, 5.0);
        let removed = inv.remove(Contraband::Weapons, 20.0);
        assert!((removed - 5.0).abs() < f64::EPSILON);
        assert!(inv.is_empty());
    }

    #[test]
    fn test_inventory_remove_nonexistent() {
        let mut inv = ContrabandInventory::new();
        let removed = inv.remove(Contraband::Weapons, 10.0);
        assert!((removed).abs() < f64::EPSILON);
    }

    #[test]
    fn test_inventory_total_weight() {
        let mut inv = ContrabandInventory::new();
        inv.add(Contraband::Weapons, 10.0);
        inv.add(Contraband::Stimulants, 5.0);
        assert!((inv.total_weight() - 15.0).abs() < f64::EPSILON);
    }

    #[test]
    fn test_inventory_confiscate_all() {
        let mut inv = ContrabandInventory::new();
        inv.add(Contraband::Weapons, 10.0);
        inv.add(Contraband::Stimulants, 20.0);
        // Weapons: 10.0 * 500.0 = 5000.0, Stimulants: 20.0 * 300.0 = 6000.0
        let value = inv.confiscate_all();
        let expected = 10.0_f64.mul_add(500.0, 20.0 * 300.0);
        assert!((value - expected).abs() < f64::EPSILON);
        assert!(inv.is_empty());
    }

    #[test]
    fn test_inventory_confiscate_empty() {
        let mut inv = ContrabandInventory::new();
        let value = inv.confiscate_all();
        assert!((value).abs() < f64::EPSILON);
    }

    // --- BlackMarket tests ---

    #[test]
    fn test_black_market_generate() {
        let mut rng = Rng::new(42);
        let market = BlackMarket::generate(&mut rng);
        assert_eq!(market.entries.len(), ALL_CONTRABAND.len());
        for entry in &market.entries {
            assert!(entry.buy_price > 0.0);
            assert!(entry.sell_price > 0.0);
            assert!(entry.stock > 0.0);
        }
    }

    #[test]
    fn test_black_market_buy_price() {
        let mut rng = Rng::new(42);
        let market = BlackMarket::generate(&mut rng);
        for &c in ALL_CONTRABAND {
            let price = market.buy_price(c);
            assert!(price.is_some());
            assert!(price.unwrap() > 0.0);
        }
    }

    #[test]
    fn test_black_market_sell_price() {
        let mut rng = Rng::new(42);
        let market = BlackMarket::generate(&mut rng);
        for &c in ALL_CONTRABAND {
            let price = market.sell_price(c);
            assert!(price.is_some());
            assert!(price.unwrap() > 0.0);
        }
    }

    #[test]
    fn test_black_market_buy_price_no_stock() {
        let mut rng = Rng::new(42);
        let mut market = BlackMarket::generate(&mut rng);
        // Drain all stock of weapons
        for entry in &mut market.entries {
            if entry.contraband == Contraband::Weapons {
                entry.stock = 0.0;
            }
        }
        assert!(market.buy_price(Contraband::Weapons).is_none());
        // Other items should still be purchasable
        assert!(market.buy_price(Contraband::Stimulants).is_some());
    }

    // --- Detection tests ---

    #[test]
    fn test_check_detection_no_hold() {
        let mut detected: i32 = 0;
        let n: i32 = 10_000;
        for i in 0..n {
            let mut rng = Rng::new(i as u64);
            if check_detection(0, &mut rng) {
                detected += 1;
            }
        }
        let ratio = f64::from(detected) / f64::from(n);
        // Should be around 30% with no smuggler hold
        assert!(ratio > 0.25, "detection rate too low: {ratio}");
        assert!(ratio < 0.35, "detection rate too high: {ratio}");
    }

    #[test]
    fn test_check_detection_with_hold_l1() {
        // L1 reduces by 0.3 -> effective chance = 0.0, never detects
        for i in 0..1_000 {
            let mut rng = Rng::new(i);
            assert!(!check_detection(1, &mut rng));
        }
    }

    #[test]
    fn test_check_detection_with_hold_l2() {
        // L2 reduces by 0.6 -> effective chance clamped to 0.0, never detects
        for i in 0..1_000 {
            let mut rng = Rng::new(i);
            assert!(!check_detection(2, &mut rng));
        }
    }

    // --- has_black_market tests ---

    #[test]
    fn test_has_black_market_trade_station() {
        assert!(has_black_market(SettlementType::TradeStation));
    }

    #[test]
    fn test_has_black_market_colony() {
        assert!(has_black_market(SettlementType::Colony));
    }

    #[test]
    fn test_no_black_market_other_types() {
        assert!(!has_black_market(SettlementType::MiningOutpost));
        assert!(!has_black_market(SettlementType::IceHarvester));
        assert!(!has_black_market(SettlementType::AgriDome));
        assert!(!has_black_market(SettlementType::Refinery));
        assert!(!has_black_market(SettlementType::TechHub));
        assert!(!has_black_market(SettlementType::Factory));
        assert!(!has_black_market(SettlementType::BioLab));
        assert!(!has_black_market(SettlementType::ResearchStation));
    }

    #[test]
    fn test_detection_rep_penalty_value() {
        assert!((DETECTION_REP_PENALTY - 15.0).abs() < f64::EPSILON);
    }
}
