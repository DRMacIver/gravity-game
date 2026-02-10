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
#[allow(missing_docs)]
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
#[allow(missing_docs)]
pub struct ScenarioProgress {
    pub scenario_id: u32,
    pub starting_credits: f64,
    pub trades_at_start: u32,
    pub missions_at_start: u32,
    pub smuggle_complete: u32,
    pub distress_complete: u32,
    pub passenger_complete: u32,
}

#[allow(missing_docs)]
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
        VictoryCondition::TimedDelivery { resource, amount_kg, days } => {
            // Must hold the required cargo AND be within the time limit
            game.ship.cargo_amount(*resource) >= *amount_kg && game.time <= *days * 86_400.0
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

/// Get all 100 scenarios.
pub fn get_scenarios() -> Vec<Scenario> {
    vec![
        // ===== Tier 1: Tutorial & Basics (1-10) =====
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
        // ===== Tier 2: Trading Fundamentals (11-25) =====
        Scenario {
            id: 11,
            title: "Supply Chain",
            briefing: "The refinery needs ore, and the factory needs metals. Connect the dots.",
            victory: VictoryCondition::All(vec![
                VictoryCondition::CompleteTrades(3),
                VictoryCondition::VisitStations(3),
            ]),
            system_size: SystemSize::Medium,
            play_time: PlayTime::Medium,
            starting: StartingConditions { credits: 15_000.0, ..StartingConditions::default() },
            is_tutorial: false,
            seed_offset: 10,
        },
        Scenario {
            id: 12,
            title: "Arbitrage",
            briefing: "Two stations are pricing the same goods wildly differently. Exploit the gap before it closes.",
            victory: VictoryCondition::EarnProfit(50_000.0),
            system_size: SystemSize::Medium,
            play_time: PlayTime::Medium,
            starting: StartingConditions { credits: 10_000.0, ..StartingConditions::default() },
            is_tutorial: false,
            seed_offset: 11,
        },
        Scenario {
            id: 13,
            title: "The Smuggler's Dilemma",
            briefing: "Smuggling pays well, but getting caught means losing everything. How much risk can you stomach?",
            victory: VictoryCondition::CompleteSmugglingRuns(3),
            system_size: SystemSize::Medium,
            play_time: PlayTime::Medium,
            starting: StartingConditions { credits: 10_000.0, ..StartingConditions::default() },
            is_tutorial: false,
            seed_offset: 12,
        },
        Scenario {
            id: 14,
            title: "Commodity King",
            briefing: "Corner the market on a single resource. Buy it all up and control the price.",
            victory: VictoryCondition::HoldResource { amount_kg: 800.0 },
            system_size: SystemSize::Medium,
            play_time: PlayTime::Medium,
            starting: StartingConditions { credits: 20_000.0, cargo_level: 2, ..StartingConditions::default() },
            is_tutorial: false,
            seed_offset: 13,
        },
        Scenario {
            id: 15,
            title: "The Broker",
            briefing: "News travels slowly between stations. You know prices others don't. Use that advantage.",
            victory: VictoryCondition::ReachCredits(75_000.0),
            system_size: SystemSize::Medium,
            play_time: PlayTime::Medium,
            starting: StartingConditions {
                credits: 15_000.0,
                modules: vec![(ModuleType::Radio, 1)],
                ..StartingConditions::default()
            },
            is_tutorial: false,
            seed_offset: 14,
        },
        Scenario {
            id: 16,
            title: "Bidding War",
            briefing: "Two rival colonies both need Electronics desperately. Play them against each other.",
            victory: VictoryCondition::All(vec![
                VictoryCondition::EarnProfit(20_000.0),
                VictoryCondition::CompleteTrades(2),
            ]),
            system_size: SystemSize::Small,
            play_time: PlayTime::Medium,
            starting: StartingConditions { credits: 20_000.0, ..StartingConditions::default() },
            is_tutorial: false,
            seed_offset: 15,
        },
        Scenario {
            id: 17,
            title: "Recession",
            briefing: "The economy is in freefall. Prices are dropping everywhere. Find opportunity in chaos.",
            victory: VictoryCondition::ReachCredits(60_000.0),
            system_size: SystemSize::Medium,
            play_time: PlayTime::Medium,
            starting: StartingConditions { credits: 30_000.0, ..StartingConditions::default() },
            is_tutorial: false,
            seed_offset: 16,
        },
        Scenario {
            id: 18,
            title: "Boom Town",
            briefing: "A new colony has just been founded. They need everything and have mining wealth to pay for it.",
            victory: VictoryCondition::All(vec![
                VictoryCondition::CompleteTrades(5),
                VictoryCondition::VisitStations(3),
            ]),
            system_size: SystemSize::Medium,
            play_time: PlayTime::Medium,
            starting: StartingConditions { credits: 15_000.0, ..StartingConditions::default() },
            is_tutorial: false,
            seed_offset: 17,
        },
        Scenario {
            id: 19,
            title: "Trade Route Pioneer",
            briefing: "No one's mapped the trade routes in this system yet. Find the most profitable loops.",
            victory: VictoryCondition::All(vec![
                VictoryCondition::CompleteTrades(6),
                VictoryCondition::EarnProfit(30_000.0),
            ]),
            system_size: SystemSize::Medium,
            play_time: PlayTime::Medium,
            starting: StartingConditions { credits: 15_000.0, ..StartingConditions::default() },
            is_tutorial: false,
            seed_offset: 18,
        },
        Scenario {
            id: 20,
            title: "Luxury Goods Express",
            briefing: "The outer colonies are starved for luxury items. Premium cargo, premium prices, premium risk.",
            victory: VictoryCondition::All(vec![
                VictoryCondition::CompleteTrades(3),
                VictoryCondition::VisitStations(4),
            ]),
            system_size: SystemSize::Large,
            play_time: PlayTime::Medium,
            starting: StartingConditions { credits: 25_000.0, engine_level: 2, ..StartingConditions::default() },
            is_tutorial: false,
            seed_offset: 19,
        },
        Scenario {
            id: 21,
            title: "The Middleman",
            briefing: "You don't mine. You don't manufacture. You connect the people who do.",
            victory: VictoryCondition::EarnProfit(100_000.0),
            system_size: SystemSize::Large,
            play_time: PlayTime::Long,
            starting: StartingConditions { credits: 10_000.0, ..StartingConditions::default() },
            is_tutorial: false,
            seed_offset: 20,
        },
        Scenario {
            id: 22,
            title: "Emergency Supplies",
            briefing: "A plague has hit the outer colonies. They need Pharmaceuticals, yesterday.",
            victory: VictoryCondition::TimedDelivery { resource: Resource::Pharmaceuticals, amount_kg: 500.0, days: 120.0 },
            system_size: SystemSize::Medium,
            play_time: PlayTime::Medium,
            starting: StartingConditions {
                credits: 20_000.0,
                engine_level: 2,
                preloaded_cargo: vec![(Resource::Pharmaceuticals, 200.0)],
                ..StartingConditions::default()
            },
            is_tutorial: false,
            seed_offset: 21,
        },
        Scenario {
            id: 23,
            title: "Data Courier",
            briefing: "Research stations need data transfers. High-tech, low-mass, high-value.",
            victory: VictoryCondition::All(vec![
                VictoryCondition::DeliverResource { resource: Resource::Data, amount_kg: 100.0 },
                VictoryCondition::VisitStations(4),
            ]),
            system_size: SystemSize::Large,
            play_time: PlayTime::Long,
            starting: StartingConditions { credits: 15_000.0, ..StartingConditions::default() },
            is_tutorial: false,
            seed_offset: 22,
        },
        Scenario {
            id: 24,
            title: "Trade War",
            briefing: "Two factions are in a trade embargo. Goods that cross the line are worth a fortune.",
            victory: VictoryCondition::EarnProfit(80_000.0),
            system_size: SystemSize::Medium,
            play_time: PlayTime::Long,
            starting: StartingConditions { credits: 15_000.0, ..StartingConditions::default() },
            is_tutorial: false,
            seed_offset: 23,
        },
        Scenario {
            id: 25,
            title: "The Tycoon",
            briefing: "Build a trading empire from nothing. Start broke, end rich.",
            victory: VictoryCondition::ReachCredits(200_000.0),
            system_size: SystemSize::Large,
            play_time: PlayTime::Long,
            starting: StartingConditions { credits: 5_000.0, ..StartingConditions::default() },
            is_tutorial: false,
            seed_offset: 24,
        },
        // ===== Tier 3: Navigation & Orbital Mechanics (26-40) =====
        Scenario {
            id: 26,
            title: "Orbital Patience",
            briefing: "The best transfers come to those who wait. Time your departure for maximum efficiency.",
            victory: VictoryCondition::All(vec![
                VictoryCondition::CompleteTrades(2),
                VictoryCondition::EarnProfit(10_000.0),
            ]),
            system_size: SystemSize::Small,
            play_time: PlayTime::Short,
            starting: StartingConditions { credits: 15_000.0, ..StartingConditions::default() },
            is_tutorial: false,
            seed_offset: 25,
        },
        Scenario {
            id: 27,
            title: "The Inner Circuit",
            briefing: "Stay close to the sun. The inner system is small, fast, and hot.",
            victory: VictoryCondition::VisitStations(4),
            system_size: SystemSize::Medium,
            play_time: PlayTime::Medium,
            starting: StartingConditions {
                credits: 15_000.0,
                modules: vec![(ModuleType::RadiationShield, 1)],
                ..StartingConditions::default()
            },
            is_tutorial: false,
            seed_offset: 26,
        },
        Scenario {
            id: 28,
            title: "The Grand Tour",
            briefing: "Visit every inhabited body in the system. A true explorer's challenge.",
            victory: VictoryCondition::VisitAllStations,
            system_size: SystemSize::Medium,
            play_time: PlayTime::Long,
            starting: StartingConditions { credits: 25_000.0, engine_level: 2, ..StartingConditions::default() },
            is_tutorial: false,
            seed_offset: 27,
        },
        Scenario {
            id: 29,
            title: "Slingshot 101",
            briefing: "Why burn fuel when gravity can do the work? Use a gas giant's gravity to change your course.",
            victory: VictoryCondition::All(vec![
                VictoryCondition::VisitStations(3),
                VictoryCondition::EarnProfit(15_000.0),
            ]),
            system_size: SystemSize::Medium,
            play_time: PlayTime::Medium,
            starting: StartingConditions { credits: 15_000.0, ..StartingConditions::default() },
            is_tutorial: false,
            seed_offset: 28,
        },
        Scenario {
            id: 30,
            title: "Minimum Fuel Challenge",
            briefing: "Your fuel gauges are broken — you can only see how much you've used. Use as little as possible.",
            victory: VictoryCondition::All(vec![
                VictoryCondition::VisitStations(3),
                VictoryCondition::EarnProfit(15_000.0),
            ]),
            system_size: SystemSize::Medium,
            play_time: PlayTime::Medium,
            starting: StartingConditions { credits: 10_000.0, ..StartingConditions::default() },
            is_tutorial: false,
            seed_offset: 29,
        },
        Scenario {
            id: 31,
            title: "Racing the Clock",
            briefing: "A contract: pick up cargo, deliver it. You have 30 days. Go.",
            victory: VictoryCondition::TimedDelivery { resource: Resource::Electronics, amount_kg: 150.0, days: 30.0 },
            system_size: SystemSize::Small,
            play_time: PlayTime::Short,
            starting: StartingConditions {
                credits: 15_000.0,
                engine_level: 2,
                preloaded_cargo: vec![(Resource::Electronics, 150.0)],
                ..StartingConditions::default()
            },
            is_tutorial: false,
            seed_offset: 30,
        },
        Scenario {
            id: 32,
            title: "Belt Runner",
            briefing: "Navigate the asteroid belt. Stations here are small, close together, and hard to reach from outside.",
            victory: VictoryCondition::EarnProfit(40_000.0),
            system_size: SystemSize::Large,
            play_time: PlayTime::Medium,
            starting: StartingConditions { credits: 10_000.0, ..StartingConditions::default() },
            is_tutorial: false,
            seed_offset: 31,
        },
        Scenario {
            id: 33,
            title: "Sun Diver",
            briefing: "The innermost stations orbit dangerously close to the star. The rewards match the risk.",
            victory: VictoryCondition::All(vec![
                VictoryCondition::VisitStations(3),
                VictoryCondition::EarnProfit(25_000.0),
            ]),
            system_size: SystemSize::Medium,
            play_time: PlayTime::Medium,
            starting: StartingConditions {
                credits: 20_000.0,
                modules: vec![(ModuleType::RadiationShield, 2)],
                ..StartingConditions::default()
            },
            is_tutorial: false,
            seed_offset: 32,
        },
        Scenario {
            id: 34,
            title: "Moon Hopper",
            briefing: "A gas giant's moons form their own mini-system. Trade between them without leaving orbit.",
            victory: VictoryCondition::All(vec![
                VictoryCondition::VisitStations(4),
                VictoryCondition::EarnProfit(30_000.0),
            ]),
            system_size: SystemSize::Medium,
            play_time: PlayTime::Medium,
            starting: StartingConditions { credits: 10_000.0, ..StartingConditions::default() },
            is_tutorial: false,
            seed_offset: 33,
        },
        Scenario {
            id: 35,
            title: "Gravity Well",
            briefing: "Use the sun's gravity as a slingshot to reach the outer system on a shoestring fuel budget.",
            victory: VictoryCondition::VisitStations(5),
            system_size: SystemSize::Large,
            play_time: PlayTime::Long,
            starting: StartingConditions { credits: 15_000.0, ..StartingConditions::default() },
            is_tutorial: false,
            seed_offset: 34,
        },
        Scenario {
            id: 36,
            title: "Return Trip",
            briefing: "Getting there is only half the challenge. You also need to get back.",
            victory: VictoryCondition::All(vec![
                VictoryCondition::VisitStations(4),
                VictoryCondition::EarnProfit(20_000.0),
            ]),
            system_size: SystemSize::Large,
            play_time: PlayTime::Long,
            starting: StartingConditions { credits: 20_000.0, ..StartingConditions::default() },
            is_tutorial: false,
            seed_offset: 35,
        },
        Scenario {
            id: 37,
            title: "The Detour",
            briefing: "Sometimes the fastest route isn't direct. A gravity assist might save days.",
            victory: VictoryCondition::All(vec![
                VictoryCondition::CompleteTrades(3),
                VictoryCondition::VisitStations(4),
            ]),
            system_size: SystemSize::Medium,
            play_time: PlayTime::Medium,
            starting: StartingConditions { credits: 15_000.0, engine_level: 2, ..StartingConditions::default() },
            is_tutorial: false,
            seed_offset: 36,
        },
        Scenario {
            id: 38,
            title: "Comet Catcher",
            briefing: "A high-value research target is on an eccentric orbit. Timing is everything.",
            victory: VictoryCondition::All(vec![
                VictoryCondition::CompleteTrades(2),
                VictoryCondition::VisitStations(3),
            ]),
            system_size: SystemSize::Medium,
            play_time: PlayTime::Medium,
            starting: StartingConditions { credits: 20_000.0, engine_level: 2, ..StartingConditions::default() },
            is_tutorial: false,
            seed_offset: 37,
        },
        Scenario {
            id: 39,
            title: "Three-Body Tango",
            briefing: "Three stations in shifting orbits. Their relative positions keep changing.",
            victory: VictoryCondition::VisitStations(3),
            system_size: SystemSize::Small,
            play_time: PlayTime::Medium,
            starting: StartingConditions { credits: 15_000.0, fuel_fraction: 0.5, ..StartingConditions::default() },
            is_tutorial: false,
            seed_offset: 38,
        },
        Scenario {
            id: 40,
            title: "The Navigator's Trial",
            briefing: "Complete 5 fuel-efficient transfers. Prove you're the best pilot in the system.",
            victory: VictoryCondition::All(vec![
                VictoryCondition::CompleteTrades(5),
                VictoryCondition::VisitStations(5),
            ]),
            system_size: SystemSize::Large,
            play_time: PlayTime::Long,
            starting: StartingConditions { credits: 25_000.0, engine_level: 2, ..StartingConditions::default() },
            is_tutorial: false,
            seed_offset: 39,
        },
        // ===== Tier 4: Ship Customisation & Upgrades (41-55) =====
        Scenario {
            id: 41,
            title: "The Retrofit",
            briefing: "Your ship needs work. Earn enough to upgrade, then prove the investment was worth it.",
            victory: VictoryCondition::All(vec![
                VictoryCondition::PurchaseUpgrade,
                VictoryCondition::EarnProfit(20_000.0),
            ]),
            system_size: SystemSize::Medium,
            play_time: PlayTime::Medium,
            starting: StartingConditions { credits: 15_000.0, ..StartingConditions::default() },
            is_tutorial: false,
            seed_offset: 40,
        },
        Scenario {
            id: 42,
            title: "Mining Prospector",
            briefing: "Rich asteroids are out there, full of rare metals. If only you had the right equipment...",
            victory: VictoryCondition::All(vec![
                VictoryCondition::EarnProfit(40_000.0),
                VictoryCondition::VisitStations(4),
            ]),
            system_size: SystemSize::Large,
            play_time: PlayTime::Medium,
            starting: StartingConditions {
                credits: 10_000.0,
                modules: vec![(ModuleType::MiningRig, 1)],
                ..StartingConditions::default()
            },
            is_tutorial: false,
            seed_offset: 41,
        },
        Scenario {
            id: 43,
            title: "Passenger Liner",
            briefing: "Outfit your ship for passengers. Comfort pays well out here.",
            victory: VictoryCondition::CompletePassengerMissions(5),
            system_size: SystemSize::Medium,
            play_time: PlayTime::Medium,
            starting: StartingConditions {
                credits: 15_000.0,
                modules: vec![(ModuleType::PassengerBerth, 1)],
                ..StartingConditions::default()
            },
            is_tutorial: false,
            seed_offset: 42,
        },
        Scenario {
            id: 44,
            title: "The Custom Job",
            briefing: "Build the ship you want, not the ship you were given. Every module slot matters.",
            victory: VictoryCondition::InstallModules(5),
            system_size: SystemSize::Large,
            play_time: PlayTime::Long,
            starting: StartingConditions { credits: 30_000.0, ..StartingConditions::default() },
            is_tutorial: false,
            seed_offset: 43,
        },
        Scenario {
            id: 45,
            title: "Arms Dealer",
            briefing: "Not all cargo is welcome everywhere. Smuggling pays well for the daring.",
            victory: VictoryCondition::All(vec![
                VictoryCondition::CompleteSmugglingRuns(3),
                VictoryCondition::EarnProfit(80_000.0),
            ]),
            system_size: SystemSize::Medium,
            play_time: PlayTime::Long,
            starting: StartingConditions {
                credits: 15_000.0,
                modules: vec![(ModuleType::SmugglerHold, 1)],
                ..StartingConditions::default()
            },
            is_tutorial: false,
            seed_offset: 44,
        },
        Scenario {
            id: 46,
            title: "The Surveyor",
            briefing: "Map the system. Your radar reveals what's hidden beyond visual range.",
            victory: VictoryCondition::VisitStations(6),
            system_size: SystemSize::Large,
            play_time: PlayTime::Medium,
            starting: StartingConditions {
                credits: 15_000.0,
                modules: vec![(ModuleType::Radar, 1)],
                ..StartingConditions::default()
            },
            is_tutorial: false,
            seed_offset: 45,
        },
        Scenario {
            id: 47,
            title: "Ship Shopping",
            briefing: "Your starter ship is holding you back. It's time to trade up.",
            victory: VictoryCondition::All(vec![
                VictoryCondition::BuyShip,
                VictoryCondition::CompleteTrades(2),
            ]),
            system_size: SystemSize::Medium,
            play_time: PlayTime::Medium,
            starting: StartingConditions { credits: 40_000.0, ..StartingConditions::default() },
            is_tutorial: false,
            seed_offset: 46,
        },
        Scenario {
            id: 48,
            title: "Fleet of One",
            briefing: "Choosing the right ship for each job matters. A hauler for cargo, a courier for speed.",
            victory: VictoryCondition::All(vec![
                VictoryCondition::BuyShip,
                VictoryCondition::CompleteMissions(3),
            ]),
            system_size: SystemSize::Large,
            play_time: PlayTime::Long,
            starting: StartingConditions { credits: 60_000.0, ..StartingConditions::default() },
            is_tutorial: false,
            seed_offset: 47,
        },
        Scenario {
            id: 49,
            title: "Cold Sleep Express",
            briefing: "Long transits age you. Cryopods can slow that down. But they're expensive...",
            victory: VictoryCondition::All(vec![
                VictoryCondition::SurviveToAge(30.0),
                VictoryCondition::EarnProfit(50_000.0),
            ]),
            system_size: SystemSize::Large,
            play_time: PlayTime::Medium,
            starting: StartingConditions {
                credits: 20_000.0,
                modules: vec![(ModuleType::Cryopod, 1)],
                ..StartingConditions::default()
            },
            is_tutorial: false,
            seed_offset: 48,
        },
        Scenario {
            id: 50,
            title: "Range Extender",
            briefing: "Your radio picks up prices from across the system. Knowledge is profit.",
            victory: VictoryCondition::All(vec![
                VictoryCondition::ReachCredits(60_000.0),
                VictoryCondition::CompleteTrades(5),
            ]),
            system_size: SystemSize::Large,
            play_time: PlayTime::Medium,
            starting: StartingConditions {
                credits: 20_000.0,
                modules: vec![(ModuleType::Radio, 2)],
                ..StartingConditions::default()
            },
            is_tutorial: false,
            seed_offset: 49,
        },
        Scenario {
            id: 51,
            title: "The Specialist",
            briefing: "Build a ship perfectly suited for one job. Jack of all trades, master of none? Not you.",
            victory: VictoryCondition::All(vec![
                VictoryCondition::InstallModules(3),
                VictoryCondition::EarnProfit(50_000.0),
            ]),
            system_size: SystemSize::Medium,
            play_time: PlayTime::Long,
            starting: StartingConditions { credits: 25_000.0, ..StartingConditions::default() },
            is_tutorial: false,
            seed_offset: 50,
        },
        Scenario {
            id: 52,
            title: "Radiation Runner",
            briefing: "The inner system hides the most valuable resources. But you'll need serious shielding.",
            victory: VictoryCondition::All(vec![
                VictoryCondition::VisitStations(4),
                VictoryCondition::EarnProfit(40_000.0),
            ]),
            system_size: SystemSize::Large,
            play_time: PlayTime::Long,
            starting: StartingConditions {
                credits: 30_000.0,
                modules: vec![(ModuleType::RadiationShield, 1)],
                ..StartingConditions::default()
            },
            is_tutorial: false,
            seed_offset: 51,
        },
        Scenario {
            id: 53,
            title: "The Mechanic",
            briefing: "Not every station can install every module. Plan your upgrade path carefully.",
            victory: VictoryCondition::All(vec![
                VictoryCondition::InstallModules(4),
                VictoryCondition::VisitStations(5),
            ]),
            system_size: SystemSize::Large,
            play_time: PlayTime::Long,
            starting: StartingConditions { credits: 40_000.0, ..StartingConditions::default() },
            is_tutorial: false,
            seed_offset: 52,
        },
        Scenario {
            id: 54,
            title: "Deep Space Hauler",
            briefing: "Max out your cargo capacity. The outer system needs bulk deliveries.",
            victory: VictoryCondition::All(vec![
                VictoryCondition::HoldResource { amount_kg: 2_000.0 },
                VictoryCondition::EarnProfit(60_000.0),
            ]),
            system_size: SystemSize::Large,
            play_time: PlayTime::Long,
            starting: StartingConditions { credits: 30_000.0, cargo_level: 2, ..StartingConditions::default() },
            is_tutorial: false,
            seed_offset: 53,
        },
        Scenario {
            id: 55,
            title: "Ship of Theseus",
            briefing: "Replace every component on your ship one by one. Is it even the same ship anymore?",
            victory: VictoryCondition::All(vec![
                VictoryCondition::PurchaseUpgrade,
                VictoryCondition::InstallModules(3),
                VictoryCondition::EarnProfit(40_000.0),
            ]),
            system_size: SystemSize::Large,
            play_time: PlayTime::Long,
            starting: StartingConditions { credits: 20_000.0, ..StartingConditions::default() },
            is_tutorial: false,
            seed_offset: 54,
        },
        // ===== Tier 5: Events, News & Living World (56-70) =====
        Scenario {
            id: 56,
            title: "Breaking News",
            briefing: "The news feed is buzzing. Every headline hides an opportunity for a savvy trader.",
            victory: VictoryCondition::All(vec![
                VictoryCondition::CompleteMissions(3),
                VictoryCondition::EarnProfit(30_000.0),
            ]),
            system_size: SystemSize::Medium,
            play_time: PlayTime::Medium,
            starting: StartingConditions {
                credits: 20_000.0,
                modules: vec![(ModuleType::Radio, 1)],
                ..StartingConditions::default()
            },
            is_tutorial: false,
            seed_offset: 55,
        },
        Scenario {
            id: 57,
            title: "First Contact Protocol",
            briefing: "Anomalous signals detected from the outer system. Investigate and report back.",
            victory: VictoryCondition::All(vec![
                VictoryCondition::VisitStations(6),
                VictoryCondition::EarnProfit(40_000.0),
            ]),
            system_size: SystemSize::Large,
            play_time: PlayTime::Long,
            starting: StartingConditions {
                credits: 20_000.0,
                engine_level: 2,
                modules: vec![(ModuleType::Radar, 2)],
                ..StartingConditions::default()
            },
            is_tutorial: false,
            seed_offset: 56,
        },
        Scenario {
            id: 58,
            title: "Political Tensions",
            briefing: "Two major colonies are on the brink of conflict. Stay informed, stay alive, stay profitable.",
            victory: VictoryCondition::EarnProfit(50_000.0),
            system_size: SystemSize::Large,
            play_time: PlayTime::Long,
            starting: StartingConditions { credits: 20_000.0, ..StartingConditions::default() },
            is_tutorial: false,
            seed_offset: 57,
        },
        Scenario {
            id: 59,
            title: "The Humanitarian",
            briefing: "A colony has been devastated by disaster. They need supplies, not profiteering.",
            victory: VictoryCondition::All(vec![
                VictoryCondition::CompleteDistressMissions(3),
                VictoryCondition::VisitStations(4),
            ]),
            system_size: SystemSize::Medium,
            play_time: PlayTime::Medium,
            starting: StartingConditions { credits: 30_000.0, cargo_level: 2, ..StartingConditions::default() },
            is_tutorial: false,
            seed_offset: 58,
        },
        Scenario {
            id: 60,
            title: "Tech Breakthrough",
            briefing: "Scientists are on the verge of a breakthrough. Deliver their research materials and witness history.",
            victory: VictoryCondition::All(vec![
                VictoryCondition::DeliverResource { resource: Resource::Data, amount_kg: 200.0 },
                VictoryCondition::DeliverResource { resource: Resource::Electronics, amount_kg: 300.0 },
            ]),
            system_size: SystemSize::Medium,
            play_time: PlayTime::Medium,
            starting: StartingConditions { credits: 20_000.0, ..StartingConditions::default() },
            is_tutorial: false,
            seed_offset: 59,
        },
        Scenario {
            id: 61,
            title: "Plague Ship",
            briefing: "Your last port had an outbreak. Nobody wants you docking. Find a quarantine station or wait it out.",
            victory: VictoryCondition::All(vec![
                VictoryCondition::VisitStations(2),
                VictoryCondition::EarnProfit(20_000.0),
            ]),
            system_size: SystemSize::Medium,
            play_time: PlayTime::Medium,
            starting: StartingConditions { credits: 15_000.0, fuel_fraction: 0.5, ..StartingConditions::default() },
            is_tutorial: false,
            seed_offset: 60,
        },
        Scenario {
            id: 62,
            title: "Course Correction",
            briefing: "You're en route when bad news hits: your destination just got hit by a meteor. Time to change plans.",
            victory: VictoryCondition::All(vec![
                VictoryCondition::CompleteTrades(2),
                VictoryCondition::EarnProfit(15_000.0),
            ]),
            system_size: SystemSize::Medium,
            play_time: PlayTime::Short,
            starting: StartingConditions { credits: 15_000.0, ..StartingConditions::default() },
            is_tutorial: false,
            seed_offset: 61,
        },
        Scenario {
            id: 63,
            title: "The Informant",
            briefing: "Someone on the news feed is sending coded messages. The prices they hint at are real.",
            victory: VictoryCondition::All(vec![
                VictoryCondition::CompleteTrades(5),
                VictoryCondition::EarnProfit(60_000.0),
            ]),
            system_size: SystemSize::Large,
            play_time: PlayTime::Long,
            starting: StartingConditions {
                credits: 20_000.0,
                modules: vec![(ModuleType::Radio, 2)],
                ..StartingConditions::default()
            },
            is_tutorial: false,
            seed_offset: 62,
        },
        Scenario {
            id: 64,
            title: "Evacuation",
            briefing: "A station is in danger. Evacuate as many civilians as you can.",
            victory: VictoryCondition::CompletePassengerMissions(6),
            system_size: SystemSize::Medium,
            play_time: PlayTime::Medium,
            starting: StartingConditions {
                credits: 15_000.0,
                modules: vec![(ModuleType::PassengerBerth, 2)],
                ..StartingConditions::default()
            },
            is_tutorial: false,
            seed_offset: 63,
        },
        Scenario {
            id: 65,
            title: "Market Manipulation",
            briefing: "Someone is manipulating prices. News reports hint at artificial scarcity. Beat them at their own game.",
            victory: VictoryCondition::EarnProfit(80_000.0),
            system_size: SystemSize::Large,
            play_time: PlayTime::Long,
            starting: StartingConditions { credits: 20_000.0, ..StartingConditions::default() },
            is_tutorial: false,
            seed_offset: 64,
        },
        Scenario {
            id: 66,
            title: "The Pioneer",
            briefing: "A new colony needs construction materials. Help them get started.",
            victory: VictoryCondition::All(vec![
                VictoryCondition::DeliverResource { resource: Resource::Metals, amount_kg: 500.0 },
                VictoryCondition::DeliverResource { resource: Resource::Machinery, amount_kg: 300.0 },
            ]),
            system_size: SystemSize::Large,
            play_time: PlayTime::Long,
            starting: StartingConditions { credits: 25_000.0, cargo_level: 2, ..StartingConditions::default() },
            is_tutorial: false,
            seed_offset: 65,
        },
        Scenario {
            id: 67,
            title: "Storm Warning",
            briefing: "Solar storm incoming. All ships near the star need to evacuate. You have 20 days.",
            victory: VictoryCondition::TimedDelivery { resource: Resource::Water, amount_kg: 50.0, days: 20.0 },
            system_size: SystemSize::Medium,
            play_time: PlayTime::Short,
            starting: StartingConditions {
                credits: 15_000.0,
                preloaded_cargo: vec![(Resource::Water, 50.0)],
                engine_level: 2,
                ..StartingConditions::default()
            },
            is_tutorial: false,
            seed_offset: 66,
        },
        Scenario {
            id: 68,
            title: "Election Day",
            briefing: "A major colony is holding elections. The outcome will change trade policy across the system.",
            victory: VictoryCondition::ReachCredits(60_000.0),
            system_size: SystemSize::Large,
            play_time: PlayTime::Long,
            starting: StartingConditions { credits: 25_000.0, ..StartingConditions::default() },
            is_tutorial: false,
            seed_offset: 67,
        },
        Scenario {
            id: 69,
            title: "Broadcast Range",
            briefing: "Your radio picks up opportunities others miss. But range matters.",
            victory: VictoryCondition::CompleteMissions(5),
            system_size: SystemSize::Large,
            play_time: PlayTime::Long,
            starting: StartingConditions {
                credits: 15_000.0,
                modules: vec![(ModuleType::Radio, 3)],
                ..StartingConditions::default()
            },
            is_tutorial: false,
            seed_offset: 68,
        },
        Scenario {
            id: 70,
            title: "Living World",
            briefing: "The system never sleeps. Watch the news, ride the waves, and thrive in a dynamic economy.",
            victory: VictoryCondition::EarnProfit(150_000.0),
            system_size: SystemSize::Large,
            play_time: PlayTime::Long,
            starting: StartingConditions {
                credits: 20_000.0,
                modules: vec![(ModuleType::Radio, 2)],
                ..StartingConditions::default()
            },
            is_tutorial: false,
            seed_offset: 69,
        },
        // ===== Tier 6: Advanced Challenges (71-85) =====
        Scenario {
            id: 71,
            title: "The Speed Run",
            briefing: "Earn 100,000 credits. The clock is ticking. Every day counts.",
            victory: VictoryCondition::All(vec![
                VictoryCondition::ReachCredits(100_000.0),
                VictoryCondition::TimedDelivery { resource: Resource::Water, amount_kg: 0.0, days: 365.0 },
            ]),
            system_size: SystemSize::Large,
            play_time: PlayTime::Medium,
            starting: StartingConditions { credits: 10_000.0, ..StartingConditions::default() },
            is_tutorial: false,
            seed_offset: 70,
        },
        Scenario {
            id: 72,
            title: "Retirement Plan",
            briefing: "You're not getting any younger. Build enough wealth to retire before old age catches up.",
            victory: VictoryCondition::All(vec![
                VictoryCondition::ReachCredits(500_000.0),
                VictoryCondition::SurviveToAge(55.0),
            ]),
            system_size: SystemSize::Large,
            play_time: PlayTime::Long,
            starting: StartingConditions { credits: 10_000.0, ..StartingConditions::default() },
            is_tutorial: false,
            seed_offset: 71,
        },
        Scenario {
            id: 73,
            title: "No Fuel Wasted",
            briefing: "Complete a complex trade route using the absolute minimum fuel. Elegance in motion.",
            victory: VictoryCondition::All(vec![
                VictoryCondition::VisitStations(5),
                VictoryCondition::EarnProfit(50_000.0),
            ]),
            system_size: SystemSize::Large,
            play_time: PlayTime::Long,
            starting: StartingConditions {
                credits: 20_000.0,
                engine_level: 3,
                fuel_fraction: 0.3,
                ..StartingConditions::default()
            },
            is_tutorial: false,
            seed_offset: 72,
        },
        Scenario {
            id: 74,
            title: "Hostile Territory",
            briefing: "Half the system has turned hostile. Trade sanctions limit your options.",
            victory: VictoryCondition::EarnProfit(100_000.0),
            system_size: SystemSize::Large,
            play_time: PlayTime::Long,
            starting: StartingConditions { credits: 15_000.0, ..StartingConditions::default() },
            is_tutorial: false,
            seed_offset: 73,
        },
        Scenario {
            id: 75,
            title: "The Gauntlet",
            briefing: "A series of challenges. Each one harder than the last. Five stages. No breaks.",
            victory: VictoryCondition::All(vec![
                VictoryCondition::CompleteTrades(5),
                VictoryCondition::CompleteMissions(5),
                VictoryCondition::VisitStations(5),
                VictoryCondition::EarnProfit(75_000.0),
            ]),
            system_size: SystemSize::Large,
            play_time: PlayTime::Long,
            starting: StartingConditions { credits: 25_000.0, engine_level: 2, ..StartingConditions::default() },
            is_tutorial: false,
            seed_offset: 74,
        },
        Scenario {
            id: 76,
            title: "Cold Equations",
            briefing: "Every kilogram counts. Your ship is overloaded. Jettison cargo or burn more fuel — choose wisely.",
            victory: VictoryCondition::All(vec![
                VictoryCondition::HoldResource { amount_kg: 1_500.0 },
                VictoryCondition::CompleteTrades(2),
            ]),
            system_size: SystemSize::Medium,
            play_time: PlayTime::Medium,
            starting: StartingConditions {
                credits: 10_000.0,
                fuel_fraction: 0.3,
                cargo_level: 2,
                preloaded_cargo: vec![(Resource::Metals, 800.0)],
                ..StartingConditions::default()
            },
            is_tutorial: false,
            seed_offset: 75,
        },
        Scenario {
            id: 77,
            title: "Dark System",
            briefing: "No radio, no radar, no news. Navigate by orbital charts alone.",
            victory: VictoryCondition::EarnProfit(60_000.0),
            system_size: SystemSize::Medium,
            play_time: PlayTime::Long,
            starting: StartingConditions { credits: 10_000.0, ..StartingConditions::default() },
            is_tutorial: false,
            seed_offset: 76,
        },
        Scenario {
            id: 78,
            title: "Ice Age",
            briefing: "A dust cloud is passing through the inner system. Only outer stations remain operational.",
            victory: VictoryCondition::EarnProfit(80_000.0),
            system_size: SystemSize::Large,
            play_time: PlayTime::Long,
            starting: StartingConditions {
                credits: 20_000.0,
                engine_level: 3,
                modules: vec![(ModuleType::Cryopod, 1)],
                ..StartingConditions::default()
            },
            is_tutorial: false,
            seed_offset: 77,
        },
        Scenario {
            id: 79,
            title: "The Collector",
            briefing: "Accumulate one unit of every resource type. A complete collection.",
            victory: VictoryCondition::HoldResource { amount_kg: 500.0 },
            system_size: SystemSize::Large,
            play_time: PlayTime::Long,
            starting: StartingConditions { credits: 30_000.0, cargo_level: 3, ..StartingConditions::default() },
            is_tutorial: false,
            seed_offset: 78,
        },
        Scenario {
            id: 80,
            title: "Slingshot Master",
            briefing: "Complete transfers using gravity assists. Your weak engine forces creativity.",
            victory: VictoryCondition::All(vec![
                VictoryCondition::VisitStations(4),
                VictoryCondition::EarnProfit(30_000.0),
            ]),
            system_size: SystemSize::Large,
            play_time: PlayTime::Long,
            starting: StartingConditions { credits: 15_000.0, ..StartingConditions::default() },
            is_tutorial: false,
            seed_offset: 79,
        },
        Scenario {
            id: 81,
            title: "The Embargo",
            briefing: "Trade sanctions have cut off the outer system. Smuggle supplies through the blockade.",
            victory: VictoryCondition::All(vec![
                VictoryCondition::CompleteSmugglingRuns(4),
                VictoryCondition::EarnProfit(60_000.0),
            ]),
            system_size: SystemSize::Large,
            play_time: PlayTime::Long,
            starting: StartingConditions {
                credits: 20_000.0,
                modules: vec![(ModuleType::SmugglerHold, 1)],
                ..StartingConditions::default()
            },
            is_tutorial: false,
            seed_offset: 80,
        },
        Scenario {
            id: 82,
            title: "Generation Gap",
            briefing: "Your career spans decades. Start young, end wise. Make every year count.",
            victory: VictoryCondition::All(vec![
                VictoryCondition::ReachCredits(500_000.0),
                VictoryCondition::SurviveToAge(50.0),
            ]),
            system_size: SystemSize::Large,
            play_time: PlayTime::Epic,
            starting: StartingConditions { credits: 10_000.0, starting_age: 20.0, ..StartingConditions::default() },
            is_tutorial: false,
            seed_offset: 81,
        },
        Scenario {
            id: 83,
            title: "The Monopolist",
            briefing: "Control the supply of a single resource. Buy it all up. Price it your way.",
            victory: VictoryCondition::All(vec![
                VictoryCondition::HoldResource { amount_kg: 3_000.0 },
                VictoryCondition::EarnProfit(100_000.0),
            ]),
            system_size: SystemSize::Medium,
            play_time: PlayTime::Long,
            starting: StartingConditions { credits: 100_000.0, cargo_level: 4, ..StartingConditions::default() },
            is_tutorial: false,
            seed_offset: 82,
        },
        Scenario {
            id: 84,
            title: "Rescue Mission",
            briefing: "Distress signals from deep space. Mount a rescue and bring them home.",
            victory: VictoryCondition::All(vec![
                VictoryCondition::CompleteDistressMissions(4),
                VictoryCondition::VisitStations(5),
            ]),
            system_size: SystemSize::Large,
            play_time: PlayTime::Long,
            starting: StartingConditions { credits: 20_000.0, engine_level: 3, fuel_tank_level: 2, ..StartingConditions::default() },
            is_tutorial: false,
            seed_offset: 83,
        },
        Scenario {
            id: 85,
            title: "The Opportunist",
            briefing: "React to everything. Every event is an opportunity. Say yes and make it work.",
            victory: VictoryCondition::CompleteMissions(15),
            system_size: SystemSize::Large,
            play_time: PlayTime::Long,
            starting: StartingConditions {
                credits: 25_000.0,
                modules: vec![(ModuleType::Radio, 2), (ModuleType::PassengerBerth, 1)],
                ..StartingConditions::default()
            },
            is_tutorial: false,
            seed_offset: 84,
        },
        // ===== Tier 7: Expert Scenarios (86-95) =====
        Scenario {
            id: 86,
            title: "Naked Start",
            briefing: "No credits. No cargo. No upgrades. Just you and the void. Figure it out.",
            victory: VictoryCondition::ReachCredits(100_000.0),
            system_size: SystemSize::Large,
            play_time: PlayTime::Long,
            starting: StartingConditions { credits: 0.0, ..StartingConditions::default() },
            is_tutorial: false,
            seed_offset: 85,
        },
        Scenario {
            id: 87,
            title: "One Shot",
            briefing: "You have fuel for exactly one transfer. Make it count.",
            victory: VictoryCondition::EarnProfit(15_000.0),
            system_size: SystemSize::Medium,
            play_time: PlayTime::Short,
            starting: StartingConditions {
                credits: 20_000.0,
                fuel_fraction: 0.15,
                preloaded_cargo: vec![(Resource::LuxuryGoods, 200.0)],
                ..StartingConditions::default()
            },
            is_tutorial: false,
            seed_offset: 86,
        },
        Scenario {
            id: 88,
            title: "The Hermit",
            briefing: "You live on the edge. The outermost station is home. Make a living from there.",
            victory: VictoryCondition::EarnProfit(80_000.0),
            system_size: SystemSize::Large,
            play_time: PlayTime::Long,
            starting: StartingConditions { credits: 10_000.0, engine_level: 2, ..StartingConditions::default() },
            is_tutorial: false,
            seed_offset: 87,
        },
        Scenario {
            id: 89,
            title: "Market Crash",
            briefing: "Everything is worth nothing. Prices have crashed across the system. Find value in the chaos.",
            victory: VictoryCondition::EarnProfit(50_000.0),
            system_size: SystemSize::Large,
            play_time: PlayTime::Long,
            starting: StartingConditions { credits: 5_000.0, ..StartingConditions::default() },
            is_tutorial: false,
            seed_offset: 88,
        },
        Scenario {
            id: 90,
            title: "Aging Star",
            briefing: "The star is becoming unstable. Radiation is increasing. Each year, the safe zone shrinks.",
            victory: VictoryCondition::All(vec![
                VictoryCondition::ReachCredits(200_000.0),
                VictoryCondition::SurviveToAge(40.0),
            ]),
            system_size: SystemSize::Large,
            play_time: PlayTime::Epic,
            starting: StartingConditions {
                credits: 20_000.0,
                modules: vec![(ModuleType::RadiationShield, 2)],
                ..StartingConditions::default()
            },
            is_tutorial: false,
            seed_offset: 89,
        },
        Scenario {
            id: 91,
            title: "The Diplomat",
            briefing: "Three rival groups of stations. You're neutral — for now. Trade with all, anger none.",
            victory: VictoryCondition::All(vec![
                VictoryCondition::ReachCredits(100_000.0),
                VictoryCondition::VisitStations(8),
            ]),
            system_size: SystemSize::Large,
            play_time: PlayTime::Epic,
            starting: StartingConditions { credits: 15_000.0, ..StartingConditions::default() },
            is_tutorial: false,
            seed_offset: 90,
        },
        Scenario {
            id: 92,
            title: "Entropy",
            briefing: "Everything is breaking down. Stations are going offline one by one. Trade while you can.",
            victory: VictoryCondition::EarnProfit(100_000.0),
            system_size: SystemSize::Large,
            play_time: PlayTime::Long,
            starting: StartingConditions { credits: 15_000.0, ..StartingConditions::default() },
            is_tutorial: false,
            seed_offset: 91,
        },
        Scenario {
            id: 93,
            title: "The Heir",
            briefing: "Your parent was a legendary trader. You've inherited their ship — and their debts.",
            victory: VictoryCondition::ReachCredits(250_000.0),
            system_size: SystemSize::Large,
            play_time: PlayTime::Epic,
            starting: StartingConditions {
                ship_class: ShipClass::Freighter,
                credits: 5_000.0,
                engine_level: 2,
                cargo_level: 2,
                ..StartingConditions::default()
            },
            is_tutorial: false,
            seed_offset: 92,
        },
        Scenario {
            id: 94,
            title: "Solar Eclipse",
            briefing: "A rare alignment blocks sunlight to the inner system. Plan accordingly.",
            victory: VictoryCondition::TimedDelivery { resource: Resource::Machinery, amount_kg: 400.0, days: 90.0 },
            system_size: SystemSize::Medium,
            play_time: PlayTime::Medium,
            starting: StartingConditions { credits: 20_000.0, ..StartingConditions::default() },
            is_tutorial: false,
            seed_offset: 93,
        },
        Scenario {
            id: 95,
            title: "Perfectionist",
            briefing: "Complete every possible achievement. Visit every station, trade every resource, complete every mission type.",
            victory: VictoryCondition::All(vec![
                VictoryCondition::VisitAllStations,
                VictoryCondition::CompleteTrades(14),
                VictoryCondition::CompleteMissions(7),
            ]),
            system_size: SystemSize::Large,
            play_time: PlayTime::Epic,
            starting: StartingConditions { credits: 20_000.0, ..StartingConditions::default() },
            is_tutorial: false,
            seed_offset: 94,
        },
        // ===== Tier 8: Legendary (96-100) =====
        Scenario {
            id: 96,
            title: "Empire Builder",
            briefing: "From a single ship to a trading empire. The ultimate test of economic mastery.",
            victory: VictoryCondition::All(vec![
                VictoryCondition::ReachCredits(2_000_000.0),
                VictoryCondition::BuyShip,
                VictoryCondition::VisitAllStations,
            ]),
            system_size: SystemSize::Huge,
            play_time: PlayTime::Epic,
            starting: StartingConditions { credits: 10_000.0, starting_age: 20.0, ..StartingConditions::default() },
            is_tutorial: false,
            seed_offset: 95,
        },
        Scenario {
            id: 97,
            title: "The Exodus",
            briefing: "The star is dying. Coordinate the evacuation of the entire system. Every life counts.",
            victory: VictoryCondition::All(vec![
                VictoryCondition::CompletePassengerMissions(20),
                VictoryCondition::VisitStations(10),
            ]),
            system_size: SystemSize::Huge,
            play_time: PlayTime::Epic,
            starting: StartingConditions {
                credits: 50_000.0,
                modules: vec![(ModuleType::PassengerBerth, 3), (ModuleType::Cryopod, 2)],
                ..StartingConditions::default()
            },
            is_tutorial: false,
            seed_offset: 96,
        },
        Scenario {
            id: 98,
            title: "Trade Federation",
            briefing: "Unite the system under one trade federation. Visit every station and complete agreements.",
            victory: VictoryCondition::All(vec![
                VictoryCondition::VisitAllStations,
                VictoryCondition::CompleteMissions(20),
                VictoryCondition::ReachCredits(500_000.0),
            ]),
            system_size: SystemSize::Huge,
            play_time: PlayTime::Epic,
            starting: StartingConditions {
                credits: 30_000.0,
                modules: vec![(ModuleType::Radio, 3)],
                ..StartingConditions::default()
            },
            is_tutorial: false,
            seed_offset: 97,
        },
        Scenario {
            id: 99,
            title: "The Last Trader",
            briefing: "You are the last independent trader in a system consumed by monopolies. Survive, thrive, resist.",
            victory: VictoryCondition::ReachCredits(1_000_000.0),
            system_size: SystemSize::Huge,
            play_time: PlayTime::Epic,
            starting: StartingConditions { credits: 10_000.0, ..StartingConditions::default() },
            is_tutorial: false,
            seed_offset: 98,
        },
        Scenario {
            id: 100,
            title: "Legacy",
            briefing: "Your entire career, compressed into one final scenario. Every skill, every trick, every lesson. This is your legacy.",
            victory: VictoryCondition::All(vec![
                VictoryCondition::ReachCredits(5_000_000.0),
                VictoryCondition::BuyShip,
                VictoryCondition::VisitAllStations,
                VictoryCondition::CompleteMissions(50),
                VictoryCondition::SurviveToAge(55.0),
            ]),
            system_size: SystemSize::Huge,
            play_time: PlayTime::Epic,
            starting: StartingConditions { credits: 5_000.0, starting_age: 18.0, ..StartingConditions::default() },
            is_tutorial: false,
            seed_offset: 99,
        },
    ]
}

/// Total number of scenarios designed.
pub const TOTAL_SCENARIOS: u32 = 100;

/// Number of tiers in the scenario campaign.
pub const NUM_TIERS: usize = 8;

/// Tier boundaries: (start ID, end ID, name).
pub const TIERS: [(u32, u32, &str); NUM_TIERS] = [
    (1, 10, "Tutorial & Basics"),
    (11, 25, "Trading Fundamentals"),
    (26, 40, "Navigation & Orbital Mechanics"),
    (41, 55, "Ship Customisation & Upgrades"),
    (56, 70, "Events, News & Living World"),
    (71, 85, "Advanced Challenges"),
    (86, 95, "Expert Scenarios"),
    (96, 100, "Legendary"),
];

/// Get the tier index (0-based) for a scenario ID.
pub fn tier_for_scenario(id: u32) -> usize {
    TIERS.iter().position(|&(start, end, _)| id >= start && id <= end).unwrap_or(0)
}

/// Campaign state tracking progress across scenarios.
#[derive(Clone, Debug)]
pub struct CampaignState {
    /// Set of completed scenario IDs.
    pub completed: std::collections::HashSet<u32>,
}

impl Default for CampaignState {
    fn default() -> Self {
        Self::new()
    }
}

impl CampaignState {
    /// Create a new empty campaign.
    pub fn new() -> Self {
        Self { completed: std::collections::HashSet::new() }
    }

    /// Mark a scenario as completed.
    pub fn complete_scenario(&mut self, id: u32) {
        self.completed.insert(id);
    }

    /// Check if a scenario is completed.
    pub fn is_completed(&self, id: u32) -> bool {
        self.completed.contains(&id)
    }

    /// Get the highest tier that is fully unlocked.
    /// Tier 0 (Tutorial & Basics) is always unlocked.
    /// Each subsequent tier unlocks when 60% of the previous tier is completed.
    pub fn highest_unlocked_tier(&self) -> usize {
        let mut unlocked = 0;
        for (tier_idx, &(start, end, _)) in TIERS.iter().enumerate() {
            if tier_idx == 0 {
                unlocked = 0;
                continue;
            }
            let prev = &TIERS[tier_idx - 1];
            let prev_total = prev.1 - prev.0 + 1;
            let prev_completed =
                (prev.0..=prev.1).filter(|id| self.is_completed(*id)).count() as u32;
            let threshold = (f64::from(prev_total) * 0.6).ceil() as u32;
            if prev_completed >= threshold {
                unlocked = tier_idx;
            } else {
                break;
            }
            let _ = (start, end);
        }
        unlocked
    }

    /// Get scenarios available to play (in unlocked tiers, not yet completed).
    pub fn available_scenarios(&self) -> Vec<&'static Scenario> {
        let max_tier = self.highest_unlocked_tier();
        let scenarios = get_scenarios();
        // Leak the Vec to get 'static references (this is fine since scenarios are constant data)
        let scenarios: &'static [Scenario] = scenarios.leak();
        scenarios
            .iter()
            .filter(|s| {
                let tier = tier_for_scenario(s.id);
                tier <= max_tier
            })
            .collect()
    }

    /// Number of scenarios completed in total.
    pub fn total_completed(&self) -> usize {
        self.completed.len()
    }

    /// Completion percentage for a given tier index.
    pub fn tier_completion(&self, tier_idx: usize) -> f64 {
        if tier_idx >= NUM_TIERS {
            return 0.0;
        }
        let (start, end, _) = TIERS[tier_idx];
        let total = f64::from(end - start + 1);
        let completed = (start..=end).filter(|id| self.is_completed(*id)).count() as f64;
        completed / total
    }
}

/// Configuration for sandbox mode — customizable free-play.
#[derive(Clone, Debug)]
#[allow(missing_docs)]
pub struct SandboxConfig {
    pub system_size: SystemSize,
    pub starting: StartingConditions,
    pub all_tech_unlocked: bool,
    pub seed: Option<u64>,
}

impl Default for SandboxConfig {
    fn default() -> Self {
        Self {
            system_size: SystemSize::Large,
            starting: StartingConditions::default(),
            all_tech_unlocked: true,
            seed: None,
        }
    }
}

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
    fn test_all_100_scenarios_present() {
        let scenarios = get_scenarios();
        assert_eq!(scenarios.len(), TOTAL_SCENARIOS as usize);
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
        let mut game = Game::new_tutorial();
        let progress = ScenarioProgress::new(&get_scenarios()[0], &game);
        // Needs both cargo AND time to pass
        game.ship.add_cargo(Resource::Water, 100.0);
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
    fn test_timed_delivery_fails_without_cargo() {
        let game = Game::new_tutorial();
        let progress = ScenarioProgress::new(&get_scenarios()[0], &game);
        // Within time limit but no cargo → should fail
        assert!(!check_victory(
            &VictoryCondition::TimedDelivery {
                resource: Resource::Pharmaceuticals,
                amount_kg: 200.0,
                days: 60.0
            },
            &game,
            &progress,
        ));
    }

    #[test]
    fn test_timed_delivery_fails_after_deadline() {
        let mut game = Game::new_tutorial();
        let progress = ScenarioProgress::new(&get_scenarios()[0], &game);
        game.ship.add_cargo(Resource::Pharmaceuticals, 200.0);
        game.time = 61.0 * 86_400.0; // Past deadline
        assert!(!check_victory(
            &VictoryCondition::TimedDelivery {
                resource: Resource::Pharmaceuticals,
                amount_kg: 200.0,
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

    // ===== Campaign State Tests =====

    #[test]
    fn test_campaign_state_new() {
        let campaign = CampaignState::new();
        assert!(campaign.completed.is_empty());
        assert_eq!(campaign.total_completed(), 0);
    }

    #[test]
    fn test_campaign_state_default() {
        let campaign = CampaignState::default();
        assert!(campaign.completed.is_empty());
    }

    #[test]
    fn test_campaign_complete_scenario() {
        let mut campaign = CampaignState::new();
        assert!(!campaign.is_completed(1));
        campaign.complete_scenario(1);
        assert!(campaign.is_completed(1));
        assert_eq!(campaign.total_completed(), 1);
    }

    #[test]
    fn test_campaign_tier_unlock_initial() {
        let campaign = CampaignState::new();
        // Tier 0 always unlocked
        assert_eq!(campaign.highest_unlocked_tier(), 0);
    }

    #[test]
    fn test_campaign_tier_unlock_after_completing_tier_1() {
        let mut campaign = CampaignState::new();
        // Tier 1 has 10 scenarios (1-10), 60% = 6 needed
        for id in 1..=6 {
            campaign.complete_scenario(id);
        }
        assert_eq!(campaign.highest_unlocked_tier(), 1);
    }

    #[test]
    fn test_campaign_tier_not_unlocked_insufficient() {
        let mut campaign = CampaignState::new();
        // Only 5 of 10 — not enough for 60%
        for id in 1..=5 {
            campaign.complete_scenario(id);
        }
        assert_eq!(campaign.highest_unlocked_tier(), 0);
    }

    #[test]
    fn test_campaign_tier_completion() {
        let mut campaign = CampaignState::new();
        campaign.complete_scenario(1);
        campaign.complete_scenario(2);
        // Tier 0 has 10 scenarios, 2 done = 20%
        let pct = campaign.tier_completion(0);
        assert!((pct - 0.2).abs() < 0.001);
    }

    #[test]
    fn test_campaign_tier_completion_out_of_bounds() {
        let campaign = CampaignState::new();
        assert_eq!(campaign.tier_completion(99), 0.0);
    }

    #[test]
    fn test_campaign_available_scenarios() {
        let campaign = CampaignState::new();
        let available = campaign.available_scenarios();
        // Should have tier 0 scenarios (1-10)
        assert_eq!(available.len(), 10);
        assert_eq!(available[0].id, 1);
        assert_eq!(available[9].id, 10);
    }

    #[test]
    fn test_campaign_available_scenarios_with_unlock() {
        let mut campaign = CampaignState::new();
        for id in 1..=6 {
            campaign.complete_scenario(id);
        }
        let available = campaign.available_scenarios();
        // Tier 0 (10) + Tier 1 (15) = 25
        assert_eq!(available.len(), 25);
    }

    #[test]
    fn test_tier_for_scenario() {
        assert_eq!(tier_for_scenario(1), 0);
        assert_eq!(tier_for_scenario(10), 0);
        assert_eq!(tier_for_scenario(11), 1);
        assert_eq!(tier_for_scenario(25), 1);
        assert_eq!(tier_for_scenario(26), 2);
        assert_eq!(tier_for_scenario(96), 7);
        assert_eq!(tier_for_scenario(100), 7);
    }

    #[test]
    fn test_tier_constants() {
        assert_eq!(NUM_TIERS, 8);
        assert_eq!(TIERS[0].2, "Tutorial & Basics");
        assert_eq!(TIERS[7].2, "Legendary");
    }

    // ===== Sandbox Config Tests =====

    #[test]
    fn test_sandbox_config_default() {
        let config = SandboxConfig::default();
        assert_eq!(config.system_size, SystemSize::Large);
        assert!(config.all_tech_unlocked);
        assert!(config.seed.is_none());
        assert_eq!(config.starting.credits, 10_000.0);
    }

    // ===== Scenario Data Validation Tests =====

    #[test]
    fn test_all_scenario_ids_match_tier_ranges() {
        let scenarios = get_scenarios();
        for s in &scenarios {
            let tier = tier_for_scenario(s.id);
            let (start, end, _) = TIERS[tier];
            assert!(
                s.id >= start && s.id <= end,
                "Scenario {} tier {} has range {}..={} but id is outside",
                s.id,
                tier,
                start,
                end
            );
        }
    }

    #[test]
    fn test_tier_ranges_are_contiguous_and_cover_all() {
        // Tier ranges must be contiguous: prev.end + 1 == next.start
        for i in 1..NUM_TIERS {
            assert_eq!(TIERS[i - 1].1 + 1, TIERS[i].0, "Gap between tier {} and {}", i - 1, i);
        }
        // First tier starts at 1, last covers 100
        assert_eq!(TIERS[0].0, 1);
        assert_eq!(TIERS[NUM_TIERS - 1].1, 100);
    }

    #[test]
    fn test_all_scenarios_have_valid_starting_conditions() {
        let scenarios = get_scenarios();
        for s in &scenarios {
            assert!(s.starting.credits >= 0.0, "Scenario {} has negative credits", s.id);
            assert!(s.starting.engine_level >= 1, "Scenario {} has engine level 0", s.id);
            assert!(s.starting.fuel_tank_level >= 1, "Scenario {} has fuel tank 0", s.id);
            assert!(s.starting.cargo_level >= 1, "Scenario {} has cargo level 0", s.id);
            assert!(s.starting.nav_level >= 1, "Scenario {} has nav level 0", s.id);
            assert!(
                (0.0..=1.0).contains(&s.starting.fuel_fraction),
                "Scenario {} has fuel fraction {} outside [0, 1]",
                s.id,
                s.starting.fuel_fraction
            );
            assert!(s.starting.starting_age > 0.0, "Scenario {} has non-positive age", s.id);
        }
    }

    #[test]
    fn test_all_scenarios_have_nonempty_briefings() {
        let scenarios = get_scenarios();
        for s in &scenarios {
            assert!(!s.title.is_empty(), "Scenario {} has empty title", s.id);
            assert!(!s.briefing.is_empty(), "Scenario {} has empty briefing", s.id);
        }
    }

    #[test]
    fn test_all_victory_descriptions_nonempty() {
        let scenarios = get_scenarios();
        for s in &scenarios {
            let desc = victory_description(&s.victory);
            assert!(!desc.is_empty(), "Scenario {} has empty victory description", s.id);
        }
    }

    #[test]
    fn test_scenario_seeding_reproducibility() {
        // Same scenario should produce the same system when using same seed
        let scenarios = get_scenarios();
        let s = &scenarios[0];
        let sys1 = crate::world::SolarSystem::generate(s.seed_offset);
        let sys2 = crate::world::SolarSystem::generate(s.seed_offset);
        assert_eq!(sys1.bodies.len(), sys2.bodies.len());
        for (b1, b2) in sys1.bodies.iter().zip(&sys2.bodies) {
            assert_eq!(b1.name, b2.name);
        }
    }

    #[test]
    fn test_scenario_seed_offsets_unique() {
        let scenarios = get_scenarios();
        let mut offsets: Vec<u64> = scenarios.iter().map(|s| s.seed_offset).collect();
        offsets.sort_unstable();
        offsets.dedup();
        assert_eq!(offsets.len(), scenarios.len(), "Duplicate seed offsets found");
    }

    #[test]
    fn test_victory_empty_all_any() {
        // Empty All => trivially true, Empty Any => trivially false
        let game = Game::new_tutorial();
        let progress = ScenarioProgress::new(&get_scenarios()[0], &game);
        assert!(check_victory(&VictoryCondition::All(vec![]), &game, &progress));
        assert!(!check_victory(&VictoryCondition::Any(vec![]), &game, &progress));
    }

    #[test]
    fn test_victory_nested_all_any() {
        let game = Game::new_tutorial();
        let progress = ScenarioProgress::new(&get_scenarios()[0], &game);
        // All(Any(EarnProfit(0), ReachCredits(999999)), EarnProfit(0))
        // Inner Any is true (EarnProfit(0) is met), outer All both met
        let nested = VictoryCondition::All(vec![
            VictoryCondition::Any(vec![
                VictoryCondition::EarnProfit(0.0),
                VictoryCondition::ReachCredits(999_999.0),
            ]),
            VictoryCondition::EarnProfit(0.0),
        ]);
        assert!(check_victory(&nested, &game, &progress));
    }

    #[test]
    fn test_highest_unlocked_tier_progression() {
        let mut campaign = CampaignState::new();
        // Tier 0 always unlocked
        assert_eq!(campaign.highest_unlocked_tier(), 0);

        // Complete 6 of 10 in tier 0 (60%) → unlocks tier 1
        for id in 1..=6 {
            campaign.complete_scenario(id);
        }
        assert_eq!(campaign.highest_unlocked_tier(), 1);

        // Complete 9 of 15 in tier 1 (60%) → unlocks tier 2
        for id in 11..=19 {
            campaign.complete_scenario(id);
        }
        assert_eq!(campaign.highest_unlocked_tier(), 2);
    }

    #[test]
    fn test_tier_completion_accuracy() {
        let mut campaign = CampaignState::new();
        assert!((campaign.tier_completion(0) - 0.0).abs() < 0.001);
        campaign.complete_scenario(1);
        // 1 of 10 = 10%
        assert!((campaign.tier_completion(0) - 0.1).abs() < 0.001);
        for id in 2..=10 {
            campaign.complete_scenario(id);
        }
        assert!((campaign.tier_completion(0) - 1.0).abs() < 0.001);
    }

    fn check_victory_condition_values(c: &VictoryCondition, id: u32) {
        match c {
            VictoryCondition::EarnProfit(v) => {
                assert!(*v > 0.0 && v.is_finite(), "Scenario {id}: invalid profit target");
            }
            VictoryCondition::ReachCredits(v) => {
                assert!(*v > 0.0 && v.is_finite(), "Scenario {id}: invalid credit target");
            }
            VictoryCondition::CompleteTrades(n) => {
                assert!(*n > 0, "Scenario {id}: zero trades target");
            }
            VictoryCondition::DeliverResource { amount_kg, .. } => {
                assert!(
                    *amount_kg > 0.0 && amount_kg.is_finite(),
                    "Scenario {id}: invalid delivery amount"
                );
            }
            VictoryCondition::CompleteMissions(n) => {
                assert!(*n > 0, "Scenario {id}: zero missions target");
            }
            VictoryCondition::CompletePassengerMissions(n) => {
                assert!(*n > 0, "Scenario {id}: zero passenger missions");
            }
            VictoryCondition::VisitStations(n) => {
                assert!(*n > 0, "Scenario {id}: zero stations to visit");
            }
            VictoryCondition::InstallModules(n) => {
                assert!(*n > 0, "Scenario {id}: zero modules to install");
            }
            VictoryCondition::CompleteSmugglingRuns(n) => {
                assert!(*n > 0, "Scenario {id}: zero smuggling runs");
            }
            VictoryCondition::CompleteDistressMissions(n) => {
                assert!(*n > 0, "Scenario {id}: zero distress missions");
            }
            VictoryCondition::HoldResource { amount_kg } => {
                assert!(
                    *amount_kg > 0.0 && amount_kg.is_finite(),
                    "Scenario {id}: invalid hold amount"
                );
            }
            VictoryCondition::TimedDelivery { amount_kg, days, .. } => {
                assert!(*amount_kg >= 0.0, "Scenario {id}: negative timed delivery amount");
                assert!(*days > 0.0, "Scenario {id}: non-positive time limit");
            }
            VictoryCondition::SurviveToAge(age) => {
                assert!(*age > 0.0, "Scenario {id}: non-positive survival age");
            }
            VictoryCondition::All(conditions) | VictoryCondition::Any(conditions) => {
                assert!(!conditions.is_empty());
                for c in conditions {
                    check_victory_condition_values(c, id);
                }
            }
            VictoryCondition::VisitAllStations
            | VictoryCondition::PurchaseUpgrade
            | VictoryCondition::BuyShip => {}
        }
    }

    #[test]
    fn test_all_scenarios_victory_conditions_reachable_values() {
        // Verify victory condition targets are reasonable (not negative, not infinity)
        let scenarios = get_scenarios();
        for s in &scenarios {
            check_victory_condition_values(&s.victory, s.id);
        }
    }

    #[test]
    fn test_all_scenarios_starting_conditions_fit_ship_class() {
        let scenarios = get_scenarios();
        for s in &scenarios {
            // Module slots: starting modules should fit
            let slots = s.starting.ship_class.module_slots() as usize;
            assert!(s.starting.modules.len() <= slots);
            // Preloaded cargo should fit in the ship's cargo capacity at the given level
            let cargo_cap = crate::ship::cargo_capacity_pub(s.starting.cargo_level);
            let total_cargo: f64 = s.starting.preloaded_cargo.iter().map(|(_, kg)| kg).sum();
            assert!(total_cargo <= cargo_cap + 0.01);
        }
    }

    #[test]
    fn test_scenario_difficulty_increases_with_tiers() {
        let scenarios = get_scenarios();
        // Average credit target should increase with tier
        let mut tier_avg_credits: Vec<(usize, f64)> = Vec::new();
        for tier in 1..=8_usize {
            let tier_scenarios: Vec<&Scenario> =
                scenarios.iter().filter(|s| tier_for_scenario(s.id) == tier).collect();
            let credits: Vec<f64> = tier_scenarios.iter().map(|s| s.starting.credits).collect();
            if !credits.is_empty() {
                let avg = credits.iter().sum::<f64>() / credits.len() as f64;
                tier_avg_credits.push((tier, avg));
            }
        }
        // Higher tiers generally have more starting credits (not strictly increasing,
        // but tier 8 should have more than tier 1)
        if tier_avg_credits.len() >= 2 {
            let first = tier_avg_credits.first().unwrap().1;
            let last = tier_avg_credits.last().unwrap().1;
            // Last tier's avg starting credits should be >= first tier's
            // (more starting resources needed for harder scenarios)
            assert!(
                last >= first,
                "Tier 8 avg credits ({last:.0}) should be >= tier 1 ({first:.0})"
            );
        }
    }

    #[test]
    fn test_all_scenarios_produce_valid_games() {
        // Verify every scenario can instantiate a Game without panicking
        let scenarios = get_scenarios();
        for s in &scenarios {
            let game = Game::new_from_scenario(s, 42);
            assert!(matches!(game.state, crate::game::GameState::Docked));
            assert!(game.docked_at.is_some());
            assert!(game.ship.credits >= 0.0);
            assert!(game.ship.fuel >= 0.0);
        }
    }

    #[test]
    fn test_only_scenario_1_is_tutorial() {
        let scenarios = get_scenarios();
        for s in &scenarios {
            if s.id == 1 {
                assert!(s.is_tutorial, "Scenario 1 should be tutorial");
            } else {
                assert!(!s.is_tutorial, "Scenario {} should not be tutorial", s.id);
            }
        }
    }
}
