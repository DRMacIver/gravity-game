use std::f64::consts::PI;

use glam::DVec2;

pub const G: f64 = 6.674e-11;
pub const AU: f64 = 1.496e11;

#[derive(Clone, Debug)]
pub struct OrbitalElements {
    pub semi_major_axis: f64,
    pub eccentricity: f64,
    pub argument_of_periapsis: f64,
    pub mean_anomaly_at_epoch: f64,
    pub period: f64,
}

impl OrbitalElements {
    pub fn new(
        semi_major_axis: f64,
        eccentricity: f64,
        arg_periapsis: f64,
        mean_anomaly_0: f64,
        parent_mass: f64,
    ) -> Self {
        let period = 2.0 * PI * (semi_major_axis.powi(3) / (G * parent_mass)).sqrt();
        Self {
            semi_major_axis,
            eccentricity,
            argument_of_periapsis: arg_periapsis,
            mean_anomaly_at_epoch: mean_anomaly_0,
            period,
        }
    }

    pub fn circular(radius: f64, mean_anomaly_0: f64, parent_mass: f64) -> Self {
        Self::new(radius, 0.0, 0.0, mean_anomaly_0, parent_mass)
    }

    pub fn position_at_time(&self, time: f64) -> DVec2 {
        let mean_anomaly = self.mean_anomaly_at_epoch + 2.0 * PI * time / self.period;
        let ecc_anomaly = solve_kepler(mean_anomaly, self.eccentricity);
        let true_anomaly = eccentric_to_true(ecc_anomaly, self.eccentricity);
        let r = self.semi_major_axis * self.eccentricity.mul_add(-ecc_anomaly.cos(), 1.0);
        let angle = true_anomaly + self.argument_of_periapsis;
        DVec2::from_angle(angle) * r
    }

    pub fn velocity_at_time(&self, time: f64, parent_mass: f64) -> DVec2 {
        let pos = self.position_at_time(time);
        let r = pos.length();
        let speed = orbital_speed(parent_mass, r, self.semi_major_axis);
        let radial_angle = pos.y.atan2(pos.x);
        let mean_anomaly = self.mean_anomaly_at_epoch + 2.0 * PI * time / self.period;
        let ecc_anomaly = solve_kepler(mean_anomaly, self.eccentricity);
        let true_anomaly = eccentric_to_true(ecc_anomaly, self.eccentricity);
        let flight_path = (self.eccentricity * true_anomaly.sin())
            .atan2(self.eccentricity.mul_add(true_anomaly.cos(), 1.0));
        let vel_angle = radial_angle + PI / 2.0 - flight_path;
        DVec2::from_angle(vel_angle) * speed
    }
}

/// Solve Kepler's equation M = E - e*sin(E) for E using Newton-Raphson.
pub fn solve_kepler(mean_anomaly: f64, eccentricity: f64) -> f64 {
    let m = mean_anomaly % (2.0 * PI);
    let mut e = m;
    for _ in 0..30 {
        let de = eccentricity.mul_add(e.sin(), m - e) / eccentricity.mul_add(-e.cos(), 1.0);
        e += de;
        if de.abs() < 1e-12 {
            break;
        }
    }
    e
}

/// Convert eccentric anomaly to true anomaly.
fn eccentric_to_true(ecc_anomaly: f64, eccentricity: f64) -> f64 {
    2.0 * ((1.0 + eccentricity).sqrt() * (ecc_anomaly / 2.0).sin())
        .atan2((1.0 - eccentricity).sqrt() * (ecc_anomaly / 2.0).cos())
}

/// Vis-viva equation: orbital speed at distance r in orbit with semi-major axis a.
pub fn orbital_speed(parent_mass: f64, r: f64, semi_major_axis: f64) -> f64 {
    (G * parent_mass * (2.0 / r - 1.0 / semi_major_axis)).max(0.0).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SUN_MASS: f64 = 1.989e30;

    #[test]
    fn test_kepler_circular() {
        let m = 1.5;
        let e = solve_kepler(m, 0.0);
        assert!((e - m).abs() < 1e-10);
    }

    #[test]
    fn test_kepler_elliptical() {
        let m = 2.0;
        let ecc = 0.3;
        let e = solve_kepler(m, ecc);
        let check = e - ecc * e.sin();
        assert!((check - m).abs() < 1e-10);
    }

    #[test]
    fn test_circular_orbit_position() {
        let orbit = OrbitalElements::circular(AU, 0.0, SUN_MASS);
        let pos = orbit.position_at_time(0.0);
        assert!((pos.length() - AU).abs() / AU < 1e-6);
    }

    #[test]
    fn test_circular_orbit_period() {
        let orbit = OrbitalElements::circular(AU, 0.0, SUN_MASS);
        let expected_days = 365.25;
        let actual_days = orbit.period / 86400.0;
        assert!(
            (actual_days - expected_days).abs() / expected_days < 0.01,
            "period: {actual_days} days, expected ~{expected_days} days"
        );
    }

    #[test]
    fn test_orbit_returns_to_start() {
        let orbit = OrbitalElements::new(AU, 0.2, 0.5, 0.0, SUN_MASS);
        let start = orbit.position_at_time(0.0);
        let end = orbit.position_at_time(orbit.period);
        assert!(start.distance(end) / AU < 1e-6, "orbit should return to start");
    }

    #[test]
    fn test_orbital_speed_circular() {
        let r = AU;
        let speed = orbital_speed(SUN_MASS, r, r);
        let expected = (G * SUN_MASS / r).sqrt();
        assert!((speed - expected).abs() / expected < 1e-10);
    }

    #[test]
    fn test_eccentric_to_true_at_periapsis() {
        let ta = eccentric_to_true(0.0, 0.3);
        assert!(ta.abs() < 1e-10);
    }

    #[test]
    fn test_velocity_magnitude_circular() {
        let orbit = OrbitalElements::circular(AU, 0.0, SUN_MASS);
        let vel = orbit.velocity_at_time(0.0, SUN_MASS);
        let expected_speed = (G * SUN_MASS / AU).sqrt();
        assert!((vel.length() - expected_speed).abs() / expected_speed < 0.01);
    }
}
