//! Seeded randomness. A small known algorithm, written here so that a seed gives the same futures in every version of
//! Fauxphone whatever happens in a dependency.

/// SplitMix64 (Steele, Lea, Flood, 2014; the constants are from the paper).
#[derive(Debug, Clone)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Rng(seed)
    }

    /// An independent stream, for example one per future.
    pub fn stream(seed: u64, index: u64) -> Self {
        let mut r = Rng(seed ^ index.wrapping_mul(0xD1B5_4A32_D192_ED03));
        r.next();
        r
    }

    #[allow(clippy::should_implement_trait)]
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Both ends included. The bias is below one in a billion for the ranges used here.
    pub fn between(&mut self, low: u64, high: u64) -> u64 {
        if high <= low { low } else { low + self.next() % (high - low).saturating_add(1).max(1) }
    }
}

#[cfg(test)]
mod tests {
    use super::Rng;

    #[test]
    fn known_values_never_change() {
        let mut r = Rng::new(1234567);
        assert_eq!([r.next(), r.next(), r.next()], [6457827717110365317, 3203168211198807973, 9817491932198370423]);
    }

    #[test]
    fn between_stays_inside() {
        let mut r = Rng::new(1);
        assert!((0..1000).all(|_| (3..=5).contains(&r.between(3, 5))));
        assert_eq!(r.between(7, 7), 7);
    }
}
