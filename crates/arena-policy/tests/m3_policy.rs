//! The exported M3 policy (`models/duel-m3.policy`) must play like the checkpoint it came
//! from: greedy, against the built-in bot, it won about 91% of rounds in M3's evaluation.

use std::time::Instant;

use arena_ai::bot::{decides_now, BasicBot};
use arena_ai::nav::NavCache;
use arena_ai::scenario::bot_seed;
use arena_core::world::{Input, Outcome, MAX_TANKS};
use arena_core::{round_seed, Config, World};
use arena_policy::{Policy, PolicyBot};

#[test]
fn the_m3_policy_beats_the_built_in_bot() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../models/duel-m3.policy");
    let policy = Policy::decode(&std::fs::read(path).expect("models/duel-m3.policy")).unwrap();
    assert!(
        policy.meta.contains("\"iteration\":8600"),
        "{}",
        policy.meta
    );
    let (mut win, mut draw, mut loss, mut decisions) = (0u32, 0u32, 0u32, 0u32);
    let started = Instant::now();
    let pairs = 100;
    for i in 0..pairs {
        let seed = round_seed(2026, i);
        for me in 0..2 {
            let mut world = World::new(Config::duel(true), seed);
            let mut learner = PolicyBot::default();
            let mut bot = BasicBot::new(bot_seed(seed, 1 - me));
            let mut nav = NavCache::default();
            let mut inputs = [Input::default(); MAX_TANKS];
            while !world.is_over() {
                if decides_now(&world) {
                    inputs[me] = learner.decide(&policy, &world, me);
                    inputs[1 - me] = bot.decide(&world, &mut nav, 1 - me);
                    decisions += 1;
                }
                world.step(&inputs[..2]);
                for x in &mut inputs {
                    x.fire = false;
                }
            }
            match world.outcome() {
                Outcome::Win(s) if s as usize == me => win += 1,
                Outcome::Draw => draw += 1,
                _ => loss += 1,
            }
        }
    }
    let rounds = win + draw + loss;
    let rate = win as f64 / rounds as f64;
    let us = started.elapsed().as_micros() as f64 / decisions as f64;
    eprintln!(
        "policy vs built-in: {win}/{draw}/{loss} of {rounds} ({:.1}%), {us:.0} us per decision",
        rate * 100.0
    );
    assert!(rate >= 0.80, "win rate {rate}");
}
