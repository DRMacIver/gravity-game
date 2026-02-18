use glam::DVec2;

/// Cubic Hermite interpolation of 2D position+velocity samples.
///
/// Stores `(time, position, velocity)` tuples sorted by time and
/// evaluates at arbitrary times via cubic Hermite splines. The
/// interpolant is C1-continuous and exactly matches both position
/// and velocity at every sample point.
#[derive(Clone, Debug)]
pub struct HermiteSamples {
    /// Sorted by time ascending. Each entry is `(t, pos, vel)`.
    samples: Vec<(f64, DVec2, DVec2)>,
    /// If samples are uniformly spaced, store `1.0/dt` for O(1) index lookup.
    inv_dt: Option<f64>,
}

/// Evaluate cubic Hermite interpolation for a single component.
///
/// Given endpoint values and derivatives at `t0` and `t1`, returns
/// the interpolated `(value, derivative)` at parameter `s` in `[0, 1]`.
fn hermite_1d(p0: f64, v0: f64, p1: f64, v1: f64, dt: f64, s: f64) -> (f64, f64) {
    let s2 = s * s;
    let s3 = s2 * s;
    let h00 = 2.0f64.mul_add(s3, -3.0 * s2) + 1.0;
    let h10 = s3.mul_add(1.0, s.mul_add(1.0, -2.0 * s2)) * dt;
    let h01 = (-2.0f64).mul_add(s3, 3.0 * s2);
    let h11 = (s3 - s2) * dt;
    let pos = h01.mul_add(p1, h00 * p0) + h11.mul_add(v1, h10 * v0);
    // dp/dt = dp/ds / dt
    let dh00 = 6.0f64.mul_add(s2, -6.0 * s) / dt;
    let dh10 = 3.0f64.mul_add(s2, (-4.0f64).mul_add(s, 1.0));
    let dh01 = (-6.0f64).mul_add(s2, 6.0 * s) / dt;
    let dh11 = s * 3.0f64.mul_add(s, -2.0);
    let vel = dh01.mul_add(p1, dh00 * p0) + dh11.mul_add(v1, dh10 * v0);
    (pos, vel)
}

impl HermiteSamples {
    /// Create from a vector of `(time, position, velocity)` samples.
    ///
    /// Samples must be sorted by time in ascending order.
    pub fn new(samples: Vec<(f64, DVec2, DVec2)>) -> Self {
        debug_assert!(
            samples.windows(2).all(|w| w[0].0 <= w[1].0),
            "HermiteSamples: input must be sorted by time"
        );
        // Detect uniform spacing for O(1) lookup
        let inv_dt = if samples.len() >= 3 {
            let dt0 = samples[1].0 - samples[0].0;
            let uniform = dt0 > 1e-15
                && samples.windows(2).all(|w| {
                    let dt = w[1].0 - w[0].0;
                    (dt - dt0).abs() < dt0 * 1e-6
                });
            if uniform {
                Some(1.0 / dt0)
            } else {
                None
            }
        } else {
            None
        };
        Self { samples, inv_dt }
    }

    /// Number of stored samples.
    pub fn len(&self) -> usize {
        self.samples.len()
    }

    /// Whether there are no samples.
    pub fn is_empty(&self) -> bool {
        self.samples.is_empty()
    }

    /// Time of the first sample.
    pub fn t_start(&self) -> f64 {
        self.samples.first().map_or(0.0, |s| s.0)
    }

    /// Time of the last sample.
    pub fn t_end(&self) -> f64 {
        self.samples.last().map_or(0.0, |s| s.0)
    }

    /// Append new samples and recompute the uniform-spacing flag.
    ///
    /// `new_samples` must be sorted and start after the current last sample.
    pub fn append_samples(&mut self, new_samples: &[(f64, DVec2, DVec2)]) {
        if new_samples.is_empty() {
            return;
        }
        debug_assert!(
            self.samples.is_empty() || new_samples[0].0 >= self.samples.last().unwrap().0,
            "append_samples: new data must follow existing"
        );
        self.samples.extend_from_slice(new_samples);
        // Re-detect uniform spacing
        self.inv_dt = if self.samples.len() >= 3 {
            let dt0 = self.samples[1].0 - self.samples[0].0;
            let uniform = dt0 > 1e-15
                && self.samples.windows(2).all(|w| {
                    let dt = w[1].0 - w[0].0;
                    (dt - dt0).abs() < dt0 * 1e-6
                });
            if uniform {
                Some(1.0 / dt0)
            } else {
                None
            }
        } else {
            None
        };
    }

    /// Spacing between the first two samples (the "native" dt).
    ///
    /// Returns `None` if fewer than 2 samples exist.
    pub fn native_dt(&self) -> Option<f64> {
        if self.samples.len() >= 2 {
            Some(self.samples[1].0 - self.samples[0].0)
        } else {
            None
        }
    }

    /// Resample to uniform spacing for O(1) index lookups.
    ///
    /// Evaluates `self.at(t)` at each uniformly-spaced sample point from
    /// `t_start` to `t_end` with the given `dt`. The result will have
    /// `inv_dt` set, enabling fast direct-index lookups.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    pub fn resample_uniform(&self, dt: f64) -> Self {
        if self.samples.len() < 2 || dt <= 0.0 {
            return self.clone();
        }
        let t0 = self.samples[0].0;
        let t1 = self.samples.last().unwrap().0;
        let n = ((t1 - t0) / dt).round() as usize;
        if n == 0 {
            return self.clone();
        }
        let mut new_samples = Vec::with_capacity(n + 1);
        for i in 0..=n {
            let t = (i as f64).mul_add(dt, t0);
            let (pos, vel) = self.at(t);
            new_samples.push((t, pos, vel));
        }
        Self::new(new_samples)
    }

    /// Evaluate position and velocity at time `t` via cubic Hermite interpolation.
    ///
    /// Clamps to the boundary samples if `t` is outside the sample range.
    pub fn at(&self, t: f64) -> (DVec2, DVec2) {
        match self.samples.len() {
            0 => (DVec2::ZERO, DVec2::ZERO),
            1 => (self.samples[0].1, self.samples[0].2),
            n => {
                // Clamp to boundaries
                if t <= self.samples[0].0 {
                    return (self.samples[0].1, self.samples[0].2);
                }
                if t >= self.samples[n - 1].0 {
                    return (self.samples[n - 1].1, self.samples[n - 1].2);
                }

                // Find bracket [i, i+1] containing t
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                let i = self.inv_dt.map_or_else(
                    || {
                        // Binary search fallback for non-uniform spacing
                        self.samples.partition_point(|s| s.0 <= t).saturating_sub(1).min(n - 2)
                    },
                    |inv_dt| {
                        // O(1) direct index for uniformly-spaced samples
                        let idx = ((t - self.samples[0].0) * inv_dt) as usize;
                        idx.min(n - 2)
                    },
                );

                let (t0, p0, v0) = self.samples[i];
                let (t1, p1, v1) = self.samples[i + 1];
                let dt = t1 - t0;
                if dt.abs() < 1e-15 {
                    return (p0, v0);
                }
                let s = (t - t0) / dt;

                let (px, vx) = hermite_1d(p0.x, v0.x, p1.x, v1.x, dt, s);
                let (py, vy) = hermite_1d(p0.y, v0.y, p1.y, v1.y, dt, s);
                (DVec2::new(px, py), DVec2::new(vx, vy))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::f64::consts::PI;

    use super::*;
    use crate::orbit::G;

    #[test]
    fn test_exact_at_sample_points() {
        let samples = vec![
            (0.0, DVec2::new(1.0, 2.0), DVec2::new(3.0, 4.0)),
            (1.0, DVec2::new(5.0, 6.0), DVec2::new(7.0, 8.0)),
            (2.0, DVec2::new(9.0, 10.0), DVec2::new(11.0, 12.0)),
        ];
        let h = HermiteSamples::new(samples.clone());
        for (t, pos, vel) in &samples {
            let (p, v) = h.at(*t);
            assert!((p - *pos).length() < 1e-10);
            assert!((v - *vel).length() < 1e-10);
        }
    }

    #[test]
    fn test_clamp_below_range() {
        let samples = vec![
            (10.0, DVec2::new(1.0, 0.0), DVec2::new(0.0, 1.0)),
            (20.0, DVec2::new(2.0, 0.0), DVec2::new(0.0, 2.0)),
        ];
        let h = HermiteSamples::new(samples);
        let (p, v) = h.at(5.0);
        assert!((p - DVec2::new(1.0, 0.0)).length() < 1e-10);
        assert!((v - DVec2::new(0.0, 1.0)).length() < 1e-10);
    }

    #[test]
    fn test_clamp_above_range() {
        let samples = vec![
            (10.0, DVec2::new(1.0, 0.0), DVec2::new(0.0, 1.0)),
            (20.0, DVec2::new(2.0, 0.0), DVec2::new(0.0, 2.0)),
        ];
        let h = HermiteSamples::new(samples);
        let (p, v) = h.at(25.0);
        assert!((p - DVec2::new(2.0, 0.0)).length() < 1e-10);
        assert!((v - DVec2::new(0.0, 2.0)).length() < 1e-10);
    }

    #[test]
    fn test_empty_samples() {
        let h = HermiteSamples::new(vec![]);
        let (p, v) = h.at(1.0);
        assert_eq!(p, DVec2::ZERO);
        assert_eq!(v, DVec2::ZERO);
        assert!(h.is_empty());
        assert_eq!(h.len(), 0);
    }

    #[test]
    fn test_single_sample() {
        let h = HermiteSamples::new(vec![(5.0, DVec2::new(3.0, 4.0), DVec2::new(1.0, 2.0))]);
        let (p, v) = h.at(5.0);
        assert!((p - DVec2::new(3.0, 4.0)).length() < 1e-10);
        assert!((v - DVec2::new(1.0, 2.0)).length() < 1e-10);
        assert_eq!(h.len(), 1);
        assert!(!h.is_empty());
    }

    #[test]
    fn test_c1_continuity() {
        // Check that velocity is continuous across segment boundaries
        let samples = vec![
            (0.0, DVec2::new(0.0, 0.0), DVec2::new(1.0, 0.0)),
            (1.0, DVec2::new(1.0, 1.0), DVec2::new(0.0, 1.0)),
            (2.0, DVec2::new(0.0, 2.0), DVec2::new(-1.0, 0.0)),
        ];
        let h = HermiteSamples::new(samples);

        // Check velocity just before and after the middle sample at t=1.0
        let eps = 1e-8;
        let (_, v_before) = h.at(1.0 - eps);
        let (_, v_after) = h.at(1.0 + eps);
        assert!((v_before - v_after).length() < 1e-4);
    }

    #[test]
    #[allow(clippy::many_single_char_names)]
    fn test_circular_orbit_recovery() {
        // A circular orbit should be well-represented by Hermite interpolation
        let star_mass = 1.989e30;
        let r = 1.496e11; // 1 AU
        let v = (G * star_mass / r).sqrt();
        let period = 2.0 * PI * (r.powi(3) / (G * star_mass)).sqrt();
        let n_samples = 100;
        let dt = period / f64::from(n_samples);

        let mut samples = Vec::new();
        for i in 0..=n_samples {
            let t = f64::from(i) * dt;
            let angle = 2.0 * PI * t / period;
            let pos = DVec2::new(r * angle.cos(), r * angle.sin());
            let vel = DVec2::new(-v * angle.sin(), v * angle.cos());
            samples.push((t, pos, vel));
        }
        let h = HermiteSamples::new(samples);

        // Check at intermediate times
        for i in 0..50 {
            let t = (f64::from(i) + 0.5) * dt;
            let (p, _) = h.at(t);
            let expected_r = r;
            let actual_r = p.length();
            assert!((actual_r - expected_r).abs() / expected_r < 1e-6);
        }
    }

    #[test]
    fn test_linear_motion() {
        // Linear motion: pos = (t, 2t), vel = (1, 2) should be exact
        let samples = vec![
            (0.0, DVec2::new(0.0, 0.0), DVec2::new(1.0, 2.0)),
            (10.0, DVec2::new(10.0, 20.0), DVec2::new(1.0, 2.0)),
        ];
        let h = HermiteSamples::new(samples);
        let (p, v) = h.at(5.0);
        assert!((p - DVec2::new(5.0, 10.0)).length() < 1e-10);
        assert!((v - DVec2::new(1.0, 2.0)).length() < 1e-10);
    }

    #[test]
    fn test_t_start_t_end() {
        let samples = vec![(3.0, DVec2::ZERO, DVec2::ZERO), (7.0, DVec2::ZERO, DVec2::ZERO)];
        let h = HermiteSamples::new(samples);
        assert!((h.t_start() - 3.0).abs() < 1e-15);
        assert!((h.t_end() - 7.0).abs() < 1e-15);
    }

    #[test]
    fn test_t_start_t_end_empty() {
        let h = HermiteSamples::new(vec![]);
        assert!(h.t_start().abs() < 1e-15);
        assert!(h.t_end().abs() < 1e-15);
    }

    #[test]
    fn test_hermite_1d_endpoints() {
        let (p, v) = hermite_1d(1.0, 2.0, 3.0, 4.0, 1.0, 0.0);
        assert!((p - 1.0).abs() < 1e-12);
        assert!((v - 2.0).abs() < 1e-12);
        let (p, v) = hermite_1d(1.0, 2.0, 3.0, 4.0, 1.0, 1.0);
        assert!((p - 3.0).abs() < 1e-12);
        assert!((v - 4.0).abs() < 1e-12);
    }

    #[test]
    fn test_many_samples_binary_search() {
        // Verify that binary search finds the right segment for many samples
        let n = 1000;
        let samples: Vec<_> = (0..=n)
            .map(|i| {
                let t = f64::from(i);
                (t, DVec2::new(t, 0.0), DVec2::new(1.0, 0.0))
            })
            .collect();
        let h = HermiteSamples::new(samples);

        let (p, _) = h.at(500.5);
        assert!((p.x - 500.5).abs() < 1e-6);
    }

    #[test]
    fn test_zero_dt_segment() {
        // Two adjacent samples whose times differ by less than 1e-15 (one ULP
        // apart at 1.0). Placed in the MIDDLE of the array so the upper-boundary
        // clamp (line 80) doesn't fire before we reach the dt check.
        let t = 1.0_f64;
        let t_next = f64::from_bits(t.to_bits() + 1); // next representable f64
        assert!(t_next - t < 1e-15);

        let samples = vec![
            (0.0, DVec2::new(1.0, 0.0), DVec2::new(0.0, 1.0)),
            (t, DVec2::new(2.0, 0.0), DVec2::new(0.0, 2.0)),
            (t_next, DVec2::new(3.0, 0.0), DVec2::new(0.0, 3.0)),
            (2.0, DVec2::new(4.0, 0.0), DVec2::new(0.0, 4.0)),
        ];
        let h = HermiteSamples::new(samples);
        // partition_point(<=1.0) = 2, sub 1 = 1, min(n-2=2) = 1
        // bracket [1,2] = (1.0, 1.0+ULP), dt ≈ 2.2e-16 < 1e-15 → early return
        let (p, v) = h.at(t);
        assert_eq!(p, DVec2::new(2.0, 0.0));
        assert_eq!(v, DVec2::new(0.0, 2.0));
    }

    #[test]
    fn test_append_samples_extends_range() {
        let initial = vec![
            (0.0, DVec2::new(0.0, 0.0), DVec2::new(1.0, 0.0)),
            (1.0, DVec2::new(1.0, 0.0), DVec2::new(1.0, 0.0)),
        ];
        let mut h = HermiteSamples::new(initial);
        assert!((h.t_end() - 1.0).abs() < 1e-15);

        let extension = vec![
            (2.0, DVec2::new(2.0, 0.0), DVec2::new(1.0, 0.0)),
            (3.0, DVec2::new(3.0, 0.0), DVec2::new(1.0, 0.0)),
        ];
        h.append_samples(&extension);
        assert_eq!(h.len(), 4);
        assert!((h.t_end() - 3.0).abs() < 1e-15);
        let (p, _) = h.at(2.5);
        assert!((p.x - 2.5).abs() < 1e-6);
    }

    #[test]
    fn test_append_samples_empty_noop() {
        let mut h = HermiteSamples::new(vec![(0.0, DVec2::new(0.0, 0.0), DVec2::new(1.0, 0.0))]);
        h.append_samples(&[]);
        assert_eq!(h.len(), 1);
    }

    #[test]
    fn test_append_samples_nonuniform() {
        let mut h = HermiteSamples::new(vec![
            (0.0, DVec2::new(0.0, 0.0), DVec2::new(1.0, 0.0)),
            (1.0, DVec2::new(1.0, 0.0), DVec2::new(1.0, 0.0)),
            (2.0, DVec2::new(2.0, 0.0), DVec2::new(1.0, 0.0)),
        ]);
        // Append non-uniformly spaced samples
        h.append_samples(&[
            (3.0, DVec2::new(3.0, 0.0), DVec2::new(1.0, 0.0)),
            (5.0, DVec2::new(5.0, 0.0), DVec2::new(1.0, 0.0)),
        ]);
        assert_eq!(h.len(), 5);
        // Non-uniform → falls back to binary search (inv_dt = None)
        let (p, _) = h.at(4.0);
        assert!(p.x > 3.0);
    }

    #[test]
    fn test_native_dt_uniform() {
        let samples = vec![
            (0.0, DVec2::new(0.0, 0.0), DVec2::new(1.0, 0.0)),
            (10.0, DVec2::new(10.0, 0.0), DVec2::new(1.0, 0.0)),
            (20.0, DVec2::new(20.0, 0.0), DVec2::new(1.0, 0.0)),
        ];
        let h = HermiteSamples::new(samples);
        assert!((h.native_dt().unwrap() - 10.0).abs() < 1e-15);
    }

    #[test]
    fn test_native_dt_too_few() {
        let h = HermiteSamples::new(vec![(0.0, DVec2::ZERO, DVec2::ZERO)]);
        assert!(h.native_dt().is_none());
        let h2 = HermiteSamples::new(vec![]);
        assert!(h2.native_dt().is_none());
    }

    #[test]
    fn test_resample_uniform_preserves_positions() {
        // Uniform-spacing input: resample at same dt should preserve positions
        let n = 100;
        let dt = 1.0;
        let samples: Vec<_> = (0..=n)
            .map(|i| {
                let t = f64::from(i) * dt;
                (t, DVec2::new(t, t * t), DVec2::new(1.0, 2.0 * t))
            })
            .collect();
        let h = HermiteSamples::new(samples);
        let resampled = h.resample_uniform(dt);
        assert!(resampled.inv_dt.is_some());
        for i in 0..=n {
            let t = f64::from(i) * dt;
            let (p_orig, v_orig) = h.at(t);
            let (p_new, v_new) = resampled.at(t);
            assert!((p_orig - p_new).length() < 1e-6);
            assert!((v_orig - v_new).length() < 1e-6);
        }
    }

    #[test]
    fn test_resample_uniform_mixed_spacing() {
        // Create mixed-spacing samples (mimics timeline + orbit coverage extension)
        let mut samples = Vec::new();
        // Fine spacing: dt=10 for t=0..100
        for i in 0..=10 {
            let t = f64::from(i) * 10.0;
            samples.push((t, DVec2::new(t, 0.0), DVec2::new(1.0, 0.0)));
        }
        // Coarse spacing: dt=50 for t=150..300
        for i in 1..=4 {
            let t = f64::from(i).mul_add(50.0, 100.0);
            samples.push((t, DVec2::new(t, 0.0), DVec2::new(1.0, 0.0)));
        }
        let h = HermiteSamples::new(samples);
        assert!(h.inv_dt.is_none()); // Mixed → no O(1) lookup

        let resampled = h.resample_uniform(10.0);
        assert!(resampled.inv_dt.is_some()); // Now uniform → O(1)

        // Check positions at sample points
        let (p, _) = resampled.at(150.0);
        assert!((p.x - 150.0).abs() < 1.0);
    }

    #[test]
    fn test_resample_uniform_too_few_samples() {
        let h = HermiteSamples::new(vec![(0.0, DVec2::ZERO, DVec2::X)]);
        let resampled = h.resample_uniform(1.0);
        assert_eq!(resampled.len(), 1);
    }

    #[test]
    fn test_resample_uniform_n_rounds_to_zero() {
        // When the span is much smaller than dt, n rounds to 0
        let samples = vec![(0.0, DVec2::ZERO, DVec2::X), (0.1, DVec2::X, DVec2::X)];
        let h = HermiteSamples::new(samples);
        let resampled = h.resample_uniform(1000.0);
        assert_eq!(resampled.len(), 2); // clone of original
    }

    #[test]
    fn test_resample_uniform_zero_dt() {
        let samples = vec![(0.0, DVec2::ZERO, DVec2::X), (10.0, DVec2::X, DVec2::X)];
        let h = HermiteSamples::new(samples);
        let resampled = h.resample_uniform(0.0);
        assert_eq!(resampled.len(), 2);
    }

    #[test]
    fn test_append_samples_to_two() {
        // Only 1 sample initially, append 1 more → 2 total (< 3 threshold)
        let mut h = HermiteSamples::new(vec![(0.0, DVec2::ZERO, DVec2::X)]);
        h.append_samples(&[(1.0, DVec2::X, DVec2::X)]);
        assert_eq!(h.len(), 2);
    }
}
