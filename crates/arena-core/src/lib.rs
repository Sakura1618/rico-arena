//! Deterministic integer game kernel. Implements `docs/rulebook/rulebook-v1.md`.
//!
//! Integer arithmetic only: no floats, no clocks, no platform randomness. All timing is in
//! ticks of 1/60 s; lengths are in units of 2^-20 cell; angles are 16-bit.
#![no_std]

pub mod check;
pub mod geom;
pub mod hash;
pub mod map;
pub mod params;
pub mod rng;
pub mod scenario;
pub mod trig;
pub mod world;

pub use map::Map;
pub use rng::{round_seed, Rng};
pub use world::{Bullet, Config, Events, Input, Mode, Outcome, Phase, Tank, World};

/// Bumped whenever a change can alter a simulation result.
pub const KERNEL_VERSION: u32 = 2;

/// Hash of the kernel version, every kernel parameter and the sine table (R-TICK-004).
pub const RULES_HASH: u64 = hash::rules_hash();
