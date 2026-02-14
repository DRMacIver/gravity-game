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
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_settlement_names() {
        for &s in ALL_SETTLEMENTS {
            assert!(!s.name().is_empty());
        }
    }

    #[test]
    fn test_all_settlements_count() {
        assert_eq!(ALL_SETTLEMENTS.len(), 10);
    }
}
