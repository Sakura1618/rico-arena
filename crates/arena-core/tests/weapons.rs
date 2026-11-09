//! Regression scenarios for crates and weapons batch one (rulebook chapters 6 and 7). Each
//! test sets up a small arena, gives a tank a weapon through a crate and checks the numbers
//! the rulebook states.

use arena_core::check::check_step;
use arena_core::params::*;
use arena_core::rng::{mix, round_seed};
use arena_core::scenario::{seed_crates, RandomPolicy};
use arena_core::world::{mine, shot, weapon, Crate};
use arena_core::{Config, Input, Map, Phase, World};

/// An open arena of `cols` × `rows` cells, walled all round, with weapons on, crate draws
/// off and two tanks: seat 0 at cell (0, 0) facing +x, seat 1 in the far corner.
fn arena(cols: i32, rows: i32) -> World {
    let mut w = World::new(Config::duel(false).with_weapons(true), 7);
    let mut m = Map::empty(cols, rows);
    for r in 0..rows {
        m.active[r as usize] = (1 << cols) - 1;
        m.vwall[r as usize] = 1 | 1 << cols;
    }
    m.hwall[0] = (1 << cols) - 1;
    m.hwall[rows as usize] = (1 << cols) - 1;
    w = w.with_map_for_tests(m);
    while w.phase() == Phase::Countdown {
        w.step(&[]);
    }
    w.set_crates(&[], false);
    w.place_tank_for_tests(0, cell(0), cell(0), 0);
    w.place_tank_for_tests(1, cell(cols - 1), cell(rows - 1), 32_768);
    w
}

fn cell(c: i32) -> i32 {
    c * CELL + CELL / 2
}

/// Seat 0 drives onto a crate of `weapon` placed one cell east, then turns to `angle`.
fn give(w: &mut World, weapon: u8) {
    w.set_crates(
        &[Crate {
            col: 1,
            row: 0,
            weapon,
        }],
        false,
    );
    let go = Input {
        mv: 1024,
        ..Input::default()
    };
    for _ in 0..80 {
        w.step(&[go, Input::default()]);
        if w.crates().is_empty() {
            break;
        }
    }
    assert!(w.crates().is_empty(), "crate not picked up");
}

fn fire() -> [Input; 2] {
    [
        Input {
            fire: true,
            hold: true,
            ..Input::default()
        },
        Input::default(),
    ]
}

fn idle() -> [Input; 2] {
    [Input::default(); 2]
}

fn stepped(w: &mut World, inputs: &[Input; 2]) {
    let prev = w.clone();
    w.step(inputs);
    check_step(&prev, w).unwrap();
}

#[test]
fn crate_pickup_fills_the_store_in_order() {
    let mut w = arena(6, 1);
    give(&mut w, weapon::MINE);
    give(&mut w, weapon::TWIN);
    let a = w.tanks()[0].arms;
    assert_eq!(a.held, [weapon::MINE, weapon::TWIN, 0]);
    assert_eq!(a.ammo[0] as i32, MINE_COUNT);
    assert_eq!(a.ammo[1] as i32, TWIN_BULLETS / 2);
}

#[test]
fn a_full_store_leaves_the_crate() {
    let mut w = arena(6, 1);
    for k in [weapon::MINE, weapon::TWIN, weapon::LASER] {
        give(&mut w, k);
    }
    w.place_tank_for_tests(0, cell(0), cell(0), 0);
    w.set_crates(
        &[Crate {
            col: 1,
            row: 0,
            weapon: weapon::MISSILE,
        }],
        false,
    );
    for _ in 0..80 {
        stepped(
            &mut w,
            &[
                Input {
                    mv: 1024,
                    ..Input::default()
                },
                Input::default(),
            ],
        );
    }
    assert_eq!(
        w.crates().len(),
        1,
        "a full tank must not pick up (R-CRATE-005)"
    );
}

#[test]
fn twin_fires_both_barrels_five_times() {
    let mut w = arena(8, 1);
    give(&mut w, weapon::TWIN);
    let mut shots = 0;
    for t in 0..10 {
        let inputs = if t % 2 == 0 { fire() } else { idle() };
        stepped(&mut w, &inputs);
        if w.events().fired & 1 != 0 {
            shots += 1;
        }
    }
    let twins: Vec<_> = w
        .bullets()
        .iter()
        .filter(|b| b.kind == shot::TWIN)
        .collect();
    assert_eq!(shots, 5);
    assert_eq!(twins.len() as i32, TWIN_BULLETS);
    assert_eq!(w.tanks()[0].arms.held[0], weapon::NONE);
    // Pairs straddle the axis by the barrel offset.
    let t = w.tanks()[0];
    for b in &twins {
        assert!(
            ((b.y - t.y).abs() - TWIN_OFFSET).abs() <= 1,
            "offset {}",
            b.y - t.y
        );
        assert!(b.life as i32 + 1 >= TWIN_LIFETIME - 10);
    }
}

#[test]
fn shotgun_spreads_twenty_pellets_and_waits() {
    let mut w = arena(8, 2);
    give(&mut w, weapon::SHOTGUN);
    stepped(&mut w, &fire());
    let pellets: Vec<_> = w
        .bullets()
        .iter()
        .filter(|b| b.kind == shot::PELLET)
        .collect();
    assert_eq!(pellets.len() as i32, SHOTGUN_PELLETS);
    // Symmetric fan: vy values pair up with opposite signs.
    let mut vys: Vec<i32> = pellets.iter().map(|b| b.vy).collect();
    vys.sort();
    for k in 0..vys.len() / 2 {
        assert_eq!(vys[k], -vys[vys.len() - 1 - k]);
    }
    // Requests inside the cooldown are void.
    for _ in 0..SHOTGUN_COOLDOWN - 1 {
        stepped(&mut w, &fire());
        assert_eq!(w.events().fired & 1, 0);
    }
    stepped(&mut w, &fire());
    assert_eq!(w.events().fired & 1, 1, "the shot after the cooldown");
}

#[test]
fn gatling_spins_up_then_fires_twenty_rounds() {
    let mut w = arena(10, 3);
    give(&mut w, weapon::GATLING);
    let hold = [
        Input {
            hold: true,
            ..Input::default()
        },
        Input::default(),
    ];
    let mut times = Vec::new();
    for t in 1..=200 {
        stepped(&mut w, &hold);
        if w.events().fired & 1 != 0 {
            times.push(t);
        }
    }
    assert_eq!(times.len() as i32, GATLING_ROUNDS);
    assert_eq!(times[0], 1 + GATLING_SPINUP);
    let gaps: Vec<i32> = times.windows(2).map(|p| p[1] - p[0]).collect();
    for (k, g) in gaps.iter().enumerate() {
        assert_eq!(*g, GATLING_INTERVAL[k % 2]);
    }
    // Releasing the trigger resets the spin-up.
    let mut w = arena(10, 3);
    give(&mut w, weapon::GATLING);
    for _ in 0..GATLING_SPINUP {
        stepped(&mut w, &hold);
    }
    stepped(&mut w, &idle());
    for t in 1..=GATLING_SPINUP {
        stepped(&mut w, &hold);
        assert_eq!(w.events().fired & 1, 0, "fired {t} ticks after re-pressing");
    }
}

#[test]
fn laser_is_fast_and_freezes_the_shooter() {
    let mut w = arena(12, 1);
    give(&mut w, weapon::LASER);
    let x0 = w.tanks()[0].x;
    stepped(&mut w, &fire());
    let l = *w.bullets().iter().find(|b| b.kind == shot::LASER).unwrap();
    assert_eq!(l.vx, LASER_SPEED);
    let go = [
        Input {
            mv: 1024,
            ..Input::default()
        },
        Input::default(),
    ];
    for _ in 0..LASER_FREEZE {
        stepped(&mut w, &go);
        assert_eq!(w.tanks()[0].x, x0, "frozen tanks do not move");
    }
    stepped(&mut w, &go);
    assert!(w.tanks()[0].x > x0);
}

#[test]
fn missile_flies_straight_then_turns_toward_the_nearest_tank() {
    // Seat 1 sits a row below, so the missile has to turn after its straight phase.
    let mut w = arena(12, 3);
    w.place_tank_for_tests(1, cell(8), cell(2), 16_384);
    give(&mut w, weapon::MISSILE);
    stepped(&mut w, &fire());
    let id = w
        .bullets()
        .iter()
        .find(|b| b.kind == shot::MISSILE)
        .unwrap()
        .id;
    let mut first_turn = None;
    for t in 1..400 {
        stepped(&mut w, &idle());
        let Some(m) = w.bullets().iter().find(|b| b.id == id) else {
            break;
        };
        if m.vy != 0 && first_turn.is_none() {
            first_turn = Some(t);
        }
    }
    let t = first_turn.expect("the missile never turned");
    assert!(t >= MISSILE_STRAIGHT - 1, "turned after {t} ticks");
    assert!(!w.tanks()[1].alive, "the missile should find seat 1");
}

#[test]
fn mine_arms_triggers_and_explodes() {
    let mut w = arena(8, 1);
    give(&mut w, weapon::MINE);
    w.place_tank_for_tests(0, cell(3), cell(0), 0);
    stepped(&mut w, &fire());
    // Dropped clear of the tank's rear, so it arms in the same tick (R-WPN-009).
    let m = w.mines()[0];
    assert_eq!(m.state, mine::ARMED);
    assert!(
        ((m.x - cell(3)) + MINE_DROP).abs() <= 1,
        "dropped behind the tank"
    );
    for _ in 0..MINE_VISIBLE {
        stepped(&mut w, &idle());
    }
    assert!(!w.mines()[0].visible(), "hidden after {MINE_VISIBLE} ticks");
    // Back over it, then drive off: it explodes into fragments when the tank leaves.
    let back = [
        Input {
            mv: -1024,
            ..Input::default()
        },
        Input::default(),
    ];
    let go = [
        Input {
            mv: 1024,
            ..Input::default()
        },
        Input::default(),
    ];
    for _ in 0..20 {
        stepped(&mut w, &back);
    }
    assert_eq!(w.mines()[0].state, mine::TRIGGERED);
    assert!(w.mines()[0].visible());
    let mut exploded = false;
    for _ in 0..60 {
        stepped(&mut w, &go);
        if w.events().exploded == 1 {
            exploded = true;
            break;
        }
    }
    assert!(exploded);
    let frags = w
        .bullets()
        .iter()
        .filter(|b| b.kind == shot::FRAGMENT)
        .count();
    assert_eq!(frags as i32, MINE_FRAGMENTS);
}

#[test]
fn shield_absorbs_shots_from_outside_and_expires() {
    let mut w = arena(8, 1);
    give(&mut w, weapon::SHIELD);
    assert_eq!(w.tanks()[0].arms.shield as i32, SHIELD_DURATION - 1);
    // Seat 1 faces seat 0 down the corridor and fires.
    w.place_tank_for_tests(1, cell(5), cell(0), 32_768);
    let shot = [
        Input::default(),
        Input {
            fire: true,
            ..Input::default()
        },
    ];
    stepped(&mut w, &shot);
    let mut absorbed = false;
    for _ in 0..200 {
        stepped(&mut w, &idle());
        absorbed |= w.events().absorbed & 1 != 0;
        if absorbed {
            break;
        }
    }
    assert!(absorbed && w.tanks()[0].alive);
    for _ in 0..SHIELD_DURATION {
        stepped(&mut w, &idle());
    }
    assert_eq!(w.tanks()[0].arms.shield, 0);
}

#[test]
fn a_shot_fired_inside_a_shield_comes_back_and_kills() {
    // R-WPN-010: the shield the shot was fired inside never absorbs it, even after it has
    // left the circle and bounced back from a wall 1.5 cells away.
    let mut w = arena(8, 1);
    give(&mut w, weapon::SHIELD);
    w.place_tank_for_tests(0, cell(1), cell(0), 32_768);
    stepped(&mut w, &fire());
    assert_eq!(w.bullets().len(), 1);
    assert_eq!(w.bullets()[0].exempt, 1);
    let mut killed = false;
    for _ in 0..200 {
        let shielded = w.tanks()[0].arms.shield > 0;
        stepped(&mut w, &idle());
        assert_eq!(w.events().absorbed, 0);
        if w.events().destroyed & 1 != 0 {
            assert!(shielded, "the shield was still up");
            assert_eq!(w.events().killers[0], 1, "own shot");
            killed = true;
            break;
        }
    }
    assert!(killed);
}

#[test]
fn a_point_blank_shot_is_absorbed_on_the_way_out() {
    // Seat 1 stands half a cell from the shielded seat 0: its centre is outside the shield
    // but its muzzle is inside, so the shot enters the shield during the launch sweep.
    let mut w = arena(8, 1);
    give(&mut w, weapon::SHIELD);
    w.place_tank_for_tests(0, cell(3), cell(0), 49_152);
    w.place_tank_for_tests(1, cell(3) + CELL / 2, cell(0), 32_768);
    let shot = [
        Input::default(),
        Input {
            fire: true,
            ..Input::default()
        },
    ];
    stepped(&mut w, &shot);
    assert_eq!(w.events().fired, 2);
    assert_eq!(w.events().absorbed, 1);
    assert!(w.bullets().is_empty());
    for _ in 0..30 {
        stepped(&mut w, &idle());
    }
    assert!(w.tanks()[0].alive && w.tanks()[1].alive);
}

#[test]
fn crates_appear_on_schedule_up_to_the_cap() {
    let mut w = World::new(Config::duel(false).with_weapons(true), round_seed(11, 0));
    while w.phase() == Phase::Countdown {
        w.step(&[]);
    }
    let first = w.crate_timer() as i32;
    assert!((CRATE_INTERVAL[0]..=CRATE_INTERVAL[1]).contains(&first));
    let mut seen = Vec::new();
    for t in 1..=3000 {
        w.step(&[]);
        if w.events().spawned > 0 {
            seen.push(t);
        }
    }
    assert_eq!(
        seen.len() as i32,
        CRATE_MAX_ALIVE,
        "stops at the cap: {seen:?}"
    );
    assert_eq!(seen[0], first);
    for g in seen.windows(2).map(|p| p[1] - p[0]) {
        assert!((CRATE_INTERVAL[0]..=CRATE_INTERVAL[1]).contains(&g));
    }
}

#[test]
fn symmetric_maps_get_crates_in_mirrored_pairs() {
    let mut w = World::new(Config::duel(true).with_weapons(true), round_seed(12, 0));
    for _ in 0..4000 {
        w.step(&[]);
        if w.is_over() {
            break;
        }
    }
    let map = *w.map();
    let crates = w.crates();
    assert!(!crates.is_empty());
    for c in crates {
        let m = (map.cols - 1 - c.col as i32, map.rows - 1 - c.row as i32);
        assert!(
            crates
                .iter()
                .any(|d| (d.col as i32, d.row as i32) == m && d.weapon == c.weapon),
            "crate at {:?} has no mirror twin",
            (c.col, c.row)
        );
    }
}

/// Random play with weapons uses every weapon, and the invariants hold throughout.
#[test]
fn random_play_uses_every_weapon() {
    let mut kinds = [0u32; 7];
    let mut picked = 0;
    let (mut absorbed, mut exploded) = (0, 0);
    for seed in 0..60u64 {
        let config = if seed % 2 == 0 {
            Config::duel(false)
        } else {
            Config::free_for_all(false)
        }
        .with_weapons(true);
        let mut w = World::new(config, round_seed(seed, 0));
        seed_crates(&mut w, seed, true);
        let mut policy = RandomPolicy::with_fire_odds(mix(seed ^ 0x5EED), 30);
        let mut seen = std::collections::HashSet::new();
        while !w.is_over() {
            let prev = w.clone();
            w.step(&policy.inputs(w.players()));
            check_step(&prev, &w).unwrap();
            picked += w.events().picked.count_ones();
            absorbed += w.events().absorbed.count_ones();
            exploded += w.events().exploded as u32;
            for b in w.bullets() {
                if seen.insert(b.id) {
                    kinds[b.kind as usize] += 1;
                }
            }
        }
    }
    println!("picked {picked}, absorbed {absorbed}, exploded {exploded}, shots by kind {kinds:?}");
    assert!(kinds.iter().all(|&k| k > 0), "kinds fired: {kinds:?}");
    assert!(picked > 0 && exploded > 0 && absorbed > 0);
}
