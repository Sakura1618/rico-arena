//! WebAssembly exports for the web app (`web/app`), the debug page and the cross-target
//! hash check.
//!
//! One module instance holds a game being played (the "play" world) and a replay being
//! watched (the "replay" world). The page reads a snapshot of `SNAP_LEN` i32 values from
//! linear memory at the pointer `arena_snapshot` (or `arena_replay_snapshot`) returns:
//!
//! ```text
//!   0 tick        1 phase       2 timer      3 play_ticks  4 overtime_ticks
//!   5 outcome (-2 pending, -1 draw, else winning side)    6 cols  7 rows
//!   8 players     9 projectiles 10 destroyed 11 fired     12 respawned
//!  13 mode       14 flags (1 symmetric, 2 weapons)
//!  15 killers: 4 bits per destroyed seat v at 4v (bit k: seat k's projectile), bounce
//!     hits at bits 16..20
//!  16..32  active cells per row     32..49  horizontal walls per line
//!  49..65  vertical walls per row
//!  65..97  tanks, 8 each: x, y, angle, alive, side, respawn, score,
//!          stored weapons (4 bits per slot, first in use)
//!  97..113 tank weapons, 4 each: uses left (8 bits per slot), shield ticks,
//!          laser freeze | shotgun cooldown << 8, gatling ticks held | rounds << 16
//! 113 crates  114 mines  115 picked | absorbed << 8 | exploded << 16 | spawned << 24
//! 116 ticks to the next crate draw
//! 117..133 crates, 4 each: col, row, weapon, 0
//! 133..325 mines, 4 each: id, x, y, owner | state << 8 | visible << 16
//! 325..3397 projectiles, 8 each: id, x, y, vx, vy, life,
//!          owner | armed << 8 | kind << 16, heading
//! ```
//!
//! Bytes go in through `arena_in(len)` (the page writes `len` bytes at the returned
//! address, then calls the function that reads them) and come out through `arena_out()` /
//! `arena_out_len()`. Functions that can fail leave an error message there.

use arena_ai::bot::{decides_now, BasicBot};
use arena_ai::nav::NavCache;
use arena_ai::scenario::bot_seed;
use arena_core::scenario::{golden_hash, GOLDEN};
use arena_core::world::{Input, HOLD, MAX_BULLETS, MAX_CRATES, MAX_MINES, MAX_TANKS};
use arena_core::{Config, Mode, World, KERNEL_VERSION, RULES_HASH};
use arena_policy::{Policy, PolicyBot};
use arena_proto::world::{for_seat, start_message, state_message};
use arena_proto::{Action, Start, State, API_VERSION};
use arena_replay::{Cadence, Playback, Recorder, Replay};
use std::cell::RefCell;

pub const SNAP_LEN: usize = 325 + 8 * MAX_BULLETS;
const _: () = assert!(MAX_CRATES == 4 && MAX_MINES == 48 && HOLD == 3);

thread_local! {
    static WORLD: RefCell<Option<World>> = const { RefCell::new(None) };
    static SEED: RefCell<u64> = const { RefCell::new(0) };
    static INPUTS: RefCell<[Input; MAX_TANKS]> = const { RefCell::new([Input { mv: 0, turn: 0, fire: false, hold: false }; MAX_TANKS]) };
    static SNAP: RefCell<[i32; SNAP_LEN]> = const { RefCell::new([0; SNAP_LEN]) };
    static IN: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    static OUT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    static LABELS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    static REC: RefCell<Option<Recorder>> = const { RefCell::new(None) };
    static NAV: RefCell<NavCache> = RefCell::new(NavCache::default());
    static BOTS: RefCell<[BasicBot; MAX_TANKS]> = RefCell::new(core::array::from_fn(|_| BasicBot::new(0)));
    static POLICIES: RefCell<Vec<Policy>> = const { RefCell::new(Vec::new()) };
    static POLICY_BOTS: RefCell<[PolicyBot; MAX_TANKS]> = RefCell::new(Default::default());
    static PLAYBACK: RefCell<Option<Playback>> = const { RefCell::new(None) };
    static RSNAP: RefCell<[i32; SNAP_LEN]> = const { RefCell::new([0; SNAP_LEN]) };
    static RINPUTS: RefCell<[i32; 3 * MAX_TANKS]> = const { RefCell::new([0; 3 * MAX_TANKS]) };
}

fn ptr<T>(p: *const T) -> u32 {
    p as usize as u32
}

fn set_out(bytes: &[u8]) -> u32 {
    OUT.with(|o| {
        let mut o = o.borrow_mut();
        o.clear();
        o.extend_from_slice(bytes);
        o.len() as u32
    })
}

fn input_bytes() -> Vec<u8> {
    IN.with(|b| b.borrow().clone())
}

// ---- bytes in and out -----------------------------------------------------------------------

/// Makes room for `len` bytes of input and returns their address.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn arena_in(len: u32) -> u32 {
    IN.with(|b| {
        let mut b = b.borrow_mut();
        b.clear();
        b.resize(len as usize, 0);
        ptr(b.as_ptr())
    })
}

/// Address of the last output.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn arena_out() -> u32 {
    OUT.with(|o| ptr(o.borrow().as_ptr()))
}

#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn arena_out_len() -> u32 {
    OUT.with(|o| o.borrow().len() as u32)
}

// ---- versions and constants -----------------------------------------------------------------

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

#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn arena_api_version() -> u32 {
    API_VERSION
}

/// Kernel constants the page needs for drawing and timing, so it never duplicates them.
/// 0 half length, 1 half width, 2 barrel reach, 3 barrel half width, 4 bullet radius,
/// 5 wall thickness, 6 cell, 7 countdown, 8 end delay, 9 round timeout,
/// 10 deathmatch duration, 11 bullet lifetime, 12 input levels, 13 respawn delay,
/// 14 crate radius, 15 shield radius, 16 mine radius, 17 shield duration, 18 pellet radius,
/// 19 gatling radius, 20 laser radius, 21 missile radius, 22 fragment radius,
/// 23 twin offset, 24 mine visible ticks, 25 laser lifetime, 26 laser speed.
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
        14 => CRATE_RADIUS,
        15 => SHIELD_RADIUS,
        16 => MINE_RADIUS,
        17 => SHIELD_DURATION,
        18 => SHOTGUN_RADIUS,
        19 => GATLING_RADIUS,
        20 => LASER_RADIUS,
        21 => MISSILE_RADIUS,
        22 => MINE_FRAGMENT_RADIUS,
        23 => TWIN_OFFSET,
        24 => MINE_VISIBLE,
        25 => LASER_LIFETIME,
        26 => LASER_SPEED,
        _ => 0,
    }
}

/// Seed of round `round` of a multi-round match (R-ROUND-009).
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn arena_round_seed(match_seed: u64, round: u32) -> u64 {
    arena_core::round_seed(match_seed, round)
}

// ---- the game being played ------------------------------------------------------------------

/// Seat labels for the next round's replay, one per line (`p1`, `builtin@1`, ...), read
/// from the input bytes. Call before `arena_new`.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn arena_labels() {
    let text = String::from_utf8_lossy(&input_bytes()).into_owned();
    LABELS.with(|l| *l.borrow_mut() = text.lines().map(str::to_owned).collect());
}

fn mode_of(mode: u32) -> Mode {
    match mode {
        0 => Mode::Duel,
        1 => Mode::FreeForAll,
        2 => Mode::Teams,
        _ => Mode::Deathmatch,
    }
}

/// Starts a round. mode: 0 duel, 1 free-for-all, 2 teams, 3 deathmatch; flags: 1 symmetric
/// map, 2 crates and weapons. Returns 0 on success, 1 if the configuration is invalid.
/// Recording of the round's replay (every tick's inputs, format 2) starts here.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn arena_new(mode: u32, players: u32, flags: u32, seed: u64) -> u32 {
    let config = Config {
        mode: mode_of(mode),
        players: players.min(255) as u8,
        symmetric: flags & 1 != 0,
        weapons: flags & 2 != 0,
    };
    if !config.is_valid() {
        return 1;
    }
    WORLD.with(|w| *w.borrow_mut() = Some(World::new(config, seed)));
    SEED.with(|s| *s.borrow_mut() = seed);
    NAV.with(|n| n.borrow_mut().invalidate());
    BOTS.with(|b| *b.borrow_mut() = core::array::from_fn(|s| BasicBot::new(bot_seed(seed, s))));
    POLICY_BOTS.with(|b| *b.borrow_mut() = Default::default());
    INPUTS.with(|i| *i.borrow_mut() = [Input::default(); MAX_TANKS]);
    let labels: Vec<String> = LABELS.with(|l| {
        let l = l.borrow();
        (0..config.players as usize)
            .map(|s| {
                l.get(s)
                    .cloned()
                    .unwrap_or_else(|| format!("seat-{}", s + 1))
            })
            .collect()
    });
    REC.with(|r| {
        *r.borrow_mut() = Some(Recorder::with_cadence(
            config,
            seed,
            API_VERSION,
            labels,
            Cadence::Tick,
        ))
    });
    0
}

/// Sets a seat's input; move and turn are already quantized to -1024 ..= 1024. `fire` is
/// the press this tick, `hold` whether the key is down (R-FIRE-001).
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn arena_input(seat: u32, mv: i32, turn: i32, fire: u32, hold: u32) {
    if (seat as usize) < MAX_TANKS {
        INPUTS.with(|i| {
            i.borrow_mut()[seat as usize] = Input {
                mv: mv.clamp(-1024, 1024) as i16,
                turn: turn.clamp(-1024, 1024) as i16,
                fire: fire != 0,
                hold: hold != 0 || fire != 0,
            }
        });
    }
}

/// Advances one tick and records its inputs. Fire requests last one tick and are cleared
/// afterwards.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn arena_step() {
    INPUTS.with(|i| {
        let mut inputs = i.borrow_mut();
        WORLD.with(|w| {
            if let Some(world) = w.borrow_mut().as_mut() {
                if world.is_over() {
                    return;
                }
                REC.with(|r| {
                    if let Some(rec) = r.borrow_mut().as_mut() {
                        rec.decision(&inputs);
                    }
                });
                world.step(&inputs[..world.players()]);
                REC.with(|r| {
                    if let Some(rec) = r.borrow_mut().as_mut() {
                        rec.tick(world);
                    }
                });
            }
        });
        for inp in inputs.iter_mut() {
            inp.fire = false;
        }
    });
}

/// Test support: puts crates of rotating kinds next to the play world's tanks
/// (`arena_core::scenario::seed_crates`), so that end-to-end tests and the debug page reach
/// every weapon quickly. Crates placed this way are not in the round's inputs, so its
/// replay no longer verifies. Returns the crates now on the map.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn arena_debug_crates(salt: u32) -> u32 {
    WORLD.with(|w| match w.borrow_mut().as_mut() {
        Some(world) => {
            arena_core::scenario::seed_crates(world, salt as u64, true);
            world.crates().len() as u32
        }
        None => 0,
    })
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
            ptr(s.as_ptr())
        })
    })
}

/// Ends the round's recording and writes the replay bytes to the output. `forfeit` marks
/// seats that lost by fault (a server bot that crashed). Returns the length, or 0 when no
/// round is being recorded.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn arena_replay_bytes(forfeit: u32) -> u32 {
    let Some(rec) = REC.with(|r| r.borrow_mut().take()) else {
        return 0;
    };
    WORLD.with(|w| match w.borrow().as_ref() {
        Some(world) => set_out(&rec.finish(world, forfeit as u8).encode()),
        None => 0,
    })
}

fn fill(w: &World, s: &mut [i32; SNAP_LEN]) {
    s.fill(0);
    let map = w.map();
    let e = w.events();
    let mut killers = 0i32;
    for (v, k) in e.killers.iter().enumerate() {
        killers |= ((k & 0xf) as i32) << (4 * v);
    }
    killers |= ((e.bounce_hits & 0xf) as i32) << 16;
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
        w.config().symmetric as i32 | (w.config().weapons as i32) << 1,
        killers,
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
        let a = &t.arms;
        let held = a
            .held
            .iter()
            .enumerate()
            .fold(0, |m, (k, &h)| m | (h as i32) << (4 * k));
        let ammo = a
            .ammo
            .iter()
            .enumerate()
            .fold(0, |m, (k, &n)| m | (n as i32) << (8 * k));
        let o = 65 + 8 * i;
        s[o..o + 8].copy_from_slice(&[
            t.x,
            t.y,
            t.angle as i32,
            t.alive as i32,
            t.side as i32,
            t.respawn as i32,
            t.score,
            held,
        ]);
        let o = 97 + 4 * i;
        s[o..o + 4].copy_from_slice(&[
            ammo,
            a.shield as i32,
            a.freeze as i32 | (a.cooldown as i32) << 8,
            a.gun as i32 | (a.burst as i32) << 16,
        ]);
    }
    s[113] = w.crates().len() as i32;
    s[114] = w.mines().len() as i32;
    s[115] = e.picked as i32
        | (e.absorbed as i32) << 8
        | (e.exploded as i32) << 16
        | (e.spawned as i32) << 24;
    s[116] = w.crate_timer().min(i32::MAX as u32) as i32;
    for (k, c) in w.crates().iter().enumerate() {
        let o = 117 + 4 * k;
        s[o..o + 3].copy_from_slice(&[c.col as i32, c.row as i32, c.weapon as i32]);
    }
    for (k, m) in w.mines().iter().enumerate() {
        let o = 133 + 4 * k;
        s[o..o + 4].copy_from_slice(&[
            m.id as i32,
            m.x,
            m.y,
            m.owner as i32 | (m.state as i32) << 8 | (m.visible() as i32) << 16,
        ]);
    }
    for (k, b) in w.bullets().iter().enumerate().take(MAX_BULLETS) {
        let o = 325 + 8 * k;
        s[o..o + 8].copy_from_slice(&[
            b.id as i32,
            b.x,
            b.y,
            b.vx,
            b.vy,
            b.life as i32,
            b.owner as i32 | (b.armed as i32) << 8 | (b.kind as i32) << 16,
            b.heading as i32,
        ]);
    }
}

// ---- bots that run in the page ----------------------------------------------------------------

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
        if seat >= world.players() || !decides_now(world) {
            return;
        }
        let input = NAV
            .with(|n| BOTS.with(|b| b.borrow_mut()[seat].decide(world, &mut n.borrow_mut(), seat)));
        INPUTS.with(|i| i.borrow_mut()[seat] = input);
    });
}

/// Loads a `.policy` file from the input bytes. Returns its index, or -1 with the reason
/// in the output.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn arena_policy_load() -> i32 {
    match Policy::decode(&input_bytes()) {
        Ok(p) => POLICIES.with(|ps| {
            let mut ps = ps.borrow_mut();
            ps.push(p);
            ps.len() as i32 - 1
        }),
        Err(e) => {
            set_out(e.as_bytes());
            -1
        }
    }
}

/// Writes a loaded policy's description (JSON from the trainer) to the output.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn arena_policy_meta(index: u32) -> u32 {
    POLICIES.with(|ps| {
        ps.borrow()
            .get(index as usize)
            .map_or(0, |p| set_out(p.meta.as_bytes()))
    })
}

/// Lets loaded policy `index` decide for `seat`, with the built-in bot's cadence.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn arena_policy_bot(seat: u32, index: u32) {
    let seat = seat as usize;
    WORLD.with(|w| {
        let w = w.borrow();
        let Some(world) = w.as_ref() else { return };
        if seat >= world.players() || !decides_now(world) {
            return;
        }
        let input = POLICIES.with(|ps| {
            let ps = ps.borrow();
            let p = ps.get(index as usize)?;
            Some(POLICY_BOTS.with(|b| b.borrow_mut()[seat].decide(p, world, seat)))
        });
        if let Some(input) = input {
            INPUTS.with(|i| i.borrow_mut()[seat] = input);
        }
    });
}

/// True (1) on the ticks a bot decides.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn arena_decides_now() -> u32 {
    WORLD.with(|w| w.borrow().as_ref().is_some_and(decides_now) as u32)
}

// ---- bots that run on the local server (protocol v1 messages) ------------------------------

/// Writes the protocol `Start` message for `seat` to the output; returns its length.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn arena_msg_start(seat: u32, decide_us: u32, start_us: u32) -> u32 {
    let seed = SEED.with(|s| *s.borrow());
    WORLD.with(|w| {
        let w = w.borrow();
        let Some(world) = w.as_ref() else { return 0 };
        let seat = seat as usize;
        if seat >= world.players() {
            return 0;
        }
        let m = start_message(world, seat, bot_seed(seed, seat), decide_us, start_us);
        let mut b = vec![0u8; Start::SIZE];
        m.write(&mut b);
        set_out(&b)
    })
}

/// Writes the protocol `State` message of the current tick, as the bot in `seat` sees it,
/// to the output; `skipped` reports that its previous decision was skipped.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn arena_msg_state(seat: u32, skipped: u32) -> u32 {
    WORLD.with(|w| {
        let w = w.borrow();
        let Some(world) = w.as_ref() else { return 0 };
        let mut b = vec![0u8; State::SIZE];
        for_seat(state_message(world, skipped != 0), seat as usize).write(&mut b);
        set_out(&b)
    })
}

/// Sets `seat`'s input from a protocol `Action` in the input bytes. 0: done, 1: not an
/// action, 2: out of range (the seat loses by fault, as in the league).
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn arena_action(seat: u32) -> u32 {
    let Some(a) = Action::read(&input_bytes()) else {
        return 1;
    };
    let input = Input {
        mv: a.r#move,
        turn: a.turn,
        fire: a.fire != 0,
        hold: a.fire != 0,
    };
    if !input.is_valid() {
        return 2;
    }
    if (seat as usize) < MAX_TANKS {
        INPUTS.with(|i| i.borrow_mut()[seat as usize] = input);
    }
    0
}

// ---- replays ---------------------------------------------------------------------------------

/// Loads a replay from the input bytes. 0 on success; 1 with the reason in the output.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn arena_replay_load() -> u32 {
    match Replay::decode(&input_bytes()).and_then(Playback::new) {
        Ok(p) => {
            PLAYBACK.with(|pb| *pb.borrow_mut() = Some(p));
            0
        }
        Err(e) => {
            set_out(e.as_bytes());
            1
        }
    }
}

fn json_str(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Writes the loaded replay's header as JSON to the output.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn arena_replay_meta() -> u32 {
    PLAYBACK.with(|pb| {
        let pb = pb.borrow();
        let Some(p) = pb.as_ref() else { return 0 };
        let r = p.replay();
        let seats: Vec<String> = r.seats.iter().map(|s| json_str(s)).collect();
        let text = format!(
            "{{\"format\":{},\"kernel\":{},\"rules\":\"{:016x}\",\"api\":{},\"mode\":{},\"players\":{},\"symmetric\":{},\"weapons\":{},\"seed\":\"{}\",\"seats\":[{}],\"end\":{},\"recordedEnd\":{},\"outcome\":{},\"forfeit\":{}}}",
            r.cadence.format(),
            r.kernel_version,
            r.rules_hash,
            r.api_version,
            r.config.mode as u8,
            r.config.players,
            r.config.symmetric,
            r.config.weapons,
            r.seed,
            seats.join(","),
            p.end(),
            r.end_tick,
            r.outcome,
            r.forfeit
        );
        set_out(text.as_bytes())
    })
}

/// Re-simulates the loaded replay and checks its hashes: 0 if it matches; 1 with the
/// reason in the output.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn arena_replay_verify() -> u32 {
    PLAYBACK.with(|pb| {
        let pb = pb.borrow();
        let Some(p) = pb.as_ref() else { return 1 };
        match p.replay().verify() {
            Ok(()) => 0,
            Err(e) => {
                set_out(e.as_bytes());
                1
            }
        }
    })
}

/// Moves the replay to the state after `tick` ticks.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn arena_replay_seek(tick: u32) {
    PLAYBACK.with(|pb| {
        if let Some(p) = pb.borrow_mut().as_mut() {
            p.seek(tick);
        }
    });
}

/// Advances the replay one tick; 0 at the end.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn arena_replay_step() -> u32 {
    PLAYBACK.with(|pb| pb.borrow_mut().as_mut().is_some_and(Playback::step) as u32)
}

/// Fills the replay snapshot (same layout as `arena_snapshot`) and returns its address.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn arena_replay_snapshot() -> u32 {
    PLAYBACK.with(|pb| {
        RSNAP.with(|s| {
            let mut s = s.borrow_mut();
            if let Some(p) = pb.borrow().as_ref() {
                fill(p.world(), &mut s);
            }
            ptr(s.as_ptr())
        })
    })
}

/// The inputs of the step that led to the replay's current tick: move, turn, fire per
/// seat (12 i32). Returns their address.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn arena_replay_inputs() -> u32 {
    PLAYBACK.with(|pb| {
        RINPUTS.with(|s| {
            let mut s = s.borrow_mut();
            if let Some(p) = pb.borrow().as_ref() {
                for (k, i) in p.last_inputs().iter().enumerate() {
                    s[3 * k] = i.mv as i32;
                    s[3 * k + 1] = i.turn as i32;
                    s[3 * k + 2] = i.fire as i32;
                }
            }
            ptr(s.as_ptr())
        })
    })
}

/// Plays the whole replay once and writes, as i32 values, one record per tick: tick,
/// fired, destroyed, respawned, killers (packed as in the snapshot), bullet count, then
/// (id, x, y) per bullet. The timeline's markers and the bullet paths come from it. The
/// replay is left where it was.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn arena_replay_scan() -> u32 {
    PLAYBACK.with(|pb| {
        let mut pb = pb.borrow_mut();
        let Some(p) = pb.as_mut() else { return 0 };
        let here = p.world().tick();
        p.seek(0);
        let mut v: Vec<i32> = Vec::with_capacity(p.end() as usize * 16);
        while p.step() {
            let w = p.world();
            let e = w.events();
            let mut killers = 0i32;
            for (s, k) in e.killers.iter().enumerate() {
                killers |= ((k & 0xf) as i32) << (4 * s);
            }
            killers |= ((e.bounce_hits & 0xf) as i32) << 16;
            v.extend_from_slice(&[
                w.tick() as i32,
                e.fired as i32,
                e.destroyed as i32,
                e.respawned as i32,
                killers,
                w.bullets().len() as i32,
            ]);
            for b in w.bullets() {
                v.extend_from_slice(&[b.id as i32, b.x, b.y]);
            }
        }
        p.seek(here);
        let bytes: Vec<u8> = v.iter().flat_map(|x| x.to_le_bytes()).collect();
        set_out(&bytes)
    })
}

// ---- debug overlay ---------------------------------------------------------------------------

fn with_world<R>(src: u32, f: impl FnOnce(&World) -> R) -> Option<R> {
    if src == 0 {
        WORLD.with(|w| w.borrow().as_ref().map(f))
    } else {
        PLAYBACK.with(|pb| pb.borrow().as_ref().map(|p| f(p.world())))
    }
}

/// Whether tank `a` has a clear straight line to tank `b` (bullet-sized), in the play
/// world (`src` 0) or the replay (1).
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn arena_los(src: u32, a: u32, b: u32) -> u32 {
    with_world(src, |w| {
        let t = w.tanks();
        let (Some(ta), Some(tb)) = (t.get(a as usize), t.get(b as usize)) else {
            return 0;
        };
        arena_ai::los::clear(
            w.map(),
            ta.x,
            ta.y,
            tb.x,
            tb.y,
            arena_core::params::BULLET_RADIUS,
        ) as u32
    })
    .unwrap_or(0)
}

/// Where a shot from `seat`'s barrel would go if fired now, everything else held still:
/// writes the path's corners (muzzle, each bounce, end) as i32 (x, y) pairs to the output
/// and returns the number of pairs; 0 when the tank cannot fire now.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn arena_aim(src: u32, seat: u32, max_ticks: u32) -> u32 {
    let path = with_world(src, |w| aim_path(w, seat as usize, max_ticks)).unwrap_or_default();
    let bytes: Vec<u8> = path
        .iter()
        .flat_map(|(x, y)| x.to_le_bytes().into_iter().chain(y.to_le_bytes()))
        .collect();
    set_out(&bytes);
    path.len() as u32
}

fn aim_path(w: &World, seat: usize, max_ticks: u32) -> Vec<(i32, i32)> {
    if seat >= w.players() || !w.tanks()[seat].alive || w.is_over() {
        return Vec::new();
    }
    let mut sim = w.clone();
    let before: Vec<u32> = sim.bullets().iter().map(|b| b.id).collect();
    let mut inputs = [Input::default(); MAX_TANKS];
    inputs[seat].fire = true;
    sim.step(&inputs[..sim.players()]);
    let Some(shot) = sim
        .bullets()
        .iter()
        .find(|b| b.owner as usize == seat && !before.contains(&b.id))
        .copied()
    else {
        return Vec::new();
    };
    let mut path = vec![(shot.x, shot.y)];
    let (mut vx, mut vy, mut last) = (shot.vx, shot.vy, (shot.x, shot.y));
    let idle = [Input::default(); MAX_TANKS];
    for _ in 0..max_ticks {
        sim.step(&idle[..sim.players()]);
        let Some(b) = sim.bullets().iter().find(|b| b.id == shot.id) else {
            break;
        };
        if b.vx.signum() != vx.signum() || b.vy.signum() != vy.signum() {
            path.push(last);
            vx = b.vx;
            vy = b.vy;
        }
        last = (b.x, b.y);
    }
    path.push(last);
    path
}

// ---- cross-target hash checks -----------------------------------------------------------------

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
