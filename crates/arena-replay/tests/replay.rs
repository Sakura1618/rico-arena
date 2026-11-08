use arena_ai::bot::decides_now;
use arena_core::scenario::RandomPolicy;
use arena_core::world::{Input, MAX_TANKS};
use arena_core::{round_seed, Config, World};
use arena_replay::{Recorder, Replay, HASH_EVERY};

/// Plays a game with random inputs held between decisions; stops early at `stop_at`.
fn record(config: Config, seed: u64, stop_at: Option<u32>) -> Replay {
    let n = config.players as usize;
    let labels = (0..n).map(|s| format!("random-{s}@1")).collect();
    let mut rec = Recorder::new(config, seed, 1, labels);
    let mut world = World::new(config, seed);
    let mut policy = RandomPolicy::with_fire_odds(seed ^ 99, 60);
    let mut inputs = [Input::default(); MAX_TANKS];
    while !world.is_over() {
        if decides_now(&world) {
            if Some(world.tick()) >= stop_at && stop_at.is_some() {
                return rec.finish(&world, 0b10);
            }
            inputs = policy.inputs(n);
            rec.decision(&inputs);
        }
        world.step(&inputs[..n]);
        for i in &mut inputs {
            i.fire = false;
        }
        rec.tick(&world);
    }
    rec.finish(&world, 0)
}

#[test]
fn recorded_games_round_trip_and_verify() {
    for (k, config) in [
        Config::duel(false),
        Config::free_for_all(true),
        Config::teams(false),
    ]
    .into_iter()
    .enumerate()
    {
        // The first seed whose game outlasts a hash interval, so hashes get checked.
        let r = (0..200)
            .map(|i| record(config, round_seed(k as u64, i), None))
            .find(|r| r.end_tick > HASH_EVERY + 100)
            .expect("a long enough game");
        assert!(!r.hashes.is_empty());
        let bytes = r.encode();
        let back = Replay::decode(&bytes).unwrap();
        assert_eq!(back, r);
        back.verify().unwrap();
    }
}

#[test]
fn tampering_and_truncation_are_caught() {
    let r = record(Config::duel(false), round_seed(11, 0), None);
    let mut bad = r.clone();
    let i = 1; // early, while every tank is alive
    bad.decisions[i][0].mv = if bad.decisions[i][0].mv == 1024 {
        -1024
    } else {
        1024
    };
    assert!(bad.verify().is_err());
    let mut bad = r.clone();
    bad.final_hash ^= 1;
    assert!(bad.verify().is_err());
    let mut bad = r.clone();
    bad.decisions.push([Input::default(); MAX_TANKS]);
    assert!(bad.verify().is_err());
    let bytes = r.encode();
    assert!(Replay::decode(&bytes[..bytes.len() - 1]).is_err());
    assert!(Replay::decode(&bytes[1..]).is_err());
}

#[test]
fn a_forfeit_stops_the_game_where_it_happened() {
    let r = record(Config::duel(true), round_seed(5, 1), Some(400));
    assert_eq!((r.end_tick, r.outcome, r.forfeit), (400, -2, 0b10));
    Replay::decode(&r.encode()).unwrap().verify().unwrap();
}
