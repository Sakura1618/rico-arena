//! Replays (plan: "种子 + 量化动作日志 + 周期状态哈希").
//!
//! A replay holds one game: the round seed and configuration, the effective input of every
//! seat at every decision tick ([`arena_ai::bot::decides_now`]), a state hash every
//! [`HASH_EVERY`] ticks, and the end. A skipped decision is recorded as the input that
//! held, so re-simulating needs no bots. [`Replay::verify`] re-simulates and compares.
//!
//! Binary layout (little-endian):
//!
//! ```text
//! magic "RICOREP1" | format u32 | kernel_version u32 | rules_hash u64 | api_version u32
//! mode u8 | players u8 | flags u8 (1 symmetric, 2 weapons) | forfeit u8 | seed u64
//! seats: count u8, then per seat len u8 + UTF-8 label
//! inputs: count u32, then runs: repeat u16 + players x (move i16, turn i16, buttons u8)
//!   buttons: 1 fire request, 2 trigger held (R-FIRE-001)
//! hashes: count u32, then (tick u32, hash u64)
//! end_tick u32 | outcome i32 | final_hash u64
//! ```
//!
//! Format 1 ([`Cadence::Decision`], the league's) holds one input row per decision tick;
//! the row holds until the next decision and its fire request counts on the decision tick
//! only. Format 2 ([`Cadence::Tick`]) holds one row per tick played: games with human
//! players, whose input is read every tick (R-TICK-001). [`Playback`] steps a replay of
//! either format and seeks to any tick through keyframes.

#![no_std]

extern crate alloc;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use arena_ai::bot::decides_now;
use arena_core::world::{Input, Mode, MAX_TANKS};
use arena_core::{Config, World, KERNEL_VERSION, RULES_HASH};

pub const MAGIC: &[u8; 8] = b"RICOREP1";
/// The format the league writes: one input row per decision tick.
pub const FORMAT: u32 = 1;
/// One input row per tick (games with human players).
pub const FORMAT_TICKS: u32 = 2;

/// When a replay's input rows apply.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cadence {
    /// One row per decision tick ([`decides_now`]), held until the next one (format 1).
    Decision,
    /// One row per tick (format 2).
    Tick,
}

impl Cadence {
    pub fn format(self) -> u32 {
        match self {
            Cadence::Decision => FORMAT,
            Cadence::Tick => FORMAT_TICKS,
        }
    }
}
/// Ticks between recorded state hashes.
pub const HASH_EVERY: u32 = 600;

/// Most decisions a replay may hold: a round is over within a few thousand ticks
/// (R-ROUND-009, deathmatch with overtime about 7,400), so this is room for an hour at one
/// decision per tick. Decoding refuses more before allocating: decisions are stored as runs
/// of up to 65,535 repeats, so a few bytes could otherwise ask for billions of them (M7
/// security review).
pub const MAX_DECISIONS: usize = 1 << 18;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Replay {
    pub kernel_version: u32,
    pub rules_hash: u64,
    pub api_version: u32,
    pub config: Config,
    pub seed: u64,
    /// One label per seat, such as `rust-basic@1`.
    pub seats: Vec<String>,
    /// When the rows of `decisions` apply.
    pub cadence: Cadence,
    /// Effective inputs at each decision tick (or each tick, see `cadence`); `fire` is the
    /// request for that tick only.
    pub decisions: Vec<[Input; MAX_TANKS]>,
    /// (tick, state hash) after every `HASH_EVERY`-th tick.
    pub hashes: Vec<(u32, u64)>,
    /// Tick at which the game ended: the round finished, or a bot faulted.
    pub end_tick: u32,
    /// `Outcome::code` at the end (-2 when a forfeit stopped the game early).
    pub outcome: i32,
    /// Seats that lost by fault (bit per seat).
    pub forfeit: u8,
    pub final_hash: u64,
}

/// Builds a replay while a game runs.
pub struct Recorder {
    replay: Replay,
}

impl Recorder {
    /// A recorder of decision-tick inputs (format 1): call [`Recorder::decision`] at each
    /// decision tick.
    pub fn new(config: Config, seed: u64, api_version: u32, seats: Vec<String>) -> Recorder {
        Recorder::with_cadence(config, seed, api_version, seats, Cadence::Decision)
    }

    /// A recorder with the given cadence; for [`Cadence::Tick`] call
    /// [`Recorder::decision`] with the inputs of every tick, before stepping it.
    pub fn with_cadence(
        config: Config,
        seed: u64,
        api_version: u32,
        seats: Vec<String>,
        cadence: Cadence,
    ) -> Recorder {
        Recorder {
            replay: Replay {
                kernel_version: KERNEL_VERSION,
                rules_hash: RULES_HASH,
                api_version,
                config,
                seed,
                seats,
                cadence,
                decisions: Vec::new(),
                hashes: Vec::new(),
                end_tick: 0,
                outcome: -2,
                forfeit: 0,
                final_hash: 0,
            },
        }
    }

    /// Records the inputs applied at a decision tick.
    pub fn decision(&mut self, inputs: &[Input; MAX_TANKS]) {
        self.replay.decisions.push(*inputs);
    }

    /// Call after every `World::step`.
    pub fn tick(&mut self, world: &World) {
        if world.tick().is_multiple_of(HASH_EVERY) {
            self.replay.hashes.push((world.tick(), world.state_hash()));
        }
    }

    pub fn finish(mut self, world: &World, forfeit: u8) -> Replay {
        self.replay.end_tick = world.tick();
        self.replay.outcome = if world.is_over() {
            world.outcome().code() as i32
        } else {
            -2
        };
        self.replay.forfeit = forfeit;
        self.replay.final_hash = world.state_hash();
        self.replay
    }
}

fn mode_code(m: Mode) -> u8 {
    m as u8
}

fn mode_of(code: u8) -> Option<Mode> {
    Some(match code {
        0 => Mode::Duel,
        1 => Mode::FreeForAll,
        2 => Mode::Teams,
        3 => Mode::Deathmatch,
        _ => return None,
    })
}

impl Replay {
    pub fn encode(&self) -> Vec<u8> {
        let n = self.config.players as usize;
        let mut b = Vec::with_capacity(64 + self.decisions.len() * (2 + 5 * n));
        b.extend_from_slice(MAGIC);
        b.extend_from_slice(&self.cadence.format().to_le_bytes());
        b.extend_from_slice(&self.kernel_version.to_le_bytes());
        b.extend_from_slice(&self.rules_hash.to_le_bytes());
        b.extend_from_slice(&self.api_version.to_le_bytes());
        b.push(mode_code(self.config.mode));
        b.push(self.config.players);
        b.push(self.config.symmetric as u8 | (self.config.weapons as u8) << 1);
        b.push(self.forfeit);
        b.extend_from_slice(&self.seed.to_le_bytes());
        b.push(self.seats.len() as u8);
        for s in &self.seats {
            let s = &s.as_bytes()[..s.len().min(255)];
            b.push(s.len() as u8);
            b.extend_from_slice(s);
        }
        b.extend_from_slice(&(self.decisions.len() as u32).to_le_bytes());
        let mut i = 0;
        while i < self.decisions.len() {
            let row = &self.decisions[i];
            let mut run = 1;
            while i + run < self.decisions.len() && run < u16::MAX as usize {
                if self.decisions[i + run][..n] != row[..n] {
                    break;
                }
                run += 1;
            }
            b.extend_from_slice(&(run as u16).to_le_bytes());
            for inp in &row[..n] {
                b.extend_from_slice(&inp.mv.to_le_bytes());
                b.extend_from_slice(&inp.turn.to_le_bytes());
                b.push(inp.fire as u8 | (inp.hold as u8) << 1);
            }
            i += run;
        }
        b.extend_from_slice(&(self.hashes.len() as u32).to_le_bytes());
        for (t, h) in &self.hashes {
            b.extend_from_slice(&t.to_le_bytes());
            b.extend_from_slice(&h.to_le_bytes());
        }
        b.extend_from_slice(&self.end_tick.to_le_bytes());
        b.extend_from_slice(&self.outcome.to_le_bytes());
        b.extend_from_slice(&self.final_hash.to_le_bytes());
        b
    }

    pub fn decode(b: &[u8]) -> Result<Replay, String> {
        let mut r = Reader { b, at: 0 };
        if r.take(8)? != MAGIC {
            return Err("not a replay".into());
        }
        let cadence = match r.u32()? {
            FORMAT => Cadence::Decision,
            FORMAT_TICKS => Cadence::Tick,
            f => {
                return Err(format!(
                    "replay format {f}, expected {FORMAT} or {FORMAT_TICKS}"
                ))
            }
        };
        let kernel_version = r.u32()?;
        let rules_hash = r.u64()?;
        let api_version = r.u32()?;
        let mode = mode_of(r.u8()?).ok_or("bad mode")?;
        let players = r.u8()?;
        let flags = r.u8()?;
        let forfeit = r.u8()?;
        let config = Config {
            mode,
            players,
            symmetric: flags & 1 != 0,
            weapons: flags & 2 != 0,
        };
        if !config.is_valid() {
            return Err(format!("invalid configuration {config:?}"));
        }
        let seed = r.u64()?;
        let mut seats = Vec::new();
        for _ in 0..r.u8()? {
            let len = r.u8()? as usize;
            seats.push(String::from_utf8_lossy(r.take(len)?).into_owned());
        }
        let count = r.u32()? as usize;
        if count > MAX_DECISIONS {
            return Err(format!(
                "{count} decisions, more than any round has ({MAX_DECISIONS} at most)"
            ));
        }
        let n = players as usize;
        let mut decisions = Vec::with_capacity(count.min(1 << 20));
        while decisions.len() < count {
            let run = r.u16()? as usize;
            if run == 0 || decisions.len() + run > count {
                return Err("bad decision run".into());
            }
            let mut row = [Input::default(); MAX_TANKS];
            for inp in row.iter_mut().take(n) {
                let mv = r.u16()? as i16;
                let turn = r.u16()? as i16;
                let buttons = r.u8()?;
                *inp = Input {
                    mv,
                    turn,
                    fire: buttons & 1 != 0,
                    hold: buttons & 2 != 0,
                };
                if !inp.is_valid() {
                    return Err("input out of range".into());
                }
            }
            for _ in 0..run {
                decisions.push(row);
            }
        }
        let mut hashes = Vec::new();
        for _ in 0..r.u32()? {
            hashes.push((r.u32()?, r.u64()?));
        }
        let end_tick = r.u32()?;
        let outcome = r.u32()? as i32;
        let final_hash = r.u64()?;
        if r.at != b.len() {
            return Err("trailing bytes".into());
        }
        Ok(Replay {
            kernel_version,
            rules_hash,
            api_version,
            config,
            seed,
            seats,
            cadence,
            decisions,
            hashes,
            end_tick,
            outcome,
            forfeit,
            final_hash,
        })
    }

    /// Checks that this kernel can replay the game.
    pub fn check_versions(&self) -> Result<(), String> {
        if self.kernel_version != KERNEL_VERSION || self.rules_hash != RULES_HASH {
            return Err(format!(
                "recorded with kernel {} rules {:016x}; this is kernel {KERNEL_VERSION} rules {RULES_HASH:016x}",
                self.kernel_version, self.rules_hash
            ));
        }
        Ok(())
    }

    /// Re-simulates the game from its seed and inputs and checks every recorded hash, the
    /// end tick, the outcome and the final hash. Needs the same kernel and rules.
    pub fn verify(&self) -> Result<(), String> {
        self.check_versions()?;
        let mut world = World::new(self.config, self.seed);
        let mut cursor = Cursor::default();
        let mut hashes = self.hashes.iter();
        while world.tick() < self.end_tick && !world.is_over() {
            cursor.step(self, &mut world)?;
            if world.tick().is_multiple_of(HASH_EVERY) {
                let want = hashes
                    .next()
                    .ok_or("fewer hashes recorded than ticks played")?;
                let got = (world.tick(), world.state_hash());
                if *want != got {
                    return Err(format!(
                        "tick {}: hash {:016x}, recorded tick {} hash {:016x}",
                        got.0, got.1, want.0, want.1
                    ));
                }
            }
        }
        if cursor.next != self.decisions.len() {
            return Err(format!(
                "{} inputs unused",
                self.decisions.len() - cursor.next
            ));
        }
        if hashes.next().is_some() {
            return Err("more hashes recorded than ticks played".into());
        }
        if world.tick() != self.end_tick {
            return Err(format!(
                "ended at tick {}, recorded {}",
                world.tick(),
                self.end_tick
            ));
        }
        let outcome = if world.is_over() {
            world.outcome().code() as i32
        } else {
            -2
        };
        if outcome != self.outcome || world.state_hash() != self.final_hash {
            return Err(format!(
                "end differs: outcome {outcome} hash {:016x}, recorded {} {:016x}",
                world.state_hash(),
                self.outcome,
                self.final_hash
            ));
        }
        Ok(())
    }
}

/// Where a re-simulation is in the replay's input rows.
#[derive(Clone, Copy, Debug, Default)]
struct Cursor {
    /// The next row to apply.
    next: usize,
    /// Inputs that hold between decision ticks (fire already cleared).
    held: [Input; MAX_TANKS],
    /// Inputs applied by the last step, fire requests included.
    last: [Input; MAX_TANKS],
}

impl Cursor {
    /// Applies the inputs due at `world`'s tick and steps it once.
    fn step(&mut self, replay: &Replay, world: &mut World) -> Result<(), String> {
        let due = match replay.cadence {
            Cadence::Decision => decides_now(world),
            Cadence::Tick => true,
        };
        if due {
            let row = replay
                .decisions
                .get(self.next)
                .ok_or_else(|| format!("inputs end at row {}, tick {}", self.next, world.tick()))?;
            self.held = *row;
            self.next += 1;
        }
        let n = replay.config.players as usize;
        world.step(&self.held[..n]);
        self.last = self.held;
        for i in &mut self.held {
            i.fire = false;
        }
        Ok(())
    }
}

/// Ticks between the keyframes a [`Playback`] keeps.
pub const KEY_EVERY: u32 = 120;

/// Steps through a replay and seeks to any tick: keeps the world every [`KEY_EVERY`]
/// ticks, so a seek re-simulates fewer than `KEY_EVERY` ticks.
pub struct Playback {
    replay: Replay,
    keys: Vec<(World, Cursor)>,
    world: World,
    cursor: Cursor,
    end: u32,
}

impl Playback {
    /// Plays the whole replay once to build the keyframes and find where it ends. The
    /// recorded hashes are not checked here ([`Replay::verify`] does that).
    pub fn new(replay: Replay) -> Result<Playback, String> {
        replay.check_versions()?;
        let start = World::new(replay.config, replay.seed);
        let mut world = start.clone();
        let mut cursor = Cursor::default();
        let mut keys = Vec::new();
        while world.tick() < replay.end_tick && !world.is_over() {
            if world.tick().is_multiple_of(KEY_EVERY) {
                keys.push((world.clone(), cursor));
            }
            cursor.step(&replay, &mut world)?;
        }
        let end = world.tick();
        Ok(Playback {
            replay,
            keys,
            world: start,
            cursor: Cursor::default(),
            end,
        })
    }

    pub fn replay(&self) -> &Replay {
        &self.replay
    }

    /// The world at the current tick.
    pub fn world(&self) -> &World {
        &self.world
    }

    /// The tick the game ends at.
    pub fn end(&self) -> u32 {
        self.end
    }

    /// Inputs applied by the step that led to the current tick (all idle at tick 0).
    pub fn last_inputs(&self) -> &[Input; MAX_TANKS] {
        &self.cursor.last
    }

    /// Advances one tick; false at the end.
    pub fn step(&mut self) -> bool {
        if self.world.tick() >= self.end {
            return false;
        }
        // Every row was checked while the keyframes were built.
        self.cursor.step(&self.replay, &mut self.world).is_ok()
    }

    /// Moves to the state after `tick` ticks (clamped to the end): from the current state
    /// when it is at most a keyframe interval behind, otherwise from the last keyframe at
    /// or before `tick`.
    pub fn seek(&mut self, tick: u32) {
        let tick = tick.min(self.end);
        let here = self.world.tick();
        if tick < here || tick - here >= KEY_EVERY {
            let k = (tick / KEY_EVERY) as usize;
            if let Some((w, c)) = self.keys.get(k.min(self.keys.len().saturating_sub(1))) {
                self.world = w.clone();
                self.cursor = *c;
            }
        }
        while self.world.tick() < tick && self.step() {}
    }
}

struct Reader<'a> {
    b: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let s = self
            .b
            .get(self.at..self.at + n)
            .ok_or_else(|| String::from("truncated replay"))?;
        self.at += n;
        Ok(s)
    }
    fn u8(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }
    fn u16(&mut self) -> Result<u16, String> {
        let s = self.take(2)?;
        Ok(u16::from_le_bytes([s[0], s[1]]))
    }
    fn u32(&mut self) -> Result<u32, String> {
        let s = self.take(4)?;
        Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
    }
    fn u64(&mut self) -> Result<u64, String> {
        let s = self.take(8)?;
        let mut a = [0u8; 8];
        a.copy_from_slice(s);
        Ok(u64::from_le_bytes(a))
    }
}
