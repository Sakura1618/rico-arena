//! The built-in scripted bot (`arena-ai`'s `BasicBot`), run in-process.

use arena_ai::bot::BasicBot;
use arena_ai::nav::NavCache;
use arena_core::World;
use arena_proto::{Start, State};

use crate::{input_action, Bot, Decision, Fault};

/// `BasicBot` in one seat. Its seed comes from the start message, like any other bot's.
pub struct Builtin {
    bot: BasicBot,
    nav: NavCache,
    seat: usize,
}

impl Builtin {
    pub fn new() -> Builtin {
        Builtin {
            bot: BasicBot::new(0),
            nav: NavCache::default(),
            seat: 0,
        }
    }
}

impl Default for Builtin {
    fn default() -> Self {
        Self::new()
    }
}

impl Bot for Builtin {
    fn start(&mut self, start: &Start) -> Result<Decision, Fault> {
        self.bot = BasicBot::new(start.seed);
        self.nav = NavCache::default();
        self.seat = start.seat as usize;
        Ok(Decision::start(true, 0))
    }

    fn decide(&mut self, world: Option<&World>, _state: &State) -> Result<Decision, Fault> {
        let world = world.ok_or_else(|| {
            Fault::Protocol("the built-in bot runs only where the game runs".into())
        })?;
        let input = self.bot.decide(world, &mut self.nav, self.seat);
        Ok(Decision {
            action: Some(input_action(&input)),
            used: 0,
        })
    }
}
