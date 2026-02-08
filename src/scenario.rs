use crate::economy::Resource;
use crate::game::Game;
use crate::ship::{ModuleType, ShipClass};

/// Size category for generated solar systems.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SystemSize {
    Tutorial,
    Small,
    Medium,
    Large,
    Huge,
}

impl SystemSize {
    /// Approximate number of bodies for this system size.
    pub const fn body_count_hint(self) -> (usize, usize) {
        match self {
            Self::Tutorial => (4, 4),
            Self::Small => (6, 10),
            Self::Medium => (12, 20),
            Self::Large => (25, 35),
            Self::Huge => (40, 55),
        }
    }
}

/// Estimated play time for a scenario.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlayTime {
    Short,
    Medium,
    Long,
    Epic,
}

impl PlayTime {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Short => "5-15 min",
            Self::Medium => "15-45 min",
            Self::Long => "45-90 min",
            Self::Epic => "90+ min",
        }
    }
}

/// A condition that must be met to win a scenario.
#[derive(Clone, Debug)]
pub enum VictoryCondition {
    /// Earn this many credits above starting credits.
    EarnProfit(f64),
    /// Reach this total credit balance.
    ReachCredits(f64),
    /// Complete N profitable trades (buy then sell for profit).
    CompleteTrades(u32),
    /// Deliver a specific amount of a resource to a station type.
    DeliverResource { resource: Resource, amount_kg: f64 },
    /// Complete N missions of any type.
    CompleteMissions(u32),
    /// Complete N passenger missions.
    CompletePassengerMissions(u32),
    /// Visit N different stations.
    VisitStations(u32),
    /// Visit all inhabited stations.
    VisitAllStations,
    /// Install N different module types.
    InstallModules(u32),
    /// Purchase any ship upgrade.
    PurchaseUpgrade,
    /// Buy a new ship class.
    BuyShip,
    /// Complete N smuggling runs.
    CompleteSmugglingRuns(u32),
    /// Complete N distress missions.
    CompleteDistressMissions(u32),
    /// Hold this amount of a single resource at once.
    HoldResource { amount_kg: f64 },
    /// Deliver specific resource within a time limit (game-days).
    TimedDelivery { resource: Resource, amount_kg: f64, days: f64 },
    /// Survive to a certain biological age.
    SurviveToAge(f64),
    /// All conditions must be met.
    All(Vec<Self>),
    /// Any one condition suffices.
    Any(Vec<Self>),
}

/// Starting conditions for a scenario.
#[derive(Clone, Debug)]
pub struct StartingConditions {
    pub ship_class: ShipClass,
    pub credits: f64,
    pub engine_level: u32,
    pub fuel_tank_level: u32,
    pub cargo_level: u32,
    pub nav_level: u32,
    pub modules: Vec<(ModuleType, u32)>,
    pub fuel_fraction: f64,
    pub starting_age: f64,
    pub preloaded_cargo: Vec<(Resource, f64)>,
}

impl Default for StartingConditions {
    fn default() -> Self {
        Self {
            ship_class: ShipClass::Shuttle,
            credits: 10_000.0,
            engine_level: 1,
            fuel_tank_level: 1,
            cargo_level: 1,
            nav_level: 1,
            modules: Vec::new(),
            fuel_fraction: 0.75,
            starting_age: 25.0,
            preloaded_cargo: Vec::new(),
        }
    }
}

/// Definition of a single scenario.
#[derive(Clone, Debug)]
pub struct Scenario {
    pub id: u32,
    pub title: &'static str,
    pub briefing: &'static str,
    pub victory: VictoryCondition,
    pub system_size: SystemSize,
    pub play_time: PlayTime,
    pub starting: StartingConditions,
    pub is_tutorial: bool,
    pub seed_offset: u64,
}

/// State for tracking scenario progress.
#[derive(Clone, Debug)]
pub struct ScenarioProgress {
    pub scenario_id: u32,
    pub starting_credits: f64,
    pub trades_at_start: u32,
    pub missions_at_start: u32,
    pub smuggle_complete: u32,
    pub distress_complete: u32,
    pub passenger_complete: u32,
}

impl ScenarioProgress {
    pub const fn new(scenario: &Scenario, game: &Game) -> Self {
        Self {
            scenario_id: scenario.id,
            starting_credits: game.ship.credits,
            trades_at_start: game.stats.trades_completed,
            missions_at_start: game.stats.missions_completed,
            smuggle_complete: 0,
            distress_complete: 0,
            passenger_complete: 0,
        }
    }
}

/// Check if a victory condition is met.
pub fn check_victory(
    condition: &VictoryCondition,
    game: &Game,
    progress: &ScenarioProgress,
) -> bool {
    match condition {
        VictoryCondition::EarnProfit(target) => {
            game.ship.credits - progress.starting_credits >= *target
        }
        VictoryCondition::ReachCredits(target) => game.ship.credits >= *target,
        VictoryCondition::CompleteTrades(n) => {
            game.stats.trades_completed - progress.trades_at_start >= *n
        }
        VictoryCondition::DeliverResource { resource, amount_kg } => {
            // Checked via mission completion tracking, simplified to credit check
            game.ship.cargo_amount(*resource) >= *amount_kg
        }
        VictoryCondition::CompleteMissions(n) => {
            game.stats.missions_completed - progress.missions_at_start >= *n
        }
        VictoryCondition::CompletePassengerMissions(n) => progress.passenger_complete >= *n,
        VictoryCondition::VisitStations(n) => game.stats.bodies_visited.len() as u32 >= *n,
        VictoryCondition::VisitAllStations => {
            let inhabited = game.system.inhabited_indices().len();
            game.stats.bodies_visited.len() >= inhabited
        }
        VictoryCondition::InstallModules(n) => game.ship.modules.len() as u32 >= *n,
        VictoryCondition::PurchaseUpgrade => {
            game.stats.upgrades_purchased > 0
                || game.ship.engine_level > 1
                || game.ship.fuel_tank_level > 1
                || game.ship.cargo_level > 1
                || game.ship.nav_level > 1
        }
        VictoryCondition::BuyShip => game.stats.ships_bought > 0,
        VictoryCondition::CompleteSmugglingRuns(n) => progress.smuggle_complete >= *n,
        VictoryCondition::CompleteDistressMissions(n) => progress.distress_complete >= *n,
        VictoryCondition::HoldResource { amount_kg } => {
            game.ship.cargo.iter().any(|c| c.amount_kg >= *amount_kg)
        }
        VictoryCondition::TimedDelivery { resource: _, amount_kg: _, days } => {
            // Time-based: check if still within time limit
            game.time <= *days * 86_400.0
        }
        VictoryCondition::SurviveToAge(age) => game.player_age.bio_age_years() >= *age,
        VictoryCondition::All(conditions) => {
            conditions.iter().all(|c| check_victory(c, game, progress))
        }
        VictoryCondition::Any(conditions) => {
            conditions.iter().any(|c| check_victory(c, game, progress))
        }
    }
}

/// Get the first N scenarios (building up over time).
pub fn get_scenarios() -> Vec<Scenario> {
    vec![
        Scenario {
            id: 1,
            title: "First Steps",
            briefing: "Welcome to the solar system, trader. Your uncle left you a beat-up shuttle and a dream. Earn 5,000 credits profit to prove yourself.",
            victory: VictoryCondition::EarnProfit(5_000.0),
            system_size: SystemSize::Tutorial,
            play_time: PlayTime::Short,
            starting: StartingConditions::default(),
            is_tutorial: true,
            seed_offset: 0,
        },
        Scenario {
            id: 2,
            title: "The Milk Run",
            briefing: "A simple route between two stations. Buy low, sell high — the oldest trick in the book.",
            victory: VictoryCondition::CompleteTrades(3),
            system_size: SystemSize::Tutorial,
            play_time: PlayTime::Short,
            starting: StartingConditions { credits: 8_000.0, ..StartingConditions::default() },
            is_tutorial: false,
            seed_offset: 1,
        },
        Scenario {
            id: 3,
            title: "Water Carrier",
            briefing: "The ice harvesters need a reliable water supplier. Deliver 500 kg of Water.",
            victory: VictoryCondition::DeliverResource { resource: Resource::Water, amount_kg: 500.0 },
            system_size: SystemSize::Small,
            play_time: PlayTime::Short,
            starting: StartingConditions { credits: 12_000.0, ..StartingConditions::default() },
            is_tutorial: false,
            seed_offset: 2,
        },
        Scenario {
            id: 4,
            title: "Express Delivery",
            briefing: "Time-sensitive cargo needs to reach its destination. You have 60 days.",
            victory: VictoryCondition::TimedDelivery { resource: Resource::Pharmaceuticals, amount_kg: 200.0, days: 60.0 },
            system_size: SystemSize::Small,
            play_time: PlayTime::Short,
            starting: StartingConditions {
                credits: 15_000.0,
                preloaded_cargo: vec![(Resource::Pharmaceuticals, 200.0)],
                ..StartingConditions::default()
            },
            is_tutorial: false,
            seed_offset: 3,
        },
        Scenario {
            id: 5,
            title: "Passenger Run",
            briefing: "Three VIPs need transport. Keep them happy and get paid.",
            victory: VictoryCondition::CompletePassengerMissions(3),
            system_size: SystemSize::Small,
            play_time: PlayTime::Short,
            starting: StartingConditions {
                credits: 10_000.0,
                modules: vec![(ModuleType::PassengerBerth, 1)],
                ..StartingConditions::default()
            },
            is_tutorial: false,
            seed_offset: 4,
        },
        Scenario {
            id: 6,
            title: "Fuel Crisis",
            briefing: "Your ship barely has enough fuel. Make every burn count.",
            victory: VictoryCondition::ReachCredits(25_000.0),
            system_size: SystemSize::Small,
            play_time: PlayTime::Short,
            starting: StartingConditions { credits: 5_000.0, fuel_fraction: 0.1, ..StartingConditions::default() },
            is_tutorial: false,
            seed_offset: 5,
        },
        Scenario {
            id: 7,
            title: "Market Watcher",
            briefing: "Prices fluctuate with supply and demand. Learn to read the market.",
            victory: VictoryCondition::ReachCredits(30_000.0),
            system_size: SystemSize::Small,
            play_time: PlayTime::Medium,
            starting: StartingConditions::default(),
            is_tutorial: false,
            seed_offset: 6,
        },
        Scenario {
            id: 8,
            title: "The Long Haul",
            briefing: "The outer stations pay premium prices, but the journey is costly.",
            victory: VictoryCondition::CompleteTrades(1),
            system_size: SystemSize::Medium,
            play_time: PlayTime::Medium,
            starting: StartingConditions { credits: 12_000.0, engine_level: 2, ..StartingConditions::default() },
            is_tutorial: false,
            seed_offset: 7,
        },
        Scenario {
            id: 9,
            title: "Helping Hand",
            briefing: "Distress signals are coming in. Someone needs your help.",
            victory: VictoryCondition::CompleteDistressMissions(2),
            system_size: SystemSize::Small,
            play_time: PlayTime::Medium,
            starting: StartingConditions { credits: 15_000.0, ..StartingConditions::default() },
            is_tutorial: false,
            seed_offset: 8,
        },
        Scenario {
            id: 10,
            title: "First Upgrade",
            briefing: "Your old shuttle is showing its age. Time to invest in improvements.",
            victory: VictoryCondition::PurchaseUpgrade,
            system_size: SystemSize::Small,
            play_time: PlayTime::Medium,
            starting: StartingConditions { credits: 20_000.0, ..StartingConditions::default() },
            is_tutorial: false,
            seed_offset: 9,
        },
    ]
}

/// Total number of scenarios designed.
pub const TOTAL_SCENARIOS: u32 = 100;

/// Format a victory condition as a human-readable goal string.
pub fn victory_description(condition: &VictoryCondition) -> String {
    match condition {
        VictoryCondition::EarnProfit(n) => format!("Earn {n:.0} cr profit"),
        VictoryCondition::ReachCredits(n) => format!("Reach {n:.0} credits"),
        VictoryCondition::CompleteTrades(n) => format!("Complete {n} profitable trades"),
        VictoryCondition::DeliverResource { resource, amount_kg } => {
            format!("Deliver {amount_kg:.0} kg of {}", resource.name())
        }
        VictoryCondition::CompleteMissions(n) => format!("Complete {n} missions"),
        VictoryCondition::CompletePassengerMissions(n) => {
            format!("Complete {n} passenger missions")
        }
        VictoryCondition::VisitStations(n) => format!("Visit {n} stations"),
        VictoryCondition::VisitAllStations => "Visit every station".to_string(),
        VictoryCondition::InstallModules(n) => format!("Install {n} different modules"),
        VictoryCondition::PurchaseUpgrade => "Purchase any upgrade".to_string(),
        VictoryCondition::BuyShip => "Buy a new ship".to_string(),
        VictoryCondition::CompleteSmugglingRuns(n) => format!("Complete {n} smuggling runs"),
        VictoryCondition::CompleteDistressMissions(n) => format!("Complete {n} distress missions"),
        VictoryCondition::HoldResource { amount_kg } => {
            format!("Hold {amount_kg:.0} kg of one resource")
        }
        VictoryCondition::TimedDelivery { resource, amount_kg, days } => {
            format!("Deliver {amount_kg:.0} kg {} within {days:.0} days", resource.name())
        }
        VictoryCondition::SurviveToAge(age) => format!("Survive to age {age:.0}"),
        VictoryCondition::All(conditions) => {
            let parts: Vec<_> = conditions.iter().map(victory_description).collect();
            parts.join(" AND ")
        }
        VictoryCondition::Any(conditions) => {
            let parts: Vec<_> = conditions.iter().map(victory_description).collect();
            parts.join(" OR ")
        }
    }
}

#[cfg(test)]
#[allow(clippy::float_cmp)]
mod tests {
    use super::*;

    #[test]
    fn test_scenarios_have_unique_ids() {
        let scenarios = get_scenarios();
        let mut ids: Vec<u32> = scenarios.iter().map(|s| s.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), scenarios.len());
    }

    #[test]
    fn test_scenario_1_is_tutorial() {
        let scenarios = get_scenarios();
        assert!(scenarios[0].is_tutorial);
        assert_eq!(scenarios[0].id, 1);
    }

    #[test]
    fn test_scenarios_sequential_ids() {
        let scenarios = get_scenarios();
        for (i, s) in scenarios.iter().enumerate() {
            assert_eq!(s.id, (i + 1) as u32);
        }
    }

    #[test]
    fn test_victory_description_all_types() {
        let conditions = vec![
            VictoryCondition::EarnProfit(5000.0),
            VictoryCondition::ReachCredits(50000.0),
            VictoryCondition::CompleteTrades(3),
            VictoryCondition::DeliverResource { resource: Resource::Water, amount_kg: 500.0 },
            VictoryCondition::CompleteMissions(5),
            VictoryCondition::CompletePassengerMissions(3),
            VictoryCondition::VisitStations(4),
            VictoryCondition::VisitAllStations,
            VictoryCondition::InstallModules(3),
            VictoryCondition::PurchaseUpgrade,
            VictoryCondition::BuyShip,
            VictoryCondition::CompleteSmugglingRuns(3),
            VictoryCondition::CompleteDistressMissions(2),
            VictoryCondition::HoldResource { amount_kg: 800.0 },
            VictoryCondition::TimedDelivery {
                resource: Resource::Pharmaceuticals,
                amount_kg: 200.0,
                days: 60.0,
            },
            VictoryCondition::SurviveToAge(65.0),
        ];
        for c in &conditions {
            let desc = victory_description(c);
            assert!(!desc.is_empty());
        }
    }

    #[test]
    fn test_victory_description_composite() {
        let all = VictoryCondition::All(vec![
            VictoryCondition::ReachCredits(100.0),
            VictoryCondition::CompleteTrades(1),
        ]);
        let desc = victory_description(&all);
        assert!(desc.contains("AND"));

        let any = VictoryCondition::Any(vec![
            VictoryCondition::ReachCredits(100.0),
            VictoryCondition::CompleteTrades(1),
        ]);
        let desc = victory_description(&any);
        assert!(desc.contains("OR"));
    }

    #[test]
    fn test_check_victory_earn_profit() {
        let game = Game::new_tutorial();
        let scenario = &get_scenarios()[0];
        let mut progress = ScenarioProgress::new(scenario, &game);
        progress.starting_credits = 10_000.0;
        // Game starts with 15k, so profit = 5k
        assert!(check_victory(&VictoryCondition::EarnProfit(5_000.0), &game, &progress));
        assert!(!check_victory(&VictoryCondition::EarnProfit(50_000.0), &game, &progress));
    }

    #[test]
    fn test_check_victory_reach_credits() {
        let game = Game::new_tutorial();
        assert!(check_victory(
            &VictoryCondition::ReachCredits(10_000.0),
            &game,
            &ScenarioProgress::new(&get_scenarios()[0], &game),
        ));
    }

    #[test]
    fn test_check_victory_complete_trades() {
        let game = Game::new_tutorial();
        let progress = ScenarioProgress::new(&get_scenarios()[0], &game);
        assert!(!check_victory(&VictoryCondition::CompleteTrades(1), &game, &progress));
    }

    #[test]
    fn test_check_victory_visit_stations() {
        let game = Game::new_tutorial();
        let progress = ScenarioProgress::new(&get_scenarios()[0], &game);
        // Tutorial starts with 1 visited body
        assert!(check_victory(&VictoryCondition::VisitStations(1), &game, &progress));
        assert!(!check_victory(&VictoryCondition::VisitStations(10), &game, &progress));
    }

    #[test]
    fn test_check_victory_purchase_upgrade() {
        let game = Game::new_tutorial();
        let progress = ScenarioProgress::new(&get_scenarios()[0], &game);
        assert!(!check_victory(&VictoryCondition::PurchaseUpgrade, &game, &progress));
    }

    #[test]
    fn test_check_victory_all_and_any() {
        let game = Game::new_tutorial();
        let progress = ScenarioProgress::new(&get_scenarios()[0], &game);

        let all = VictoryCondition::All(vec![
            VictoryCondition::VisitStations(1),
            VictoryCondition::ReachCredits(10_000.0),
        ]);
        assert!(check_victory(&all, &game, &progress));

        let all_fail = VictoryCondition::All(vec![
            VictoryCondition::VisitStations(1),
            VictoryCondition::ReachCredits(1_000_000.0),
        ]);
        assert!(!check_victory(&all_fail, &game, &progress));

        let any = VictoryCondition::Any(vec![
            VictoryCondition::VisitStations(100),
            VictoryCondition::ReachCredits(10_000.0),
        ]);
        assert!(check_victory(&any, &game, &progress));
    }

    #[test]
    fn test_check_victory_modules_and_ship() {
        let game = Game::new_tutorial();
        let progress = ScenarioProgress::new(&get_scenarios()[0], &game);
        assert!(!check_victory(&VictoryCondition::InstallModules(1), &game, &progress));
        assert!(!check_victory(&VictoryCondition::BuyShip, &game, &progress));
    }

    #[test]
    fn test_check_victory_hold_resource() {
        let mut game = Game::new_tutorial();
        let progress = ScenarioProgress::new(&get_scenarios()[0], &game);
        assert!(!check_victory(
            &VictoryCondition::HoldResource { amount_kg: 100.0 },
            &game,
            &progress
        ));
        game.ship.add_cargo(Resource::Water, 200.0);
        assert!(check_victory(
            &VictoryCondition::HoldResource { amount_kg: 100.0 },
            &game,
            &progress
        ));
    }

    #[test]
    fn test_check_victory_timed_delivery() {
        let game = Game::new_tutorial();
        let progress = ScenarioProgress::new(&get_scenarios()[0], &game);
        // Game starts at time 0, so within 60 days
        assert!(check_victory(
            &VictoryCondition::TimedDelivery {
                resource: Resource::Water,
                amount_kg: 100.0,
                days: 60.0
            },
            &game,
            &progress,
        ));
    }

    #[test]
    fn test_check_victory_survive_to_age() {
        let game = Game::new_tutorial();
        let progress = ScenarioProgress::new(&get_scenarios()[0], &game);
        assert!(!check_victory(&VictoryCondition::SurviveToAge(65.0), &game, &progress));
        assert!(check_victory(&VictoryCondition::SurviveToAge(20.0), &game, &progress));
    }

    #[test]
    fn test_check_victory_mission_types() {
        let game = Game::new_tutorial();
        let progress = ScenarioProgress::new(&get_scenarios()[0], &game);
        assert!(!check_victory(&VictoryCondition::CompleteMissions(1), &game, &progress));
        assert!(!check_victory(&VictoryCondition::CompletePassengerMissions(1), &game, &progress));
        assert!(!check_victory(&VictoryCondition::CompleteSmugglingRuns(1), &game, &progress));
        assert!(!check_victory(&VictoryCondition::CompleteDistressMissions(1), &game, &progress));
    }

    #[test]
    fn test_check_victory_visit_all_stations() {
        let game = Game::new_tutorial();
        let progress = ScenarioProgress::new(&get_scenarios()[0], &game);
        // Only visited 1 station, tutorial has 3
        assert!(!check_victory(&VictoryCondition::VisitAllStations, &game, &progress));
    }

    #[test]
    fn test_system_size_body_count_hint() {
        let (min, max) = SystemSize::Tutorial.body_count_hint();
        assert_eq!(min, 4);
        assert_eq!(max, 4);
        let (min, max) = SystemSize::Small.body_count_hint();
        assert!(min >= 6);
        assert!(max <= 10);
        let (min, max) = SystemSize::Medium.body_count_hint();
        assert!(min >= 12);
        assert!(max <= 20);
        let (min, max) = SystemSize::Large.body_count_hint();
        assert!(min >= 25);
        assert!(max <= 35);
        let (min, max) = SystemSize::Huge.body_count_hint();
        assert!(min >= 40);
        assert!(max >= 50);
    }

    #[test]
    fn test_play_time_labels() {
        assert_eq!(PlayTime::Short.label(), "5-15 min");
        assert_eq!(PlayTime::Medium.label(), "15-45 min");
        assert_eq!(PlayTime::Long.label(), "45-90 min");
        assert_eq!(PlayTime::Epic.label(), "90+ min");
    }

    #[test]
    fn test_starting_conditions_default() {
        let sc = StartingConditions::default();
        assert_eq!(sc.ship_class, ShipClass::Shuttle);
        assert_eq!(sc.credits, 10_000.0);
        assert_eq!(sc.engine_level, 1);
        assert!(sc.modules.is_empty());
    }

    #[test]
    fn test_scenario_progress_new() {
        let game = Game::new_tutorial();
        let scenario = &get_scenarios()[0];
        let progress = ScenarioProgress::new(scenario, &game);
        assert_eq!(progress.scenario_id, 1);
        assert_eq!(progress.starting_credits, game.ship.credits);
    }

    #[test]
    fn test_deliver_resource_victory() {
        let mut game = Game::new_tutorial();
        let progress = ScenarioProgress::new(&get_scenarios()[0], &game);
        let cond =
            VictoryCondition::DeliverResource { resource: Resource::Water, amount_kg: 100.0 };
        assert!(!check_victory(&cond, &game, &progress));
        game.ship.add_cargo(Resource::Water, 150.0);
        assert!(check_victory(&cond, &game, &progress));
    }
}
