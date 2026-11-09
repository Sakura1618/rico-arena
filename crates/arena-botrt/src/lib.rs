//! Bot runtimes for the league: every bot, whatever its language, is driven through
//! [`Bot`]. A game calls [`Bot::start`] once with the [`Start`] message, then
//! [`Bot::decide`] on every decision tick ([`arena_ai::bot::decides_now`]).
//!
//! Fairness rules (plan, "公平规则"): a decision that runs out of budget is skipped and the
//! previous action holds; only a crash, a protocol error or an illegal action loses the game.

use arena_core::params::INPUT_LEVELS;
use arena_core::world::{Input, World};
use arena_proto::{Action, Start, State};

pub mod builtin;
pub mod frames;
pub mod js;
pub mod policy;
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
    /// `world` is the true state, used only by in-process bots (built-in, policy), which see
    /// exactly what `state` describes; external bots get `state` alone. A host that has
    /// only the messages (the server relaying a browser game) passes `None`, and only
    /// external bots can play there.
    fn decide(&mut self, world: Option<&World>, state: &State) -> Result<Decision, Fault>;
    /// Diagnostic output the bot produced so far (bounded), for the game log.
    fn take_log(&mut self) -> String {
        String::new()
    }
}

/// The kernel input for an action, or `Err` when it is out of range.
pub fn action_input(a: &Action) -> Result<Input, Fault> {
    let range = -(INPUT_LEVELS as i16)..=INPUT_LEVELS as i16;
    if !range.contains(&a.r#move) || !range.contains(&a.turn) {
        return Err(Fault::Illegal(*a));
    }
    // An AI's trigger is held exactly while it fires (R-FIRE-001).
    Ok(Input {
        mv: a.r#move,
        turn: a.turn,
        fire: a.fire != 0,
        hold: a.fire != 0,
    })
}

pub use arena_proto::world::{for_seat, in_play, input_action, start_message, state_message};
