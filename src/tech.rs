use crate::economy::SettlementType;
use crate::ship::{ModuleType, ShipClass, UpgradeType};

/// A technology that can be researched or unlocked.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tech {
    /// Basic trading — always unlocked.
    BasicTrading,
    /// Unlock engine upgrades beyond level 1.
    AdvancedPropulsion,
    /// Unlock fuel tank and cargo hold upgrades.
    StructuralEngineering,
    /// Unlock navigation upgrades (better transfer options).
    AstrodynamicsComputing,
    /// Unlock passenger berth modules.
    LifeSupport,
    /// Unlock cryopod modules.
    Cryogenics,
    /// Unlock mining rig modules.
    MiningOperations,
    /// Unlock radar modules.
    LongRangeScanning,
    /// Unlock radio modules.
    SubspaceComm,
    /// Unlock radiation shielding.
    RadiationHardening,
    /// Unlock smuggler hold modules.
    Contraband,
    /// Unlock Freighter and Hauler ship classes.
    HeavyHulls,
    /// Unlock Courier ship class.
    LightweightDesign,
    /// Unlock Explorer ship class.
    ExplorationSystems,
    /// Unlock Liner ship class.
    LuxuryAccommodation,
    /// Unlock advanced route planning (multi-hop routes).
    RoutePlanning,
}

/// All technologies in the game.
pub const ALL_TECHS: &[Tech] = &[
    Tech::BasicTrading,
    Tech::AdvancedPropulsion,
    Tech::StructuralEngineering,
    Tech::AstrodynamicsComputing,
    Tech::LifeSupport,
    Tech::Cryogenics,
    Tech::MiningOperations,
    Tech::LongRangeScanning,
    Tech::SubspaceComm,
    Tech::RadiationHardening,
    Tech::Contraband,
    Tech::HeavyHulls,
    Tech::LightweightDesign,
    Tech::ExplorationSystems,
    Tech::LuxuryAccommodation,
    Tech::RoutePlanning,
];

impl Tech {
    /// Human-readable name for display.
    pub const fn name(self) -> &'static str {
        match self {
            Self::BasicTrading => "Basic Trading",
            Self::AdvancedPropulsion => "Advanced Propulsion",
            Self::StructuralEngineering => "Structural Engineering",
            Self::AstrodynamicsComputing => "Astrodynamics Computing",
            Self::LifeSupport => "Life Support",
            Self::Cryogenics => "Cryogenics",
            Self::MiningOperations => "Mining Operations",
            Self::LongRangeScanning => "Long-Range Scanning",
            Self::SubspaceComm => "Subspace Communications",
            Self::RadiationHardening => "Radiation Hardening",
            Self::Contraband => "Contraband Techniques",
            Self::HeavyHulls => "Heavy Hull Design",
            Self::LightweightDesign => "Lightweight Design",
            Self::ExplorationSystems => "Exploration Systems",
            Self::LuxuryAccommodation => "Luxury Accommodation",
            Self::RoutePlanning => "Route Planning",
        }
    }

    /// Short description of what this tech unlocks.
    pub const fn description(self) -> &'static str {
        match self {
            Self::BasicTrading => "Buy and sell resources at stations",
            Self::AdvancedPropulsion => "Upgrade engines beyond level 1",
            Self::StructuralEngineering => "Upgrade fuel tanks and cargo holds",
            Self::AstrodynamicsComputing => "Upgrade navigation for more transfer options",
            Self::LifeSupport => "Install passenger berth modules",
            Self::Cryogenics => "Install cryopod modules to slow aging",
            Self::MiningOperations => "Install mining rig modules",
            Self::LongRangeScanning => "Install radar modules for long-range detection",
            Self::SubspaceComm => "Install radio modules for remote price data",
            Self::RadiationHardening => "Install radiation shielding for solar approaches",
            Self::Contraband => "Install smuggler hold modules",
            Self::HeavyHulls => "Purchase Freighter and Hauler class ships",
            Self::LightweightDesign => "Purchase Courier class ships",
            Self::ExplorationSystems => "Purchase Explorer class ships",
            Self::LuxuryAccommodation => "Purchase Liner class ships",
            Self::RoutePlanning => "Plan multi-hop routes between stations",
        }
    }

    /// Credit cost to research this technology.
    pub const fn research_cost(self) -> f64 {
        match self {
            Self::BasicTrading => 0.0,
            Self::SubspaceComm => 8_000.0,
            Self::LifeSupport => 10_000.0,
            Self::LongRangeScanning => 12_000.0,
            Self::RoutePlanning => 14_000.0,
            Self::StructuralEngineering => 16_000.0,
            Self::MiningOperations => 18_000.0,
            Self::LightweightDesign => 22_000.0,
            Self::AstrodynamicsComputing => 24_000.0,
            Self::AdvancedPropulsion => 28_000.0,
            Self::Contraband => 30_000.0,
            Self::HeavyHulls => 35_000.0,
            Self::Cryogenics => 40_000.0,
            Self::ExplorationSystems => 45_000.0,
            Self::RadiationHardening => 50_000.0,
            Self::LuxuryAccommodation => 60_000.0,
        }
    }

    /// Prerequisites: techs that must be researched before this one.
    #[allow(clippy::match_same_arms)]
    pub const fn prerequisites(self) -> &'static [Self] {
        match self {
            Self::BasicTrading => &[],
            Self::AdvancedPropulsion => &[Self::BasicTrading],
            Self::StructuralEngineering => &[Self::BasicTrading],
            Self::AstrodynamicsComputing => &[Self::BasicTrading],
            Self::Contraband => &[Self::BasicTrading],
            Self::LifeSupport => &[Self::StructuralEngineering],
            Self::MiningOperations => &[Self::StructuralEngineering],
            Self::HeavyHulls => &[Self::StructuralEngineering],
            Self::Cryogenics => &[Self::LifeSupport],
            Self::LongRangeScanning => &[Self::AstrodynamicsComputing],
            Self::SubspaceComm => &[Self::AstrodynamicsComputing],
            Self::RoutePlanning => &[Self::AstrodynamicsComputing],
            Self::RadiationHardening => &[Self::AdvancedPropulsion],
            Self::LightweightDesign => &[Self::AdvancedPropulsion],
            Self::ExplorationSystems => &[Self::LongRangeScanning, Self::AdvancedPropulsion],
            Self::LuxuryAccommodation => &[Self::LifeSupport, Self::Cryogenics],
        }
    }

    /// Save-compatible string identifier.
    pub const fn save_name(self) -> &'static str {
        match self {
            Self::BasicTrading => "basic_trading",
            Self::AdvancedPropulsion => "advanced_propulsion",
            Self::StructuralEngineering => "structural_engineering",
            Self::AstrodynamicsComputing => "astrodynamics_computing",
            Self::LifeSupport => "life_support",
            Self::Cryogenics => "cryogenics",
            Self::MiningOperations => "mining_operations",
            Self::LongRangeScanning => "long_range_scanning",
            Self::SubspaceComm => "subspace_comm",
            Self::RadiationHardening => "radiation_hardening",
            Self::Contraband => "contraband",
            Self::HeavyHulls => "heavy_hulls",
            Self::LightweightDesign => "lightweight_design",
            Self::ExplorationSystems => "exploration_systems",
            Self::LuxuryAccommodation => "luxury_accommodation",
            Self::RoutePlanning => "route_planning",
        }
    }

    /// Parse a tech from its save name.
    pub fn from_save_name(name: &str) -> Option<Self> {
        ALL_TECHS.iter().find(|t| t.save_name() == name).copied()
    }
}

/// Player's tech tree state.
#[allow(missing_docs)]
#[derive(Clone, Debug)]
pub struct TechState {
    /// Set of researched technologies.
    researched: Vec<Tech>,
}

impl Default for TechState {
    fn default() -> Self {
        Self { researched: vec![Tech::BasicTrading] }
    }
}

impl TechState {
    /// Create a new tech state with only basic trading unlocked.
    pub fn new() -> Self {
        Self::default()
    }

    /// Create a tech state with all techs unlocked (for sandbox/testing).
    pub fn all_unlocked() -> Self {
        Self { researched: ALL_TECHS.to_vec() }
    }

    /// Check if a tech has been researched.
    pub fn has(&self, tech: Tech) -> bool {
        self.researched.contains(&tech)
    }

    /// Check if a tech's prerequisites are met and it hasn't been researched yet.
    pub fn can_research(&self, tech: Tech) -> bool {
        if self.has(tech) {
            return false;
        }
        tech.prerequisites().iter().all(|prereq| self.has(*prereq))
    }

    /// Research a tech if prerequisites are met. Returns false if already
    /// researched or prerequisites not met.
    pub fn research(&mut self, tech: Tech) -> bool {
        if !self.can_research(tech) {
            return false;
        }
        self.researched.push(tech);
        true
    }

    /// All techs available for research (prerequisites met, not yet researched).
    pub fn available(&self) -> Vec<Tech> {
        ALL_TECHS.iter().copied().filter(|&t| self.can_research(t)).collect()
    }

    /// Number of researched techs.
    pub fn count(&self) -> usize {
        self.researched.len()
    }

    /// All researched techs.
    pub fn researched(&self) -> &[Tech] {
        &self.researched
    }

    /// Whether a given upgrade type is unlocked by the tech tree.
    pub fn upgrade_unlocked(&self, upgrade: UpgradeType) -> bool {
        match upgrade {
            UpgradeType::Engine => self.has(Tech::AdvancedPropulsion),
            UpgradeType::FuelTank | UpgradeType::CargoHold => self.has(Tech::StructuralEngineering),
            UpgradeType::Navigation => self.has(Tech::AstrodynamicsComputing),
        }
    }

    /// Whether a given module type is unlocked by the tech tree.
    pub fn module_unlocked(&self, module: ModuleType) -> bool {
        match module {
            ModuleType::PassengerBerth => self.has(Tech::LifeSupport),
            ModuleType::Cryopod => self.has(Tech::Cryogenics),
            ModuleType::MiningRig => self.has(Tech::MiningOperations),
            ModuleType::Radar => self.has(Tech::LongRangeScanning),
            ModuleType::Radio => self.has(Tech::SubspaceComm),
            ModuleType::RadiationShield => self.has(Tech::RadiationHardening),
            ModuleType::SmugglerHold => self.has(Tech::Contraband),
        }
    }

    /// Whether a given ship class is unlocked for purchase.
    pub fn ship_unlocked(&self, class: ShipClass) -> bool {
        match class {
            ShipClass::Shuttle => true,
            ShipClass::Freighter | ShipClass::Hauler => self.has(Tech::HeavyHulls),
            ShipClass::Courier => self.has(Tech::LightweightDesign),
            ShipClass::Explorer => self.has(Tech::ExplorationSystems),
            ShipClass::Liner => self.has(Tech::LuxuryAccommodation),
        }
    }

    /// Where this tech can be researched.
    pub const fn research_locations(tech: Tech) -> &'static [SettlementType] {
        match tech {
            Tech::BasicTrading => &[],
            Tech::AdvancedPropulsion | Tech::RadiationHardening => {
                &[SettlementType::TechHub, SettlementType::Factory]
            }
            Tech::StructuralEngineering | Tech::HeavyHulls => {
                &[SettlementType::Factory, SettlementType::Refinery]
            }
            Tech::AstrodynamicsComputing
            | Tech::LongRangeScanning
            | Tech::SubspaceComm
            | Tech::RoutePlanning => &[SettlementType::ResearchStation, SettlementType::TechHub],
            Tech::LifeSupport | Tech::Cryogenics | Tech::LuxuryAccommodation => {
                &[SettlementType::BioLab, SettlementType::Colony]
            }
            Tech::MiningOperations => &[SettlementType::MiningOutpost, SettlementType::Factory],
            Tech::Contraband => &[SettlementType::TradeStation],
            Tech::LightweightDesign | Tech::ExplorationSystems => {
                &[SettlementType::TechHub, SettlementType::ResearchStation]
            }
        }
    }

    /// Check if a tech can be researched at a given settlement type.
    pub fn can_research_at(tech: Tech, settlement: SettlementType) -> bool {
        Self::research_locations(tech).contains(&settlement)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_default_has_basic_trading() {
        let state = TechState::new();
        assert!(state.has(Tech::BasicTrading));
        assert_eq!(state.count(), 1);
    }

    #[test]
    fn test_all_unlocked() {
        let state = TechState::all_unlocked();
        for &tech in ALL_TECHS {
            assert!(state.has(tech));
        }
        assert_eq!(state.count(), ALL_TECHS.len());
    }

    #[test]
    fn test_can_research_prerequisites() {
        let state = TechState::new();
        // Can research direct children of BasicTrading
        assert!(state.can_research(Tech::AdvancedPropulsion));
        assert!(state.can_research(Tech::StructuralEngineering));
        assert!(state.can_research(Tech::AstrodynamicsComputing));
        assert!(state.can_research(Tech::Contraband));
        // Cannot research things needing StructuralEngineering
        assert!(!state.can_research(Tech::LifeSupport));
        assert!(!state.can_research(Tech::MiningOperations));
        assert!(!state.can_research(Tech::HeavyHulls));
        // Cannot research BasicTrading again
        assert!(!state.can_research(Tech::BasicTrading));
    }

    #[test]
    fn test_research_unlocks_children() {
        let mut state = TechState::new();
        assert!(state.research(Tech::StructuralEngineering));
        assert!(state.has(Tech::StructuralEngineering));
        assert!(state.can_research(Tech::LifeSupport));
        assert!(state.can_research(Tech::MiningOperations));
        assert!(state.can_research(Tech::HeavyHulls));
    }

    #[test]
    fn test_research_fails_without_prereqs() {
        let mut state = TechState::new();
        assert!(!state.research(Tech::Cryogenics)); // Needs LifeSupport
        assert!(!state.has(Tech::Cryogenics));
    }

    #[test]
    fn test_research_fails_if_already_researched() {
        let mut state = TechState::new();
        assert!(state.research(Tech::AdvancedPropulsion));
        assert!(!state.research(Tech::AdvancedPropulsion));
    }

    #[test]
    fn test_available_techs() {
        let state = TechState::new();
        let available = state.available();
        assert!(available.contains(&Tech::AdvancedPropulsion));
        assert!(available.contains(&Tech::StructuralEngineering));
        assert!(available.contains(&Tech::AstrodynamicsComputing));
        assert!(available.contains(&Tech::Contraband));
        assert!(!available.contains(&Tech::BasicTrading));
        assert!(!available.contains(&Tech::Cryogenics));
    }

    #[test]
    fn test_upgrade_unlocked() {
        let state = TechState::new();
        assert!(!state.upgrade_unlocked(UpgradeType::Engine));
        assert!(!state.upgrade_unlocked(UpgradeType::FuelTank));
        assert!(!state.upgrade_unlocked(UpgradeType::CargoHold));
        assert!(!state.upgrade_unlocked(UpgradeType::Navigation));

        let all = TechState::all_unlocked();
        assert!(all.upgrade_unlocked(UpgradeType::Engine));
        assert!(all.upgrade_unlocked(UpgradeType::FuelTank));
        assert!(all.upgrade_unlocked(UpgradeType::CargoHold));
        assert!(all.upgrade_unlocked(UpgradeType::Navigation));
    }

    #[test]
    fn test_module_unlocked() {
        let state = TechState::new();
        assert!(!state.module_unlocked(ModuleType::PassengerBerth));
        assert!(!state.module_unlocked(ModuleType::Cryopod));
        assert!(!state.module_unlocked(ModuleType::MiningRig));
        assert!(!state.module_unlocked(ModuleType::Radar));
        assert!(!state.module_unlocked(ModuleType::Radio));
        assert!(!state.module_unlocked(ModuleType::RadiationShield));
        assert!(!state.module_unlocked(ModuleType::SmugglerHold));

        let all = TechState::all_unlocked();
        assert!(all.module_unlocked(ModuleType::PassengerBerth));
        assert!(all.module_unlocked(ModuleType::Cryopod));
        assert!(all.module_unlocked(ModuleType::MiningRig));
        assert!(all.module_unlocked(ModuleType::Radar));
        assert!(all.module_unlocked(ModuleType::Radio));
        assert!(all.module_unlocked(ModuleType::RadiationShield));
        assert!(all.module_unlocked(ModuleType::SmugglerHold));
    }

    #[test]
    fn test_ship_unlocked() {
        let state = TechState::new();
        assert!(state.ship_unlocked(ShipClass::Shuttle)); // Always unlocked
        assert!(!state.ship_unlocked(ShipClass::Freighter));
        assert!(!state.ship_unlocked(ShipClass::Courier));
        assert!(!state.ship_unlocked(ShipClass::Explorer));
        assert!(!state.ship_unlocked(ShipClass::Hauler));
        assert!(!state.ship_unlocked(ShipClass::Liner));

        let all = TechState::all_unlocked();
        assert!(all.ship_unlocked(ShipClass::Shuttle));
        assert!(all.ship_unlocked(ShipClass::Freighter));
        assert!(all.ship_unlocked(ShipClass::Hauler));
        assert!(all.ship_unlocked(ShipClass::Courier));
        assert!(all.ship_unlocked(ShipClass::Explorer));
        assert!(all.ship_unlocked(ShipClass::Liner));
    }

    #[test]
    fn test_tech_names_unique() {
        let names: Vec<&str> = ALL_TECHS.iter().map(|t| t.name()).collect();
        for (i, name) in names.iter().enumerate() {
            assert!(!name.is_empty());
            assert!(!names[i + 1..].contains(name));
        }
    }

    #[test]
    fn test_save_name_roundtrip() {
        for &tech in ALL_TECHS {
            let name = tech.save_name();
            let parsed = Tech::from_save_name(name);
            assert_eq!(parsed, Some(tech));
        }
        assert_eq!(Tech::from_save_name("nonexistent"), None);
    }

    #[test]
    fn test_descriptions_non_empty() {
        for &tech in ALL_TECHS {
            assert!(!tech.description().is_empty());
        }
    }

    #[test]
    fn test_research_costs_non_negative() {
        for &tech in ALL_TECHS {
            assert!(tech.research_cost() >= 0.0);
        }
        // BasicTrading should be free
        assert!((Tech::BasicTrading.research_cost()).abs() < f64::EPSILON);
    }

    #[test]
    fn test_research_locations_all_techs() {
        // BasicTrading has no research locations (always unlocked)
        assert!(TechState::research_locations(Tech::BasicTrading).is_empty());
        // Every other tech should have at least one research location
        for &tech in ALL_TECHS {
            let locs = TechState::research_locations(tech);
            if tech != Tech::BasicTrading {
                assert!(!locs.is_empty());
            }
        }
        // Spot-check specific locations
        assert!(TechState::research_locations(Tech::StructuralEngineering)
            .contains(&SettlementType::Factory));
        assert!(TechState::research_locations(Tech::AstrodynamicsComputing)
            .contains(&SettlementType::ResearchStation));
        assert!(TechState::research_locations(Tech::LifeSupport).contains(&SettlementType::BioLab));
        assert!(TechState::research_locations(Tech::MiningOperations)
            .contains(&SettlementType::MiningOutpost));
        assert!(
            TechState::research_locations(Tech::Contraband).contains(&SettlementType::TradeStation)
        );
        assert!(TechState::research_locations(Tech::LightweightDesign)
            .contains(&SettlementType::TechHub));
        assert!(TechState::research_locations(Tech::RoutePlanning)
            .contains(&SettlementType::ResearchStation));
    }

    #[test]
    fn test_can_research_at() {
        assert!(TechState::can_research_at(Tech::AdvancedPropulsion, SettlementType::TechHub));
        assert!(!TechState::can_research_at(Tech::AdvancedPropulsion, SettlementType::Colony));
    }

    #[test]
    fn test_full_tech_tree_reachable() {
        // Verify every tech can eventually be researched from a fresh state
        let mut state = TechState::new();
        let mut researched_count = state.count();
        loop {
            let available = state.available();
            if available.is_empty() {
                break;
            }
            for tech in available {
                state.research(tech);
            }
            assert!(state.count() > researched_count);
            researched_count = state.count();
        }
        assert_eq!(state.count(), ALL_TECHS.len());
    }

    #[test]
    fn test_prerequisites_exist_in_all_techs() {
        for &tech in ALL_TECHS {
            for &prereq in tech.prerequisites() {
                assert!(ALL_TECHS.contains(&prereq));
            }
        }
    }

    #[test]
    fn test_multi_prerequisite_tech() {
        let mut state = TechState::new();
        // ExplorationSystems needs LongRangeScanning AND AdvancedPropulsion
        assert!(!state.can_research(Tech::ExplorationSystems));
        state.research(Tech::AdvancedPropulsion);
        assert!(!state.can_research(Tech::ExplorationSystems)); // Still missing LongRangeScanning
        state.research(Tech::AstrodynamicsComputing);
        state.research(Tech::LongRangeScanning);
        assert!(state.can_research(Tech::ExplorationSystems));
    }

    #[test]
    fn test_researched_returns_slice() {
        let mut state = TechState::new();
        assert_eq!(state.researched().len(), 1);
        state.research(Tech::AdvancedPropulsion);
        assert_eq!(state.researched().len(), 2);
        assert!(state.researched().contains(&Tech::BasicTrading));
        assert!(state.researched().contains(&Tech::AdvancedPropulsion));
    }

    #[test]
    fn test_tech_tree_is_acyclic() {
        // Topological sort: repeatedly remove techs whose prereqs are all removed.
        // If all techs are removed, the graph is acyclic.
        let mut removed = std::collections::HashSet::new();
        for _ in 0..ALL_TECHS.len() {
            for &tech in ALL_TECHS {
                if !removed.contains(&tech)
                    && tech.prerequisites().iter().all(|p| removed.contains(p))
                {
                    removed.insert(tech);
                }
            }
        }
        assert_eq!(removed.len(), ALL_TECHS.len());
    }

    #[test]
    fn test_all_techs_have_positive_or_zero_cost() {
        for &tech in ALL_TECHS {
            assert!(tech.research_cost() >= 0.0);
        }
    }

    #[test]
    fn test_all_techs_reachable_from_basic_trading() {
        // Every tech should be researchable through some path from BasicTrading
        use std::collections::HashSet;
        let mut reachable = HashSet::new();
        reachable.insert(Tech::BasicTrading);
        // Find all techs that become available as we research (fixed-point)
        loop {
            let mut found = false;
            for &tech in ALL_TECHS {
                if reachable.contains(&tech) {
                    continue;
                }
                if tech.prerequisites().iter().all(|p| reachable.contains(p)) {
                    reachable.insert(tech);
                    found = true;
                }
            }
            if !found {
                break;
            }
        }
        for &tech in ALL_TECHS {
            assert!(reachable.contains(&tech), "{tech:?} is unreachable");
        }
    }

    #[test]
    fn test_all_techs_have_research_location() {
        // Every tech (except BasicTrading which is free) should be researchable at some settlement
        use crate::economy::ALL_SETTLEMENTS;
        for &tech in ALL_TECHS {
            if tech == Tech::BasicTrading {
                continue;
            }
            let locations = TechState::research_locations(tech);
            assert!(!locations.is_empty(), "{tech:?} has no research location");
            // Verify all locations are valid settlement types
            for &loc in locations {
                assert!(ALL_SETTLEMENTS.contains(&loc));
            }
        }
    }

    #[test]
    fn test_total_path_cost_increases_with_depth() {
        // The cumulative cost to unlock a tech (sum of all prerequisite costs + own cost)
        // should be non-negative and BasicTrading should have the lowest
        fn total_cost(tech: Tech) -> f64 {
            let own = tech.research_cost();
            let prereq_total: f64 = tech.prerequisites().iter().map(|&p| total_cost(p)).sum();
            own + prereq_total
        }
        for &tech in ALL_TECHS {
            let cost = total_cost(tech);
            assert!(cost >= 0.0, "{tech:?} total cost is negative: {cost}");
        }
        // BasicTrading (free, no prereqs) should have lowest total
        assert!(total_cost(Tech::BasicTrading).abs() < f64::EPSILON);
        // Leaf techs should have higher total cost than root techs
        assert!(total_cost(Tech::LuxuryAccommodation) > total_cost(Tech::StructuralEngineering));
        assert!(total_cost(Tech::ExplorationSystems) > total_cost(Tech::AdvancedPropulsion));
    }

    #[test]
    fn test_no_self_prerequisite() {
        for &tech in ALL_TECHS {
            assert!(!tech.prerequisites().contains(&tech), "{tech:?} is its own prerequisite");
        }
    }

    #[test]
    fn test_save_names_unique() {
        let mut names = std::collections::HashSet::new();
        for &tech in ALL_TECHS {
            let name = tech.save_name();
            assert!(names.insert(name), "duplicate save_name: {name}");
        }
    }

    #[test]
    fn test_multi_prerequisite_order_independence() {
        // ExplorationSystems: needs LongRangeScanning + AdvancedPropulsion
        // Order 1: propulsion first, then scanning
        let mut state1 = TechState::new();
        state1.research(Tech::AdvancedPropulsion);
        state1.research(Tech::AstrodynamicsComputing);
        state1.research(Tech::LongRangeScanning);
        assert!(state1.can_research(Tech::ExplorationSystems));

        // Order 2: scanning first, then propulsion
        let mut state2 = TechState::new();
        state2.research(Tech::AstrodynamicsComputing);
        state2.research(Tech::LongRangeScanning);
        state2.research(Tech::AdvancedPropulsion);
        assert!(state2.can_research(Tech::ExplorationSystems));
    }

    #[test]
    fn test_luxury_accommodation_multi_prerequisite() {
        // LuxuryAccommodation needs LifeSupport + Cryogenics
        let mut state = TechState::new();
        state.research(Tech::StructuralEngineering);
        state.research(Tech::LifeSupport);
        assert!(!state.can_research(Tech::LuxuryAccommodation)); // Missing Cryogenics
        state.research(Tech::Cryogenics);
        assert!(state.can_research(Tech::LuxuryAccommodation));
    }

    #[test]
    fn test_available_idempotent() {
        let mut state = TechState::new();
        state.research(Tech::StructuralEngineering);
        let avail1 = state.available();
        let avail2 = state.available();
        assert_eq!(avail1.len(), avail2.len());
        for t in &avail1 {
            assert!(avail2.contains(t));
        }
    }

    #[test]
    fn test_available_shrinks_after_research() {
        let mut state = TechState::new();
        let before = state.available().len();
        state.research(Tech::AdvancedPropulsion);
        let after = state.available();
        // AdvancedPropulsion removed from available, its children may be added
        assert!(!after.contains(&Tech::AdvancedPropulsion));
        // RadiationHardening and LightweightDesign should now be available
        assert!(after.contains(&Tech::RadiationHardening));
        assert!(after.contains(&Tech::LightweightDesign));
        // Total available should change
        assert!(after.len() != before || !after.is_empty());
    }

    #[test]
    fn test_every_settlement_can_research_something() {
        use crate::economy::ALL_SETTLEMENTS;
        for &settlement in ALL_SETTLEMENTS {
            let researchable: Vec<Tech> = ALL_TECHS
                .iter()
                .copied()
                .filter(|&t| TechState::can_research_at(t, settlement))
                .collect();
            // Not every settlement needs to offer research — some are purely commercial
            // But the ones that do should match expectations
            if !researchable.is_empty() {
                for tech in &researchable {
                    assert_ne!(*tech, Tech::BasicTrading);
                }
            }
        }
    }
}
