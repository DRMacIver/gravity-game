use crate::economy::SettlementType;

/// The four major factions in the solar system.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[allow(missing_docs)]
pub enum Faction {
    MinersGuild,
    IndustrialUnion,
    TechConsortium,
    MerchantAlliance,
}

pub const ALL_FACTIONS: &[Faction] = &[
    Faction::MinersGuild,
    Faction::IndustrialUnion,
    Faction::TechConsortium,
    Faction::MerchantAlliance,
];

#[allow(missing_docs)]
impl Faction {
    pub const fn name(self) -> &'static str {
        match self {
            Self::MinersGuild => "Miners' Guild",
            Self::IndustrialUnion => "Industrial Union",
            Self::TechConsortium => "Tech Consortium",
            Self::MerchantAlliance => "Merchant Alliance",
        }
    }

    /// Which faction a settlement belongs to.
    pub const fn from_settlement(s: SettlementType) -> Self {
        match s {
            SettlementType::MiningOutpost | SettlementType::IceHarvester => Self::MinersGuild,
            SettlementType::Refinery | SettlementType::Factory | SettlementType::AgriDome => {
                Self::IndustrialUnion
            }
            SettlementType::TechHub | SettlementType::ResearchStation | SettlementType::BioLab => {
                Self::TechConsortium
            }
            SettlementType::TradeStation | SettlementType::Colony => Self::MerchantAlliance,
        }
    }
}

/// Tracks reputation with each faction. Range: -100.0 to 100.0.
/// Starts at 0 (neutral). Positive = friendly, negative = hostile.
#[derive(Clone, Debug)]
pub struct FactionReputation {
    scores: [f64; 4],
}

impl Default for FactionReputation {
    fn default() -> Self {
        Self::new()
    }
}

#[allow(missing_docs)]
impl FactionReputation {
    pub const fn new() -> Self {
        Self { scores: [0.0; 4] }
    }

    const fn idx(f: Faction) -> usize {
        match f {
            Faction::MinersGuild => 0,
            Faction::IndustrialUnion => 1,
            Faction::TechConsortium => 2,
            Faction::MerchantAlliance => 3,
        }
    }

    /// Get reputation score for a faction (-100 to 100).
    pub const fn get(&self, faction: Faction) -> f64 {
        self.scores[Self::idx(faction)]
    }

    /// Modify reputation with a faction by `delta`. Clamped to [-100, 100].
    pub fn modify(&mut self, faction: Faction, delta: f64) {
        let idx = Self::idx(faction);
        self.scores[idx] = (self.scores[idx] + delta).clamp(-100.0, 100.0);
    }

    /// Set reputation to a specific value (for loading saves).
    pub fn set(&mut self, faction: Faction, value: f64) {
        self.scores[Self::idx(faction)] = value.clamp(-100.0, 100.0);
    }

    /// Price multiplier based on reputation. Friendly = discount, hostile = surcharge.
    /// At rep 100: 0.90 (10% discount). At rep -100: 1.15 (15% surcharge). At 0: 1.0.
    pub fn price_multiplier(&self, faction: Faction) -> f64 {
        let rep = self.get(faction);
        if rep >= 0.0 {
            rep.mul_add(-0.001, 1.0) // 0 to -10% at rep 100
        } else {
            rep.mul_add(-0.0015, 1.0) // 0 to +15% at rep -100
        }
    }

    /// Reputation tier label for display.
    pub fn tier(rep: f64) -> &'static str {
        if rep >= 75.0 {
            "Allied"
        } else if rep >= 40.0 {
            "Friendly"
        } else if rep >= 10.0 {
            "Warm"
        } else if rep > -10.0 {
            "Neutral"
        } else if rep > -40.0 {
            "Cool"
        } else if rep > -75.0 {
            "Hostile"
        } else {
            "Enemy"
        }
    }

    /// Reputation gained from completing a trade at a faction's settlement.
    pub const fn trade_rep_gain() -> f64 {
        2.0
    }

    /// Reputation gained from completing a mission for a faction.
    pub const fn mission_rep_gain() -> f64 {
        5.0
    }

    /// Apply passive reputation decay toward neutral. Call periodically.
    pub fn decay(&mut self, dt_days: f64) {
        let decay_rate = 0.01 * dt_days; // ~1 point per 100 days
        for score in &mut self.scores {
            if *score > 0.0 {
                *score = (*score - decay_rate).max(0.0);
            } else if *score < 0.0 {
                *score = (*score + decay_rate).min(0.0);
            }
        }
    }

    /// All scores as slice (for serialization).
    pub const fn scores(&self) -> &[f64; 4] {
        &self.scores
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_faction_names() {
        for &f in ALL_FACTIONS {
            assert!(!f.name().is_empty());
        }
    }

    #[test]
    fn test_all_settlements_mapped() {
        use crate::economy::ALL_SETTLEMENTS;
        for &s in ALL_SETTLEMENTS {
            let _ = Faction::from_settlement(s);
        }
    }

    #[test]
    fn test_reputation_default_zero() {
        let rep = FactionReputation::default();
        for &f in ALL_FACTIONS {
            assert!((rep.get(f)).abs() < f64::EPSILON);
        }
    }

    #[test]
    fn test_reputation_modify() {
        let mut rep = FactionReputation::new();
        rep.modify(Faction::MinersGuild, 25.0);
        assert!((rep.get(Faction::MinersGuild) - 25.0).abs() < f64::EPSILON);
        assert!((rep.get(Faction::IndustrialUnion)).abs() < f64::EPSILON);
    }

    #[test]
    fn test_reputation_clamp() {
        let mut rep = FactionReputation::new();
        rep.modify(Faction::MinersGuild, 200.0);
        assert!((rep.get(Faction::MinersGuild) - 100.0).abs() < f64::EPSILON);
        rep.modify(Faction::MinersGuild, -500.0);
        assert!((rep.get(Faction::MinersGuild) - (-100.0)).abs() < f64::EPSILON);
    }

    #[test]
    fn test_price_multiplier_neutral() {
        let rep = FactionReputation::new();
        assert!((rep.price_multiplier(Faction::MinersGuild) - 1.0).abs() < f64::EPSILON);
    }

    #[test]
    fn test_price_multiplier_friendly() {
        let mut rep = FactionReputation::new();
        rep.modify(Faction::MinersGuild, 100.0);
        let mult = rep.price_multiplier(Faction::MinersGuild);
        assert!((mult - 0.9).abs() < 0.001);
    }

    #[test]
    fn test_price_multiplier_hostile() {
        let mut rep = FactionReputation::new();
        rep.modify(Faction::MinersGuild, -100.0);
        let mult = rep.price_multiplier(Faction::MinersGuild);
        assert!((mult - 1.15).abs() < 0.001);
    }

    #[test]
    fn test_tier_labels() {
        assert_eq!(FactionReputation::tier(80.0), "Allied");
        assert_eq!(FactionReputation::tier(50.0), "Friendly");
        assert_eq!(FactionReputation::tier(20.0), "Warm");
        assert_eq!(FactionReputation::tier(0.0), "Neutral");
        assert_eq!(FactionReputation::tier(-20.0), "Cool");
        assert_eq!(FactionReputation::tier(-50.0), "Hostile");
        assert_eq!(FactionReputation::tier(-80.0), "Enemy");
    }

    #[test]
    fn test_decay_positive() {
        let mut rep = FactionReputation::new();
        rep.modify(Faction::MinersGuild, 50.0);
        rep.decay(100.0); // 100 days = 1 point decay
        assert!(rep.get(Faction::MinersGuild) < 50.0);
        assert!(rep.get(Faction::MinersGuild) > 48.0);
    }

    #[test]
    fn test_decay_negative() {
        let mut rep = FactionReputation::new();
        rep.modify(Faction::MinersGuild, -50.0);
        rep.decay(100.0);
        assert!(rep.get(Faction::MinersGuild) > -50.0);
        assert!(rep.get(Faction::MinersGuild) < -48.0);
    }

    #[test]
    fn test_decay_doesnt_overshoot_zero() {
        let mut rep = FactionReputation::new();
        rep.modify(Faction::MinersGuild, 0.5);
        rep.decay(10000.0); // massive decay
        assert!((rep.get(Faction::MinersGuild)).abs() < f64::EPSILON);
    }

    #[test]
    fn test_set_reputation() {
        let mut rep = FactionReputation::new();
        rep.set(Faction::TechConsortium, 42.0);
        assert!((rep.get(Faction::TechConsortium) - 42.0).abs() < f64::EPSILON);
    }

    #[test]
    fn test_set_reputation_clamps() {
        let mut rep = FactionReputation::new();
        rep.set(Faction::TechConsortium, 999.0);
        assert!((rep.get(Faction::TechConsortium) - 100.0).abs() < f64::EPSILON);
    }

    #[test]
    fn test_scores_accessor() {
        let mut rep = FactionReputation::new();
        rep.modify(Faction::MinersGuild, 10.0);
        rep.modify(Faction::MerchantAlliance, -20.0);
        let scores = rep.scores();
        assert!((scores[0] - 10.0).abs() < f64::EPSILON);
        assert!((scores[3] - (-20.0)).abs() < f64::EPSILON);
    }

    #[test]
    fn test_const_gains() {
        assert!(FactionReputation::trade_rep_gain() > 0.0);
        assert!(FactionReputation::mission_rep_gain() > FactionReputation::trade_rep_gain());
    }

    #[test]
    fn test_faction_from_all_settlements() {
        use crate::economy::SettlementType;
        assert_eq!(Faction::from_settlement(SettlementType::MiningOutpost), Faction::MinersGuild);
        assert_eq!(Faction::from_settlement(SettlementType::IceHarvester), Faction::MinersGuild);
        assert_eq!(Faction::from_settlement(SettlementType::AgriDome), Faction::IndustrialUnion);
        assert_eq!(Faction::from_settlement(SettlementType::Refinery), Faction::IndustrialUnion);
        assert_eq!(Faction::from_settlement(SettlementType::Factory), Faction::IndustrialUnion);
        assert_eq!(Faction::from_settlement(SettlementType::TechHub), Faction::TechConsortium);
        assert_eq!(
            Faction::from_settlement(SettlementType::ResearchStation),
            Faction::TechConsortium
        );
        assert_eq!(Faction::from_settlement(SettlementType::BioLab), Faction::TechConsortium);
        assert_eq!(
            Faction::from_settlement(SettlementType::TradeStation),
            Faction::MerchantAlliance
        );
        assert_eq!(Faction::from_settlement(SettlementType::Colony), Faction::MerchantAlliance);
    }
}

#[cfg(test)]
mod proptests {
    use super::*;
    use proptest::prelude::{prop_assert, proptest};

    proptest! {
        #[test]
        fn price_multiplier_bounded(rep in -100.0_f64..=100.0) {
            let mut fr = FactionReputation::new();
            fr.set(Faction::MinersGuild, rep);
            let m = fr.price_multiplier(Faction::MinersGuild);
            // At +100: 0.90, at -100: 1.15
            prop_assert!((0.9 - f64::EPSILON..=1.15 + f64::EPSILON).contains(&m),
                "price_multiplier out of bounds: {m} for rep={rep}");
        }

        #[test]
        fn price_multiplier_monotonic(
            rep1 in -100.0_f64..50.0,
            rep_delta in 1.0_f64..50.0,
        ) {
            let rep2 = (rep1 + rep_delta).min(100.0);
            let mut fr1 = FactionReputation::new();
            let mut fr2 = FactionReputation::new();
            fr1.set(Faction::MinersGuild, rep1);
            fr2.set(Faction::MinersGuild, rep2);
            // Higher rep → lower multiplier (cheaper prices)
            prop_assert!(fr2.price_multiplier(Faction::MinersGuild) <= fr1.price_multiplier(Faction::MinersGuild),
                "not monotonic: rep {rep1}={}, rep {rep2}={}",
                fr1.price_multiplier(Faction::MinersGuild),
                fr2.price_multiplier(Faction::MinersGuild));
        }

        #[test]
        fn decay_never_overshoots(rep in -100.0_f64..=100.0, dt in 0.1_f64..500.0) {
            let mut fr = FactionReputation::new();
            fr.set(Faction::MinersGuild, rep);
            fr.decay(dt);
            let after = fr.get(Faction::MinersGuild);
            if rep > 0.0 {
                prop_assert!(after >= 0.0, "positive rep overshot to {after}");
                prop_assert!(after <= rep, "decayed up from {rep} to {after}");
            } else if rep < 0.0 {
                prop_assert!(after <= 0.0, "negative rep overshot to {after}");
                prop_assert!(after >= rep, "decayed down from {rep} to {after}");
            } else {
                prop_assert!((after).abs() < f64::EPSILON, "zero rep changed to {after}");
            }
        }

        #[test]
        fn reputation_clamped(value in -200.0_f64..200.0) {
            let mut fr = FactionReputation::new();
            fr.set(Faction::MinersGuild, value);
            let stored = fr.get(Faction::MinersGuild);
            prop_assert!((-100.0..=100.0).contains(&stored),
                "rep not clamped: {stored} for input {value}");
        }

        #[test]
        fn decay_idempotent_split(
            rep in -100.0_f64..=100.0,
            dt1 in 0.1_f64..50.0,
            dt2 in 0.1_f64..50.0,
        ) {
            // decay(dt1 + dt2) should give same result as decay(dt1) then decay(dt2)
            let mut fr_combined = FactionReputation::new();
            fr_combined.set(Faction::MinersGuild, rep);
            fr_combined.decay(dt1 + dt2);

            let mut fr_split = FactionReputation::new();
            fr_split.set(Faction::MinersGuild, rep);
            fr_split.decay(dt1);
            fr_split.decay(dt2);

            let diff = (fr_combined.get(Faction::MinersGuild) - fr_split.get(Faction::MinersGuild)).abs();
            prop_assert!(diff < 1e-10,
                "decay not idempotent: combined={}, split={}",
                fr_combined.get(Faction::MinersGuild),
                fr_split.get(Faction::MinersGuild));
        }
    }
}
