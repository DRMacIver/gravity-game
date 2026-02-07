use crate::economy::{Resource, ALL_RESOURCES};
use crate::rng::Rng;
use crate::world::SolarSystem;

#[allow(missing_docs)]
#[derive(Clone, Debug)]
pub enum EventType {
    Passenger { destination: usize, reward: f64 },
    Delivery { destination: usize, resource: Resource, amount_kg: f64, reward: f64 },
    BroadcastRequest { body: usize, resource: Resource, bonus_multiplier: f64, deadline: f64 },
    RareFind { resource: Resource, amount_kg: f64, price: f64 },
}

impl EventType {
    /// Returns the destination body index for events that have one.
    pub const fn destination_body(&self) -> Option<usize> {
        match self {
            Self::Passenger { destination, .. } | Self::Delivery { destination, .. } => {
                Some(*destination)
            }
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

/// Generate random events available at a given body.
pub fn generate_events(
    system: &SolarSystem,
    body_idx: usize,
    current_time: f64,
    rng: &mut Rng,
) -> Vec<Event> {
    let mut events = Vec::new();
    let inhabited = system.inhabited_indices();

    if inhabited.len() < 2 {
        return events;
    }

    // Passenger event (40% chance)
    if rng.gen_bool(0.4) {
        let dest = pick_different(rng, &inhabited, body_idx);
        let reward = rng.gen_range(500.0, 5000.0);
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
        let resource = *rng.pick(ALL_RESOURCES);
        let amount_kg = rng.gen_range(20.0, 200.0);
        let reward = amount_kg * resource.base_price() * rng.gen_range(1.5, 3.0);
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
        let resource = *rng.pick(ALL_RESOURCES);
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
        events.push(Event {
            description: format!(
                "Salvager offers {amount_kg:.0} kg of {res_name} at {price:.1} cr/kg"
            ),
            event_type: EventType::RareFind { resource, amount_kg, price },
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

/// Check if a mission is complete. Returns the reward if so.
pub fn check_mission_complete(
    mission: &Mission,
    current_body: usize,
    cargo_has: impl Fn(Resource) -> f64,
) -> Option<MissionResult> {
    match &mission.event_type {
        EventType::Passenger { destination, reward } => {
            if current_body == *destination {
                Some(MissionResult { reward: *reward, remove_cargo: None })
            } else {
                None
            }
        }
        EventType::Delivery { destination, resource, amount_kg, reward } => {
            if current_body == *destination && cargo_has(*resource) >= *amount_kg {
                Some(MissionResult { reward: *reward, remove_cargo: Some((*resource, *amount_kg)) })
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
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert!(total_events > 0, "should generate some events across multiple seeds");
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
        let mission = Mission {
            description: "test".to_string(),
            event_type: EventType::Passenger { destination: 5, reward: 1000.0 },
            accepted_time: 0.0,
        };
        let result = check_mission_complete(&mission, 5, |_| 0.0);
        assert!(result.is_some());
        assert!((result.unwrap().reward - 1000.0).abs() < 0.01);
    }

    #[test]
    fn test_passenger_mission_wrong_destination() {
        let mission = Mission {
            description: "test".to_string(),
            event_type: EventType::Passenger { destination: 5, reward: 1000.0 },
            accepted_time: 0.0,
        };
        let result = check_mission_complete(&mission, 3, |_| 0.0);
        assert!(result.is_none());
    }

    #[test]
    fn test_delivery_mission_complete() {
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
        let result =
            check_mission_complete(&mission, 5, |r| if r == Resource::Water { 150.0 } else { 0.0 });
        assert!(result.is_some());
        let r = result.unwrap();
        assert!((r.reward - 2000.0).abs() < 0.01);
        assert!(r.remove_cargo.is_some());
    }

    #[test]
    fn test_delivery_mission_insufficient_cargo() {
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
        let result = check_mission_complete(&mission, 5, |_| 50.0);
        assert!(result.is_none());
    }

    #[test]
    fn test_broadcast_not_completable() {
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
        let result = check_mission_complete(&mission, 5, |_| 1000.0);
        assert!(result.is_none());
    }

    #[test]
    fn test_rare_find_not_completable() {
        let mission = Mission {
            description: "test".to_string(),
            event_type: EventType::RareFind {
                resource: Resource::Data,
                amount_kg: 10.0,
                price: 50.0,
            },
            accepted_time: 0.0,
        };
        let result = check_mission_complete(&mission, 0, |_| 0.0);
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
}
