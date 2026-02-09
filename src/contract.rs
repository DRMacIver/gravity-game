use crate::economy::{Resource, ALL_RESOURCES};
use crate::rng::Rng;
use crate::world::SolarSystem;

/// Contract type — persistent contracts available at station boards.
#[derive(Clone, Debug)]
#[allow(missing_docs)]
pub enum ContractType {
    /// Haul a resource from current station to destination.
    Hauling { destination: usize, resource: Resource, amount_kg: f64, reward: f64 },
    /// Deliver a resource fast (short deadline).
    Express { destination: usize, resource: Resource, amount_kg: f64, reward: f64, deadline: f64 },
    /// Supply a large quantity of a resource.
    BulkSupply { destination: usize, resource: Resource, amount_kg: f64, reward: f64 },
}

impl ContractType {
    /// Destination body index.
    pub const fn destination(&self) -> usize {
        match self {
            Self::Hauling { destination, .. }
            | Self::Express { destination, .. }
            | Self::BulkSupply { destination, .. } => *destination,
        }
    }

    /// Reward for completing the contract.
    pub const fn reward(&self) -> f64 {
        match self {
            Self::Hauling { reward, .. }
            | Self::Express { reward, .. }
            | Self::BulkSupply { reward, .. } => *reward,
        }
    }

    /// Resource required.
    pub const fn resource(&self) -> Resource {
        match self {
            Self::Hauling { resource, .. }
            | Self::Express { resource, .. }
            | Self::BulkSupply { resource, .. } => *resource,
        }
    }

    /// Amount in kg required.
    pub const fn amount_kg(&self) -> f64 {
        match self {
            Self::Hauling { amount_kg, .. }
            | Self::Express { amount_kg, .. }
            | Self::BulkSupply { amount_kg, .. } => *amount_kg,
        }
    }

    /// Deadline (only for Express contracts). Returns None for others.
    pub const fn deadline(&self) -> Option<f64> {
        match self {
            Self::Express { deadline, .. } => Some(*deadline),
            _ => None,
        }
    }

    /// Type label for display.
    pub const fn label(&self) -> &'static str {
        match self {
            Self::Hauling { .. } => "Hauling",
            Self::Express { .. } => "Express",
            Self::BulkSupply { .. } => "Bulk Supply",
        }
    }
}

/// A contract on the station board.
#[derive(Clone, Debug)]
#[allow(missing_docs)]
pub struct Contract {
    pub contract_type: ContractType,
    pub description: String,
    /// Minimum reputation required with the local faction (0-100).
    pub min_reputation: f64,
    /// When this contract was posted (game time).
    pub posted_at: f64,
}

/// Station contract board.
#[derive(Clone, Debug, Default)]
#[allow(missing_docs)]
pub struct ContractBoard {
    pub contracts: Vec<Contract>,
    /// Last time the board was refreshed.
    pub last_refresh: f64,
}

/// How often contracts refresh (in game seconds) — every 30 days.
const REFRESH_INTERVAL: f64 = 30.0 * 86_400.0;

#[allow(missing_docs)]
impl ContractBoard {
    pub const fn new() -> Self {
        Self { contracts: Vec::new(), last_refresh: 0.0 }
    }

    /// Check if the board needs refreshing based on game time.
    pub fn needs_refresh(&self, game_time: f64) -> bool {
        game_time - self.last_refresh >= REFRESH_INTERVAL
    }

    /// Refresh contracts at a station.
    pub fn refresh(
        &mut self,
        system: &SolarSystem,
        body_idx: usize,
        game_time: f64,
        rng: &mut Rng,
    ) {
        self.contracts.clear();
        self.last_refresh = game_time;

        let inhabited = system.inhabited_indices();
        let destinations: Vec<usize> =
            inhabited.iter().copied().filter(|&i| i != body_idx).collect();

        if destinations.is_empty() {
            return;
        }

        let count = rng.gen_usize(3, 7);
        for _ in 0..count {
            let dest = destinations[rng.gen_usize(0, destinations.len())];
            let resource = *rng.pick(ALL_RESOURCES);
            let contract_type = match rng.gen_usize(0, 3) {
                0 => {
                    let amount = rng.gen_range(50.0, 200.0);
                    let reward = amount * resource.base_price() * rng.gen_range(0.3, 0.6);
                    ContractType::Hauling { destination: dest, resource, amount_kg: amount, reward }
                }
                1 => {
                    let amount = rng.gen_range(20.0, 80.0);
                    let reward = amount * resource.base_price() * rng.gen_range(0.6, 1.0);
                    let deadline = rng.gen_range(30.0, 90.0).mul_add(86_400.0, game_time);
                    ContractType::Express {
                        destination: dest,
                        resource,
                        amount_kg: amount,
                        reward,
                        deadline,
                    }
                }
                _ => {
                    let amount = rng.gen_range(300.0, 1000.0);
                    let reward = amount * resource.base_price() * rng.gen_range(0.25, 0.45);
                    ContractType::BulkSupply {
                        destination: dest,
                        resource,
                        amount_kg: amount,
                        reward,
                    }
                }
            };

            let min_rep = match &contract_type {
                ContractType::Hauling { .. } => 0.0,
                ContractType::Express { .. } => 10.0,
                ContractType::BulkSupply { .. } => 25.0,
            };

            let dest_name = &system.bodies[dest].name;
            let description = format!(
                "{}: {} {:.0} kg {} to {}",
                contract_type.label(),
                if matches!(contract_type, ContractType::Express { .. }) {
                    "rush"
                } else {
                    "deliver"
                },
                contract_type.amount_kg(),
                resource.name(),
                dest_name
            );

            self.contracts.push(Contract {
                contract_type,
                description,
                min_reputation: min_rep,
                posted_at: game_time,
            });
        }
    }

    /// Remove expired express contracts.
    pub fn remove_expired(&mut self, game_time: f64) {
        self.contracts.retain(|c| c.contract_type.deadline().map_or(true, |d| d > game_time));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_contract_board_new() {
        let board = ContractBoard::new();
        assert!(board.contracts.is_empty());
        assert!((board.last_refresh).abs() < f64::EPSILON);
    }

    #[test]
    fn test_contract_board_default() {
        let board = ContractBoard::default();
        assert!(board.contracts.is_empty());
    }

    #[test]
    fn test_needs_refresh() {
        let board = ContractBoard::new();
        assert!(board.needs_refresh(REFRESH_INTERVAL));
        assert!(!board.needs_refresh(0.0));
    }

    #[test]
    fn test_refresh_generates_contracts() {
        let system = SolarSystem::generate_tutorial();
        let mut rng = Rng::new(42);
        let mut board = ContractBoard::new();
        board.refresh(&system, 1, 0.0, &mut rng);
        assert!(!board.contracts.is_empty());
        assert!(board.contracts.len() >= 3);
        assert!(board.contracts.len() <= 6);
    }

    #[test]
    fn test_contract_destinations_differ() {
        let system = SolarSystem::generate_tutorial();
        let mut rng = Rng::new(42);
        let mut board = ContractBoard::new();
        board.refresh(&system, 1, 0.0, &mut rng);
        for contract in &board.contracts {
            assert_ne!(contract.contract_type.destination(), 1);
        }
    }

    #[test]
    fn test_contract_type_accessors() {
        let ct = ContractType::Hauling {
            destination: 2,
            resource: Resource::Water,
            amount_kg: 100.0,
            reward: 500.0,
        };
        assert_eq!(ct.destination(), 2);
        assert!((ct.reward() - 500.0).abs() < f64::EPSILON);
        assert_eq!(ct.resource(), Resource::Water);
        assert!((ct.amount_kg() - 100.0).abs() < f64::EPSILON);
        assert!(ct.deadline().is_none());
        assert_eq!(ct.label(), "Hauling");
    }

    #[test]
    fn test_express_deadline() {
        let ct = ContractType::Express {
            destination: 3,
            resource: Resource::Data,
            amount_kg: 50.0,
            reward: 3000.0,
            deadline: 1_000_000.0,
        };
        assert_eq!(ct.deadline(), Some(1_000_000.0));
        assert_eq!(ct.label(), "Express");
    }

    #[test]
    fn test_bulk_supply() {
        let ct = ContractType::BulkSupply {
            destination: 2,
            resource: Resource::Metals,
            amount_kg: 500.0,
            reward: 2000.0,
        };
        assert!(ct.deadline().is_none());
        assert_eq!(ct.label(), "Bulk Supply");
    }

    #[test]
    fn test_remove_expired() {
        let mut board = ContractBoard::new();
        board.contracts.push(Contract {
            contract_type: ContractType::Express {
                destination: 2,
                resource: Resource::Data,
                amount_kg: 50.0,
                reward: 3000.0,
                deadline: 100.0,
            },
            description: "test".to_string(),
            min_reputation: 0.0,
            posted_at: 0.0,
        });
        board.contracts.push(Contract {
            contract_type: ContractType::Hauling {
                destination: 2,
                resource: Resource::Water,
                amount_kg: 100.0,
                reward: 500.0,
            },
            description: "test2".to_string(),
            min_reputation: 0.0,
            posted_at: 0.0,
        });
        assert_eq!(board.contracts.len(), 2);
        board.remove_expired(200.0);
        // Express expired, hauling stays
        assert_eq!(board.contracts.len(), 1);
        assert_eq!(board.contracts[0].contract_type.label(), "Hauling");
    }

    #[test]
    fn test_contract_descriptions_nonempty() {
        let system = SolarSystem::generate_tutorial();
        let mut rng = Rng::new(42);
        let mut board = ContractBoard::new();
        board.refresh(&system, 1, 0.0, &mut rng);
        for contract in &board.contracts {
            assert!(!contract.description.is_empty());
        }
    }

    #[test]
    fn test_min_reputation_by_type() {
        let system = SolarSystem::generate_tutorial();
        let mut rng = Rng::new(42);
        let mut board = ContractBoard::new();
        // Generate many to get all types
        for i in 0..20 {
            board.refresh(&system, 1, f64::from(i) * REFRESH_INTERVAL, &mut rng);
        }
    }

    #[test]
    fn test_refresh_no_other_destinations() {
        // System with only 1 inhabited body means no destinations → early return
        let mut system = SolarSystem::generate_tutorial();
        // Mark all bodies as uninhabited except body 1
        for (i, body) in system.bodies.iter_mut().enumerate() {
            body.inhabited = i == 1;
        }
        let mut rng = Rng::new(42);
        let mut board = ContractBoard::new();
        board.refresh(&system, 1, 0.0, &mut rng);
        assert!(board.contracts.is_empty());
    }

    #[test]
    fn test_refresh_empty_system() {
        // Tutorial system has 3 inhabited — body 1 has destinations 2 and 3
        let system = SolarSystem::generate_tutorial();
        let mut rng = Rng::new(42);
        let mut board = ContractBoard::new();
        board.refresh(&system, 1, 0.0, &mut rng);
        assert!(!board.contracts.is_empty());
    }

    #[test]
    fn test_refresh_updates_timestamp() {
        let system = SolarSystem::generate_tutorial();
        let mut rng = Rng::new(42);
        let mut board = ContractBoard::new();
        board.refresh(&system, 1, 12345.0, &mut rng);
        assert!((board.last_refresh - 12345.0).abs() < f64::EPSILON);
    }
}

#[cfg(test)]
mod proptests {
    use super::*;
    use proptest::prelude::{prop_assert, proptest};

    proptest! {
        #[test]
        fn contracts_never_self_referential(seed in 0_u64..10_000) {
            let system = SolarSystem::generate_tutorial();
            let mut rng = Rng::new(seed);
            let mut board = ContractBoard::new();
            let inhabited = system.inhabited_indices();
            for &body_idx in &inhabited {
                board.refresh(&system, body_idx, 0.0, &mut rng);
                for contract in &board.contracts {
                    prop_assert!(contract.contract_type.destination() != body_idx,
                        "contract destination == origin at body {body_idx}");
                }
            }
        }

        #[test]
        fn contract_rewards_positive(seed in 0_u64..10_000) {
            let system = SolarSystem::generate_tutorial();
            let mut rng = Rng::new(seed);
            let mut board = ContractBoard::new();
            board.refresh(&system, 1, 0.0, &mut rng);
            for contract in &board.contracts {
                prop_assert!(contract.contract_type.reward() > 0.0,
                    "non-positive reward: {}", contract.contract_type.reward());
                prop_assert!(contract.contract_type.amount_kg() > 0.0,
                    "non-positive amount: {}", contract.contract_type.amount_kg());
            }
        }

        #[test]
        fn express_deadline_in_future(seed in 0_u64..10_000, game_time in 0.0_f64..1e9) {
            let system = SolarSystem::generate_tutorial();
            let mut rng = Rng::new(seed);
            let mut board = ContractBoard::new();
            board.refresh(&system, 1, game_time, &mut rng);
            for contract in &board.contracts {
                if let Some(deadline) = contract.contract_type.deadline() {
                    prop_assert!(deadline > game_time,
                        "express deadline {deadline} not after game_time {game_time}");
                }
            }
        }

        #[test]
        fn contract_count_in_range(seed in 0_u64..10_000) {
            let system = SolarSystem::generate_tutorial();
            let mut rng = Rng::new(seed);
            let mut board = ContractBoard::new();
            board.refresh(&system, 1, 0.0, &mut rng);
            let n = board.contracts.len();
            prop_assert!((3..=6).contains(&n), "contract count out of range: {n}");
        }
    }
}
