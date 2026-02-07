use std::f64::consts::PI;

use glam::DVec2;

use crate::orbit::{orbital_speed, G};
use crate::ship::{nav_options, Ship};
use crate::world::SolarSystem;

#[allow(missing_docs)]
#[derive(Clone, Debug)]
pub struct TransferOption {
    pub label: String,
    pub delta_v: f64,
    pub travel_time: f64,
    pub fuel_required: f64,
    pub affordable: bool,
    pub waypoints: Vec<DVec2>,
}

/// Compute transfer options between two bodies.
pub fn compute_transfers(
    system: &SolarSystem,
    ship: &Ship,
    from_idx: usize,
    to_idx: usize,
    current_time: f64,
) -> Vec<TransferOption> {
    let from_pos = system.body_position(from_idx, current_time);
    let to_pos = system.body_position(to_idx, current_time);

    let r1 = from_pos.length().max(1.0);
    let r2 = to_pos.length().max(1.0);

    // Hohmann-like transfer estimate
    let a_transfer = (r1 + r2) / 2.0;
    let hohmann_time = PI * (a_transfer.powi(3) / (G * system.star_mass)).sqrt();

    // Hohmann delta-v (two impulses)
    let v1 = orbital_speed(system.star_mass, r1, r1);
    let v_transfer_depart = orbital_speed(system.star_mass, r1, a_transfer);
    let dv1 = (v_transfer_depart - v1).abs();

    let v2 = orbital_speed(system.star_mass, r2, r2);
    let v_transfer_arrive = orbital_speed(system.star_mass, r2, a_transfer);
    let dv2 = (v2 - v_transfer_arrive).abs();

    // Add escape/capture delta-v for moons
    let escape_dv = escape_delta_v(system, from_idx);
    let capture_dv = escape_delta_v(system, to_idx);

    let base_dv = (dv1 + dv2 + escape_dv + capture_dv).max(100.0);

    let num_options = nav_options(ship.nav_level);

    let time_multipliers: &[f64] = &[1.5, 1.0, 0.6, 0.35, 0.2, 0.1, 0.05];
    let dv_multipliers: &[f64] = &[0.8, 1.0, 1.6, 2.8, 5.0, 10.0, 20.0];
    let labels: &[&str] =
        &["Slow Drift", "Economy", "Standard", "Express", "Fast", "Emergency", "Maximum Burn"];

    let offset = (7 - num_options.min(7)) / 2;

    let departure_angle = from_pos.y.atan2(from_pos.x);

    (0..num_options.min(7))
        .map(|i| {
            let idx = offset + i;
            let travel_time = hohmann_time * time_multipliers[idx];
            let delta_v = base_dv * dv_multipliers[idx];
            let fuel_required = ship.fuel_for_delta_v(delta_v).unwrap_or(f64::INFINITY);
            let affordable = fuel_required.is_finite() && fuel_required <= ship.fuel;

            let arrival_angle = to_pos.y.atan2(to_pos.x);
            let waypoints = compute_waypoints(departure_angle, r1, arrival_angle, r2);

            TransferOption {
                label: labels[idx].to_string(),
                delta_v,
                travel_time,
                fuel_required,
                affordable,
                waypoints,
            }
        })
        .collect()
}

/// Compute escape delta-v for a moon (to leave its parent's gravity well).
fn escape_delta_v(system: &SolarSystem, body_idx: usize) -> f64 {
    let body = &system.bodies[body_idx];
    if let Some(parent_idx) = body.parent {
        let parent = &system.bodies[parent_idx];
        // Only add escape dv for moons (parent is a planet, not the star)
        if parent.parent.is_some() {
            if let Some(orbit) = &body.orbit {
                let v_orbital =
                    orbital_speed(parent.mass, orbit.semi_major_axis, orbit.semi_major_axis);
                let v_escape = v_orbital * std::f64::consts::SQRT_2;
                return v_escape - v_orbital;
            }
        }
    }
    0.0
}

/// Generate waypoints for trajectory visualization using a Hohmann ellipse profile.
///
/// The trajectory always sweeps prograde (counterclockwise) from
/// `departure_angle` to `arrival_angle`, with radii following the
/// Hohmann transfer ellipse equation.
fn compute_waypoints(departure_angle: f64, r1: f64, arrival_angle: f64, r2: f64) -> Vec<DVec2> {
    let steps = 60;

    // Prograde (counterclockwise) angular sweep, clamped to [π/2, 2π]
    let mut sweep = (arrival_angle - departure_angle).rem_euclid(2.0 * PI);
    if sweep < 1e-12 {
        sweep = 2.0 * PI;
    }
    // Minimum sweep to avoid degenerate paths
    if sweep < PI / 2.0 {
        sweep += 2.0 * PI;
    }

    // Hohmann ellipse parameters
    let a = (r1 + r2) / 2.0;
    let e = (r2 - r1).abs() / (r1 + r2);
    let semi_latus = a * e.mul_add(-e, 1.0);
    let outward = r2 >= r1;

    (0..=steps)
        .map(|i| {
            let t = f64::from(i) / f64::from(steps);
            let angle = sweep.mul_add(t, departure_angle);

            // True anomaly along the Hohmann ellipse
            let nu = if outward {
                // Periapsis at departure (ν = 0 → π)
                t * PI
            } else {
                // Apoapsis at departure (ν = π → 2π)
                (1.0 + t) * PI
            };
            let r = if e < 1e-12 {
                r1 // circular case
            } else {
                semi_latus / e.mul_add(nu.cos(), 1.0)
            };

            DVec2::from_angle(angle) * r
        })
        .collect()
}

/// Adjust waypoints so the trajectory smoothly ends at `dest_pos`.
///
/// Each waypoint is shifted proportionally: the first stays put, the last
/// moves to `dest_pos`, and intermediate points blend linearly.  This
/// preserves the overall elliptical shape while tracking a moving body.
pub fn adjust_waypoints(waypoints: &[DVec2], dest_pos: DVec2) -> Vec<DVec2> {
    let n = waypoints.len();
    if n <= 1 {
        return if n == 0 { vec![] } else { vec![dest_pos] };
    }
    let last = waypoints[n - 1];
    let offset = dest_pos - last;
    let denom = (n - 1) as f64;
    waypoints.iter().enumerate().map(|(i, &wp)| wp + offset * (i as f64 / denom)).collect()
}

/// Interpolate ship position along a transfer at a given fraction (0.0 to 1.0).
pub fn interpolate_position(waypoints: &[DVec2], fraction: f64) -> DVec2 {
    if waypoints.is_empty() {
        return DVec2::ZERO;
    }
    if waypoints.len() == 1 || fraction <= 0.0 {
        return waypoints[0];
    }
    if fraction >= 1.0 {
        return *waypoints.last().unwrap();
    }
    let t = fraction * (waypoints.len() - 1) as f64;
    let i = t as usize;
    let frac = t - i as f64;
    let a = waypoints[i];
    let b = waypoints[(i + 1).min(waypoints.len() - 1)];
    a + (b - a) * frac
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ship::Ship;

    #[test]
    fn test_compute_transfers() {
        let system = SolarSystem::generate(42);
        let ship = Ship::new_starter();
        let inhabited = system.inhabited_indices();
        assert!(inhabited.len() >= 2);
        let options = compute_transfers(&system, &ship, inhabited[0], inhabited[1], 0.0);
        assert!(!options.is_empty());
        for opt in &options {
            assert!(opt.delta_v > 0.0);
            assert!(opt.travel_time > 0.0);
            assert!(!opt.label.is_empty());
            assert!(!opt.waypoints.is_empty());
        }
    }

    #[test]
    fn test_transfer_options_ordered() {
        let system = SolarSystem::generate(42);
        let ship = Ship::new_starter();
        let inhabited = system.inhabited_indices();
        let options = compute_transfers(&system, &ship, inhabited[0], inhabited[1], 0.0);
        for w in options.windows(2) {
            assert!(w[1].delta_v >= w[0].delta_v);
        }
    }

    #[test]
    fn test_interpolate_position() {
        let waypoints = vec![DVec2::new(0.0, 0.0), DVec2::new(1.0, 0.0), DVec2::new(2.0, 0.0)];
        let mid = interpolate_position(&waypoints, 0.5);
        assert!((mid.x - 1.0).abs() < 0.01);

        let start = interpolate_position(&waypoints, 0.0);
        assert!(start.x.abs() < 0.01);

        let end = interpolate_position(&waypoints, 1.0);
        assert!((end.x - 2.0).abs() < 0.01);
    }

    #[test]
    fn test_interpolate_empty() {
        assert_eq!(interpolate_position(&[], 0.5), DVec2::ZERO);
    }

    #[test]
    fn test_interpolate_single() {
        let waypoints = vec![DVec2::new(5.0, 3.0)];
        let pos = interpolate_position(&waypoints, 0.5);
        assert_eq!(pos, DVec2::new(5.0, 3.0));
    }

    #[test]
    fn test_escape_delta_v_star_child() {
        let system = SolarSystem::generate(42);
        let planetoid_idx = system
            .bodies
            .iter()
            .position(|b| b.body_type == crate::world::BodyType::Planetoid)
            .unwrap();
        let dv = escape_delta_v(&system, planetoid_idx);
        assert!(dv.abs() < 1e-6);
    }

    #[test]
    fn test_escape_delta_v_moon() {
        let system = SolarSystem::generate(42);
        let moon_idx = system
            .bodies
            .iter()
            .position(|b| {
                b.body_type == crate::world::BodyType::Moon
                    && b.parent.is_some_and(|p| system.bodies[p].parent.is_some())
            })
            .unwrap();
        let dv = escape_delta_v(&system, moon_idx);
        assert!(dv > 0.0, "moon should have escape delta-v");
    }

    #[test]
    fn test_waypoints_count() {
        let waypoints = compute_waypoints(0.0, 1e11, PI / 2.0, 2e11);
        assert_eq!(waypoints.len(), 61);
    }

    #[test]
    fn test_waypoints_prograde_outward() {
        // Departure at 0 rad, arrival at π/2, r1 < r2
        let waypoints = compute_waypoints(0.0, 1e11, PI / 2.0, 2e11);
        // Midpoint should be in upper half-plane (counterclockwise sweep)
        let mid = &waypoints[30];
        assert!(mid.y > 0.0, "midpoint should be in upper half-plane");
        // First point at r1
        let first = &waypoints[0];
        assert!((first.length() - 1e11).abs() / 1e11 < 0.01);
        // Last point at r2
        let last = waypoints.last().unwrap();
        assert!((last.length() - 2e11).abs() / 2e11 < 0.01);
    }

    #[test]
    fn test_waypoints_prograde_inward() {
        // r1 > r2 — inward transfer, should still sweep counterclockwise
        let waypoints = compute_waypoints(0.0, 2e11, PI, 1e11);
        let mid = &waypoints[30];
        assert!(mid.y > 0.0, "midpoint should be in upper half-plane");
    }

    #[test]
    fn test_waypoints_arrival_position() {
        let arrival_angle = 1.5;
        let r2 = 2e11;
        let waypoints = compute_waypoints(0.0, 1e11, arrival_angle, r2);
        let last = waypoints.last().unwrap();
        let actual_angle = last.y.atan2(last.x);
        // Angle should match arrival_angle (mod 2π)
        let diff = (actual_angle - arrival_angle).rem_euclid(2.0 * PI);
        let wrapped = diff.min(2.0f64.mul_add(PI, -diff));
        assert!(wrapped < 0.1, "last waypoint angle should match arrival_angle");
        assert!((last.length() - r2).abs() / r2 < 0.01);
    }

    #[test]
    fn test_waypoints_departure_position() {
        let departure_angle = 0.5;
        let r1 = 1.5e11;
        let waypoints = compute_waypoints(departure_angle, r1, 2.0, 2e11);
        let first = &waypoints[0];
        let actual_angle = first.y.atan2(first.x);
        assert!((actual_angle - departure_angle).abs() < 0.01);
        assert!((first.length() - r1).abs() / r1 < 0.01);
    }

    #[test]
    fn test_waypoints_equal_radii() {
        // When r1 == r2, all points should be at constant radius (semicircle)
        let r = 1e11;
        let waypoints = compute_waypoints(0.0, r, PI, r);
        for wp in &waypoints {
            assert!((wp.length() - r).abs() / r < 0.01, "all points should be at radius r");
        }
    }

    #[test]
    fn test_waypoints_small_sweep_wraps() {
        // When arrival_angle is close to departure_angle, sweep should wrap
        // to avoid degenerate paths (minimum π/2)
        let waypoints = compute_waypoints(0.0, 1e11, 0.1, 2e11);
        assert_eq!(waypoints.len(), 61);
        // Sweep should be > π/2, so midpoint should not be near angle 0
        let mid = &waypoints[30];
        let mid_angle = mid.y.atan2(mid.x);
        assert!(mid_angle.abs() > 0.3, "sweep should have wrapped to avoid degenerate path");
    }

    #[test]
    fn test_waypoints_same_angle() {
        // departure == arrival angle → sweep wraps to full 2π
        let waypoints = compute_waypoints(1.0, 1e11, 1.0, 2e11);
        assert_eq!(waypoints.len(), 61);
        let first = &waypoints[0];
        let last = waypoints.last().unwrap();
        // First and last should be at same angle but different radii
        let angle_first = first.y.atan2(first.x);
        let angle_last = last.y.atan2(last.x);
        assert!((angle_first - angle_last).abs() < 0.1);
    }

    #[test]
    fn test_waypoints_arrival_angle_wraps() {
        // Test where arrival_angle is nearly opposite departure_angle,
        // causing the angle to wrap around
        let arrival_angle = -2.5; // wraps to large positive sweep from 0
        let r2 = 2e11;
        let waypoints = compute_waypoints(0.0, 1e11, arrival_angle, r2);
        let last = waypoints.last().unwrap();
        let actual_angle = last.y.atan2(last.x);
        let diff = (actual_angle - arrival_angle).rem_euclid(2.0 * PI);
        let wrapped = diff.min(2.0f64.mul_add(PI, -diff));
        assert!(wrapped < 0.1);
    }

    #[test]
    fn test_adjust_waypoints_empty() {
        assert!(adjust_waypoints(&[], DVec2::new(1.0, 2.0)).is_empty());
    }

    #[test]
    fn test_adjust_waypoints_single() {
        let wps = vec![DVec2::new(1.0, 0.0)];
        let adjusted = adjust_waypoints(&wps, DVec2::new(3.0, 0.0));
        assert_eq!(adjusted.len(), 1);
        assert!((adjusted[0].x - 3.0).abs() < 0.01);
    }

    #[test]
    fn test_adjust_waypoints_preserves_first() {
        let wps = vec![DVec2::new(0.0, 0.0), DVec2::new(1.0, 0.0), DVec2::new(2.0, 0.0)];
        let adjusted = adjust_waypoints(&wps, DVec2::new(4.0, 0.0));
        // First stays put
        assert!((adjusted[0].x - 0.0).abs() < 0.01);
        // Last moves to dest
        assert!((adjusted[2].x - 4.0).abs() < 0.01);
        // Middle gets half the offset
        assert!((adjusted[1].x - 2.0).abs() < 0.01);
    }

    #[test]
    fn test_adjust_waypoints_no_change_when_dest_matches() {
        let wps = vec![DVec2::new(0.0, 0.0), DVec2::new(1.0, 0.0)];
        let adjusted = adjust_waypoints(&wps, DVec2::new(1.0, 0.0));
        assert!((adjusted[0] - wps[0]).length() < 0.01);
        assert!((adjusted[1] - wps[1]).length() < 0.01);
    }
}
