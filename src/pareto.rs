/// A 2D Pareto frontier over `(fuel, time)`.
///
/// The frontier is sorted by increasing fuel cost, which (by the Pareto
/// property) is simultaneously sorted by decreasing time. Any point where
/// both fuel and time are worse than an existing point is dominated and
/// never stored.
///
/// Uses a sorted `Vec` with `partition_point` for `O(log n)` operations.
#[derive(Clone, Debug)]
pub struct ParetoFrontier {
    /// Sorted by fuel ascending. Time is descending (Pareto property).
    points: Vec<(f64, f64)>,
    /// Analytical lower bound on transfer time (no real trajectory can beat this).
    pub min_possible_time: f64,
}

impl ParetoFrontier {
    /// Create an empty Pareto frontier.
    pub const fn new() -> Self {
        Self { points: Vec::new(), min_possible_time: f64::INFINITY }
    }

    /// Add a point `(fuel, time)`. Returns `true` if it is Pareto-optimal.
    ///
    /// Dominated points (both fuel and time worse than an existing point)
    /// are rejected. If the new point dominates existing points, they are evicted.
    pub fn add(&mut self, fuel: f64, time: f64) -> bool {
        // Find first index where p.fuel >= new fuel (strictly less)
        let idx = self.points.partition_point(|p| p.0 < fuel);

        // Check domination by a strictly cheaper point
        if idx > 0 && self.points[idx - 1].1 <= time {
            return false; // dominated by a cheaper-fuel point
        }

        // Check domination by an equal-fuel point with equal or better time
        if idx < self.points.len()
            && (self.points[idx].0 - fuel).abs() < 1e-15
            && self.points[idx].1 <= time
        {
            return false;
        }

        // The new point is Pareto-optimal. Remove dominated points forward.
        // These are contiguous points starting at idx with time >= new time.
        let mut end = idx;
        while end < self.points.len() && self.points[end].1 >= time {
            end += 1;
        }

        // Replace the dominated block with the new point
        self.points.splice(idx..end, std::iter::once((fuel, time)));
        true
    }

    /// Check if `(fuel, time)` is dominated by any point on the frontier.
    pub fn dominates(&self, fuel: f64, time: f64) -> bool {
        let idx = self.points.partition_point(|p| p.0 <= fuel);
        if idx > 0 {
            let (_, best_time) = self.points[idx - 1];
            return best_time <= time;
        }
        false
    }

    /// Read-only access to the frontier points `(fuel, time)`.
    pub fn points(&self) -> &[(f64, f64)] {
        &self.points
    }

    /// Number of points on the frontier.
    pub fn len(&self) -> usize {
        self.points.len()
    }

    /// Whether the frontier is empty.
    pub fn is_empty(&self) -> bool {
        self.points.is_empty()
    }

    /// Select `n` well-spaced points along the frontier by dividing the
    /// fuel range into `n` equal bins and picking the fastest route per bin.
    ///
    /// Returns indices into the frontier.
    pub fn select_spaced(&self, n: usize) -> Vec<usize> {
        if self.points.len() <= n {
            return (0..self.points.len()).collect();
        }
        let fuel_min = self.points.first().map_or(0.0, |p| p.0);
        let fuel_max = self.points.last().map_or(0.0, |p| p.0);
        let fuel_range = fuel_max - fuel_min;
        if fuel_range < 1e-15 {
            // Pareto property guarantees distinct fuel values for len > 1,
            // so this is unreachable when len > n > 0.
            unreachable!()
        }

        #[allow(clippy::cast_precision_loss)]
        let bin_width = fuel_range / n as f64;
        let mut selected = Vec::with_capacity(n);

        for i in 0..n {
            #[allow(clippy::cast_precision_loss)]
            let bin_lo = (i as f64).mul_add(bin_width, fuel_min);
            let bin_hi = bin_lo + bin_width;

            // Find the point in this bin with the lowest time
            let mut best_idx = None;
            let mut best_time = f64::INFINITY;
            for (j, &(fuel, time)) in self.points.iter().enumerate() {
                let in_last_bin = i == n - 1 && (fuel - bin_hi).abs() < 1e-10;
                if fuel >= bin_lo && (fuel < bin_hi || in_last_bin) && time < best_time {
                    best_time = time;
                    best_idx = Some(j);
                }
            }
            if let Some(idx) = best_idx {
                selected.push(idx);
            }
        }

        selected
    }
}

impl Default for ParetoFrontier {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_empty_dominates_nothing() {
        let frontier = ParetoFrontier::new();
        assert!(!frontier.dominates(100.0, 100.0));
        assert!(frontier.is_empty());
        assert_eq!(frontier.len(), 0);
    }

    #[test]
    fn test_add_single_point() {
        let mut frontier = ParetoFrontier::new();
        assert!(frontier.add(100.0, 50.0));
        assert_eq!(frontier.len(), 1);
        assert_eq!(frontier.points()[0], (100.0, 50.0));
    }

    #[test]
    fn test_dominated_point_rejected() {
        let mut frontier = ParetoFrontier::new();
        frontier.add(100.0, 50.0); // cheap and fast
        assert!(!frontier.add(200.0, 60.0)); // more expensive AND slower
        assert_eq!(frontier.len(), 1);
    }

    #[test]
    fn test_better_point_evicts_dominated() {
        let mut frontier = ParetoFrontier::new();
        frontier.add(200.0, 60.0);
        assert!(frontier.add(100.0, 50.0)); // cheaper AND faster
        assert_eq!(frontier.len(), 1);
        assert_eq!(frontier.points()[0], (100.0, 50.0));
    }

    #[test]
    fn test_pareto_optimal_both_kept() {
        let mut frontier = ParetoFrontier::new();
        frontier.add(100.0, 100.0); // cheap but slow
        frontier.add(200.0, 50.0); // expensive but fast
        assert_eq!(frontier.len(), 2);
        // Sorted by fuel ascending
        assert!((frontier.points()[0].0 - 100.0).abs() < f64::EPSILON);
        assert!((frontier.points()[1].0 - 200.0).abs() < f64::EPSILON);
    }

    #[test]
    fn test_dominates_check() {
        let mut frontier = ParetoFrontier::new();
        frontier.add(100.0, 50.0);
        // Point with same fuel but slower → dominated
        assert!(frontier.dominates(100.0, 60.0));
        // Point with more fuel and slower → dominated
        assert!(frontier.dominates(150.0, 60.0));
        // Point with less fuel → not dominated (no point with fuel <= 50)
        assert!(!frontier.dominates(50.0, 60.0));
        // Point with same fuel but faster → not dominated
        assert!(!frontier.dominates(100.0, 40.0));
    }

    #[test]
    fn test_select_spaced_fewer_than_n() {
        let mut frontier = ParetoFrontier::new();
        frontier.add(100.0, 100.0);
        frontier.add(200.0, 50.0);
        let selected = frontier.select_spaced(5);
        assert_eq!(selected, vec![0, 1]);
    }

    #[test]
    fn test_select_spaced_distributes_across_fuel_range() {
        let mut frontier = ParetoFrontier::new();
        // Create a larger frontier
        for i in 0..10 {
            let fuel = f64::from(i).mul_add(10.0, 100.0);
            let time = f64::from(i).mul_add(-5.0, 100.0);
            frontier.add(fuel, time);
        }
        let selected = frontier.select_spaced(3);
        assert!(selected.len() <= 3);
        // Selected indices should be spread out
        assert!(selected.len() >= 2);
    }

    #[test]
    fn test_min_possible_time() {
        let mut frontier = ParetoFrontier::new();
        assert!(frontier.min_possible_time.is_infinite());
        frontier.min_possible_time = 42.0;
        assert!((frontier.min_possible_time - 42.0).abs() < f64::EPSILON);
    }

    #[test]
    fn test_multiple_evictions() {
        let mut frontier = ParetoFrontier::new();
        frontier.add(100.0, 100.0);
        frontier.add(150.0, 80.0);
        frontier.add(200.0, 60.0);
        assert_eq!(frontier.len(), 3);
        // Add a point that dominates the middle two
        assert!(frontier.add(90.0, 70.0));
        // (100, 100) is dominated by (90, 70) and (150, 80) is dominated by (90, 70)
        // Only (90, 70) and (200, 60) should remain
        assert_eq!(frontier.len(), 2);
    }

    #[test]
    fn test_default_frontier() {
        let frontier = ParetoFrontier::default();
        assert!(frontier.is_empty());
    }

    #[test]
    fn test_select_spaced_empty() {
        let frontier = ParetoFrontier::new();
        let selected = frontier.select_spaced(5);
        assert!(selected.is_empty());
    }

    #[test]
    fn test_select_spaced_single_fuel_value() {
        let mut frontier = ParetoFrontier::new();
        frontier.add(100.0, 50.0);
        let selected = frontier.select_spaced(5);
        assert_eq!(selected.len(), 1);
    }

    #[test]
    fn test_equal_fuel_different_time() {
        let mut frontier = ParetoFrontier::new();
        frontier.add(100.0, 50.0);
        // Same fuel, faster → should replace
        assert!(frontier.add(100.0, 40.0));
        assert_eq!(frontier.len(), 1);
        assert!((frontier.points()[0].1 - 40.0).abs() < f64::EPSILON);
    }

    #[test]
    fn test_equal_fuel_slower_rejected() {
        let mut frontier = ParetoFrontier::new();
        frontier.add(100.0, 50.0);
        assert!(!frontier.add(100.0, 60.0)); // same fuel but slower
        assert_eq!(frontier.len(), 1);
    }
}
