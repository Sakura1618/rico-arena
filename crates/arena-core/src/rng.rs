//! SplitMix64 random numbers (R-UNIT-006).

/// The SplitMix64 output mix; also the mixing step of the state hash (R-TICK-003).
#[inline]
pub const fn mix(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

pub const GOLDEN_GAMMA: u64 = 0x9E37_79B9_7F4A_7C15;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Rng {
    pub state: u64,
}

impl Rng {
    pub const fn new(seed: u64) -> Rng {
        Rng { state: seed }
    }

    #[inline]
    pub fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(GOLDEN_GAMMA);
        mix(self.state)
    }

    /// Uniform integer in [0, n): the high 64 bits of `next * n`. `n` must be positive.
    #[inline]
    pub fn below(&mut self, n: u32) -> u32 {
        debug_assert!(n > 0);
        ((self.next_u64() as u128 * n as u128) >> 64) as u32
    }

    /// True with probability `p / 1024`.
    #[inline]
    pub fn chance(&mut self, p: i32) -> bool {
        (self.below(1024) as i32) < p
    }

    /// A uniformly random 16-bit angle: the high 16 bits of the next output (R-MAP-008).
    #[inline]
    pub fn angle(&mut self) -> u16 {
        (self.next_u64() >> 48) as u16
    }
}

/// Seed of round `round` (counting from 0) in a multi-round match (R-ROUND-009).
pub fn round_seed(match_seed: u64, round: u32) -> u64 {
    let mut rng = Rng::new(match_seed);
    let mut out = rng.next_u64();
    for _ in 0..round {
        out = rng.next_u64();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_reference_splitmix64() {
        // First outputs of SplitMix64 seeded with 0, as published with the algorithm.
        let mut r = Rng::new(0);
        assert_eq!(r.next_u64(), 0xE220_A839_7B1D_CDAF);
        assert_eq!(r.next_u64(), 0x6E78_9E6A_A1B9_65F4);
        assert_eq!(r.next_u64(), 0x06C4_5D18_8009_454F);
    }

    #[test]
    fn below_stays_in_range() {
        let mut r = Rng::new(7);
        for n in 1..200u32 {
            for _ in 0..50 {
                assert!(r.below(n) < n);
            }
        }
    }

    #[test]
    fn round_seeds_differ() {
        assert_ne!(round_seed(1, 0), round_seed(1, 1));
        assert_eq!(round_seed(1, 0), Rng::new(1).next_u64());
    }
}
