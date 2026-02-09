use crate::economy::Resource;
use crate::rng::Rng;

/// Types of discoverable anomalies.
#[derive(Clone, Debug, PartialEq, Eq)]
#[allow(missing_docs)]
pub enum AnomalyType {
    /// Abandoned ship with salvageable cargo.
    DerelictShip,
    /// Rich asteroid with minable resources.
    AsteroidCave,
    /// Mysterious signal source yielding data.
    SignalSource,
    /// Ancient tech cache yielding rare components.
    TechCache,
    /// Gravitational anomaly yielding research data.
    GravityWell,
}

pub const ALL_ANOMALY_TYPES: &[AnomalyType] = &[
    AnomalyType::DerelictShip,
    AnomalyType::AsteroidCave,
    AnomalyType::SignalSource,
    AnomalyType::TechCache,
    AnomalyType::GravityWell,
];

#[allow(missing_docs)]
impl AnomalyType {
    pub const fn name(&self) -> &'static str {
        match self {
            Self::DerelictShip => "Derelict Ship",
            Self::AsteroidCave => "Asteroid Cave",
            Self::SignalSource => "Signal Source",
            Self::TechCache => "Tech Cache",
            Self::GravityWell => "Gravity Well",
        }
    }

    pub const fn description(&self) -> &'static str {
        match self {
            Self::DerelictShip => {
                "An abandoned vessel drifting in space. May contain valuable cargo."
            }
            Self::AsteroidCave => "A deep fissure in an asteroid rich with mineral deposits.",
            Self::SignalSource => "A repeating signal from an unknown origin. Worth investigating.",
            Self::TechCache => "Hidden cache of pre-colonial technology. Extremely valuable.",
            Self::GravityWell => {
                "An unusual gravitational distortion. Research institutions pay well for data."
            }
        }
    }

    /// Minimum radar level required to detect this anomaly.
    pub const fn min_radar_level(&self) -> u32 {
        match self {
            Self::DerelictShip | Self::AsteroidCave => 1,
            Self::SignalSource => 2,
            Self::TechCache | Self::GravityWell => 3,
        }
    }
}

/// A discovered anomaly at a specific location.
#[derive(Clone, Debug)]
#[allow(missing_docs)]
pub struct Anomaly {
    pub anomaly_type: AnomalyType,
    /// Body index near which the anomaly is located.
    pub body_idx: usize,
    /// Whether the player has already explored this anomaly.
    pub explored: bool,
}

/// Reward from exploring an anomaly.
#[derive(Clone, Debug)]
pub struct AnomalyReward {
    /// Resource gained.
    pub resource: Resource,
    /// Amount in kg.
    pub amount_kg: f64,
    /// Credit bonus.
    pub credits: f64,
}

impl AnomalyReward {
    /// Generate a reward for the given anomaly type.
    pub fn generate(anomaly_type: &AnomalyType, rng: &mut Rng) -> Self {
        match anomaly_type {
            AnomalyType::DerelictShip => Self {
                resource: *rng.pick(&[
                    Resource::Metals,
                    Resource::Electronics,
                    Resource::Machinery,
                ]),
                amount_kg: rng.gen_range(20.0, 80.0),
                credits: rng.gen_range(1000.0, 5000.0),
            },
            AnomalyType::AsteroidCave => Self {
                resource: *rng.pick(&[Resource::IronOre, Resource::RareMetals, Resource::Carbon]),
                amount_kg: rng.gen_range(50.0, 200.0),
                credits: rng.gen_range(500.0, 2000.0),
            },
            AnomalyType::SignalSource => Self {
                resource: Resource::Data,
                amount_kg: rng.gen_range(5.0, 20.0),
                credits: rng.gen_range(2000.0, 8000.0),
            },
            AnomalyType::TechCache => Self {
                resource: *rng.pick(&[Resource::Electronics, Resource::RareMetals]),
                amount_kg: rng.gen_range(10.0, 40.0),
                credits: rng.gen_range(5000.0, 15000.0),
            },
            AnomalyType::GravityWell => Self {
                resource: Resource::Data,
                amount_kg: rng.gen_range(10.0, 50.0),
                credits: rng.gen_range(3000.0, 12000.0),
            },
        }
    }
}

/// Tracker for discovered anomalies in the system.
#[derive(Clone, Debug, Default)]
#[allow(missing_docs)]
pub struct AnomalyTracker {
    pub anomalies: Vec<Anomaly>,
    /// Total anomalies explored (stat).
    pub total_explored: u32,
}

#[allow(missing_docs)]
impl AnomalyTracker {
    pub const fn new() -> Self {
        Self { anomalies: Vec::new(), total_explored: 0 }
    }

    /// Try to discover an anomaly near a body. Chance depends on radar level.
    /// Returns true if a new anomaly was discovered.
    pub fn try_discover(&mut self, body_idx: usize, radar_level: u32, rng: &mut Rng) -> bool {
        // Don't discover at the same body twice
        if self.anomalies.iter().any(|a| a.body_idx == body_idx) {
            return false;
        }

        // Base discovery chance: 15% with radar L1, 25% L2, 35% L3
        let chance = match radar_level {
            0 => return false,
            1 => 0.15,
            2 => 0.25,
            _ => 0.35,
        };

        if rng.gen_range(0.0, 1.0) > chance {
            return false;
        }

        // Pick a random anomaly type that this radar level can detect
        // Radar level >= 1 always has eligible types (DerelictShip/AsteroidCave need L1)
        let eligible: Vec<&AnomalyType> =
            ALL_ANOMALY_TYPES.iter().filter(|a| a.min_radar_level() <= radar_level).collect();

        let anomaly_type = (*eligible[rng.gen_usize(0, eligible.len())]).clone();
        self.anomalies.push(Anomaly { anomaly_type, body_idx, explored: false });
        true
    }

    /// Explore an anomaly at index. Returns reward if successful.
    pub fn explore(&mut self, idx: usize, rng: &mut Rng) -> Option<AnomalyReward> {
        let anomaly = self.anomalies.get_mut(idx)?;
        if anomaly.explored {
            return None;
        }
        anomaly.explored = true;
        self.total_explored += 1;
        Some(AnomalyReward::generate(&anomaly.anomaly_type, rng))
    }

    /// Count of unexplored anomalies.
    pub fn unexplored_count(&self) -> usize {
        self.anomalies.iter().filter(|a| !a.explored).count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_anomaly_type_names() {
        for t in ALL_ANOMALY_TYPES {
            assert!(!t.name().is_empty());
            assert!(!t.description().is_empty());
        }
    }

    #[test]
    fn test_min_radar_levels() {
        assert_eq!(AnomalyType::DerelictShip.min_radar_level(), 1);
        assert_eq!(AnomalyType::AsteroidCave.min_radar_level(), 1);
        assert_eq!(AnomalyType::SignalSource.min_radar_level(), 2);
        assert_eq!(AnomalyType::TechCache.min_radar_level(), 3);
        assert_eq!(AnomalyType::GravityWell.min_radar_level(), 3);
    }

    #[test]
    fn test_anomaly_reward_generation() {
        let mut rng = Rng::new(42);
        for t in ALL_ANOMALY_TYPES {
            let reward = AnomalyReward::generate(t, &mut rng);
            assert!(reward.amount_kg > 0.0);
            assert!(reward.credits > 0.0);
        }
    }

    #[test]
    fn test_tracker_new() {
        let tracker = AnomalyTracker::new();
        assert!(tracker.anomalies.is_empty());
        assert_eq!(tracker.total_explored, 0);
    }

    #[test]
    fn test_tracker_default() {
        let tracker = AnomalyTracker::default();
        assert!(tracker.anomalies.is_empty());
    }

    #[test]
    fn test_try_discover_no_radar() {
        let mut tracker = AnomalyTracker::new();
        let mut rng = Rng::new(42);
        assert!(!tracker.try_discover(1, 0, &mut rng));
    }

    #[test]
    fn test_try_discover_with_radar() {
        let mut tracker = AnomalyTracker::new();
        let mut rng = Rng::new(42);
        // Try many bodies to ensure at least one discovery
        let mut found = false;
        for body_idx in 0..100 {
            if tracker.try_discover(body_idx, 3, &mut rng) {
                found = true;
            }
        }
        assert!(found);
    }

    #[test]
    fn test_no_duplicate_discovery() {
        let mut tracker = AnomalyTracker::new();
        let mut rng = Rng::new(42);
        // Force a discovery at body 1 by trying many times with different rng seeds
        let mut found = false;
        for seed in 0..100 {
            let mut rng2 = Rng::new(seed);
            if tracker.try_discover(1, 3, &mut rng2) {
                found = true;
                break;
            }
        }
        if found {
            // Second discovery at same body should always fail
            assert!(!tracker.try_discover(1, 3, &mut rng));
        }
    }

    #[test]
    fn test_explore_anomaly() {
        let mut tracker = AnomalyTracker::new();
        tracker.anomalies.push(Anomaly {
            anomaly_type: AnomalyType::DerelictShip,
            body_idx: 1,
            explored: false,
        });
        let mut rng = Rng::new(42);
        let reward = tracker.explore(0, &mut rng);
        assert!(reward.is_some());
        let reward = reward.unwrap();
        assert!(reward.credits > 0.0);
        assert!(reward.amount_kg > 0.0);
        assert_eq!(tracker.total_explored, 1);
        assert!(tracker.anomalies[0].explored);
    }

    #[test]
    fn test_explore_already_explored() {
        let mut tracker = AnomalyTracker::new();
        tracker.anomalies.push(Anomaly {
            anomaly_type: AnomalyType::SignalSource,
            body_idx: 2,
            explored: true,
        });
        let mut rng = Rng::new(42);
        assert!(tracker.explore(0, &mut rng).is_none());
    }

    #[test]
    fn test_explore_invalid_index() {
        let mut tracker = AnomalyTracker::new();
        let mut rng = Rng::new(42);
        assert!(tracker.explore(0, &mut rng).is_none());
        assert!(tracker.explore(99, &mut rng).is_none());
    }

    #[test]
    fn test_unexplored_count() {
        let mut tracker = AnomalyTracker::new();
        tracker.anomalies.push(Anomaly {
            anomaly_type: AnomalyType::TechCache,
            body_idx: 1,
            explored: false,
        });
        tracker.anomalies.push(Anomaly {
            anomaly_type: AnomalyType::GravityWell,
            body_idx: 2,
            explored: true,
        });
        assert_eq!(tracker.unexplored_count(), 1);
    }

    #[test]
    fn test_try_discover_radar_level_2() {
        let mut tracker = AnomalyTracker::new();
        let mut found = false;
        for body_idx in 0..200 {
            let mut rng = Rng::new(body_idx);
            if tracker.try_discover(body_idx as usize, 2, &mut rng) {
                found = true;
            }
        }
        assert!(found);
    }

    #[test]
    fn test_radar_level_filters_anomalies() {
        let mut tracker = AnomalyTracker::new();
        // With radar level 1, can only find DerelictShip and AsteroidCave
        let mut found_types = Vec::new();
        for body_idx in 0..500 {
            let mut rng = Rng::new(body_idx);
            if tracker.try_discover(body_idx as usize, 1, &mut rng) {
                let last = tracker.anomalies.last().unwrap();
                found_types.push(last.anomaly_type.clone());
            }
        }
        for t in &found_types {
            assert!(t.min_radar_level() <= 1, "found {t:?} with radar L1");
        }
    }

    #[test]
    fn test_discovery_rate_increases_with_radar() {
        // Higher radar level → higher discovery chance
        let mut discovered = [0_u32; 4];
        for radar_level in 1..=3 {
            for body_idx in 0..3000_u64 {
                let mut tracker = AnomalyTracker::new();
                let mut rng = Rng::new(body_idx);
                if tracker.try_discover(0, radar_level, &mut rng) {
                    discovered[radar_level as usize] += 1;
                }
            }
        }
        // L1=15%, L2=25%, L3=35%
        assert!(discovered[1] < discovered[2], "L2 should discover more than L1");
        assert!(discovered[2] < discovered[3], "L3 should discover more than L2");
    }
}

#[cfg(test)]
mod proptests {
    use super::*;
    use proptest::prelude::{prop_assert, proptest};

    proptest! {
        #[test]
        fn radar_level_always_filters(
            body_idx in 0_usize..1000,
            radar_level in 1_u32..=3,
            seed in 0_u64..100_000,
        ) {
            let mut tracker = AnomalyTracker::new();
            let mut rng = Rng::new(seed);
            if tracker.try_discover(body_idx, radar_level, &mut rng) {
                let anomaly = &tracker.anomalies[0];
                prop_assert!(anomaly.anomaly_type.min_radar_level() <= radar_level,
                    "found {:?} with radar L{radar_level}", anomaly.anomaly_type);
            }
        }

        #[test]
        fn no_duplicate_bodies(
            seed in 0_u64..10_000,
        ) {
            let mut tracker = AnomalyTracker::new();
            let mut rng = Rng::new(seed);
            // Try discovering at same body multiple times
            let first = tracker.try_discover(42, 3, &mut rng);
            let second = tracker.try_discover(42, 3, &mut rng);
            if first {
                prop_assert!(!second, "duplicate discovery at same body");
            }
        }

        #[test]
        fn reward_values_positive(
            seed in 0_u64..10_000,
        ) {
            let mut rng = Rng::new(seed);
            for anomaly_type in ALL_ANOMALY_TYPES {
                let reward = AnomalyReward::generate(anomaly_type, &mut rng);
                prop_assert!(reward.credits >= 0.0, "negative credits: {}", reward.credits);
                prop_assert!(reward.amount_kg > 0.0, "non-positive amount: {}", reward.amount_kg);
            }
        }

        #[test]
        fn no_radar_no_discovery(body_idx in 0_usize..1000, seed in 0_u64..10_000) {
            let mut tracker = AnomalyTracker::new();
            let mut rng = Rng::new(seed);
            prop_assert!(!tracker.try_discover(body_idx, 0, &mut rng),
                "discovered without radar");
        }
    }
}
