use crate::rng::Rng;

/// Crew member specialization.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(missing_docs)]
pub enum CrewRole {
    Pilot,
    Engineer,
    Trader,
    Medic,
}

pub const ALL_ROLES: &[CrewRole] =
    &[CrewRole::Pilot, CrewRole::Engineer, CrewRole::Trader, CrewRole::Medic];

#[allow(missing_docs)]
impl CrewRole {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Pilot => "Pilot",
            Self::Engineer => "Engineer",
            Self::Trader => "Trader",
            Self::Medic => "Medic",
        }
    }

    /// Description of the bonus this role provides.
    pub const fn bonus_desc(self) -> &'static str {
        match self {
            Self::Pilot => "Reduces fuel usage by 5% per skill level",
            Self::Engineer => "Reduces ship dry mass by 3% per skill level",
            Self::Trader => "Improves buy/sell prices by 2% per skill level",
            Self::Medic => "Reduces biological aging by 10% per skill level",
        }
    }
}

/// A crew member with a role, skill level, and wage.
#[derive(Clone, Debug)]
#[allow(missing_docs)]
pub struct CrewMember {
    pub name: String,
    pub role: CrewRole,
    /// Skill level 1-5 — higher skill = better bonuses but higher wages.
    pub skill: u32,
    /// Wage per trip (credits).
    pub wage: f64,
}

impl CrewMember {
    /// Generate a random crew member available for hire.
    pub fn generate(rng: &mut Rng) -> Self {
        let role = *rng.pick(ALL_ROLES);
        let skill = rng.gen_usize(1, 6) as u32;
        let base_wage = match role {
            CrewRole::Pilot => 500.0,
            CrewRole::Engineer => 400.0,
            CrewRole::Trader => 600.0,
            CrewRole::Medic => 450.0,
        };
        let wage = base_wage * f64::from(skill);
        let name = generate_crew_name(rng);
        Self { name, role, skill, wage }
    }

    /// Hiring cost (upfront fee to recruit).
    pub fn hire_cost(&self) -> f64 {
        self.wage * 5.0
    }
}

/// Crew roster for a ship.
#[derive(Clone, Debug, Default)]
#[allow(missing_docs)]
pub struct Crew {
    pub members: Vec<CrewMember>,
}

#[allow(missing_docs)]
impl Crew {
    pub const fn new() -> Self {
        Self { members: Vec::new() }
    }

    /// Maximum crew capacity based on ship class.
    pub const fn max_crew(ship_class: crate::ship::ShipClass) -> u32 {
        use crate::ship::ShipClass;
        match ship_class {
            ShipClass::Shuttle => 1,
            ShipClass::Courier => 2,
            ShipClass::Freighter | ShipClass::Explorer => 3,
            ShipClass::Hauler => 4,
            ShipClass::Liner => 5,
        }
    }

    /// Add a crew member. Returns false if at capacity.
    pub fn hire(&mut self, member: CrewMember, ship_class: crate::ship::ShipClass) -> bool {
        if self.members.len() as u32 >= Self::max_crew(ship_class) {
            return false;
        }
        self.members.push(member);
        true
    }

    /// Remove crew member at index. Returns the dismissed member.
    pub fn dismiss(&mut self, idx: usize) -> Option<CrewMember> {
        if idx < self.members.len() {
            Some(self.members.remove(idx))
        } else {
            None
        }
    }

    /// Total wages per trip.
    pub fn total_wages(&self) -> f64 {
        self.members.iter().map(|m| m.wage).sum()
    }

    /// Sum of skill levels for a given role.
    pub fn role_skill(&self, role: CrewRole) -> u32 {
        self.members.iter().filter(|m| m.role == role).map(|m| m.skill).sum()
    }

    /// Fuel usage multiplier (Pilot bonus): 1.0 - 0.05 * `pilot_skill`.
    pub fn fuel_multiplier(&self) -> f64 {
        let skill = self.role_skill(CrewRole::Pilot);
        0.05_f64.mul_add(-f64::from(skill), 1.0).max(0.5)
    }

    /// Dry mass multiplier (Engineer bonus): 1.0 - 0.03 * `engineer_skill`.
    pub fn mass_multiplier(&self) -> f64 {
        let skill = self.role_skill(CrewRole::Engineer);
        0.03_f64.mul_add(-f64::from(skill), 1.0).max(0.7)
    }

    /// Trade price multiplier (Trader bonus): 1.0 - 0.02 * `trader_skill`.
    /// Applied as discount on buys, premium on sells.
    pub fn trade_multiplier(&self) -> f64 {
        let skill = self.role_skill(CrewRole::Trader);
        0.02_f64.mul_add(-f64::from(skill), 1.0).max(0.8)
    }

    /// Aging factor (Medic bonus): 1.0 - 0.10 * `medic_skill`.
    pub fn aging_factor(&self) -> f64 {
        let skill = self.role_skill(CrewRole::Medic);
        0.10_f64.mul_add(-f64::from(skill), 1.0).max(0.3)
    }
}

const FIRST_NAMES: &[&str] = &[
    "Alex", "Suri", "Kai", "Nara", "Zev", "Mira", "Tor", "Lina", "Jace", "Ren", "Cass", "Dex",
    "Yara", "Nik", "Tova", "Finn", "Kira", "Sol", "Vex", "Aria",
];

const LAST_NAMES: &[&str] = &[
    "Voss", "Chen", "Okafor", "Petrov", "Nakamura", "Reyes", "Larsen", "Patel", "Kowalski",
    "Ortega", "Zhang", "Mbeki", "Strand", "Torres", "Kimura", "Novak", "Gupta", "Holt", "Cruz",
    "Ferris",
];

fn generate_crew_name(rng: &mut Rng) -> String {
    let first = FIRST_NAMES[rng.gen_usize(0, FIRST_NAMES.len())];
    let last = LAST_NAMES[rng.gen_usize(0, LAST_NAMES.len())];
    format!("{first} {last}")
}

/// Generate crew available for hire at a station.
pub fn generate_available_crew(rng: &mut Rng, count: usize) -> Vec<CrewMember> {
    (0..count).map(|_| CrewMember::generate(rng)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_role_names() {
        for &r in ALL_ROLES {
            assert!(!r.name().is_empty());
            assert!(!r.bonus_desc().is_empty());
        }
    }

    #[test]
    fn test_generate_crew_member() {
        let mut rng = Rng::new(42);
        for _ in 0..20 {
            let member = CrewMember::generate(&mut rng);
            assert!(!member.name.is_empty());
            assert!(member.skill >= 1);
            assert!(member.skill <= 5);
            assert!(member.wage > 0.0);
            assert!(member.hire_cost() > member.wage);
        }
    }

    #[test]
    fn test_crew_hire_and_dismiss() {
        let mut rng = Rng::new(42);
        let mut crew = Crew::new();
        let member = CrewMember::generate(&mut rng);
        let name = member.name.clone();
        assert!(crew.hire(member, crate::ship::ShipClass::Freighter));
        assert_eq!(crew.members.len(), 1);
        let dismissed = crew.dismiss(0);
        assert!(dismissed.is_some());
        assert_eq!(dismissed.unwrap().name, name);
        assert!(crew.members.is_empty());
    }

    #[test]
    fn test_crew_capacity_limit() {
        let mut rng = Rng::new(42);
        let mut crew = Crew::new();
        // Shuttle has capacity 1
        let m1 = CrewMember::generate(&mut rng);
        let m2 = CrewMember::generate(&mut rng);
        assert!(crew.hire(m1, crate::ship::ShipClass::Shuttle));
        assert!(!crew.hire(m2, crate::ship::ShipClass::Shuttle));
    }

    #[test]
    fn test_dismiss_invalid_index() {
        let mut crew = Crew::new();
        assert!(crew.dismiss(0).is_none());
        assert!(crew.dismiss(99).is_none());
    }

    #[test]
    fn test_total_wages() {
        let mut rng = Rng::new(42);
        let mut crew = Crew::new();
        let m1 = CrewMember::generate(&mut rng);
        let m2 = CrewMember::generate(&mut rng);
        let expected = m1.wage + m2.wage;
        crew.hire(m1, crate::ship::ShipClass::Hauler);
        crew.hire(m2, crate::ship::ShipClass::Hauler);
        assert!((crew.total_wages() - expected).abs() < 0.01);
    }

    #[test]
    fn test_fuel_multiplier() {
        let mut crew = Crew::new();
        assert!((crew.fuel_multiplier() - 1.0).abs() < f64::EPSILON);
        crew.members.push(CrewMember {
            name: "Test".to_string(),
            role: CrewRole::Pilot,
            skill: 3,
            wage: 1500.0,
        });
        assert!((crew.fuel_multiplier() - 0.85).abs() < 0.001);
    }

    #[test]
    fn test_mass_multiplier() {
        let mut crew = Crew::new();
        crew.members.push(CrewMember {
            name: "Test".to_string(),
            role: CrewRole::Engineer,
            skill: 4,
            wage: 1600.0,
        });
        assert!((crew.mass_multiplier() - 0.88).abs() < 0.001);
    }

    #[test]
    fn test_trade_multiplier() {
        let mut crew = Crew::new();
        crew.members.push(CrewMember {
            name: "Test".to_string(),
            role: CrewRole::Trader,
            skill: 5,
            wage: 3000.0,
        });
        assert!((crew.trade_multiplier() - 0.90).abs() < 0.001);
    }

    #[test]
    fn test_aging_factor() {
        let mut crew = Crew::new();
        crew.members.push(CrewMember {
            name: "Test".to_string(),
            role: CrewRole::Medic,
            skill: 5,
            wage: 2250.0,
        });
        assert!((crew.aging_factor() - 0.5).abs() < 0.001);
    }

    #[test]
    fn test_multiplier_floors() {
        let mut crew = Crew::new();
        // Add many high-skill crew to test floor clamping
        for _ in 0..5 {
            crew.members.push(CrewMember {
                name: "Test".to_string(),
                role: CrewRole::Pilot,
                skill: 5,
                wage: 2500.0,
            });
        }
        assert!(crew.fuel_multiplier() >= 0.5);
        let mut crew2 = Crew::new();
        for _ in 0..5 {
            crew2.members.push(CrewMember {
                name: "Test".to_string(),
                role: CrewRole::Medic,
                skill: 5,
                wage: 2250.0,
            });
        }
        assert!(crew2.aging_factor() >= 0.3);
    }

    #[test]
    fn test_max_crew_by_class() {
        use crate::ship::ShipClass;
        assert_eq!(Crew::max_crew(ShipClass::Shuttle), 1);
        assert_eq!(Crew::max_crew(ShipClass::Courier), 2);
        assert_eq!(Crew::max_crew(ShipClass::Freighter), 3);
        assert_eq!(Crew::max_crew(ShipClass::Explorer), 3);
        assert_eq!(Crew::max_crew(ShipClass::Hauler), 4);
        assert_eq!(Crew::max_crew(ShipClass::Liner), 5);
    }

    #[test]
    fn test_generate_available_crew() {
        let mut rng = Rng::new(42);
        let crew = generate_available_crew(&mut rng, 5);
        assert_eq!(crew.len(), 5);
        for member in &crew {
            assert!(!member.name.is_empty());
        }
    }

    #[test]
    fn test_role_skill_sum() {
        let mut crew = Crew::new();
        crew.members.push(CrewMember {
            name: "A".to_string(),
            role: CrewRole::Pilot,
            skill: 2,
            wage: 1000.0,
        });
        crew.members.push(CrewMember {
            name: "B".to_string(),
            role: CrewRole::Pilot,
            skill: 3,
            wage: 1500.0,
        });
        crew.members.push(CrewMember {
            name: "C".to_string(),
            role: CrewRole::Engineer,
            skill: 4,
            wage: 1600.0,
        });
        assert_eq!(crew.role_skill(CrewRole::Pilot), 5);
        assert_eq!(crew.role_skill(CrewRole::Engineer), 4);
        assert_eq!(crew.role_skill(CrewRole::Trader), 0);
    }

    #[test]
    fn test_crew_name_generation() {
        let mut rng = Rng::new(42);
        let name = generate_crew_name(&mut rng);
        assert!(name.contains(' '));
    }

    #[test]
    fn test_crew_default() {
        let crew = Crew::default();
        assert!(crew.members.is_empty());
    }
}

#[cfg(test)]
mod proptests {
    use super::*;
    use proptest::prelude::{prop_assert, proptest};

    proptest! {
        #[test]
        fn fuel_multiplier_bounded(seed in 0_u64..10_000) {
            let mut rng = Rng::new(seed);
            let mut crew = Crew::default();
            for _ in 0..5 {
                let member = CrewMember::generate(&mut rng);
                crew.hire(member, crate::ship::ShipClass::Hauler);
            }
            let m = crew.fuel_multiplier();
            prop_assert!((0.5..=1.0).contains(&m), "fuel_multiplier out of bounds: {m}");
        }

        #[test]
        fn mass_multiplier_bounded(seed in 0_u64..10_000) {
            let mut rng = Rng::new(seed);
            let mut crew = Crew::default();
            for _ in 0..5 {
                let member = CrewMember::generate(&mut rng);
                crew.hire(member, crate::ship::ShipClass::Hauler);
            }
            let m = crew.mass_multiplier();
            prop_assert!((0.7..=1.0).contains(&m), "mass_multiplier out of bounds: {m}");
        }

        #[test]
        fn trade_multiplier_bounded(seed in 0_u64..10_000) {
            let mut rng = Rng::new(seed);
            let mut crew = Crew::default();
            for _ in 0..5 {
                let member = CrewMember::generate(&mut rng);
                crew.hire(member, crate::ship::ShipClass::Hauler);
            }
            let m = crew.trade_multiplier();
            prop_assert!((0.8..=1.0).contains(&m), "trade_multiplier out of bounds: {m}");
        }

        #[test]
        fn aging_factor_bounded(seed in 0_u64..10_000) {
            let mut rng = Rng::new(seed);
            let mut crew = Crew::default();
            for _ in 0..5 {
                let member = CrewMember::generate(&mut rng);
                crew.hire(member, crate::ship::ShipClass::Hauler);
            }
            let a = crew.aging_factor();
            prop_assert!((0.3..=1.0).contains(&a), "aging_factor out of bounds: {a}");
        }

        #[test]
        fn multipliers_monotonic_with_skill(
            skill1 in 1_u32..3,
            skill2 in 3_u32..6,
        ) {
            // Higher skill → lower multiplier
            let mut crew1 = Crew::default();
            crew1.hire(CrewMember { name: "A".into(), role: CrewRole::Pilot, skill: skill1, wage: 1.0 },
                crate::ship::ShipClass::Hauler);
            let mut crew2 = Crew::default();
            crew2.hire(CrewMember { name: "B".into(), role: CrewRole::Pilot, skill: skill2, wage: 1.0 },
                crate::ship::ShipClass::Hauler);
            prop_assert!(crew2.fuel_multiplier() <= crew1.fuel_multiplier(),
                "fuel_multiplier not monotonic: skill {skill1}={}, skill {skill2}={}",
                crew1.fuel_multiplier(), crew2.fuel_multiplier());
        }

        #[test]
        fn wages_always_positive(seed in 0_u64..10_000) {
            let mut rng = Rng::new(seed);
            let member = CrewMember::generate(&mut rng);
            prop_assert!(member.wage > 0.0, "negative wage: {}", member.wage);
            prop_assert!(member.skill >= 1 && member.skill <= 5);
        }
    }
}
