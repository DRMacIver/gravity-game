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
    // Better initial guess for high eccentricity: E ≈ M + e*sin(M)
    let mut e = eccentricity.mul_add(m.sin(), m);
    for _ in 0..50 {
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

/// Hill sphere approximation of a body's sphere of influence.
///
/// Returns the radius (in meters) within which the body's gravity dominates
/// over the parent star's gravity. Uses the formula: `r_SOI` = a × (m/M)^(2/5).
pub fn sphere_of_influence(body_sma: f64, body_mass: f64, star_mass: f64) -> f64 {
    body_sma * (body_mass / star_mass).powf(0.4)
}

/// Stumpff function C(ψ) used in the universal variable formulation.
///
/// C(ψ) = (1 - cos √ψ)/ψ for ψ > 0 (elliptic),
///         (cosh √(−ψ) − 1)/(−ψ) for ψ < 0 (hyperbolic),
///         1/2 for ψ ≈ 0 (parabolic).
fn stumpff_c(psi: f64) -> f64 {
    if psi.abs() < 1e-10 {
        psi.mul_add(-1.0 / 24.0, 0.5)
    } else if psi > 0.0 {
        (1.0 - psi.sqrt().cos()) / psi
    } else {
        ((-psi).sqrt().cosh() - 1.0) / (-psi)
    }
}

/// Stumpff function S(ψ) used in the universal variable formulation.
///
/// S(ψ) = (√ψ − sin √ψ)/ψ^(3/2) for ψ > 0 (elliptic),
///         (sinh √(−ψ) − √(−ψ))/(−ψ)^(3/2) for ψ < 0 (hyperbolic),
///         1/6 for ψ ≈ 0 (parabolic).
fn stumpff_s(psi: f64) -> f64 {
    if psi.abs() < 1e-10 {
        psi.mul_add(-1.0 / 120.0, 1.0 / 6.0)
    } else if psi > 0.0 {
        let s = psi.sqrt();
        (s - s.sin()) / (psi * s)
    } else {
        let s = (-psi).sqrt();
        (s.sinh() - s) / ((-psi) * s)
    }
}

/// Propagate a 2-body orbit analytically using the universal variable formulation.
///
/// Given position and velocity around a body with gravitational parameter
/// μ = G × M, returns (`new_pos`, `new_vel`) after `dt` seconds. Handles
/// elliptic, parabolic, and hyperbolic orbits uniformly via Stumpff functions.
///
/// This is exact (no numerical integration error) and runs in O(1) time
/// regardless of the time step — vastly faster than numerical integration
/// for 2-body problems.
///
/// # USAGE RESTRICTION — READ CAREFULLY
///
/// This function is for **Lambert solver internals only** (finding departure
/// velocities as an optimization problem). It models star-only 2-body
/// gravity and ignores all other bodies.
///
/// **NEVER** use this to generate trajectory waypoints, compute arrival
/// velocities for delta-v billing, or produce any path the player sees or
/// the ship flies. The game's physics invariant requires ALL trajectory
/// simulation to go through REBOUND N-body (via `simulate_with_orrery`).
/// Analytical Kepler trajectories will diverge from actual N-body physics
/// in any system with more than one gravitating body.
pub fn propagate_kepler(mu: f64, pos: DVec2, vel: DVec2, dt: f64) -> (DVec2, DVec2) {
    let r0 = pos.length();
    let v0_sq = vel.length_squared();
    let rdotv = pos.dot(vel);
    let sqrt_mu = mu.sqrt();
    // α = 1/a: positive for elliptic, negative for hyperbolic, zero for parabolic
    let alpha = 2.0 / r0 - v0_sq / mu;

    // Initial guess for the universal anomaly χ
    let mut chi = if alpha > 1e-12 {
        // Elliptic: χ ≈ √μ · Δt · α (good for sub-orbit arcs)
        sqrt_mu * dt * alpha
    } else {
        // Hyperbolic / near-parabolic fallback
        sqrt_mu * dt / r0
    };

    // Newton-Raphson on the universal Kepler equation:
    //   F(χ) = (rdotv/√μ)·χ²·C(ψ) + (1−α·r₀)·χ³·S(ψ) + r₀·χ − √μ·Δt
    // where ψ = α·χ² and F'(χ) = r (the current radius, always positive).
    for _ in 0..50 {
        let psi = alpha * chi * chi;
        let c = stumpff_c(psi);
        let s = stumpff_s(psi);
        let chi2 = chi * chi;
        let chi3 = chi2 * chi;

        let f_chi = ((rdotv / sqrt_mu) * chi2).mul_add(c, alpha.mul_add(-r0, 1.0) * chi3 * s)
            + r0.mul_add(chi, -(sqrt_mu * dt));

        // F'(χ) = r (radius at current χ)
        let r = r0.mul_add(
            psi.mul_add(-c, 1.0),
            chi2 * c + (rdotv / sqrt_mu) * chi * psi.mul_add(-s, 1.0),
        );

        let delta = f_chi / r;
        chi -= delta;

        if delta.abs() < 1e-12 {
            break;
        }
    }

    // Lagrange coefficients f, g, ḟ, ġ
    let psi = alpha * chi * chi;
    let c = stumpff_c(psi);
    let s = stumpff_s(psi);

    let f = (chi * chi / r0).mul_add(-c, 1.0);
    let g = (chi * chi * chi / sqrt_mu).mul_add(-s, dt);

    let new_pos = pos * f + vel * g;
    let new_r = new_pos.length();

    let f_dot = sqrt_mu / (r0 * new_r) * chi * (psi.mul_add(s, -1.0));
    let g_dot = (chi * chi / new_r).mul_add(-c, 1.0);

    let new_vel = pos * f_dot + vel * g_dot;

    (new_pos, new_vel)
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

    // --- Known-value regression tests against real Solar System data ---

    #[test]
    fn test_earth_orbital_period() {
        // Earth: a = 1 AU, period ≈ 365.256 days
        let orbit = OrbitalElements::new(AU, 0.0167, 0.0, 0.0, SUN_MASS);
        let days = orbit.period / 86400.0;
        assert!((days - 365.256).abs() < 1.0, "Earth period: {days} days");
    }

    #[test]
    fn test_mars_orbital_period() {
        // Mars: a = 1.524 AU, e = 0.0934, period ≈ 687 days
        let a = 1.524 * AU;
        let orbit = OrbitalElements::new(a, 0.0934, 0.0, 0.0, SUN_MASS);
        let days = orbit.period / 86400.0;
        assert!((days - 687.0).abs() < 2.0, "Mars period: {days} days");
    }

    #[test]
    fn test_mercury_orbital_period() {
        // Mercury: a = 0.387 AU, e = 0.2056, period ≈ 87.97 days
        let a = 0.387 * AU;
        let orbit = OrbitalElements::new(a, 0.2056, 0.0, 0.0, SUN_MASS);
        let days = orbit.period / 86400.0;
        assert!((days - 87.97).abs() < 1.0, "Mercury period: {days} days");
    }

    #[test]
    fn test_earth_orbital_speed() {
        // Earth circular speed ≈ 29.78 km/s
        let speed = orbital_speed(SUN_MASS, AU, AU);
        let speed_kms = speed / 1000.0;
        assert!((speed_kms - 29.78).abs() < 0.1, "Earth speed: {speed_kms} km/s");
    }

    #[test]
    fn test_periapsis_position_distance() {
        // At periapsis (mean_anomaly=0), distance should be a*(1-e)
        let a = AU;
        let e = 0.3;
        let orbit = OrbitalElements::new(a, e, 0.0, 0.0, SUN_MASS);
        let pos = orbit.position_at_time(0.0);
        let expected_r = a * (1.0 - e);
        let actual_r = pos.length();
        assert!(
            (actual_r - expected_r).abs() / expected_r < 1e-6,
            "periapsis: {actual_r}, expected: {expected_r}"
        );
    }

    #[test]
    fn test_apoapsis_position_distance() {
        // At apoapsis (half period), distance should be a*(1+e)
        let a = AU;
        let e = 0.3;
        let orbit = OrbitalElements::new(a, e, 0.0, 0.0, SUN_MASS);
        let pos = orbit.position_at_time(orbit.period / 2.0);
        let expected_r = a * (1.0 + e);
        let actual_r = pos.length();
        assert!(
            (actual_r - expected_r).abs() / expected_r < 1e-6,
            "apoapsis: {actual_r}, expected: {expected_r}"
        );
    }

    #[test]
    fn test_vis_viva_at_periapsis() {
        // v_periapsis = sqrt(GM * (1+e) / (a*(1-e)))
        let a = AU;
        let e = 0.3;
        let r_peri = a * (1.0 - e);
        let expected_v = (G * SUN_MASS * (1.0 + e) / (a * (1.0 - e))).sqrt();
        let actual_v = orbital_speed(SUN_MASS, r_peri, a);
        assert!(
            (actual_v - expected_v).abs() / expected_v < 1e-10,
            "vis-viva periapsis: {actual_v}, expected: {expected_v}"
        );
    }

    #[test]
    fn test_vis_viva_at_apoapsis() {
        // v_apoapsis = sqrt(GM * (1-e) / (a*(1+e)))
        let a = AU;
        let e = 0.3;
        let r_apo = a * (1.0 + e);
        let expected_v = (G * SUN_MASS * (1.0 - e) / (a * (1.0 + e))).sqrt();
        let actual_v = orbital_speed(SUN_MASS, r_apo, a);
        assert!(
            (actual_v - expected_v).abs() / expected_v < 1e-10,
            "vis-viva apoapsis: {actual_v}, expected: {expected_v}"
        );
    }

    #[test]
    fn test_kepler_high_eccentricity() {
        // Kepler solver must converge for high eccentricity
        for &ecc in &[0.5, 0.7, 0.9, 0.95, 0.99] {
            for &m in &[0.1, 1.0, 2.0, 3.0, 5.0, 6.0] {
                let e_anom = solve_kepler(m, ecc);
                let check = ecc.mul_add(-e_anom.sin(), e_anom);
                let m_mod = m % (2.0 * PI);
                assert!(
                    (check - m_mod).abs() < 1e-8,
                    "Kepler failed: ecc={ecc}, M={m}, E={e_anom}, check={check}"
                );
            }
        }
    }

    #[test]
    fn test_kepler_negative_mean_anomaly() {
        let e_anom = solve_kepler(-1.5, 0.3);
        let check = 0.3_f64.mul_add(-e_anom.sin(), e_anom);
        let m_mod = -1.5_f64 % (2.0 * PI);
        assert!((check - m_mod).abs() < 1e-10);
    }

    #[test]
    fn test_kepler_large_mean_anomaly() {
        // Mean anomaly can be > 2π (multiple orbits)
        let m = 100.0;
        let ecc = 0.4;
        let e_anom = solve_kepler(m, ecc);
        let check = ecc.mul_add(-e_anom.sin(), e_anom);
        let m_mod = m % (2.0 * PI);
        assert!((check - m_mod).abs() < 1e-10);
    }

    #[test]
    fn test_eccentric_to_true_at_apoapsis() {
        // At E=π, true anomaly should also be π
        let ta = eccentric_to_true(PI, 0.3);
        assert!((ta - PI).abs() < 1e-10);
    }

    #[test]
    fn test_eccentric_to_true_monotonicity() {
        // True anomaly should increase monotonically with eccentric anomaly (0 to π)
        let ecc = 0.5;
        let mut prev = eccentric_to_true(0.0, ecc);
        for i in 1..=100 {
            let e_anom = PI * f64::from(i) / 100.0;
            let ta = eccentric_to_true(e_anom, ecc);
            assert!(ta > prev, "non-monotonic at E={e_anom}: {ta} <= {prev}");
            prev = ta;
        }
    }

    #[test]
    fn test_orbit_returns_to_start_high_ecc() {
        // Periodicity for high-eccentricity orbit
        let orbit = OrbitalElements::new(AU, 0.8, 1.0, 0.5, SUN_MASS);
        let start = orbit.position_at_time(0.0);
        let end = orbit.position_at_time(orbit.period);
        assert!(start.distance(end) / AU < 1e-5);
    }

    #[test]
    fn test_position_stays_in_orbital_plane() {
        // All positions should lie in the x-y plane (2D)
        let orbit = OrbitalElements::new(AU, 0.4, 0.7, 0.0, SUN_MASS);
        for i in 0..20 {
            let t = orbit.period * f64::from(i) / 20.0;
            let pos = orbit.position_at_time(t);
            // DVec2 is inherently 2D, just verify finite values
            assert!(pos.x.is_finite() && pos.y.is_finite(), "non-finite at t={t}");
        }
    }

    #[test]
    fn test_orbital_speed_never_negative() {
        let speed = orbital_speed(SUN_MASS, 2.0 * AU, AU);
        assert!(speed >= 0.0);
        // Edge case: r much larger than a (unbound-like)
        let speed2 = orbital_speed(SUN_MASS, 100.0 * AU, AU);
        assert!(speed2 >= 0.0);
    }

    #[test]
    fn test_velocity_perpendicular_to_radius_circular() {
        // For circular orbit, velocity should be perpendicular to position
        let orbit = OrbitalElements::circular(AU, 0.0, SUN_MASS);
        let mut prev_sign = None;
        for i in 0..10 {
            let t = orbit.period * f64::from(i) / 10.0;
            let pos = orbit.position_at_time(t);
            let vel = orbit.velocity_at_time(t, SUN_MASS);
            let dot = pos.dot(vel);
            let cross_mag = pos.x.mul_add(vel.y, -(pos.y * vel.x));
            // dot product should be ~0 (perpendicular)
            assert!(
                dot.abs() / (pos.length() * vel.length()) < 0.02,
                "not perpendicular at t={t}: dot={dot}"
            );
            // cross product sign should be consistent (same rotation direction)
            let sign = cross_mag > 0.0;
            if let Some(prev) = prev_sign {
                assert_eq!(sign, prev, "rotation direction changed at t={t}");
            }
            prev_sign = Some(sign);
        }
    }

    #[test]
    fn test_hohmann_delta_v_earth_to_mars() {
        // Hohmann transfer from Earth orbit (1 AU) to Mars orbit (1.524 AU)
        // dv1 ≈ 2.95 km/s, dv2 ≈ 2.65 km/s, total ≈ 5.6 km/s
        let r1 = AU;
        let r2 = 1.524 * AU;
        let a_transfer = (r1 + r2) / 2.0;

        // Departure burn
        let v_circ1 = orbital_speed(SUN_MASS, r1, r1);
        let v_dep = orbital_speed(SUN_MASS, r1, a_transfer);
        let dv1 = (v_dep - v_circ1).abs();

        // Arrival burn
        let v_circ2 = orbital_speed(SUN_MASS, r2, r2);
        let v_arr = orbital_speed(SUN_MASS, r2, a_transfer);
        let dv2 = (v_circ2 - v_arr).abs();

        let total_kms = (dv1 + dv2) / 1000.0;
        assert!((total_kms - 5.6).abs() < 0.2, "Hohmann dv: {total_kms} km/s, expected ~5.6");
    }
    // --- Conservation law tests ---

    #[test]
    fn test_orbital_energy_conservation() {
        // Specific orbital energy E = v²/2 - GM/r should equal -GM/(2a)
        let a = AU;
        let ecc = 0.4;
        let orbit = OrbitalElements::new(a, ecc, 0.7, 0.0, SUN_MASS);
        let expected_energy = -G * SUN_MASS / (2.0 * a);

        for i in 0..20 {
            let t = orbit.period * f64::from(i) / 20.0;
            let pos = orbit.position_at_time(t);
            let vel = orbit.velocity_at_time(t, SUN_MASS);
            let r = pos.length();
            let v = vel.length();
            let energy = v.powi(2) / 2.0 - G * SUN_MASS / r;
            let rel_err = (energy - expected_energy).abs() / expected_energy.abs();
            assert!(rel_err < 0.01, "energy not conserved at t={t}: E={energy}, expected={expected_energy}, err={rel_err}");
        }
    }

    #[test]
    fn test_angular_momentum_conservation() {
        // L = r × v (scalar in 2D: x*vy - y*vx) should be constant
        let a = AU;
        let ecc = 0.5;
        let orbit = OrbitalElements::new(a, ecc, 1.2, 0.3, SUN_MASS);

        let pos0 = orbit.position_at_time(0.0);
        let vel0 = orbit.velocity_at_time(0.0, SUN_MASS);
        let l0 = pos0.x.mul_add(vel0.y, -(pos0.y * vel0.x));

        for i in 1..20 {
            let t = orbit.period * f64::from(i) / 20.0;
            let pos = orbit.position_at_time(t);
            let vel = orbit.velocity_at_time(t, SUN_MASS);
            let l = pos.x.mul_add(vel.y, -(pos.y * vel.x));
            let rel_err = (l - l0).abs() / l0.abs();
            assert!(
                rel_err < 0.02,
                "angular momentum not conserved at t={t}: L={l}, L0={l0}, err={rel_err}"
            );
        }
    }

    #[test]
    fn test_velocity_perpendicular_at_apsides() {
        // At periapsis and apoapsis, velocity should be perpendicular to position
        let a = AU;
        let ecc = 0.5;
        let orbit = OrbitalElements::new(a, ecc, 0.0, 0.0, SUN_MASS);

        // Periapsis: t=0, mean_anomaly=0
        let pos_p = orbit.position_at_time(0.0);
        let vel_p = orbit.velocity_at_time(0.0, SUN_MASS);
        let cos_angle_p = pos_p.dot(vel_p) / (pos_p.length() * vel_p.length());
        assert!(cos_angle_p.abs() < 0.01, "not perpendicular at periapsis: cos={cos_angle_p}");

        // Apoapsis: t=period/2
        let pos_a = orbit.position_at_time(orbit.period / 2.0);
        let vel_a = orbit.velocity_at_time(orbit.period / 2.0, SUN_MASS);
        let cos_angle_a = pos_a.dot(vel_a) / (pos_a.length() * vel_a.length());
        assert!(cos_angle_a.abs() < 0.01, "not perpendicular at apoapsis: cos={cos_angle_a}");
    }

    #[test]
    fn test_kepler_near_parabolic() {
        // Near-parabolic orbits (e close to 1) stress the Kepler solver.
        // Verify M = E - e*sin(E) identity holds after solving.
        use std::f64::consts::PI;
        for &ecc in &[0.99, 0.999, 0.9999] {
            for &m_input in &[0.1, 0.5, PI / 2.0, PI, 3.0, 2.0_f64.mul_add(PI, -0.1)] {
                let m = m_input % (2.0 * PI);
                let e = solve_kepler(m_input, ecc);
                let reconstructed = ecc.mul_add(-e.sin(), e);
                let err = (reconstructed - m).abs();
                assert!(err < 1e-8, "Kepler failed for ecc={ecc}, M={m_input}: E={e}, err={err}");
            }
        }
    }

    #[test]
    fn test_orbit_very_small_semi_major_axis() {
        // Orbits very close to the star (e.g. Mercury-like, < 0.5 AU)
        let a = AU * 0.1; // 0.1 AU
        let orbit = OrbitalElements::new(a, 0.3, 0.0, 0.0, SUN_MASS);
        let pos = orbit.position_at_time(0.0);
        // Periapsis distance = a(1-e) = 0.07 AU
        let expected_peri = a * (1.0 - 0.3);
        assert!((pos.length() - expected_peri).abs() / expected_peri < 0.01);

        // Verify period is reasonable (much shorter than Earth's year)
        let earth_period = 2.0 * std::f64::consts::PI * (AU.powi(3) / (G * SUN_MASS)).sqrt();
        assert!(orbit.period < earth_period * 0.1);
    }

    #[test]
    fn test_orbit_very_large_semi_major_axis() {
        // Far outer system orbit (100 AU, like Sedna)
        let a = AU * 100.0;
        let orbit = OrbitalElements::new(a, 0.8, 0.0, 0.0, SUN_MASS);
        let pos = orbit.position_at_time(0.0);
        let expected_peri = a * (1.0 - 0.8);
        assert!((pos.length() - expected_peri).abs() / expected_peri < 0.01);

        // Period should be very long (1000+ Earth years)
        let earth_period = 2.0 * std::f64::consts::PI * (AU.powi(3) / (G * SUN_MASS)).sqrt();
        assert!(orbit.period > earth_period * 100.0);
    }

    #[test]
    fn test_energy_conservation_near_parabolic() {
        // Near-parabolic orbit (e=0.99): energy should still be conserved
        let a = AU;
        let ecc = 0.99;
        let orbit = OrbitalElements::new(a, ecc, 0.0, 0.0, SUN_MASS);
        let expected_energy = -G * SUN_MASS / (2.0 * a);

        for i in 0..10 {
            let t = orbit.period * f64::from(i) / 10.0;
            let pos = orbit.position_at_time(t);
            let vel = orbit.velocity_at_time(t, SUN_MASS);
            let r = pos.length();
            let v = vel.length();
            let energy = v.powi(2) / 2.0 - G * SUN_MASS / r;
            let rel_err = (energy - expected_energy).abs() / expected_energy.abs();
            assert!(rel_err < 0.05, "energy drift {rel_err} at i={i}");
        }
    }

    /// Metamorphic: Kepler solver accuracy for E - e*sin(E) == M at boundary eccentricities.
    #[test]
    fn test_kepler_accuracy_near_circular() {
        // e very close to 0: E should approximately equal M
        let ecc = 1e-14;
        for i in 0..20 {
            let m = 2.0 * PI * f64::from(i) / 20.0;
            let e_anom = solve_kepler(m, ecc);
            let m_check = ecc.mul_add(-e_anom.sin(), e_anom);
            let m_mod = m % (2.0 * PI);
            assert!((m_check - m_mod).abs() < 1e-10, "e≈0: M={m}, E={e_anom}");
        }
    }

    /// Metamorphic: Kepler solver at very high eccentricity (e=0.9999).
    #[test]
    fn test_kepler_accuracy_near_parabolic_boundary() {
        let ecc = 0.9999;
        for i in 1..20 {
            let m = 2.0 * PI * f64::from(i) / 20.0;
            let e_anom = solve_kepler(m, ecc);
            let m_check = ecc.mul_add(-e_anom.sin(), e_anom);
            let m_mod = m % (2.0 * PI);
            assert!((m_check - m_mod).abs() < 1e-6);
        }
    }

    /// Metamorphic: orbit closure — position returns to start after exactly one period.
    /// Tests across multiple eccentricities and argument of periapsis values.
    #[test]
    fn test_orbit_closure_multi_config() {
        let configs = [
            (0.0, 0.0),      // circular, no rotation
            (0.3, 1.0),      // moderate eccentricity
            (0.7, PI),       // high eccentricity, periapsis at PI
            (0.0, PI / 2.0), // circular with rotation (should be irrelevant)
            (0.5, 3.0),      // moderate eccentricity, arbitrary rotation
        ];
        for (ecc, arg_peri) in configs {
            let orbit = OrbitalElements::new(AU, ecc, arg_peri, 0.0, SUN_MASS);
            let p0 = orbit.position_at_time(0.0);
            let p1 = orbit.position_at_time(orbit.period);
            let dist = p0.distance(p1);
            assert!(
                dist / AU < 1e-6,
                "Orbit not closed: ecc={ecc}, arg_peri={arg_peri}, dist={dist}"
            );
        }
    }

    /// Metamorphic: Kepler's third law — doubling `semi_major_axis` multiplies period by 2^(3/2).
    #[test]
    fn test_keplers_third_law() {
        let a1 = AU;
        let a2 = 2.0 * AU;
        let o1 = OrbitalElements::new(a1, 0.3, 0.0, 0.0, SUN_MASS);
        let o2 = OrbitalElements::new(a2, 0.3, 0.0, 0.0, SUN_MASS);
        let ratio = o2.period / o1.period;
        let expected = 1.5_f64.exp2();
        assert!((ratio - expected).abs() / expected < 1e-10, "ratio={ratio}, expected={expected}");
    }

    #[test]
    fn test_sphere_of_influence_jupiter() {
        // Jupiter: a ≈ 5.2 AU, mass ≈ 1.898e27 kg, Sun ≈ 1.989e30 kg
        // SOI ≈ 0.32 AU
        let soi = sphere_of_influence(5.2 * AU, 1.898e27, SUN_MASS);
        let soi_au = soi / AU;
        assert!((soi_au - 0.32).abs() < 0.05, "Jupiter SOI: {soi_au} AU, expected ~0.32");
    }

    #[test]
    fn test_sphere_of_influence_earth() {
        // Earth: a = 1 AU, mass ≈ 5.972e24 kg
        // SOI ≈ 0.01 AU (~1.5 million km)
        let soi = sphere_of_influence(AU, 5.972e24, SUN_MASS);
        let soi_au = soi / AU;
        assert!(soi_au > 0.005 && soi_au < 0.02, "Earth SOI: {soi_au} AU");
    }

    /// Metamorphic: velocity perpendicular to position at periapsis and apoapsis for circular orbits.
    #[test]
    fn test_velocity_perpendicular_at_apsides_circular() {
        let orbit = OrbitalElements::circular(AU, 0.0, SUN_MASS);
        // At any time, velocity should be perpendicular to position for circular orbit
        for i in 0..10 {
            let t = orbit.period * f64::from(i) / 10.0;
            let pos = orbit.position_at_time(t);
            let vel = orbit.velocity_at_time(t, SUN_MASS);
            let dot = pos.dot(vel);
            let rel = dot.abs() / (pos.length() * vel.length());
            assert!(rel < 0.01);
        }
    }

    // --- Stumpff function tests ---

    #[test]
    fn test_stumpff_c_elliptic() {
        // C(ψ) = (1 - cos √ψ)/ψ for ψ > 0
        let psi = 1.0;
        let c = stumpff_c(psi);
        let expected = (1.0 - 1.0_f64.cos()) / 1.0;
        assert!((c - expected).abs() < 1e-12);
    }

    #[test]
    fn test_stumpff_c_hyperbolic() {
        // C(ψ) = (cosh √(−ψ) − 1)/(−ψ) for ψ < 0
        let psi = -1.0;
        let c = stumpff_c(psi);
        let expected = (1.0_f64.cosh() - 1.0) / 1.0;
        assert!((c - expected).abs() < 1e-12);
    }

    #[test]
    fn test_stumpff_c_near_zero() {
        // C(0) → 1/2
        let c = stumpff_c(0.0);
        assert!((c - 0.5).abs() < 1e-10);
    }

    #[test]
    fn test_stumpff_s_elliptic() {
        let psi = 1.0;
        let s = stumpff_s(psi);
        let expected = (1.0 - 1.0_f64.sin()) / 1.0;
        assert!((s - expected).abs() < 1e-12);
    }

    #[test]
    fn test_stumpff_s_hyperbolic() {
        let psi = -1.0;
        let s = stumpff_s(psi);
        let expected = (1.0_f64.sinh() - 1.0) / 1.0;
        assert!((s - expected).abs() < 1e-12);
    }

    #[test]
    fn test_stumpff_s_near_zero() {
        let s = stumpff_s(0.0);
        assert!((s - 1.0 / 6.0).abs() < 1e-10);
    }

    // --- propagate_kepler tests ---

    #[test]
    fn test_propagate_kepler_circular_orbit() {
        // Earth-like circular orbit: should return to start after one period
        let mu = G * SUN_MASS;
        let r = AU;
        let v = (mu / r).sqrt();
        let pos = DVec2::new(r, 0.0);
        let vel = DVec2::new(0.0, v);
        let period = 2.0 * PI * (r.powi(3) / mu).sqrt();

        let (new_pos, new_vel) = propagate_kepler(mu, pos, vel, period);
        assert!(new_pos.distance(pos) / r < 1e-8);
        assert!(new_vel.distance(vel) / v < 1e-8);
    }

    #[test]
    fn test_propagate_kepler_half_orbit() {
        // Half orbit should move to the opposite side
        let mu = G * SUN_MASS;
        let r = AU;
        let v = (mu / r).sqrt();
        let pos = DVec2::new(r, 0.0);
        let vel = DVec2::new(0.0, v);
        let period = 2.0 * PI * (r.powi(3) / mu).sqrt();

        let (new_pos, _) = propagate_kepler(mu, pos, vel, period / 2.0);
        // Should be at (-r, 0) approximately
        assert!((new_pos.x + r).abs() / r < 1e-6);
        assert!(new_pos.y.abs() / r < 1e-6);
    }

    #[test]
    fn test_propagate_kepler_quarter_orbit() {
        // Quarter orbit of a circular orbit
        let mu = G * SUN_MASS;
        let r = AU;
        let v = (mu / r).sqrt();
        let pos = DVec2::new(r, 0.0);
        let vel = DVec2::new(0.0, v);
        let period = 2.0 * PI * (r.powi(3) / mu).sqrt();

        let (new_pos, _) = propagate_kepler(mu, pos, vel, period / 4.0);
        // Should be at (0, r) approximately
        assert!(new_pos.x.abs() / r < 1e-6);
        assert!((new_pos.y - r).abs() / r < 1e-6);
    }

    #[test]
    fn test_propagate_kepler_elliptic() {
        // Eccentric orbit: start at periapsis, propagate one full period
        let mu = G * SUN_MASS;
        let a = AU;
        let e = 0.5;
        let r_peri = a * (1.0 - e);
        let v_peri = (mu * (1.0 + e) / (a * (1.0 - e))).sqrt();
        let pos = DVec2::new(r_peri, 0.0);
        let vel = DVec2::new(0.0, v_peri);
        let period = 2.0 * PI * (a.powi(3) / mu).sqrt();

        let (new_pos, new_vel) = propagate_kepler(mu, pos, vel, period);
        assert!(new_pos.distance(pos) / r_peri < 1e-6);
        assert!(new_vel.distance(vel) / v_peri < 1e-6);
    }

    #[test]
    fn test_propagate_kepler_energy_conservation() {
        // Specific orbital energy should be conserved: ε = v²/2 − μ/r
        let mu = G * SUN_MASS;
        let a = AU;
        let e = 0.4;
        let r_peri = a * (1.0 - e);
        let v_peri = (mu * (1.0 + e) / (a * (1.0 - e))).sqrt();
        let pos = DVec2::new(r_peri, 0.0);
        let vel = DVec2::new(0.0, v_peri);
        let energy0 = vel.length_squared() / 2.0 - mu / pos.length();

        let period = 2.0 * PI * (a.powi(3) / mu).sqrt();
        for i in 1..=20 {
            let dt = period * f64::from(i) / 20.0;
            let (p, v) = propagate_kepler(mu, pos, vel, dt);
            let energy = v.length_squared() / 2.0 - mu / p.length();
            let rel_err = (energy - energy0).abs() / energy0.abs();
            assert!(rel_err < 1e-8);
        }
    }

    #[test]
    fn test_propagate_kepler_angular_momentum_conservation() {
        // L = x·vy − y·vx should be conserved
        let mu = G * SUN_MASS;
        let sma = AU;
        let ecc = 0.6;
        let r_peri = sma * (1.0 - ecc);
        let v_peri = (mu * (1.0 + ecc) / (sma * (1.0 - ecc))).sqrt();
        let pos = DVec2::new(r_peri, 0.0);
        let vel = DVec2::new(0.0, v_peri);
        let ang_mom0 = pos.x.mul_add(vel.y, -(pos.y * vel.x));

        let period = 2.0 * PI * (sma.powi(3) / mu).sqrt();
        for idx in 1..=20 {
            let dt = period * f64::from(idx) / 20.0;
            let (new_pos, new_vel) = propagate_kepler(mu, pos, vel, dt);
            let ang_mom = new_pos.x.mul_add(new_vel.y, -(new_pos.y * new_vel.x));
            let rel_err = (ang_mom - ang_mom0).abs() / ang_mom0.abs();
            assert!(rel_err < 1e-8);
        }
    }

    #[test]
    fn test_propagate_kepler_matches_orbital_elements() {
        // Compare propagate_kepler output to OrbitalElements position/velocity
        let mu = G * SUN_MASS;
        let orbit = OrbitalElements::new(AU, 0.3, 0.5, 0.0, SUN_MASS);
        let pos0 = orbit.position_at_time(0.0);
        let vel0 = orbit.velocity_at_time(0.0, SUN_MASS);

        for i in 1..=10 {
            let dt = orbit.period * f64::from(i) / 10.0;
            let expected_pos = orbit.position_at_time(dt);
            let (actual_pos, _) = propagate_kepler(mu, pos0, vel0, dt);
            let err = actual_pos.distance(expected_pos) / AU;
            assert!(err < 1e-4);
        }
    }

    #[test]
    fn test_propagate_kepler_transfer_orbit() {
        // Hohmann-like transfer orbit (not a full period)
        let mu = G * SUN_MASS;
        let r1 = AU;
        let r2 = 1.524 * AU; // Mars orbit
        let a = (r1 + r2) / 2.0;
        let v_dep = (mu * (2.0 / r1 - 1.0 / a)).sqrt();
        let pos = DVec2::new(r1, 0.0);
        let vel = DVec2::new(0.0, v_dep);

        // Half period = transfer time
        let transfer_time = PI * (a.powi(3) / mu).sqrt();
        let (new_pos, _) = propagate_kepler(mu, pos, vel, transfer_time);
        // Should arrive at ~Mars orbit distance
        let arrival_r = new_pos.length();
        assert!((arrival_r - r2).abs() / r2 < 1e-6);
    }

    #[test]
    fn test_propagate_kepler_hyperbolic() {
        // Hyperbolic escape: v > v_escape
        let mu = G * SUN_MASS;
        let r = AU;
        let v_escape = (2.0 * mu / r).sqrt();
        let v = v_escape * 1.5; // well above escape speed
        let pos = DVec2::new(r, 0.0);
        let vel = DVec2::new(0.0, v);

        let dt = 86400.0 * 30.0; // 30 days
        let (new_pos, new_vel) = propagate_kepler(mu, pos, vel, dt);
        // Should be farther from the star
        assert!(new_pos.length() > r);
        // Energy should be conserved (positive for hyperbolic)
        let e0 = vel.length_squared() / 2.0 - mu / pos.length();
        let e1 = new_vel.length_squared() / 2.0 - mu / new_pos.length();
        assert!(e0 > 0.0);
        assert!((e1 - e0).abs() / e0.abs() < 1e-8);
    }
}

// --- Property-based tests ---

#[cfg(test)]
mod proptests {
    use super::*;
    use proptest::prelude::*;

    const SUN_MASS: f64 = 1.989e30;

    proptest! {
        #[test]
        fn kepler_roundtrip(
            m in 0.0_f64..=(2.0 * PI),
            ecc in 0.0_f64..0.99
        ) {
            let e_anom = solve_kepler(m, ecc);
            let check = ecc.mul_add(-e_anom.sin(), e_anom);
            let m_mod = m % (2.0 * PI);
            prop_assert!((check - m_mod).abs() < 1e-8,
                "M={m}, e={ecc}, E={e_anom}, check={check}");
        }

        #[test]
        fn orbit_periodic(
            ecc in 0.0_f64..0.9,
            arg_peri in 0.0_f64..=(2.0 * PI),
            mean_anom in 0.0_f64..=(2.0 * PI),
        ) {
            let orbit = OrbitalElements::new(AU, ecc, arg_peri, mean_anom, SUN_MASS);
            let p0 = orbit.position_at_time(0.0);
            let p1 = orbit.position_at_time(orbit.period);
            let dist = p0.distance(p1);
            prop_assert!(dist / AU < 1e-4,
                "non-periodic: dist={dist}, period={}", orbit.period);
        }

        #[test]
        fn position_distance_bounded(
            ecc in 0.0_f64..0.9,
            t_frac in 0.0_f64..1.0,
        ) {
            let orbit = OrbitalElements::new(AU, ecc, 0.0, 0.0, SUN_MASS);
            let pos = orbit.position_at_time(orbit.period * t_frac);
            let r = pos.length();
            let r_min = AU * (1.0 - ecc);
            let r_max = AU * (1.0 + ecc);
            prop_assert!(r >= r_min * 0.999 && r <= r_max * 1.001,
                "r={r}, expected [{r_min}, {r_max}]");
        }

        #[test]
        fn orbital_speed_positive(
            r_mult in 0.5_f64..5.0,
            a_mult in 0.5_f64..5.0,
        ) {
            let r = r_mult * AU;
            let a = a_mult * AU;
            // vis-viva can be negative when r > 2a (unbound), our code clamps to 0
            let speed = orbital_speed(SUN_MASS, r, a);
            prop_assert!(speed >= 0.0 && speed.is_finite());
        }

        #[test]
        fn eccentric_to_true_maps_zero_to_zero(ecc in 0.0_f64..0.99) {
            let ta = eccentric_to_true(0.0, ecc);
            prop_assert!(ta.abs() < 1e-10, "ta={ta} for E=0, e={ecc}");
        }

        #[test]
        fn eccentric_to_true_maps_pi_to_pi(ecc in 0.0_f64..0.99) {
            let ta = eccentric_to_true(PI, ecc);
            prop_assert!((ta - PI).abs() < 1e-10, "ta={ta} for E=π, e={ecc}");
        }

        #[test]
        fn energy_conserved_along_orbit(
            ecc in 0.01_f64..0.8,
            arg_peri in 0.0_f64..=(2.0 * PI),
            t_frac in 0.01_f64..0.99,
        ) {
            let orbit = OrbitalElements::new(AU, ecc, arg_peri, 0.0, SUN_MASS);
            let expected = -G * SUN_MASS / (2.0 * AU);
            let t = orbit.period * t_frac;
            let pos = orbit.position_at_time(t);
            let vel = orbit.velocity_at_time(t, SUN_MASS);
            let energy = vel.length().powi(2) / 2.0 - G * SUN_MASS / pos.length();
            let rel_err = (energy - expected).abs() / expected.abs();
            prop_assert!(rel_err < 0.02,
                "energy drift: {rel_err} at t_frac={t_frac}, ecc={ecc}");
        }

        #[test]
        fn angular_momentum_conserved(
            ecc in 0.01_f64..0.8,
            arg_peri in 0.0_f64..=(2.0 * PI),
        ) {
            let orbit = OrbitalElements::new(AU, ecc, arg_peri, 0.0, SUN_MASS);
            let pos0 = orbit.position_at_time(0.0);
            let vel0 = orbit.velocity_at_time(0.0, SUN_MASS);
            let l0 = pos0.x.mul_add(vel0.y, -(pos0.y * vel0.x));

            for i in 1..10 {
                let t = orbit.period * f64::from(i) / 10.0;
                let pos = orbit.position_at_time(t);
                let vel = orbit.velocity_at_time(t, SUN_MASS);
                let l = pos.x.mul_add(vel.y, -(pos.y * vel.x));
                let rel_err = (l - l0).abs() / l0.abs();
                prop_assert!(rel_err < 0.03,
                    "L drift: {rel_err} at i={i}, ecc={ecc}");
            }
        }

        #[test]
        fn propagate_kepler_energy_conserved(
            ecc in 0.01_f64..0.8,
            t_frac in 0.05_f64..0.95,
        ) {
            let mu = G * SUN_MASS;
            let a = AU;
            let r_peri = a * (1.0 - ecc);
            let v_peri = (mu * (1.0 + ecc) / (a * (1.0 - ecc))).sqrt();
            let pos = DVec2::new(r_peri, 0.0);
            let vel = DVec2::new(0.0, v_peri);
            let energy0 = vel.length_squared() / 2.0 - mu / pos.length();
            let period = 2.0 * PI * (a.powi(3) / mu).sqrt();
            let dt = period * t_frac;
            let (p, v) = propagate_kepler(mu, pos, vel, dt);
            let energy = v.length_squared() / 2.0 - mu / p.length();
            let rel_err = (energy - energy0).abs() / energy0.abs();
            prop_assert!(rel_err < 1e-8,
                "energy drift: {rel_err} at t_frac={t_frac}, ecc={ecc}");
        }
    }
}
