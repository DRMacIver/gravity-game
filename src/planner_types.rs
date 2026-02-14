use glam::DVec2;

use crate::transfer::{BurnMarker, Trajectory, TransferOption};

/// A single impulsive burn at a scheduled time.
#[derive(Clone, Debug)]
pub struct PlannedBurn {
    /// Time at which the burn occurs (absolute game time in seconds).
    pub time: f64,
    /// Delta-v vector: direction and magnitude of the velocity change.
    pub delta_v: DVec2,
}

/// A candidate transfer found during Lambert sampling (Phases 1-2).
///
/// These are approximate solutions — the burn vectors come from Lambert
/// solving under simplified gravity. They are refined against N-body
/// gravity in Phase 4.
#[derive(Clone, Debug)]
pub struct TransferCandidate {
    /// Departure time (absolute game time in seconds).
    pub t_depart: f64,
    /// Arrival time (absolute game time in seconds).
    pub t_arrive: f64,
    /// Sequence of impulsive burns (departure, flyby correction, etc.).
    pub burns: Vec<PlannedBurn>,
    /// Total delta-v magnitude (sum of all burn magnitudes).
    pub dv_total: f64,
    /// Fuel required (kg), from Tsiolkovsky equation.
    pub fuel: f64,
    /// Total elapsed time from `t_now` (seconds).
    pub elapsed: f64,
    /// Flyby body indices, if any.
    pub via_bodies: Vec<usize>,
}

/// A fully refined route option ready for presentation to the player.
///
/// Created from a `TransferCandidate` after N-body refinement (Phase 4).
/// Contains a physics-simulated trajectory suitable for rendering and
/// gameplay.
#[derive(Clone, Debug)]
pub struct PlannerRouteOption {
    /// Total time from now to arrival (seconds).
    pub total_time: f64,
    /// Total fuel consumed (kg).
    pub fuel_consumed: f64,
    /// Departure time (absolute game time in seconds).
    pub departure_time: f64,
    /// Ordered sequence of impulsive burns.
    pub burn_sequence: Vec<PlannedBurn>,
    /// Physics-simulated trajectory (REBOUND-backed waypoints).
    pub trajectory: Trajectory,
    /// Flyby body indices, if any.
    pub via_bodies: Vec<usize>,
}

impl PlannerRouteOption {
    /// Convert to the game's existing `TransferOption` format.
    ///
    /// Requires additional context from the game state: departure/arrival
    /// body positions, orbital velocities, etc.
    pub fn to_transfer_option(
        &self,
        label: String,
        wait_time: f64,
        departure_vel: DVec2,
        orbital_vel: DVec2,
        arrival_pos: DVec2,
    ) -> TransferOption {
        let via_body = self.via_bodies.first().copied();
        let burns = self
            .burn_sequence
            .iter()
            .map(|b| BurnMarker { position: DVec2::ZERO, dv_vector: b.delta_v })
            .collect();

        TransferOption {
            label,
            delta_v: self.burn_sequence.iter().map(|b| b.delta_v.length()).sum(),
            travel_time: self.trajectory.travel_time(),
            wait_time,
            fuel_required: self.fuel_consumed,
            affordable: true, // caller checks affordability
            trajectory: self.trajectory.clone(),
            departure_vel,
            orbital_vel,
            arrival_pos,
            via_body,
            fuel_per_burn: vec![],
            burn_fractions: vec![],
            burns,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_planned_burn_clone_debug() {
        let burn = PlannedBurn { time: 100.0, delta_v: DVec2::new(1.0, 2.0) };
        let cloned = burn.clone();
        assert!((cloned.time - burn.time).abs() < f64::EPSILON);
        assert_eq!(cloned.delta_v, burn.delta_v);
        let debug = format!("{burn:?}");
        assert!(debug.contains("PlannedBurn"));
    }

    #[test]
    fn test_transfer_candidate_construction() {
        let c = TransferCandidate {
            t_depart: 1000.0,
            t_arrive: 5000.0,
            burns: vec![PlannedBurn { time: 1000.0, delta_v: DVec2::new(100.0, 0.0) }],
            dv_total: 100.0,
            fuel: 50.0,
            elapsed: 4000.0,
            via_bodies: vec![],
        };
        assert_eq!(c.burns.len(), 1);
        assert!(c.via_bodies.is_empty());
        let debug = format!("{c:?}");
        assert!(debug.contains("TransferCandidate"));
    }

    #[test]
    fn test_transfer_candidate_with_flyby() {
        let c = TransferCandidate {
            t_depart: 1000.0,
            t_arrive: 10_000.0,
            burns: vec![
                PlannedBurn { time: 1000.0, delta_v: DVec2::new(100.0, 0.0) },
                PlannedBurn { time: 5000.0, delta_v: DVec2::new(0.0, 50.0) },
            ],
            dv_total: 150.0,
            fuel: 80.0,
            elapsed: 9000.0,
            via_bodies: vec![3],
        };
        assert_eq!(c.via_bodies, vec![3]);
        assert_eq!(c.burns.len(), 2);
    }

    #[test]
    fn test_planner_route_option_to_transfer_option() {
        let traj =
            Trajectory::from_waypoints(vec![DVec2::new(0.0, 0.0), DVec2::new(1e11, 0.0)], 86_400.0);
        let route = PlannerRouteOption {
            total_time: 86_400.0,
            fuel_consumed: 500.0,
            departure_time: 0.0,
            burn_sequence: vec![PlannedBurn { time: 0.0, delta_v: DVec2::new(1000.0, 0.0) }],
            trajectory: traj,
            via_bodies: vec![],
        };

        let option = route.to_transfer_option(
            "Economy".to_string(),
            100.0,
            DVec2::new(1000.0, 0.0),
            DVec2::new(0.0, 30_000.0),
            DVec2::new(1e11, 0.0),
        );

        assert_eq!(option.label, "Economy");
        assert!((option.travel_time - 86_400.0).abs() < 1.0);
        assert!((option.fuel_required - 500.0).abs() < 0.01);
        assert!((option.wait_time - 100.0).abs() < 0.01);
        assert!(option.via_body.is_none());
        assert_eq!(option.burns.len(), 1);
    }

    #[test]
    fn test_planner_route_with_flyby_conversion() {
        let traj =
            Trajectory::from_waypoints(vec![DVec2::new(0.0, 0.0), DVec2::new(1e11, 0.0)], 86_400.0);
        let route = PlannerRouteOption {
            total_time: 86_400.0,
            fuel_consumed: 300.0,
            departure_time: 0.0,
            burn_sequence: vec![
                PlannedBurn { time: 0.0, delta_v: DVec2::new(500.0, 0.0) },
                PlannedBurn { time: 40_000.0, delta_v: DVec2::new(0.0, 200.0) },
            ],
            trajectory: traj,
            via_bodies: vec![5],
        };

        let option = route.to_transfer_option(
            "Slingshot via Jupiter".to_string(),
            0.0,
            DVec2::ZERO,
            DVec2::ZERO,
            DVec2::ZERO,
        );

        assert_eq!(option.via_body, Some(5));
        assert_eq!(option.burns.len(), 2);
    }

    #[test]
    fn test_planner_route_clone_debug() {
        let traj = Trajectory::from_waypoints(vec![DVec2::ZERO], 1.0);
        let route = PlannerRouteOption {
            total_time: 1.0,
            fuel_consumed: 1.0,
            departure_time: 0.0,
            burn_sequence: vec![],
            trajectory: traj,
            via_bodies: vec![],
        };
        let cloned = route.clone();
        assert!((cloned.total_time - route.total_time).abs() < f64::EPSILON);
        let debug = format!("{route:?}");
        assert!(debug.contains("PlannerRouteOption"));
    }
}
