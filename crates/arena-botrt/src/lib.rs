//! Bot runtimes for the league: every bot, whatever its language, is driven through
//! [`Bot`]. A game calls [`Bot::start`] once with the [`Start`] message, then
//! [`Bot::decide`] on every decision tick ([`arena_ai::bot::decides_now`]).
//!
//! Fairness rules (plan, "公平规则"): a decision that runs out of budget is skipped and the
//! previous action holds; only a crash, a protocol error or an illegal action loses the game.

use arena_core::params::INPUT_LEVELS;
use arena_core::world::{Input, Phase, World, MAX_BULLETS, MAX_TANKS};
use arena_core::{KERNEL_VERSION, RULES_HASH};
use arena_proto::{Action, Bullet, Start, State, Tank, API_VERSION};

pub mod builtin;
pub mod frames;
pub mod js;
pub mod py;
pub mod wasm;

/// What a bot did with one call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Decision {
    /// `None` when the call ran out of budget: the decision is skipped. For the start
    /// message, `Some` (an idle action, unused) means the bot finished starting within its
    /// budget and `None` that it did not, so it sits the game out (see `game::play`).
    pub action: Option<Action>,
    /// Budget used, in the runtime's own unit (fuel, gas, microseconds).
    pub used: u64,
}

impl Decision {
    /// The answer to the start message: `finished` within budget or not.
    pub fn start(finished: bool, used: u64) -> Decision {
        Decision {
            action: finished.then(Action::default),
            used,
        }
    }
}

/// Why a bot lost the game outright.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fault {
    /// The bot trapped, threw or exited.
    Crash(String),
    /// The bot broke the protocol: wrong version, missing export, malformed reply.
    Protocol(String),
    /// The action is out of range (move or turn beyond ±INPUT_LEVELS).
    Illegal(Action),
}

impl core::fmt::Display for Fault {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Fault::Crash(m) => write!(f, "crash: {m}"),
            Fault::Protocol(m) => write!(f, "protocol: {m}"),
            Fault::Illegal(a) => write!(f, "illegal action: move {} turn {}", a.r#move, a.turn),
        }
    }
}

/// Compute budgets, in the runtime's unit, for the start message and for each decision.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Budget {
    pub start: u64,
    pub decide: u64,
}

/// One bot instance playing one game.
pub trait Bot: Send {
    fn start(&mut self, start: &Start) -> Result<Decision, Fault>;
    /// `world` is the true state, used only by in-process built-in bots, which see exactly
    /// what `state` describes; external bots get `state` alone.
    fn decide(&mut self, world: &World, state: &State) -> Result<Decision, Fault>;
    /// Diagnostic output the bot produced so far (bounded), for the game log.
    fn take_log(&mut self) -> String {
        String::new()
    }
}

/// The start message for `seat` of `world`.
pub fn start_message(
    world: &World,
    seat: usize,
    seed: u64,
    decide_us: u32,
    start_us: u32,
) -> Start {
    let map = world.map();
    let config = world.config();
    let mut active = [0u32; 16];
    let mut hwall = [0u32; 17];
    let mut vwall = [0u32; 16];
    active.copy_from_slice(&map.active);
    hwall.copy_from_slice(&map.hwall);
    vwall.copy_from_slice(&map.vwall);
    Start {
        api_version: API_VERSION,
        kernel_version: KERNEL_VERSION,
        rules_hash: RULES_HASH,
        seed,
        mode: config.mode as u8,
        players: config.players,
        seat: seat as u8,
        side: world.tanks()[seat].side,
        cols: map.cols,
        rows: map.rows,
        active,
        hwall,
        vwall,
        decide_budget_us: decide_us,
        start_budget_us: start_us,
    }
}

/// The visible state of `world` (R-AI-003). `skipped` reports the bot's previous decision.
pub fn state_message(world: &World, skipped: bool) -> State {
    let mut tanks = [Tank::default(); MAX_TANKS];
    for (out, t) in tanks.iter_mut().zip(world.tanks()) {
        *out = Tank {
            x: t.x,
            y: t.y,
            score: t.score,
            angle: t.angle,
            respawn: t.respawn,
            alive: t.alive as u8,
            side: t.side,
            _pad0: 0,
        };
    }
    let mut bullets = [Bullet::default(); MAX_BULLETS];
    let live = world.bullets();
    for (out, b) in bullets.iter_mut().zip(live) {
        *out = Bullet {
            id: b.id,
            x: b.x,
            y: b.y,
            vx: b.vx,
            vy: b.vy,
            life: b.life,
            owner: b.owner,
            armed: b.armed as u8,
        };
    }
    State {
        tick: world.tick(),
        play_ticks: world.play_ticks(),
        overtime_ticks: world.overtime_ticks(),
        timer: world.timer(),
        phase: world.phase() as u8,
        players: world.players() as u8,
        bullet_count: live.len() as u8,
        skipped: skipped as u8,
        tanks,
        bullets,
    }
}

/// The kernel input for an action, or `Err` when it is out of range.
pub fn action_input(a: &Action) -> Result<Input, Fault> {
    let range = -(INPUT_LEVELS as i16)..=INPUT_LEVELS as i16;
    if !range.contains(&a.r#move) || !range.contains(&a.turn) {
        return Err(Fault::Illegal(*a));
    }
    Ok(Input {
        mv: a.r#move,
        turn: a.turn,
        fire: a.fire != 0,
    })
}

/// The protocol action for a kernel input.
pub fn input_action(i: &Input) -> Action {
    Action {
        r#move: i.mv,
        turn: i.turn,
        fire: i.fire as u8,
        special: 0,
        _pad0: 0,
    }
}

/// True while the round is in a phase where decisions matter.
pub fn in_play(world: &World) -> bool {
    !matches!(world.phase(), Phase::Countdown | Phase::Over)
}
