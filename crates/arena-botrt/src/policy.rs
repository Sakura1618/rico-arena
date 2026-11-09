//! Trained policies (`.policy` files, `arena-policy`), run in-process like the built-in
//! bot: they read the true world, which holds exactly what the state message describes,
//! and are trusted local code, so they are not metered.

use std::sync::Arc;

use arena_core::World;
use arena_policy::{Policy, PolicyBot};
use arena_proto::{Start, State};

use crate::{input_action, Bot, Decision, Fault};

/// A loaded policy file, shared by every game that seats it.
pub type SharedPolicy = Arc<Policy>;

/// Loads a `.policy` file.
pub fn load(bytes: &[u8]) -> Result<SharedPolicy, String> {
    Policy::decode(bytes).map(Arc::new)
}

/// A policy in one seat.
pub struct PolicyRt {
    policy: SharedPolicy,
    bot: PolicyBot,
    seat: usize,
}

impl PolicyRt {
    pub fn new(policy: SharedPolicy) -> PolicyRt {
        PolicyRt {
            policy,
            bot: PolicyBot::default(),
            seat: 0,
        }
    }
}

impl Bot for PolicyRt {
    fn start(&mut self, start: &Start) -> Result<Decision, Fault> {
        self.bot = PolicyBot::default();
        self.seat = start.seat as usize;
        Ok(Decision::start(true, 0))
    }

    fn decide(&mut self, world: Option<&World>, _state: &State) -> Result<Decision, Fault> {
        let world = world
            .ok_or_else(|| Fault::Protocol("a policy runs only where the game runs".into()))?;
        let input = self.bot.decide(&self.policy, world, self.seat);
        Ok(Decision {
            action: Some(input_action(&input)),
            used: 0,
        })
    }
}
