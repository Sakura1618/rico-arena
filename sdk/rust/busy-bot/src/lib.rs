//! Stress bot for season timing: drives toward the nearest enemy, fires on a timer, and
//! spends about 90% of the announced decision budget, in real time on the reference
//! machine, every decision. The work is a dependent multiply-add chain whose speed was
//! measured on the reference machine (`ROUNDS_PER_US`); fuel is not used for this because
//! fuel per microsecond depends heavily on the instruction mix. The multiplier is hidden
//! from the optimiser: with a constant one, LLVM folds eight steps into one multiply-add,
//! and the speed (and fuel) of a round would depend on the compiler.

#![no_std]

use rico_bot::{action, angle, phase, Action, Bot, Start, State};

/// Rounds of `burn` per microsecond on the reference machine (Ryzen 7 9800X3D), measured
/// on an idle machine in M4 (`crates/arena-botrt/examples/wasm_rate.rs`, docs/reports/m4.md).
const ROUNDS_PER_US: u64 = 1_250;
const SHARE_PERCENT: u64 = 90;

struct Busy {
    seat: usize,
    side: u8,
    rounds: u64,
    state: u32,
    mul: u32,
}

fn burn(rounds: u64, mut x: u32, mul: u32) -> u32 {
    for _ in 0..rounds {
        x = x.wrapping_mul(mul).wrapping_add(1_013_904_223);
    }
    core::hint::black_box(x)
}

impl Bot for Busy {
    fn start(start: &Start) -> Self {
        Busy {
            seat: start.seat as usize,
            side: start.side,
            rounds: start.decide_budget_us as u64 * ROUNDS_PER_US * SHARE_PERCENT / 100,
            state: start.seed as u32,
            mul: core::hint::black_box(1_664_525),
        }
    }

    fn decide(&mut self, s: &State) -> Action {
        self.state = burn(self.rounds, self.state, self.mul);
        let me = s.tanks[self.seat];
        if me.alive == 0 || s.phase == phase::COUNTDOWN {
            return Action::default();
        }
        let target = s.tanks[..s.players as usize]
            .iter()
            .enumerate()
            .filter(|(i, t)| *i != self.seat && t.alive != 0 && t.side != self.side)
            .min_by_key(|(_, t)| {
                let (dx, dy) = ((t.x - me.x) as i64, (t.y - me.y) as i64);
                dx * dx + dy * dy
            });
        let Some((_, t)) = target else {
            return Action::default();
        };
        let want = angle::atan2((t.y - me.y) as i64, (t.x - me.x) as i64);
        let err = angle::diff(want, me.angle);
        let turn = (err / 2).clamp(-1024, 1024);
        let fire = s.tick.is_multiple_of(90) && err.abs() < 2000;
        action(if err.abs() < 8000 { 1024 } else { 0 }, turn, fire)
    }
}

rico_bot::export_bot!(Busy);
