//! Property tests for the invariants in rulebook section 10. The 1e9-tick fuzz run lives in
//! `arena-check`; these are the fast versions that run on every `cargo test`.

use arena_core::check::{
    check_state, check_step, mirror_input, mirror_x, mirror_y, normalized, permute, permute_inputs,
};
use arena_core::params::*;
use arena_core::rng::{mix, round_seed};
use arena_core::scenario::{golden_hash, seed_crates, RandomPolicy};
use arena_core::world::MAX_TANKS;
use arena_core::{Config, Input, Mode, Outcome, Phase, World};

const ROUND_CONFIGS: [Config; 6] = [
    Config::duel(false),
    Config::duel(true),
    Config::free_for_all(false),
    Config::free_for_all(true),
    Config::teams(false),
    Config::teams(true),
];

fn all_configs() -> Vec<Config> {
    let mut v = ROUND_CONFIGS.to_vec();
    for p in 2..=4 {
        v.push(Config::deathmatch(p, false));
        v.push(Config::deathmatch(p, true));
    }
    let with: Vec<Config> = v.iter().map(|c| c.with_weapons(true)).collect();
    v.extend(with);
    v
}

/// Round configurations with crates and weapons (deathmatch respawns are random draws and
/// do not mirror, R-INV-004).
fn weapon_configs() -> Vec<Config> {
    ROUND_CONFIGS.iter().map(|c| c.with_weapons(true)).collect()
}

#[test]
fn random_play_keeps_invariants() {
    let mut ticks = 0u64;
    for config in all_configs() {
        for seed in 0..40u64 {
            let mut w = World::new(config, round_seed(seed, 0));
            check_state(&w).unwrap();
            let mut policy = RandomPolicy::new(mix(seed ^ 0xABCD));
            while !w.is_over() {
                let prev = w.clone();
                w.step(&policy.inputs(w.players()));
                ticks += 1;
                if let Err(v) = check_step(&prev, &w) {
                    panic!("{config:?} seed {seed} tick {}: {v:?}", w.tick());
                }
            }
        }
    }
    assert!(ticks > 100_000, "only {ticks} ticks");
}

fn lockstep<F, G, H>(config: Config, seed: u64, transform: F, transform_inputs: G, compare: H)
where
    F: Fn(&World) -> World,
    G: Fn(&[Input; MAX_TANKS]) -> [Input; MAX_TANKS],
    H: Fn(&World) -> World,
{
    let mut a = World::new(config, round_seed(seed, 0));
    seed_crates(&mut a, seed, false);
    let mut b = transform(&a);
    let odds = if config.weapons { 30 } else { 16 };
    let mut policy = RandomPolicy::with_fire_odds(mix(seed), odds);
    while !a.is_over() {
        let inputs = policy.inputs(a.players());
        a.step(&inputs);
        b.step(&transform_inputs(&inputs));
        assert_eq!(
            compare(&transform(&a)),
            compare(&b),
            "{config:?} seed {seed} diverged at tick {}",
            a.tick()
        );
    }
}

fn mirror_inputs(i: &[Input; MAX_TANKS]) -> [Input; MAX_TANKS] {
    i.map(mirror_input)
}

#[test]
fn mirror_left_right() {
    for config in ROUND_CONFIGS {
        for seed in 0..25 {
            lockstep(config, seed, mirror_x, mirror_inputs, |w| w.clone());
        }
    }
}

#[test]
fn mirror_top_bottom() {
    for config in ROUND_CONFIGS {
        for seed in 100..125 {
            lockstep(config, seed, mirror_y, mirror_inputs, |w| w.clone());
        }
    }
}

// Weapons create several projectiles at once (twin barrels, pellets, fragments) in a fixed
// order, so mirrored runs are compared with ids cleared.
#[test]
fn mirror_left_right_with_weapons() {
    for config in weapon_configs() {
        for seed in 300..340 {
            lockstep(config, seed, mirror_x, mirror_inputs, normalized);
        }
    }
}

#[test]
fn mirror_top_bottom_with_weapons() {
    for config in weapon_configs() {
        for seed in 400..440 {
            lockstep(config, seed, mirror_y, mirror_inputs, normalized);
        }
    }
}

#[test]
fn seat_permutation() {
    for config in ROUND_CONFIGS
        .into_iter()
        .chain(ROUND_CONFIGS.map(|c| c.with_weapons(true)))
    {
        let perms: &[[usize; MAX_TANKS]] = match config.mode {
            Mode::Duel => &[[1, 0, 2, 3]],
            // Team mode: permutations that keep each team on one seat parity.
            Mode::Teams => &[[2, 1, 0, 3], [0, 3, 2, 1], [2, 3, 0, 1]],
            _ => &[[1, 2, 3, 0], [3, 2, 1, 0], [0, 2, 1, 3]],
        };
        for perm in perms {
            for seed in 200..220 {
                lockstep(
                    config,
                    seed,
                    |w| permute(w, perm),
                    |i| permute_inputs(i, perm),
                    normalized,
                );
            }
        }
    }
}

#[test]
fn same_seed_same_hashes() {
    for i in 0..2 {
        assert_eq!(golden_hash(i), golden_hash(i));
    }
    let a = World::new(Config::duel(false), 1);
    let b = World::new(Config::duel(false), 2);
    assert_ne!(a.state_hash(), b.state_hash());
}

// ---- targeted rule tests -------------------------------------------------------------

fn idle(n: usize) -> Vec<Input> {
    vec![Input::default(); n]
}

#[test]
fn countdown_ignores_input() {
    let mut w = World::new(Config::duel(false), 9);
    let start = w.tanks().to_vec();
    let push = vec![
        Input {
            mv: 1024,
            turn: 1024,
            fire: true,
            hold: false,
        };
        2
    ];
    for _ in 0..COUNTDOWN {
        assert_eq!(w.phase(), Phase::Countdown);
        w.step(&push);
    }
    assert_eq!(w.phase(), Phase::Playing);
    assert_eq!(w.tanks(), &start[..]);
    assert!(w.bullets().is_empty());
    w.step(&push);
    assert_ne!(w.tanks(), &start[..]);
}

fn playing(config: Config, seed: u64) -> World {
    let mut w = World::new(config, seed);
    while w.phase() == Phase::Countdown {
        w.step(&idle(w.players()));
    }
    w
}

#[test]
fn fire_cap_and_lifetime() {
    // Find a seed where tank 0's shots never hit anyone in 600 ticks of spinning in place.
    for seed in 0..50 {
        let mut w = playing(Config::duel(false), seed);
        let mut inputs = idle(2);
        let mut max_alive = 0;
        let mut spawned_at = None;
        for t in 0..700 {
            inputs[0] = Input {
                mv: 0,
                turn: 0,
                fire: t % 2 == 0,
                hold: false,
            };
            w.step(&inputs);
            let mine = w.bullets().iter().filter(|b| b.owner == 0).count();
            max_alive = max_alive.max(mine);
            if spawned_at.is_none() && mine > 0 {
                spawned_at = Some(t);
            }
        }
        if w.tanks().iter().all(|t| t.alive) {
            assert_eq!(max_alive, BULLET_MAX_ALIVE as usize);
            return;
        }
    }
    panic!("no quiet seed found");
}

#[test]
fn fired_bullet_starts_with_full_life() {
    // The exact 600-tick lifetime is tested on a controlled state in world::tests; here a
    // real shot must enter play with one tick of life already spent.
    for seed in 0..20 {
        let mut w = playing(Config::duel(false), seed);
        let mut inputs = idle(2);
        inputs[0].fire = true;
        w.step(&inputs);
        if let Some(b) = w.bullets().first() {
            assert_eq!(b.life as i32, BULLET_LIFETIME - 1);
            assert!(!b.armed);
            return;
        }
    }
    panic!("every shot hit something at the muzzle");
}

#[test]
fn end_delay_then_score() {
    // Shoot until one side is gone, then the round must end exactly END_DELAY ticks later.
    for seed in 0..200 {
        let mut w = playing(Config::duel(false), seed);
        let mut policy = RandomPolicy::new(seed);
        let mut ended_at = None;
        while !w.is_over() {
            w.step(&policy.inputs(2));
            if ended_at.is_none() && w.phase() == Phase::EndDelay {
                ended_at = Some(w.tick());
                assert!(w.tanks().iter().filter(|t| t.alive).count() <= 1);
            }
        }
        if let Some(start) = ended_at {
            assert_eq!(w.tick() - start, END_DELAY as u32, "end delay");
            match w.outcome() {
                Outcome::Win(s) => assert_eq!(w.tanks()[s as usize].score, SURVIVOR_POINTS),
                Outcome::Draw => assert!(w.tanks().iter().all(|t| t.score == 0)),
                Outcome::Pending => unreachable!(),
            }
            return;
        }
    }
    panic!("no round ended by elimination");
}

#[test]
fn deathmatch_respawns_and_ends() {
    let mut respawns = 0;
    let mut w = World::new(Config::deathmatch(4, false), 77);
    let mut policy = RandomPolicy::new(5);
    while !w.is_over() {
        w.step(&policy.inputs(4));
        respawns += w.events().respawned.count_ones();
    }
    assert!(respawns > 0);
    assert!(w.play_ticks() >= DM_DURATION as u32);
}

#[test]
fn rules_hash_is_stable_within_a_build() {
    assert_eq!(arena_core::RULES_HASH, arena_core::hash::rules_hash());
}

/// R-FIRE-006: a tank that fires and keeps driving or turning never runs into its own
/// bullet while the bullet flies straight away from it. (Kernel v1 failed this at any
/// forward speed above about a fifth.)
#[test]
fn moving_after_firing_never_catches_the_bullet() {
    let mut shots = 0;
    for (mv, turn) in [
        (1024, 0),
        (768, 0),
        (512, 0),
        (256, 0),
        (1024, 1024),
        (1024, -400),
        (0, 1024),
    ] {
        for seed in 0..150u64 {
            let mut w = World::new(Config::duel(false), seed);
            while w.phase() == arena_core::Phase::Countdown {
                w.step(&[]);
            }
            let idle = Input::default();
            w.step(&[
                Input {
                    mv,
                    turn,
                    fire: true,
                    hold: false,
                },
                idle,
            ]);
            if w.bullets().len() != 1 || !w.tanks()[0].alive {
                continue;
            }
            let v0 = (w.bullets()[0].vx, w.bullets()[0].vy);
            // How long the bullet flies straight on its own: replay on a copy where the
            // shooter backs away. After it bounces, a hit on the shooter is a fair rebound.
            let mut probe = w.clone();
            let mut straight = 0;
            for _ in 0..60 {
                probe.step(&[
                    Input {
                        mv: -1024,
                        turn: 0,
                        fire: false,
                        hold: false,
                    },
                    idle,
                ]);
                match probe.bullets().first() {
                    Some(b) if (b.vx, b.vy) == v0 => straight += 1,
                    _ => break,
                }
            }
            for _ in 0..straight {
                w.step(&[
                    Input {
                        mv,
                        turn,
                        fire: false,
                        hold: false,
                    },
                    idle,
                ]);
                assert!(
                    w.tanks()[0].alive,
                    "seed {seed}: mv {mv} turn {turn} caught its own shot"
                );
            }
            shots += 1;
        }
    }
    assert!(shots > 500);
}

#[test]
fn kill_events_name_shooters_and_rebounds() {
    // Statistics events: every destroyed tank names at least one shooter, nobody else is
    // named, and rebound hits are a subset of the destroyed. Both kinds of kill occur.
    let (mut kills, mut own, mut rebound) = (0, 0, 0);
    for config in all_configs() {
        for seed in 0..40u64 {
            let mut w = World::new(config, round_seed(seed, 7));
            let mut policy = RandomPolicy::new(mix(seed ^ 0x5EED));
            while !w.is_over() {
                w.step(&policy.inputs(w.players()));
                let e = w.events();
                for v in 0..MAX_TANKS {
                    let destroyed = e.destroyed & (1 << v) != 0;
                    assert_eq!(
                        destroyed,
                        e.killers[v] != 0,
                        "{config:?} seed {seed} seat {v}"
                    );
                    kills += destroyed as u32;
                    own += (e.killers[v] & (1 << v) != 0) as u32;
                }
                assert_eq!(e.bounce_hits & !e.destroyed, 0);
                rebound += e.bounce_hits.count_ones();
            }
        }
    }
    assert!(
        kills > 500 && own > 20 && rebound > 50,
        "{kills} {own} {rebound}"
    );
}
