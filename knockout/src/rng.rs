/// SplitMix64 — a seeded PRNG for the ε-greedy escape draw.
/// Deterministic per seed; the stream differs from Python's Mersenne Twister,
/// which only matters for which random pair an ε-escape picks (the algorithm,
/// the seed, and the murkiest-first ordering are what the fixtures pin).
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Rng(seed)
    }

    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Uniform in [0, 1), like Python's random.random().
    pub fn random(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }

    /// Uniform index in [0, n), like random.choice over an n-element list.
    pub fn index(&mut self, n: usize) -> usize {
        assert!(n > 0);
        ((self.random() * n as f64) as usize).min(n - 1)
    }
}

#[cfg(test)]
mod tests {
    use super::Rng;

    #[test]
    fn deterministic_per_seed() {
        let mut r = Rng::new(42);
        let a: Vec<u64> = (0..8).map(|_| r.next_u64()).collect();
        let mut r2 = Rng::new(42);
        let b: Vec<u64> = (0..8).map(|_| r2.next_u64()).collect();
        assert_eq!(a, b);
        // a different seed streams differently
        let mut r3 = Rng::new(43);
        assert_ne!(a[0], r3.next_u64());
    }

    #[test]
    fn random_in_unit_range() {
        let mut r = Rng::new(7);
        for _ in 0..1000 {
            let x = r.random();
            assert!((0.0..1.0).contains(&x), "{x}");
        }
    }
}