use rand::rngs::SmallRng;
use rand::{Rng as RandRng, SeedableRng};

/// Thin wrapper around `SmallRng` providing a convenient, deterministic API.
/// Uses `SmallRng` for fast, reproducible generation with `seed_from_u64`.
pub struct Rng(SmallRng);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(SmallRng::seed_from_u64(seed))
    }

    pub fn gen_range(&mut self, min: f64, max: f64) -> f64 {
        self.0.gen_range(min..max)
    }

    pub fn gen_usize(&mut self, min: usize, max: usize) -> usize {
        if min >= max {
            return min;
        }
        self.0.gen_range(min..max)
    }

    pub fn gen_bool(&mut self, probability: f64) -> bool {
        self.0.gen_bool(probability.clamp(0.0, 1.0))
    }

    pub fn pick<'a, T>(&mut self, slice: &'a [T]) -> &'a T {
        let idx = self.gen_usize(0, slice.len());
        &slice[idx]
    }

    /// Generate a snapshot seed from the current RNG state.
    /// This can be used to recreate a similar RNG later.
    pub fn snapshot_seed(&mut self) -> u64 {
        let hi = self.gen_usize(0, usize::MAX) as u64;
        let lo = self.gen_usize(0, usize::MAX) as u64;
        (hi << 32) | (lo & 0xFFFF_FFFF)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_deterministic() {
        let mut a = Rng::new(42);
        let mut b = Rng::new(42);
        for _ in 0..100 {
            assert_eq!(a.gen_range(0.0, 100.0).to_bits(), b.gen_range(0.0, 100.0).to_bits());
        }
    }

    #[test]
    fn test_gen_range() {
        let mut rng = Rng::new(123);
        for _ in 0..1000 {
            let v = rng.gen_range(0.0, 1.0);
            assert!((0.0..1.0).contains(&v));
        }
    }

    #[test]
    fn test_gen_usize() {
        let mut rng = Rng::new(456);
        for _ in 0..1000 {
            let v = rng.gen_usize(5, 10);
            assert!((5..10).contains(&v));
        }
    }

    #[test]
    fn test_gen_usize_equal() {
        let mut rng = Rng::new(789);
        assert_eq!(rng.gen_usize(5, 5), 5);
    }

    #[test]
    fn test_gen_bool() {
        let mut rng = Rng::new(101);
        let mut trues = 0;
        let n = 10_000;
        for _ in 0..n {
            if rng.gen_bool(0.5) {
                trues += 1;
            }
        }
        let ratio = f64::from(trues) / f64::from(n);
        assert!((0.45..0.55).contains(&ratio));
    }

    #[test]
    fn test_pick() {
        let mut rng = Rng::new(202);
        let items = [1, 2, 3, 4, 5];
        for _ in 0..100 {
            let v = rng.pick(&items);
            assert!(items.contains(v));
        }
    }

    #[test]
    fn test_snapshot_seed_deterministic() {
        let mut a = Rng::new(42);
        let mut b = Rng::new(42);
        assert_eq!(a.snapshot_seed(), b.snapshot_seed());
    }

    #[test]
    fn test_snapshot_seed_varies() {
        let mut rng = Rng::new(42);
        let s1 = rng.snapshot_seed();
        let s2 = rng.snapshot_seed();
        assert_ne!(s1, s2);
    }

    #[test]
    fn test_gen_bool_extremes() {
        let mut rng = Rng::new(42);
        // probability 0.0 should always be false
        for _ in 0..100 {
            assert!(!rng.gen_bool(0.0));
        }
        // probability 1.0 should always be true
        for _ in 0..100 {
            assert!(rng.gen_bool(1.0));
        }
    }

    #[test]
    fn test_gen_bool_clamps_out_of_range() {
        let mut rng = Rng::new(42);
        // Negative probability clamped to 0.0 — always false
        for _ in 0..100 {
            assert!(!rng.gen_bool(-0.5));
        }
        // Probability > 1.0 clamped to 1.0 — always true
        for _ in 0..100 {
            assert!(rng.gen_bool(1.5));
        }
    }

    #[test]
    fn test_gen_usize_reversed_range() {
        let mut rng = Rng::new(42);
        // min > max should return min
        assert_eq!(rng.gen_usize(10, 5), 10);
    }

    #[test]
    fn test_pick_single_element() {
        let mut rng = Rng::new(42);
        let items = [42];
        for _ in 0..100 {
            assert_eq!(*rng.pick(&items), 42);
        }
    }

    #[test]
    fn test_different_seeds_diverge() {
        let mut a = Rng::new(1);
        let mut b = Rng::new(2);
        let mut different = false;
        for _ in 0..10 {
            if a.gen_range(0.0, 100.0).to_bits() != b.gen_range(0.0, 100.0).to_bits() {
                different = true;
                break;
            }
        }
        assert!(different);
    }
}
