use crate::economy::{Resource, SettlementType, ALL_RESOURCES};
use crate::rng::Rng;
use crate::world::SolarSystem;

#[allow(missing_docs)]
#[derive(Clone, Debug)]
pub enum EventType {
    Passenger {
        destination: usize,
        reward: f64,
    },
    Delivery {
        destination: usize,
        resource: Resource,
        amount_kg: f64,
        reward: f64,
    },
    BroadcastRequest {
        body: usize,
        resource: Resource,
        bonus_multiplier: f64,
        deadline: f64,
    },
    RareFind {
        resource: Resource,
        amount_kg: f64,
        price: f64,
    },
    Distress {
        destination: usize,
        reward: f64,
        deadline: f64,
    },
    Smuggle {
        destination: usize,
        resource: Resource,
        amount_kg: f64,
        reward: f64,
        fine_chance: f64,
    },
    Survey {
        destination: usize,
        reward: f64,
    },
}

impl EventType {
    /// Whether this event is a completable mission (has a destination to travel to).
    pub const fn is_mission(&self) -> bool {
        matches!(
            self,
            Self::Passenger { .. }
                | Self::Delivery { .. }
                | Self::Distress { .. }
                | Self::Survey { .. }
        )
    }

    /// Returns the destination body index for events that have one.
    pub const fn destination_body(&self) -> Option<usize> {
        match self {
            Self::Passenger { destination, .. }
            | Self::Delivery { destination, .. }
            | Self::Distress { destination, .. }
            | Self::Smuggle { destination, .. }
            | Self::Survey { destination, .. } => Some(*destination),
            Self::BroadcastRequest { body, .. } => Some(*body),
            Self::RareFind { .. } => None,
        }
    }
}

#[allow(missing_docs)]
#[derive(Clone, Debug)]
pub struct Event {
    pub event_type: EventType,
    pub description: String,
}

#[allow(missing_docs)]
#[derive(Clone, Debug)]
pub struct Mission {
    pub description: String,
    pub event_type: EventType,
    pub accepted_time: f64,
}

impl Mission {
    /// Check if a timed mission has expired.
    pub fn is_expired(&self, current_time: f64) -> bool {
        match &self.event_type {
            EventType::Distress { deadline, .. } => current_time > *deadline,
            _ => false,
        }
    }
}

/// Generate random events available at a given body.
pub fn generate_events(
    system: &SolarSystem,
    body_idx: usize,
    current_time: f64,
    rng: &mut Rng,
) -> Vec<Event> {
    generate_events_scaled(system, body_idx, current_time, rng, 0.0)
}

/// Generate events with difficulty scaling based on player credits.
pub fn generate_events_scaled(
    system: &SolarSystem,
    body_idx: usize,
    current_time: f64,
    rng: &mut Rng,
    credits: f64,
) -> Vec<Event> {
    let mut events = Vec::new();
    let inhabited = system.inhabited_indices();

    if inhabited.len() < 2 {
        return events;
    }

    // Difficulty tier: early (<50k), mid (50k-500k), late (>500k)
    let reward_mult = if credits > 500_000.0 {
        3.0
    } else if credits > 50_000.0 {
        1.5
    } else {
        1.0
    };

    // Passenger event (40% chance)
    if rng.gen_bool(0.4) {
        let dest = pick_different(rng, &inhabited, body_idx);
        let reward = rng.gen_range(500.0, 5000.0) * reward_mult;
        let dest_name = &system.bodies[dest].name;
        events.push(Event {
            description: format!(
                "Passenger wants transport to {dest_name}. Reward: {reward:.0} cr"
            ),
            event_type: EventType::Passenger { destination: dest, reward },
        });
    }

    // Delivery event (35% chance)
    if rng.gen_bool(0.35) {
        let dest = pick_different(rng, &inhabited, body_idx);
        let resource = pick_non_produced_resource(rng, system.bodies[dest].settlement);
        let amount_kg = rng.gen_range(20.0, 200.0);
        let reward = amount_kg * resource.base_price() * rng.gen_range(1.5, 3.0) * reward_mult;
        let dest_name = &system.bodies[dest].name;
        let res_name = resource.name();
        events.push(Event {
            description: format!(
                "Deliver {amount_kg:.0} kg of {res_name} to {dest_name}. Reward: {reward:.0} cr"
            ),
            event_type: EventType::Delivery { destination: dest, resource, amount_kg, reward },
        });
    }

    // Broadcast request (25% chance)
    if rng.gen_bool(0.25) {
        let requesting_body = pick_different(rng, &inhabited, body_idx);
        let resource = pick_non_produced_resource(rng, system.bodies[requesting_body].settlement);
        let bonus = rng.gen_range(1.5, 2.5);
        let deadline = current_time + rng.gen_range(2e6, 1e7);
        let body_name = &system.bodies[requesting_body].name;
        let res_name = resource.name();
        events.push(Event {
            description: format!(
                "{body_name} broadcasts urgent need for {res_name}! {bonus:.1}x bonus price"
            ),
            event_type: EventType::BroadcastRequest {
                body: requesting_body,
                resource,
                bonus_multiplier: bonus,
                deadline,
            },
        });
    }

    // Rare find (20% chance)
    if rng.gen_bool(0.2) {
        let resource = *rng.pick(ALL_RESOURCES);
        let amount_kg = rng.gen_range(5.0, 50.0);
        let price = resource.base_price() * rng.gen_range(0.1, 0.4);
        let res_name = resource.name();
        let stories = [
            format!("A salvager pulls alongside with {amount_kg:.0} kg of {res_name}. \"Found this floating in the debris field. It's yours for {price:.1} cr/kg.\""),
            format!("An old prospector docks with a battered cargo pod. Inside: {amount_kg:.0} kg of {res_name}. They'll part with it for {price:.1} cr/kg."),
        ];
        events.push(Event {
            description: stories[rng.gen_range(0.0, stories.len() as f64) as usize % stories.len()]
                .clone(),
            event_type: EventType::RareFind { resource, amount_kg, price },
        });
    }

    // Distress signal (15% chance; 25% if mid+)
    let distress_chance = if credits > 50_000.0 { 0.25 } else { 0.15 };
    if rng.gen_bool(distress_chance) {
        let dest = pick_different(rng, &inhabited, body_idx);
        let reward = rng.gen_range(5000.0, 25000.0) * reward_mult;
        let deadline = current_time + rng.gen_range(5e5, 3e6);
        let dest_name = &system.bodies[dest].name;
        let stories = [
            format!("DISTRESS: A research vessel near {dest_name} reports failing life support. Reward: {reward:.0} cr. Time is critical!"),
            format!("MAYDAY from {dest_name}: A mining crew is trapped after a hull breach. {reward:.0} cr reward if you reach them in time."),
            format!("Emergency beacon detected near {dest_name}. Civilian transport needs rescue. {reward:.0} cr for rapid response."),
        ];
        events.push(Event {
            description: stories[rng.gen_range(0.0, stories.len() as f64) as usize % stories.len()]
                .clone(),
            event_type: EventType::Distress { destination: dest, reward, deadline },
        });
    }

    // Smuggling opportunity (10% chance; 20% if late-game)
    let smuggle_chance = if credits > 500_000.0 { 0.2 } else { 0.1 };
    if rng.gen_bool(smuggle_chance) {
        let dest = pick_different(rng, &inhabited, body_idx);
        let resource = pick_non_produced_resource(rng, system.bodies[dest].settlement);
        let amount_kg = rng.gen_range(30.0, 150.0);
        let reward = amount_kg * resource.base_price() * rng.gen_range(2.5, 4.0) * reward_mult;
        let dest_name = &system.bodies[dest].name;
        let res_name = resource.name();
        let stories = [
            format!("A shady figure whispers: \"Get {amount_kg:.0} kg of {res_name} to {dest_name}. {reward:.0} cr, no questions asked. But the authorities might have questions...\""),
            format!("An encrypted message: \"Deliver {amount_kg:.0} kg {res_name} to {dest_name}. Payment: {reward:.0} cr. 20% interception risk.\""),
        ];
        let fine_chance = system.bodies[dest]
            .settlement
            .map_or(0.2, crate::economy::SettlementType::smuggle_fine_chance);
        events.push(Event {
            description: stories[rng.gen_range(0.0, stories.len() as f64) as usize % stories.len()]
                .clone(),
            event_type: EventType::Smuggle {
                destination: dest,
                resource,
                amount_kg,
                reward,
                fine_chance,
            },
        });
    }

    // Survey mission (10% chance — uninhabited bodies)
    if rng.gen_bool(0.1) {
        let uninhabited: Vec<usize> = system
            .bodies
            .iter()
            .enumerate()
            .filter(|(i, b)| !b.inhabited && *i != 0 && b.orbit.is_some())
            .map(|(i, _)| i)
            .collect();
        if !uninhabited.is_empty() {
            let dest = *rng.pick(&uninhabited);
            let reward = rng.gen_range(3000.0, 8000.0);
            let dest_name = &system.bodies[dest].name;
            let stories = [
                format!("Survey Contract: Conduct a close-range scan of {dest_name}. {reward:.0} cr upon completion. No one's been there in years."),
                format!("The Science Guild wants data on {dest_name}. Fly there and report back for {reward:.0} cr."),
            ];
            events.push(Event {
                description: stories
                    [rng.gen_range(0.0, stories.len() as f64) as usize % stories.len()]
                .clone(),
                event_type: EventType::Survey { destination: dest, reward },
            });
        }
    }

    events
}

/// Generate events for the tutorial, guaranteeing at least one acceptible mission.
/// Falls back to a Passenger mission to the nearest other inhabited body.
pub fn generate_tutorial_events(
    system: &SolarSystem,
    body_idx: usize,
    current_time: f64,
    rng: &mut Rng,
) -> Vec<Event> {
    let mut events = generate_events(system, body_idx, current_time, rng);

    // Ensure at least one mission-type event (Passenger/Delivery/Survey/Distress)
    let has_mission = events.iter().any(|e| e.event_type.is_mission());

    if !has_mission {
        let inhabited = system.inhabited_indices();
        let dest = pick_different(rng, &inhabited, body_idx);
        let dest_name = &system.bodies[dest].name;
        events.push(Event {
            description: format!("Passenger wants transport to {dest_name}. Reward: 1500 cr"),
            event_type: EventType::Passenger { destination: dest, reward: 1500.0 },
        });
    }

    events
}

fn pick_different(rng: &mut Rng, options: &[usize], exclude: usize) -> usize {
    loop {
        let choice = *rng.pick(options);
        if choice != exclude {
            return choice;
        }
    }
}

/// Pick a resource that the destination settlement doesn't produce.
/// Re-rolls up to 3 times; returns whatever was picked last.
fn pick_non_produced_resource(rng: &mut Rng, settlement: Option<SettlementType>) -> Resource {
    let mut resource = *rng.pick(ALL_RESOURCES);
    for _ in 0..3 {
        let dominated = settlement.is_some_and(|s| s.produces().contains(&resource));
        if !dominated {
            break;
        }
        resource = *rng.pick(ALL_RESOURCES);
    }
    resource
}

/// Check if a mission is complete. Returns the reward if so.
/// `smuggle_reduction` is from `SmugglerHold` module (0.0-0.6), reducing detection chance.
pub fn check_mission_complete(
    mission: &Mission,
    current_body: usize,
    cargo_has: impl Fn(Resource) -> f64,
    smuggle_reduction: f64,
    rng: &mut Rng,
) -> Option<MissionResult> {
    match &mission.event_type {
        EventType::Passenger { destination, reward }
        | EventType::Distress { destination, reward, .. }
        | EventType::Survey { destination, reward } => {
            if current_body == *destination {
                Some(MissionResult { reward: *reward, remove_cargo: None, smuggle_caught: false })
            } else {
                None
            }
        }
        EventType::Delivery { destination, resource, amount_kg, reward } => {
            if current_body == *destination && cargo_has(*resource) >= *amount_kg {
                Some(MissionResult {
                    reward: *reward,
                    remove_cargo: Some((*resource, *amount_kg)),
                    smuggle_caught: false,
                })
            } else {
                None
            }
        }
        EventType::Smuggle { destination, resource, amount_kg, reward, fine_chance } => {
            if current_body == *destination && cargo_has(*resource) >= *amount_kg {
                let effective_chance = *fine_chance * (1.0 - smuggle_reduction);
                let caught = effective_chance > 0.0 && rng.gen_bool(effective_chance);
                let effective_reward = if caught { *reward * 0.5 } else { *reward };
                Some(MissionResult {
                    reward: effective_reward,
                    remove_cargo: Some((*resource, *amount_kg)),
                    smuggle_caught: caught,
                })
            } else {
                None
            }
        }
        EventType::BroadcastRequest { .. } | EventType::RareFind { .. } => None,
    }
}

#[derive(Debug)]
pub struct MissionResult {
    pub reward: f64,
    pub remove_cargo: Option<(Resource, f64)>,
    pub smuggle_caught: bool,
}

/// A mid-transit event that can occur during space flight.
#[derive(Clone, Debug)]
pub struct TransitEvent {
    /// Description of what happened.
    pub description: String,
    /// Type of transit event.
    pub event_type: TransitEventType,
}

/// Types of events that can happen during transit.
#[derive(Clone, Debug)]
pub enum TransitEventType {
    /// Distress signal from a nearby body — player can divert.
    DistressSignal { body_idx: usize, reward: f64 },
    /// Fuel leak reduces available fuel.
    FuelLeak { amount: f64 },
    /// Found salvage floating in space — free resources.
    Salvage { resource: Resource, amount_kg: f64 },
    /// Navigation hazard — adds time to transit.
    NavigationHazard { delay_seconds: f64 },
    /// Pirate ambush — cargo stolen during transit.
    PirateAmbush { resource: Resource, amount_kg: f64 },
    /// Anomaly discovery — scientific data or rare find worth credits.
    AnomalyDiscovery { credits: f64 },
}

/// Roll for transit events during a flight.
///
/// Called periodically during transit. Chance increases with distance traveled.
pub fn check_transit_event(
    system: &SolarSystem,
    from: usize,
    _to: usize,
    _time: f64,
    rng: &mut Rng,
) -> Option<TransitEvent> {
    // 5% chance per check
    if rng.gen_range(0.0, 1.0) > 0.05 {
        return None;
    }

    let inhabited = system.inhabited_indices();
    if inhabited.len() < 2 {
        return None;
    }

    let roll = rng.gen_range(0.0, 1.0);
    if roll < 0.20 {
        // Distress signal
        let dest = pick_different_body(rng, &inhabited, from);
        let reward = rng.gen_range(5_000.0, 25_000.0);
        let name = &system.bodies[dest].name;
        Some(TransitEvent {
            description: format!("Distress signal received from {name}! Reward: {reward:.0} cr"),
            event_type: TransitEventType::DistressSignal { body_idx: dest, reward },
        })
    } else if roll < 0.35 {
        // Fuel leak
        let amount = rng.gen_range(50.0, 200.0);
        Some(TransitEvent {
            description: format!("Minor fuel leak detected! Lost {amount:.0} kg of fuel."),
            event_type: TransitEventType::FuelLeak { amount },
        })
    } else if roll < 0.55 {
        // Salvage
        let resource = *rng.pick(ALL_RESOURCES);
        let amount_kg = rng.gen_range(20.0, 100.0);
        Some(TransitEvent {
            description: format!(
                "Detected salvage: {amount_kg:.0} kg of {} floating nearby!",
                resource.name()
            ),
            event_type: TransitEventType::Salvage { resource, amount_kg },
        })
    } else if roll < 0.70 {
        // Navigation hazard
        let delay_days = rng.gen_range(1.0, 10.0);
        let delay_seconds = delay_days * 86_400.0;
        Some(TransitEvent {
            description: format!(
                "Navigation hazard! Forced to detour — adds {delay_days:.0} days to journey."
            ),
            event_type: TransitEventType::NavigationHazard { delay_seconds },
        })
    } else if roll < 0.85 {
        // Pirate ambush — lose some cargo
        let resource = *rng.pick(ALL_RESOURCES);
        let amount_kg = rng.gen_range(10.0, 80.0);
        Some(TransitEvent {
            description: format!(
                "Pirate raiders! They seized {amount_kg:.0} kg of {}.",
                resource.name()
            ),
            event_type: TransitEventType::PirateAmbush { resource, amount_kg },
        })
    } else {
        // Anomaly discovery — scientific data worth credits
        let credits = rng.gen_range(1_000.0, 8_000.0);
        Some(TransitEvent {
            description: format!(
                "Anomaly detected! Scanning yields valuable data worth {credits:.0} cr."
            ),
            event_type: TransitEventType::AnomalyDiscovery { credits },
        })
    }
}

/// Apply a transit event's effects to the game state.
pub fn apply_transit_event(event: &TransitEvent, ship: &mut crate::ship::Ship) {
    match &event.event_type {
        TransitEventType::FuelLeak { amount } => {
            ship.fuel = (ship.fuel - amount).max(0.0);
        }
        TransitEventType::Salvage { resource, amount_kg } => {
            ship.add_cargo(*resource, *amount_kg);
        }
        TransitEventType::PirateAmbush { resource, amount_kg } => {
            ship.remove_cargo(*resource, *amount_kg);
        }
        TransitEventType::AnomalyDiscovery { credits } => {
            ship.credits += credits;
        }
        // Distress signals require player choice; nav hazards are handled by caller
        TransitEventType::DistressSignal { .. } | TransitEventType::NavigationHazard { .. } => {}
    }
}

fn pick_different_body(rng: &mut Rng, inhabited: &[usize], exclude: usize) -> usize {
    for _ in 0..10 {
        let idx = inhabited[rng.gen_range(0.0, inhabited.len() as f64) as usize % inhabited.len()];
        if idx != exclude {
            return idx;
        }
    }
    inhabited[0]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_is_mission() {
        assert!(EventType::Passenger { destination: 0, reward: 100.0 }.is_mission());
        assert!(EventType::Delivery {
            destination: 0,
            resource: Resource::Water,
            amount_kg: 10.0,
            reward: 100.0
        }
        .is_mission());
        assert!(
            EventType::Distress { destination: 0, reward: 100.0, deadline: 1000.0 }.is_mission()
        );
        assert!(EventType::Survey { destination: 0, reward: 100.0 }.is_mission());
        assert!(!EventType::BroadcastRequest {
            body: 0,
            resource: Resource::Water,
            bonus_multiplier: 1.5,
            deadline: 1000.0
        }
        .is_mission());
        assert!(!EventType::RareFind { resource: Resource::Water, amount_kg: 10.0, price: 50.0 }
            .is_mission());
        assert!(!EventType::Smuggle {
            destination: 0,
            resource: Resource::Water,
            amount_kg: 10.0,
            reward: 100.0,
            fine_chance: 0.3
        }
        .is_mission());
    }

    #[test]
    fn test_generate_events() {
        let system = SolarSystem::generate(42);
        let inhabited = system.inhabited_indices();
        let mut rng = Rng::new(42);
        let events = generate_events(&system, inhabited[0], 0.0, &mut rng);
        // With these probabilities, we should usually get some events
        // Run multiple times to ensure we get at least one
        let mut total_events = events.len();
        for seed in 1..10 {
            let mut rng = Rng::new(seed);
            total_events += generate_events(&system, inhabited[0], 0.0, &mut rng).len();
        }
        assert!(total_events > 0);
    }

    #[test]
    fn test_event_descriptions_nonempty() {
        let system = SolarSystem::generate(42);
        let inhabited = system.inhabited_indices();
        for seed in 0..20 {
            let mut rng = Rng::new(seed);
            let events = generate_events(&system, inhabited[0], 0.0, &mut rng);
            for event in &events {
                assert!(!event.description.is_empty());
            }
        }
    }

    #[test]
    fn test_pick_different() {
        let mut rng = Rng::new(42);
        let options = vec![1, 2, 3, 4, 5];
        for _ in 0..100 {
            let choice = pick_different(&mut rng, &options, 3);
            assert_ne!(choice, 3);
            assert!(options.contains(&choice));
        }
    }

    #[test]
    fn test_passenger_mission_complete() {
        let mut rng = Rng::new(42);
        let mission = Mission {
            description: "test".to_string(),
            event_type: EventType::Passenger { destination: 5, reward: 1000.0 },
            accepted_time: 0.0,
        };
        let result = check_mission_complete(&mission, 5, |_| 0.0, 0.0, &mut rng);
        assert!(result.is_some());
        assert!((result.unwrap().reward - 1000.0).abs() < 0.01);
    }

    #[test]
    fn test_passenger_mission_wrong_destination() {
        let mut rng = Rng::new(42);
        let mission = Mission {
            description: "test".to_string(),
            event_type: EventType::Passenger { destination: 5, reward: 1000.0 },
            accepted_time: 0.0,
        };
        let result = check_mission_complete(&mission, 3, |_| 0.0, 0.0, &mut rng);
        assert!(result.is_none());
    }

    #[test]
    fn test_delivery_mission_complete() {
        let mut rng = Rng::new(42);
        let mission = Mission {
            description: "test".to_string(),
            event_type: EventType::Delivery {
                destination: 5,
                resource: Resource::Water,
                amount_kg: 100.0,
                reward: 2000.0,
            },
            accepted_time: 0.0,
        };
        let result = check_mission_complete(
            &mission,
            5,
            |r| if r == Resource::Water { 150.0 } else { 0.0 },
            0.0,
            &mut rng,
        );
        assert!(result.is_some());
        let r = result.unwrap();
        assert!((r.reward - 2000.0).abs() < 0.01);
        assert!(r.remove_cargo.is_some());
    }

    #[test]
    fn test_delivery_mission_insufficient_cargo() {
        let mut rng = Rng::new(42);
        let mission = Mission {
            description: "test".to_string(),
            event_type: EventType::Delivery {
                destination: 5,
                resource: Resource::Water,
                amount_kg: 100.0,
                reward: 2000.0,
            },
            accepted_time: 0.0,
        };
        let result = check_mission_complete(&mission, 5, |_| 50.0, 0.0, &mut rng);
        assert!(result.is_none());
    }

    #[test]
    fn test_broadcast_not_completable() {
        let mut rng = Rng::new(42);
        let mission = Mission {
            description: "test".to_string(),
            event_type: EventType::BroadcastRequest {
                body: 5,
                resource: Resource::Water,
                bonus_multiplier: 2.0,
                deadline: 1e7,
            },
            accepted_time: 0.0,
        };
        let result = check_mission_complete(&mission, 5, |_| 1000.0, 0.0, &mut rng);
        assert!(result.is_none());
    }

    #[test]
    fn test_rare_find_not_completable() {
        let mut rng = Rng::new(42);
        let mission = Mission {
            description: "test".to_string(),
            event_type: EventType::RareFind {
                resource: Resource::Data,
                amount_kg: 10.0,
                price: 50.0,
            },
            accepted_time: 0.0,
        };
        let result = check_mission_complete(&mission, 0, |_| 0.0, 0.0, &mut rng);
        assert!(result.is_none());
    }

    #[test]
    fn test_destination_body_passenger() {
        let et = EventType::Passenger { destination: 5, reward: 1000.0 };
        assert_eq!(et.destination_body(), Some(5));
    }

    #[test]
    fn test_destination_body_delivery() {
        let et = EventType::Delivery {
            destination: 10,
            resource: Resource::Water,
            amount_kg: 50.0,
            reward: 2000.0,
        };
        assert_eq!(et.destination_body(), Some(10));
    }

    #[test]
    fn test_destination_body_broadcast() {
        let et = EventType::BroadcastRequest {
            body: 7,
            resource: Resource::Electronics,
            bonus_multiplier: 2.0,
            deadline: 1e7,
        };
        assert_eq!(et.destination_body(), Some(7));
    }

    #[test]
    fn test_destination_body_rare_find() {
        let et = EventType::RareFind { resource: Resource::Data, amount_kg: 10.0, price: 50.0 };
        assert_eq!(et.destination_body(), None);
    }

    #[test]
    fn test_distress_mission_complete() {
        let mut rng = Rng::new(42);
        let mission = Mission {
            description: "test distress".to_string(),
            event_type: EventType::Distress { destination: 5, reward: 5000.0, deadline: 1e7 },
            accepted_time: 0.0,
        };
        let result = check_mission_complete(&mission, 5, |_| 0.0, 0.0, &mut rng);
        assert!(result.is_some());
        assert!((result.unwrap().reward - 5000.0).abs() < 0.01);
    }

    #[test]
    fn test_distress_mission_wrong_destination() {
        let mut rng = Rng::new(42);
        let mission = Mission {
            description: "test distress".to_string(),
            event_type: EventType::Distress { destination: 5, reward: 5000.0, deadline: 1e7 },
            accepted_time: 0.0,
        };
        assert!(check_mission_complete(&mission, 3, |_| 0.0, 0.0, &mut rng).is_none());
    }

    #[test]
    fn test_distress_expired() {
        let mission = Mission {
            description: "test distress".to_string(),
            event_type: EventType::Distress { destination: 5, reward: 5000.0, deadline: 1000.0 },
            accepted_time: 0.0,
        };
        assert!(mission.is_expired(2000.0));
        assert!(!mission.is_expired(500.0));
    }

    #[test]
    fn test_passenger_not_expired() {
        let mission = Mission {
            description: "test".to_string(),
            event_type: EventType::Passenger { destination: 5, reward: 1000.0 },
            accepted_time: 0.0,
        };
        assert!(!mission.is_expired(1e10));
    }

    #[test]
    fn test_smuggle_mission_caught() {
        // Use fine_chance=1.0 to guarantee being caught
        let mut rng = Rng::new(42);
        let mission = Mission {
            description: "test smuggle".to_string(),
            event_type: EventType::Smuggle {
                destination: 5,
                resource: Resource::Electronics,
                amount_kg: 50.0,
                reward: 10000.0,
                fine_chance: 1.0,
            },
            accepted_time: 0.0,
        };
        let result = check_mission_complete(&mission, 5, |_| 60.0, 0.0, &mut rng);
        assert!(result.is_some());
        let r = result.unwrap();
        assert!(r.smuggle_caught);
        assert!((r.reward - 5000.0).abs() < 0.01); // 50% fine
        assert!(r.remove_cargo.is_some());
    }

    #[test]
    fn test_smuggle_mission_not_caught() {
        // Use fine_chance=0.0 to guarantee not being caught (but test via zero chance)
        let mut rng = Rng::new(42);
        let mission = Mission {
            description: "test smuggle".to_string(),
            event_type: EventType::Smuggle {
                destination: 5,
                resource: Resource::Electronics,
                amount_kg: 50.0,
                reward: 10000.0,
                fine_chance: 0.0,
            },
            accepted_time: 0.0,
        };
        let result = check_mission_complete(&mission, 5, |_| 60.0, 0.0, &mut rng);
        assert!(result.is_some());
        let r = result.unwrap();
        assert!(!r.smuggle_caught);
        assert!((r.reward - 10000.0).abs() < 0.01); // Full reward
        assert!(r.remove_cargo.is_some());
    }

    #[test]
    fn test_smuggle_reduction_prevents_catch() {
        // fine_chance=1.0 but smuggle_reduction=1.0 should prevent being caught
        let mut rng = Rng::new(42);
        let mission = Mission {
            description: "test smuggle with hold".to_string(),
            event_type: EventType::Smuggle {
                destination: 5,
                resource: Resource::Electronics,
                amount_kg: 50.0,
                reward: 10000.0,
                fine_chance: 1.0,
            },
            accepted_time: 0.0,
        };
        // With 100% reduction, effective chance is 0.0 → never caught
        let result = check_mission_complete(&mission, 5, |_| 60.0, 1.0, &mut rng);
        assert!(result.is_some());
        let r = result.unwrap();
        assert!(!r.smuggle_caught);
        assert!((r.reward - 10000.0).abs() < 0.01);
    }

    #[test]
    fn test_smuggle_partial_reduction() {
        // fine_chance=0.5 with smuggle_reduction=0.6 → effective 0.2
        let mission = Mission {
            description: "test partial reduction".to_string(),
            event_type: EventType::Smuggle {
                destination: 5,
                resource: Resource::Electronics,
                amount_kg: 50.0,
                reward: 10000.0,
                fine_chance: 0.5,
            },
            accepted_time: 0.0,
        };
        // Effective chance = 0.5 * (1.0 - 0.6) = 0.2
        // Run many times to verify statistical behavior
        let mut caught_count = 0;
        for seed in 0..100 {
            let mut r = Rng::new(seed);
            if let Some(result) = check_mission_complete(&mission, 5, |_| 60.0, 0.6, &mut r) {
                if result.smuggle_caught {
                    caught_count += 1;
                }
            }
        }
        // With effective chance 0.2, expect ~20 caught out of 100
        assert!(caught_count > 5);
        assert!(caught_count < 50);
    }

    #[test]
    fn test_smuggle_insufficient_cargo() {
        let mut rng = Rng::new(42);
        let mission = Mission {
            description: "test smuggle".to_string(),
            event_type: EventType::Smuggle {
                destination: 5,
                resource: Resource::Electronics,
                amount_kg: 50.0,
                reward: 10000.0,
                fine_chance: 0.2,
            },
            accepted_time: 0.0,
        };
        assert!(check_mission_complete(&mission, 5, |_| 10.0, 0.0, &mut rng).is_none());
    }

    #[test]
    fn test_survey_mission_complete() {
        let mut rng = Rng::new(42);
        let mission = Mission {
            description: "test survey".to_string(),
            event_type: EventType::Survey { destination: 5, reward: 3000.0 },
            accepted_time: 0.0,
        };
        let result = check_mission_complete(&mission, 5, |_| 0.0, 0.0, &mut rng);
        assert!(result.is_some());
        assert!((result.unwrap().reward - 3000.0).abs() < 0.01);
    }

    #[test]
    fn test_survey_wrong_destination() {
        let mut rng = Rng::new(42);
        let mission = Mission {
            description: "test survey".to_string(),
            event_type: EventType::Survey { destination: 5, reward: 3000.0 },
            accepted_time: 0.0,
        };
        assert!(check_mission_complete(&mission, 3, |_| 0.0, 0.0, &mut rng).is_none());
    }

    #[test]
    fn test_destination_body_distress() {
        let et = EventType::Distress { destination: 5, reward: 5000.0, deadline: 1e7 };
        assert_eq!(et.destination_body(), Some(5));
    }

    #[test]
    fn test_destination_body_smuggle() {
        let et = EventType::Smuggle {
            destination: 8,
            resource: Resource::Electronics,
            amount_kg: 50.0,
            reward: 10000.0,
            fine_chance: 0.2,
        };
        assert_eq!(et.destination_body(), Some(8));
    }

    #[test]
    fn test_destination_body_survey() {
        let et = EventType::Survey { destination: 12, reward: 3000.0 };
        assert_eq!(et.destination_body(), Some(12));
    }

    #[test]
    fn test_generate_events_few_inhabited() {
        // Create a system and ensure early return when < 2 inhabited
        let mut system = SolarSystem::generate(42);
        // Mark all bodies as uninhabited
        for body in &mut system.bodies {
            body.inhabited = false;
        }
        let mut rng = Rng::new(42);
        let events = generate_events(&system, 0, 0.0, &mut rng);
        assert!(events.is_empty());
    }

    #[test]
    fn test_generate_events_scaled_zero_credits() {
        let system = SolarSystem::generate_tutorial();
        let start = system.first_inhabited().unwrap();
        let mut rng = Rng::new(42);
        let events = generate_events_scaled(&system, start, 0.0, &mut rng, 0.0);
        // Should work without panicking; same as unscaled
        assert!(events.len() <= 10);
    }

    #[test]
    fn test_generate_events_scaled_mid_credits() {
        let system = SolarSystem::generate_tutorial();
        let start = system.first_inhabited().unwrap();
        let mut rng = Rng::new(42);
        let events = generate_events_scaled(&system, start, 0.0, &mut rng, 100_000.0);
        assert!(events.len() <= 10);
    }

    #[test]
    fn test_generate_events_scaled_high_credits() {
        let system = SolarSystem::generate_tutorial();
        let start = system.first_inhabited().unwrap();
        let mut rng = Rng::new(42);
        let events = generate_events_scaled(&system, start, 0.0, &mut rng, 1_000_000.0);
        assert!(events.len() <= 10);
    }

    #[test]
    fn test_smuggle_zero_fine_chance() {
        let mut rng = Rng::new(42);
        let mission = Mission {
            description: "test smuggle no fine".to_string(),
            event_type: EventType::Smuggle {
                destination: 5,
                resource: Resource::Electronics,
                amount_kg: 50.0,
                reward: 10000.0,
                fine_chance: 0.0,
            },
            accepted_time: 0.0,
        };
        let result = check_mission_complete(&mission, 5, |_| 60.0, 0.0, &mut rng);
        assert!(result.is_some());
        assert!((result.unwrap().reward - 10000.0).abs() < 0.01);
    }

    #[test]
    fn test_generate_tutorial_events_always_has_mission() {
        let system = SolarSystem::generate_tutorial();
        let start = system.first_inhabited().unwrap();
        // Test across many seeds — should always have at least one mission event
        for seed in 0..50 {
            let mut rng = Rng::new(seed);
            let events = generate_tutorial_events(&system, start, 0.0, &mut rng);
            let has_mission = events.iter().any(|e| e.event_type.is_mission());
            assert!(has_mission);
        }
    }

    #[test]
    fn test_delivery_avoids_produced_resource() {
        let system = SolarSystem::generate(42);
        let inhabited = system.inhabited_indices();
        for seed in 0..100 {
            let mut rng = Rng::new(seed);
            let events = generate_events(&system, inhabited[0], 0.0, &mut rng);
            for event in &events {
                if let EventType::Delivery { destination, resource, .. }
                | EventType::Smuggle { destination, resource, .. } = &event.event_type
                {
                    let settlement = system.bodies[*destination].settlement;
                    if let Some(s) = settlement {
                        assert!(!s.produces().contains(resource));
                    }
                }
            }
        }
    }

    #[test]
    fn test_pick_non_produced_resource_avoids_produced() {
        let settlement = Some(SettlementType::AgriDome);
        // AgriDome produces Organics + Carbon
        for seed in 0..100 {
            let mut rng = Rng::new(seed);
            let resource = pick_non_produced_resource(&mut rng, settlement);
            assert_ne!(resource, Resource::Organics);
            assert_ne!(resource, Resource::Carbon);
        }
    }

    #[test]
    fn test_pick_non_produced_resource_no_settlement() {
        let mut rng = Rng::new(42);
        // No settlement — any resource is fine, just shouldn't panic
        let _resource = pick_non_produced_resource(&mut rng, None);
    }

    #[test]
    fn test_generate_tutorial_events_fallback() {
        // Use a system with few inhabited bodies to maximize chance of needing fallback
        let system = SolarSystem::generate_tutorial();
        let start = system.first_inhabited().unwrap();
        // Run enough seeds that some will have no natural missions
        let mut fallback_needed = false;
        for seed in 0..100 {
            let mut rng_check = Rng::new(seed);
            let normal = generate_events(&system, start, 0.0, &mut rng_check);
            let has_natural_mission = normal.iter().any(|e| e.event_type.is_mission());
            if !has_natural_mission {
                fallback_needed = true;
                let mut rng_tut = Rng::new(seed);
                let tutorial = generate_tutorial_events(&system, start, 0.0, &mut rng_tut);
                assert!(tutorial.len() > normal.len());
                break;
            }
        }
        assert!(fallback_needed);
    }

    #[test]
    fn test_check_transit_event_most_miss() {
        let system = SolarSystem::generate_tutorial();
        let inhabited = system.inhabited_indices();
        let mut rng = Rng::new(42);
        // Most checks should return None (95% miss rate)
        let mut none_count = 0;
        for _ in 0..100 {
            if check_transit_event(&system, inhabited[0], inhabited[1], 0.0, &mut rng).is_none() {
                none_count += 1;
            }
        }
        assert!(none_count > 50);
    }

    #[test]
    fn test_check_transit_event_all_types() {
        let system = SolarSystem::generate_tutorial();
        let inhabited = system.inhabited_indices();
        let mut found_distress = false;
        let mut found_fuel_leak = false;
        let mut found_salvage = false;
        let mut found_hazard = false;
        let mut found_pirate = false;
        let mut found_anomaly = false;
        for seed in 0..2000 {
            let mut rng = Rng::new(seed);
            if let Some(event) =
                check_transit_event(&system, inhabited[0], inhabited[1], 0.0, &mut rng)
            {
                match &event.event_type {
                    TransitEventType::DistressSignal { .. } => found_distress = true,
                    TransitEventType::FuelLeak { .. } => found_fuel_leak = true,
                    TransitEventType::Salvage { .. } => found_salvage = true,
                    TransitEventType::NavigationHazard { .. } => found_hazard = true,
                    TransitEventType::PirateAmbush { .. } => found_pirate = true,
                    TransitEventType::AnomalyDiscovery { .. } => found_anomaly = true,
                }
                assert!(!event.description.is_empty());
            }
        }
        assert!(found_distress);
        assert!(found_fuel_leak);
        assert!(found_salvage);
        assert!(found_hazard);
        assert!(found_pirate);
        assert!(found_anomaly);
    }

    #[test]
    fn test_check_transit_event_few_inhabited() {
        let mut system = SolarSystem::generate_tutorial();
        for body in &mut system.bodies {
            body.inhabited = false;
        }
        let mut rng = Rng::new(0);
        // Should return None when < 2 inhabited
        for seed in 0..50 {
            let mut rng2 = Rng::new(seed);
            assert!(check_transit_event(&system, 0, 1, 0.0, &mut rng2).is_none());
        }
        let _ = &mut rng;
    }

    #[test]
    fn test_apply_transit_event_fuel_leak() {
        let mut ship = crate::ship::Ship::new_starter();
        ship.fuel = 1000.0;
        let event = TransitEvent {
            description: "Fuel leak!".to_string(),
            event_type: TransitEventType::FuelLeak { amount: 150.0 },
        };
        apply_transit_event(&event, &mut ship);
        assert!((ship.fuel - 850.0).abs() < 0.01);
    }

    #[test]
    fn test_apply_transit_event_fuel_leak_clamp() {
        let mut ship = crate::ship::Ship::new_starter();
        ship.fuel = 50.0;
        let event = TransitEvent {
            description: "Big leak!".to_string(),
            event_type: TransitEventType::FuelLeak { amount: 200.0 },
        };
        apply_transit_event(&event, &mut ship);
        assert!((ship.fuel).abs() < 0.01);
    }

    #[test]
    fn test_apply_transit_event_salvage() {
        let mut ship = crate::ship::Ship::new_starter();
        let event = TransitEvent {
            description: "Found salvage!".to_string(),
            event_type: TransitEventType::Salvage { resource: Resource::Water, amount_kg: 50.0 },
        };
        apply_transit_event(&event, &mut ship);
        let water = ship.cargo.iter().find(|c| c.resource == Resource::Water);
        assert!(water.is_some());
        assert!((water.unwrap().amount_kg - 50.0).abs() < 0.01);
    }

    #[test]
    fn test_apply_transit_event_distress_no_effect() {
        let mut ship = crate::ship::Ship::new_starter();
        let initial_fuel = ship.fuel;
        let event = TransitEvent {
            description: "Distress!".to_string(),
            event_type: TransitEventType::DistressSignal { body_idx: 1, reward: 5000.0 },
        };
        apply_transit_event(&event, &mut ship);
        assert!((ship.fuel - initial_fuel).abs() < 0.01);
    }

    #[test]
    fn test_apply_transit_event_nav_hazard_no_ship_effect() {
        let mut ship = crate::ship::Ship::new_starter();
        let initial_fuel = ship.fuel;
        let event = TransitEvent {
            description: "Hazard!".to_string(),
            event_type: TransitEventType::NavigationHazard { delay_seconds: 86_400.0 },
        };
        apply_transit_event(&event, &mut ship);
        assert!((ship.fuel - initial_fuel).abs() < 0.01);
    }

    #[test]
    fn test_apply_transit_event_pirate_ambush() {
        let mut ship = crate::ship::Ship::new_starter();
        ship.add_cargo(Resource::Electronics, 50.0);
        let event = TransitEvent {
            description: "Pirates!".to_string(),
            event_type: TransitEventType::PirateAmbush {
                resource: Resource::Electronics,
                amount_kg: 30.0,
            },
        };
        apply_transit_event(&event, &mut ship);
        assert!((ship.cargo_amount(Resource::Electronics) - 20.0).abs() < 0.01);
    }

    #[test]
    fn test_apply_transit_event_pirate_no_cargo() {
        let mut ship = crate::ship::Ship::new_starter();
        let initial_credits = ship.credits;
        let event = TransitEvent {
            description: "Pirates!".to_string(),
            event_type: TransitEventType::PirateAmbush {
                resource: Resource::Electronics,
                amount_kg: 30.0,
            },
        };
        // No cargo to steal — should not crash or affect credits
        apply_transit_event(&event, &mut ship);
        assert!((ship.credits - initial_credits).abs() < 0.01);
    }

    #[test]
    fn test_apply_transit_event_anomaly_discovery() {
        let mut ship = crate::ship::Ship::new_starter();
        let initial_credits = ship.credits;
        let event = TransitEvent {
            description: "Anomaly!".to_string(),
            event_type: TransitEventType::AnomalyDiscovery { credits: 5000.0 },
        };
        apply_transit_event(&event, &mut ship);
        assert!((ship.credits - initial_credits - 5000.0).abs() < 0.01);
    }

    #[test]
    fn test_pick_different_body_fallback() {
        let mut rng = Rng::new(42);
        // With only one option that matches exclude, should return inhabited[0] as fallback
        let result = pick_different_body(&mut rng, &[5], 5);
        assert_eq!(result, 5);
    }

    #[test]
    fn test_pick_different_body_success() {
        let mut rng = Rng::new(42);
        let options = vec![1, 2, 3, 4, 5];
        for _ in 0..50 {
            let result = pick_different_body(&mut rng, &options, 3);
            assert_ne!(result, 3);
            assert!(options.contains(&result));
        }
    }

    // --- Statistical distribution tests ---

    #[test]
    fn test_event_frequency_distribution() {
        // Run event generation over many seeds and verify frequencies match expected probabilities
        let system = SolarSystem::generate(42);
        let inhabited = system.inhabited_indices();
        let body = inhabited[0];
        let n = 5000;

        let mut passenger_count = 0;
        let mut delivery_count = 0;
        let mut broadcast_count = 0;
        let mut rare_find_count = 0;
        let mut distress_count = 0;
        let mut smuggle_count = 0;
        let mut survey_count = 0;

        for seed in 0..n {
            let mut rng = Rng::new(seed);
            let events = generate_events(&system, body, 0.0, &mut rng);
            for event in &events {
                match &event.event_type {
                    EventType::Passenger { .. } => passenger_count += 1,
                    EventType::Delivery { .. } => delivery_count += 1,
                    EventType::BroadcastRequest { .. } => broadcast_count += 1,
                    EventType::RareFind { .. } => rare_find_count += 1,
                    EventType::Distress { .. } => distress_count += 1,
                    EventType::Smuggle { .. } => smuggle_count += 1,
                    EventType::Survey { .. } => survey_count += 1,
                }
            }
        }

        let n_f = n as f64;
        // Expected: Passenger 40%, Delivery 35%, Broadcast 25%, Rare 20%
        // Distress 15% (low credits), Smuggle 10%, Survey 10%
        // Allow ±5% tolerance
        let check = |name: &str, count: u32, expected: f64| {
            let actual = f64::from(count) / n_f;
            assert!(
                (actual - expected).abs() < 0.05,
                "{name}: actual={actual:.3}, expected={expected:.3}"
            );
        };
        check("Passenger", passenger_count, 0.40);
        check("Delivery", delivery_count, 0.35);
        check("Broadcast", broadcast_count, 0.25);
        check("RareFind", rare_find_count, 0.20);
        check("Distress", distress_count, 0.15);
        check("Smuggle", smuggle_count, 0.10);
        check("Survey", survey_count, 0.10);
    }

    #[test]
    fn test_reward_scaling_by_credits() {
        // Late-game (>500k) rewards should be ~3x early-game rewards on average
        let system = SolarSystem::generate(42);
        let inhabited = system.inhabited_indices();
        let body = inhabited[0];
        let n = 2000;

        let mut early_total = 0.0;
        let mut early_count = 0;
        let mut late_total = 0.0;
        let mut late_count = 0;

        for seed in 0..n {
            let mut rng_early = Rng::new(seed);
            let early = generate_events_scaled(&system, body, 0.0, &mut rng_early, 0.0);
            for e in &early {
                if let EventType::Passenger { reward, .. } = &e.event_type {
                    early_total += reward;
                    early_count += 1;
                }
            }

            let mut rng_late = Rng::new(seed);
            let late = generate_events_scaled(&system, body, 0.0, &mut rng_late, 1_000_000.0);
            for e in &late {
                if let EventType::Passenger { reward, .. } = &e.event_type {
                    late_total += reward;
                    late_count += 1;
                }
            }
        }

        if early_count > 0 && late_count > 0 {
            let early_avg = early_total / f64::from(early_count);
            let late_avg = late_total / f64::from(late_count);
            let ratio = late_avg / early_avg;
            // Late-game reward_mult = 3.0, so ratio should be near 3.0
            assert!(ratio > 2.0 && ratio < 4.0, "reward scaling ratio: {ratio:.2}, expected ~3.0");
        }
    }

    #[test]
    fn test_distress_frequency_increases_with_credits() {
        // Distress chance: 15% at low credits, 25% at mid+ credits
        let system = SolarSystem::generate(42);
        let inhabited = system.inhabited_indices();
        let body = inhabited[0];
        let n = 3000;

        let mut distress_low = 0_u32;
        let mut distress_high = 0_u32;

        for seed in 0..n {
            let mut rng_low = Rng::new(seed);
            let events_low = generate_events_scaled(&system, body, 0.0, &mut rng_low, 0.0);
            if events_low.iter().any(|e| matches!(e.event_type, EventType::Distress { .. })) {
                distress_low += 1;
            }

            let mut rng_high = Rng::new(seed);
            let events_high = generate_events_scaled(&system, body, 0.0, &mut rng_high, 100_000.0);
            if events_high.iter().any(|e| matches!(e.event_type, EventType::Distress { .. })) {
                distress_high += 1;
            }
        }

        let rate_low = f64::from(distress_low) / n as f64;
        let rate_high = f64::from(distress_high) / n as f64;
        assert!(rate_low < 0.20, "low credit distress rate too high: {rate_low}");
        assert!(rate_high > 0.20, "high credit distress rate too low: {rate_high}");
        assert!(rate_high > rate_low, "distress should increase with credits");
    }

    #[test]
    fn test_smuggle_frequency_increases_with_credits() {
        // Smuggle chance: 10% at low credits, 20% at >500k
        let system = SolarSystem::generate(42);
        let inhabited = system.inhabited_indices();
        let body = inhabited[0];
        let n = 3000;

        let mut smuggle_low = 0_u32;
        let mut smuggle_high = 0_u32;

        for seed in 0..n {
            let mut rng_low = Rng::new(seed);
            let events_low = generate_events_scaled(&system, body, 0.0, &mut rng_low, 0.0);
            if events_low.iter().any(|e| matches!(e.event_type, EventType::Smuggle { .. })) {
                smuggle_low += 1;
            }

            let mut rng_high = Rng::new(seed);
            let events_high =
                generate_events_scaled(&system, body, 0.0, &mut rng_high, 1_000_000.0);
            if events_high.iter().any(|e| matches!(e.event_type, EventType::Smuggle { .. })) {
                smuggle_high += 1;
            }
        }

        let rate_low = f64::from(smuggle_low) / n as f64;
        let rate_high = f64::from(smuggle_high) / n as f64;
        assert!(rate_low < 0.15, "low credit smuggle rate too high: {rate_low}");
        assert!(rate_high > 0.15, "high credit smuggle rate too low: {rate_high}");
        assert!(rate_high > rate_low, "smuggle should increase with credits");
    }

    #[test]
    fn test_transit_event_all_types_have_descriptions() {
        let system = SolarSystem::generate(42);
        let inhabited = system.inhabited_indices();
        let mut saw_types = std::collections::HashSet::new();
        for seed in 0..10_000_u64 {
            let mut rng = Rng::new(seed);
            if let Some(event) =
                check_transit_event(&system, inhabited[0], inhabited[1], 0.0, &mut rng)
            {
                assert!(!event.description.is_empty());
                let type_name = match &event.event_type {
                    TransitEventType::DistressSignal { .. } => "distress",
                    TransitEventType::FuelLeak { .. } => "fuel_leak",
                    TransitEventType::Salvage { .. } => "salvage",
                    TransitEventType::NavigationHazard { .. } => "nav_hazard",
                    TransitEventType::PirateAmbush { .. } => "pirate",
                    TransitEventType::AnomalyDiscovery { .. } => "anomaly",
                };
                saw_types.insert(type_name);
            }
        }
        assert_eq!(saw_types.len(), 6, "Not all 6 transit event types generated");
    }

    #[test]
    fn test_transit_event_value_ranges() {
        let system = SolarSystem::generate(42);
        let inhabited = system.inhabited_indices();
        for seed in 0..10_000_u64 {
            let mut rng = Rng::new(seed);
            if let Some(event) =
                check_transit_event(&system, inhabited[0], inhabited[1], 0.0, &mut rng)
            {
                match &event.event_type {
                    TransitEventType::DistressSignal { reward, .. } => {
                        assert!(*reward >= 5_000.0 && *reward <= 25_000.0);
                    }
                    TransitEventType::FuelLeak { amount } => {
                        assert!(*amount >= 50.0 && *amount <= 200.0);
                    }
                    TransitEventType::Salvage { amount_kg, .. } => {
                        assert!(*amount_kg >= 20.0 && *amount_kg <= 100.0);
                    }
                    TransitEventType::NavigationHazard { delay_seconds } => {
                        assert!(*delay_seconds >= 86_400.0 && *delay_seconds <= 864_000.0);
                    }
                    TransitEventType::PirateAmbush { amount_kg, .. } => {
                        assert!(*amount_kg >= 10.0 && *amount_kg <= 80.0);
                    }
                    TransitEventType::AnomalyDiscovery { credits } => {
                        assert!(*credits >= 1_000.0 && *credits <= 8_000.0);
                    }
                }
            }
        }
    }

    #[test]
    fn test_all_event_types_generated() {
        // Verify all 7 event types (Passenger, Delivery, Broadcast, RareFind, Distress, Smuggle, Survey)
        // can be generated
        let system = SolarSystem::generate(42);
        let inhabited = system.inhabited_indices();
        let body = inhabited[0];
        let mut types = std::collections::HashSet::new();
        for seed in 0..5000_u64 {
            let mut rng = Rng::new(seed);
            let events = generate_events_scaled(&system, body, 0.0, &mut rng, 600_000.0);
            for e in &events {
                let name = match &e.event_type {
                    EventType::Passenger { .. } => "Passenger",
                    EventType::Delivery { .. } => "Delivery",
                    EventType::BroadcastRequest { .. } => "Broadcast",
                    EventType::RareFind { .. } => "RareFind",
                    EventType::Distress { .. } => "Distress",
                    EventType::Smuggle { .. } => "Smuggle",
                    EventType::Survey { .. } => "Survey",
                };
                types.insert(name);
            }
        }
        assert!(types.contains("Passenger"), "No Passenger events generated");
        assert!(types.contains("Delivery"), "No Delivery events generated");
        assert!(types.contains("Broadcast"), "No Broadcast events generated");
        assert!(types.contains("RareFind"), "No RareFind events generated");
        assert!(types.contains("Distress"), "No Distress events generated");
        assert!(types.contains("Smuggle"), "No Smuggle events generated");
        // Survey requires uninhabited bodies, which generate(42) should have
        assert!(types.contains("Survey"), "No Survey events generated");
    }

    #[test]
    fn test_is_mission_exhaustive() {
        // Verify is_mission() returns correct values for all EventType variants
        assert!(EventType::Passenger { destination: 0, reward: 100.0 }.is_mission());
        assert!(EventType::Delivery {
            destination: 0,
            resource: Resource::Water,
            amount_kg: 10.0,
            reward: 100.0
        }
        .is_mission());
        assert!(!EventType::BroadcastRequest {
            body: 0,
            resource: Resource::Water,
            bonus_multiplier: 1.5,
            deadline: 1000.0
        }
        .is_mission());
        assert!(!EventType::RareFind { resource: Resource::Water, amount_kg: 10.0, price: 100.0 }
            .is_mission());
        assert!(
            EventType::Distress { destination: 0, reward: 100.0, deadline: 1000.0 }.is_mission()
        );
        assert!(!EventType::Smuggle {
            destination: 0,
            resource: Resource::Water,
            amount_kg: 10.0,
            reward: 100.0,
            fine_chance: 0.5
        }
        .is_mission());
        assert!(EventType::Survey { destination: 0, reward: 100.0 }.is_mission());
    }
}
