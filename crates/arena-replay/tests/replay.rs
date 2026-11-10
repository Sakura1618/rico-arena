use arena_ai::bot::decides_now;
use arena_core::scenario::RandomPolicy;
use arena_core::world::{Input, MAX_TANKS};
use arena_core::{round_seed, Config, World};
use arena_replay::{Cadence, Playback, Recorder, Replay, FORMAT_TICKS, HASH_EVERY};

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
fn a_replay_asking_for_too_many_decisions_is_refused_before_allocating() {
    // runs of 65,535 repeats make the encoding tiny; decoding must not expand it
    let mut r = record(Config::duel(true), round_seed(5, 1), Some(400));
    r.decisions = vec![[Input::default(); MAX_TANKS]; arena_replay::MAX_DECISIONS + 1];
    let bytes = r.encode();
    assert!(bytes.len() < 1000, "{} bytes", bytes.len());
    let e = Replay::decode(&bytes).unwrap_err();
    assert!(e.contains("decisions"), "{e}");
    r.decisions.truncate(arena_replay::MAX_DECISIONS);
    assert!(Replay::decode(&r.encode()).is_ok());
}

#[test]
fn a_forfeit_stops_the_game_where_it_happened() {
    let r = record(Config::duel(true), round_seed(5, 1), Some(400));
    assert_eq!((r.end_tick, r.outcome, r.forfeit), (400, -2, 0b10));
    Replay::decode(&r.encode()).unwrap().verify().unwrap();
}

/// Plays a game whose inputs may change on any tick, as a human's do, recording every tick.
fn record_ticks(config: Config, seed: u64) -> Replay {
    let n = config.players as usize;
    let labels = (0..n).map(|s| format!("human-{s}")).collect();
    let mut rec = Recorder::with_cadence(config, seed, 1, labels, Cadence::Tick);
    let mut world = World::new(config, seed);
    let mut policy = RandomPolicy::with_fire_odds(seed ^ 7, 40);
    let mut inputs = policy.inputs(n);
    while !world.is_over() {
        // a new input every few ticks, on odd and even ticks alike
        if world.tick() % 3 == 1 {
            inputs = policy.inputs(n);
        }
        rec.decision(&inputs);
        world.step(&inputs[..n]);
        for i in &mut inputs {
            i.fire = false;
        }
        rec.tick(&world);
    }
    rec.finish(&world, 0)
}

#[test]
fn per_tick_replays_round_trip_and_verify() {
    for (k, config) in [Config::duel(false), Config::free_for_all(false)]
        .into_iter()
        .enumerate()
    {
        let r = (0..200)
            .map(|i| record_ticks(config, round_seed(40 + k as u64, i)))
            .find(|r| r.end_tick > HASH_EVERY + 100)
            .expect("a long enough game");
        assert_eq!(r.cadence, Cadence::Tick);
        assert_eq!(r.decisions.len(), r.end_tick as usize);
        let bytes = r.encode();
        assert_eq!(
            u32::from_le_bytes(bytes[8..12].try_into().unwrap()),
            FORMAT_TICKS
        );
        let back = Replay::decode(&bytes).unwrap();
        assert_eq!(back, r);
        back.verify().unwrap();
        // the same rows read as decision-tick rows do not replay the game
        let mut wrong = back.clone();
        wrong.cadence = Cadence::Decision;
        assert!(wrong.verify().is_err());
    }
}

#[test]
fn playback_seeks_to_the_same_state_as_a_straight_run() {
    for r in [
        record(Config::free_for_all(false), round_seed(21, 3), None),
        record_ticks(Config::duel(true), round_seed(22, 1)),
    ] {
        // every tick's hash from one straight run
        let mut straight = Playback::new(r.clone()).unwrap();
        let mut hashes = vec![straight.world().state_hash()];
        while straight.step() {
            hashes.push(straight.world().state_hash());
        }
        assert_eq!(straight.end(), r.end_tick);
        assert_eq!(hashes.len() as u32, r.end_tick + 1);
        let mut p = Playback::new(r.clone()).unwrap();
        let end = p.end();
        let mut x = 12_345u32;
        for _ in 0..300 {
            x = x.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            let t = (x >> 8) % (end + 40); // past the end clamps
            p.seek(t);
            let t = t.min(end);
            assert_eq!(p.world().tick(), t);
            assert_eq!(p.world().state_hash(), hashes[t as usize], "seek to {t}");
        }
        p.seek(0);
        assert_eq!(p.world().state_hash(), hashes[0]);
        // stepping on from a seek continues the same game
        p.seek(end / 2);
        p.step();
        assert_eq!(p.world().state_hash(), hashes[(end / 2 + 1) as usize]);
    }
}
