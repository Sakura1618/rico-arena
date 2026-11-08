//! WebAssembly exports for the debug page and the cross-target hash check.
//!
//! One world per module instance. The page sets inputs, steps, then reads a snapshot of
//! `SNAP_LEN` i32 values from linear memory at the pointer `arena_snapshot` returns:
//!
//! ```text
//!   0 tick        1 phase       2 timer      3 play_ticks  4 overtime_ticks
//!   5 outcome (-2 pending, -1 draw, else winning side)    6 cols  7 rows
//!   8 players     9 bullets    10 destroyed 11 fired      12 respawned
//!  13 mode       14 symmetric  15 (unused)
//!  16..32  active cells per row     32..49  horizontal walls per line
//!  49..65  vertical walls per row
//!  65..97  tanks, 8 each: x, y, angle, alive, side, respawn, score, 0
//!  97..257 bullets, 8 each: id, x, y, vx, vy, life, owner, armed
//! ```
//! Fixed-size buffers and no pointers from JS: the page never writes into memory.

use arena_ai::bot::BasicBot;
use arena_ai::nav::NavCache;
use arena_ai::scenario::bot_seed;
use arena_core::scenario::{golden_hash, GOLDEN};
use arena_core::world::{MAX_BULLETS, MAX_TANKS};
use arena_core::{Config, Input, Mode, World, KERNEL_VERSION, RULES_HASH};
use std::cell::RefCell;

pub const SNAP_LEN: usize = 257;

thread_local! {
    static WORLD: RefCell<Option<World>> = const { RefCell::new(None) };
    static INPUTS: RefCell<[Input; MAX_TANKS]> = const { RefCell::new([Input { mv: 0, turn: 0, fire: false }; MAX_TANKS]) };
    static SNAP: RefCell<[i32; SNAP_LEN]> = const { RefCell::new([0; SNAP_LEN]) };
}

#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn arena_kernel_version() -> u32 {
    KERNEL_VERSION
}

#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn arena_rules_hash() -> u64 {
    RULES_HASH
}

/// Starts a round. mode: 0 duel, 1 free-for-all, 2 teams, 3 deathmatch. Returns 0 on
/// success, 1 if the configuration is invalid.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn arena_new(mode: u32, players: u32, symmetric: u32, seed: u64) -> u32 {
    let mode = match mode {
        0 => Mode::Duel,
        1 => Mode::FreeForAll,
        2 => Mode::Teams,
        _ => Mode::Deathmatch,
    };
    let config = Config {
        mode,
        players: players.min(255) as u8,
        symmetric: symmetric != 0,
    };
    if !config.is_valid() {
        return 1;
    }
    WORLD.with(|w| *w.borrow_mut() = Some(World::new(config, seed)));
    NAV.with(|n| n.borrow_mut().invalidate());
    BOTS.with(|b| *b.borrow_mut() = core::array::from_fn(|s| BasicBot::new(bot_seed(seed, s))));
    INPUTS.with(|i| *i.borrow_mut() = [Input::default(); MAX_TANKS]);
    0
}

/// Sets a seat's input; move and turn are already quantized to -1024 ..= 1024.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn arena_input(seat: u32, mv: i32, turn: i32, fire: u32) {
    if (seat as usize) < MAX_TANKS {
        INPUTS.with(|i| {
            i.borrow_mut()[seat as usize] = Input {
                mv: mv.clamp(-1024, 1024) as i16,
                turn: turn.clamp(-1024, 1024) as i16,
                fire: fire != 0,
            }
        });
    }
}

/// Advances one tick. Fire requests last one tick and are cleared afterwards.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn arena_step() {
    INPUTS.with(|i| {
        let mut inputs = i.borrow_mut();
        WORLD.with(|w| {
            if let Some(world) = w.borrow_mut().as_mut() {
                world.step(&inputs[..]);
            }
        });
        for inp in inputs.iter_mut() {
            inp.fire = false;
        }
    });
}

#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn arena_hash() -> u64 {
    WORLD.with(|w| w.borrow().as_ref().map_or(0, World::state_hash))
}

/// Fills the snapshot buffer and returns its address in linear memory.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn arena_snapshot() -> u32 {
    WORLD.with(|w| {
        SNAP.with(|s| {
            let mut s = s.borrow_mut();
            if let Some(world) = w.borrow().as_ref() {
                fill(world, &mut s);
            }
            s.as_ptr() as usize as u32
        })
    })
}

fn fill(w: &World, s: &mut [i32; SNAP_LEN]) {
    s.fill(0);
    let map = w.map();
    let e = w.events();
    let head = [
        w.tick() as i32,
        w.phase() as i32,
        w.timer() as i32,
        w.play_ticks() as i32,
        w.overtime_ticks() as i32,
        w.outcome().code() as i32,
        map.cols,
        map.rows,
        w.players() as i32,
        w.bullets().len() as i32,
        e.destroyed as i32,
        e.fired as i32,
        e.respawned as i32,
        w.config().mode as i32,
        w.config().symmetric as i32,
        0,
    ];
    s[..16].copy_from_slice(&head);
    for r in 0..16 {
        s[16 + r] = map.active[r] as i32;
        s[49 + r] = map.vwall[r] as i32;
    }
    for r in 0..17 {
        s[32 + r] = map.hwall[r] as i32;
    }
    for (i, t) in w.tanks().iter().enumerate() {
        let o = 65 + 8 * i;
        s[o..o + 7].copy_from_slice(&[
            t.x,
            t.y,
            t.angle as i32,
            t.alive as i32,
            t.side as i32,
            t.respawn as i32,
            t.score,
        ]);
    }
    for (k, b) in w.bullets().iter().enumerate().take(MAX_BULLETS) {
        let o = 97 + 8 * k;
        s[o..o + 8].copy_from_slice(&[
            b.id as i32,
            b.x,
            b.y,
            b.vx,
            b.vy,
            b.life as i32,
            b.owner as i32,
            b.armed as i32,
        ]);
    }
}

#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn arena_golden_count() -> u32 {
    GOLDEN.len() as u32
}

#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn arena_golden(index: u32) -> u64 {
    golden_hash(index as usize)
}

/// Kernel constants the page needs for drawing and timing, so it never duplicates them.
/// 0 half length, 1 half width, 2 barrel reach, 3 barrel half width, 4 bullet radius,
/// 5 wall thickness, 6 cell, 7 countdown, 8 end delay, 9 round timeout,
/// 10 deathmatch duration, 11 bullet lifetime, 12 input levels, 13 respawn delay.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn arena_param(id: u32) -> i32 {
    use arena_core::params::*;
    match id {
        0 => HALF_LENGTH,
        1 => HALF_WIDTH,
        2 => BARREL_REACH,
        3 => BARREL_HALF_WIDTH,
        4 => BULLET_RADIUS,
        5 => WALL_THICKNESS,
        6 => CELL,
        7 => COUNTDOWN,
        8 => END_DELAY,
        9 => ROUND_TIMEOUT,
        10 => DM_DURATION,
        11 => BULLET_LIFETIME,
        12 => INPUT_LEVELS,
        13 => DM_RESPAWN_DELAY,
        _ => 0,
    }
}

/// Seed of round `round` of a multi-round match (R-ROUND-009).
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn arena_round_seed(match_seed: u64, round: u32) -> u64 {
    arena_core::round_seed(match_seed, round)
}

#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn arena_bot_golden_count() -> u32 {
    arena_ai::scenario::BOT_GOLDEN.len() as u32
}

#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn arena_bot_golden(index: u32) -> u64 {
    arena_ai::scenario::bot_golden_hash(index as usize)
}

thread_local! {
    static NAV: RefCell<NavCache> = RefCell::new(NavCache::default());
    static BOTS: RefCell<[BasicBot; MAX_TANKS]> = RefCell::new(core::array::from_fn(|_| BasicBot::new(0)));
}

/// Lets the built-in bot decide for `seat` and sets that seat's input. Safe to call on
/// every tick: the bot decides only where the batch environment lets it
/// ([`arena_ai::bot::decides_now`]: decision ticks after the countdown), and otherwise the
/// seat's input holds. A fire request lasts one tick like any other.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn arena_bot(seat: u32) {
    let seat = seat as usize;
    WORLD.with(|w| {
        let w = w.borrow();
        let Some(world) = w.as_ref() else { return };
        if seat >= world.players() || !arena_ai::bot::decides_now(world) {
            return;
        }
        let input = NAV
            .with(|n| BOTS.with(|b| b.borrow_mut()[seat].decide(world, &mut n.borrow_mut(), seat)));
        INPUTS.with(|i| i.borrow_mut()[seat] = input);
    });
}
