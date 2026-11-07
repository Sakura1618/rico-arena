//! State hash and rules hash (R-TICK-003, R-TICK-004).

use crate::rng::{mix, GOLDEN_GAMMA};

pub const HASH_INIT: u64 = 0x243F_6A88_85A3_08D3;

#[derive(Clone, Copy, Debug)]
pub struct StateHasher(u64);

impl Default for StateHasher {
    fn default() -> Self {
        Self::new()
    }
}

impl StateHasher {
    pub const fn new() -> StateHasher {
        StateHasher(HASH_INIT)
    }

    /// h <- mix(h ^ w) + gamma (mod 2^64).
    #[inline]
    pub const fn word(self, w: u64) -> StateHasher {
        StateHasher(mix(self.0 ^ w).wrapping_add(GOLDEN_GAMMA))
    }

    /// Signed values enter as their 64-bit two's complement.
    #[inline]
    pub const fn int(self, v: i64) -> StateHasher {
        self.word(v as u64)
    }

    #[inline]
    pub const fn flag(self, b: bool) -> StateHasher {
        self.word(b as u64)
    }

    pub const fn finish(self) -> u64 {
        self.0
    }
}

/// Rules hash: kernel version, every kernel parameter and the whole sine table.
pub const fn rules_hash() -> u64 {
    let mut h = StateHasher::new().word(crate::KERNEL_VERSION as u64);
    let params = &crate::params::RULE_PARAMS;
    let mut i = 0;
    while i < params.len() {
        h = h.int(params[i]);
        i += 1;
    }
    let table = &crate::trig::TABLE;
    let mut k = 0;
    while k < table.len() {
        h = h.int(table[k] as i64);
        k += 1;
    }
    h.finish()
}
