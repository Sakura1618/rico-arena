//! Fixed bot-versus-bot games whose hashes pin the built-in bot's behavior across builds
//! and targets, next to the kernel's own golden scenarios.

use arena_core::rng::{mix, round_seed, GOLDEN_GAMMA};
use arena_core::world::MAX_TANKS;
use arena_core::{Config, Input, World};

use crate::bot::{decides_now, BasicBot};
use crate::nav::NavCache;

/// Configurations played by built-in bots in every seat.
pub const BOT_GOLDEN: [Config; 6] = [
    Config::duel(false),
    Config::duel(true),
    Config::free_for_all(false),
    Config::teams(true),
    Config::duel(true).with_weapons(true),
    Config::free_for_all(false).with_weapons(true),
];
pub const BOT_GOLDEN_TICKS: u32 = 20_000;

/// Seed of the bot in `seat` for the round seeded `round_seed`.
pub fn bot_seed(round_seed: u64, seat: usize) -> u64 {
    mix(round_seed ^ (seat as u64 + 1).wrapping_mul(GOLDEN_GAMMA))
}

/// Plays `BOT_GOLDEN[index]` for `BOT_GOLDEN_TICKS` ticks, rounds back to back, and hashes
/// every round's final state and the state at the end.
pub fn bot_golden_hash(index: usize) -> u64 {
    let config = BOT_GOLDEN[index];
    let seed = 0xB07 + index as u64;
    let n = config.players as usize;
    let mut round = 0;
    let mut rs = round_seed(seed, round);
    let mut world = World::new(config, rs);
    let mut nav = NavCache::default();
    let mut bots: [BasicBot; MAX_TANKS] = core::array::from_fn(|s| BasicBot::new(bot_seed(rs, s)));
    let mut inputs = [Input::default(); MAX_TANKS];
    let mut h = 0u64;
    for _ in 0..BOT_GOLDEN_TICKS {
        if decides_now(&world) {
            for (seat, input) in inputs.iter_mut().enumerate().take(n) {
                *input = bots[seat].decide(&world, &mut nav, seat);
            }
        }
        world.step(&inputs[..n]);
        for input in &mut inputs {
            input.fire = false;
        }
        if world.is_over() {
            h = mix(h ^ world.state_hash());
            round += 1;
            rs = round_seed(seed, round);
            world = World::new(config, rs);
            nav.invalidate();
            bots = core::array::from_fn(|s| BasicBot::new(bot_seed(rs, s)));
            inputs = [Input::default(); MAX_TANKS];
        }
    }
    mix(h ^ world.state_hash())
}
