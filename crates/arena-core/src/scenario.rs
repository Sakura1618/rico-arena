//! Scripted random play: the fuzzer's driver and the golden-hash scenarios that every build
//! target must reproduce bit for bit (R-INV-005).

use crate::hash::StateHasher;
use crate::rng::{mix, round_seed, Rng};
use crate::world::{Config, Input, World, MAX_TANKS};

/// Random but persistent inputs: each seat holds a move/turn choice for a few ticks and
/// pulls the trigger now and then.
#[derive(Clone, Debug)]
pub struct RandomPolicy {
    rng: Rng,
    hold: [u16; MAX_TANKS],
    current: [Input; MAX_TANKS],
    fire_odds: u32,
}

impl RandomPolicy {
    pub fn new(seed: u64) -> RandomPolicy {
        Self::with_fire_odds(seed, 16)
    }

    /// Fires with probability 1/odds per tick; 0 never fires (long, contact-heavy rounds).
    pub fn with_fire_odds(seed: u64, odds: u32) -> RandomPolicy {
        RandomPolicy {
            rng: Rng::new(seed),
            hold: [0; MAX_TANKS],
            current: [Input::default(); MAX_TANKS],
            fire_odds: odds,
        }
    }

    pub fn inputs(&mut self, players: usize) -> [Input; MAX_TANKS] {
        let mut out = [Input::default(); MAX_TANKS];
        for (i, slot) in out.iter_mut().enumerate().take(players) {
            if self.hold[i] == 0 {
                let r = &mut self.rng;
                self.hold[i] = 4 + r.below(40) as u16;
                let mv = match r.below(6) {
                    0 | 1 => 1024,
                    2 => 512 + r.below(513) as i16,
                    3 => -1024,
                    4 => 0,
                    _ => r.below(2049) as i16 - 1024,
                };
                let turn = match r.below(4) {
                    0 => 0,
                    1 => 1024,
                    2 => -1024,
                    _ => r.below(2049) as i16 - 1024,
                };
                // The trigger is sometimes held down for a while (the gatling reads it).
                let hold = r.below(4) == 0;
                self.current[i] = Input {
                    mv,
                    turn,
                    fire: false,
                    hold,
                };
            }
            self.hold[i] -= 1;
            let fire = self.fire_odds != 0 && self.rng.below(self.fire_odds) == 0;
            *slot = Input {
                fire,
                hold: (self.fire_odds != 0 && self.current[i].hold) || fire,
                ..self.current[i]
            };
        }
        out
    }
}

/// Golden scenarios: (configuration, fire odds). Odds 0 never fires, which gives full-length
/// rounds of driving into walls and each other.
pub const GOLDEN: [(Config, u32); 14] = [
    (Config::duel(false), 16),
    (Config::duel(true), 16),
    (Config::free_for_all(false), 16),
    (Config::free_for_all(true), 16),
    (Config::teams(false), 16),
    (Config::teams(true), 16),
    (Config::deathmatch(4, false), 16),
    (Config::deathmatch(2, true), 16),
    (Config::free_for_all(false), 0),
    (Config::duel(true), 0),
    // Crates and weapons (R-CRATE-001).
    (Config::duel(false).with_weapons(true), 16),
    (Config::duel(true).with_weapons(true), 16),
    (Config::free_for_all(false).with_weapons(true), 16),
    (Config::deathmatch(4, true).with_weapons(true), 16),
];

pub const GOLDEN_TICKS: u32 = 20_000;

/// Plays `GOLDEN_TICKS` ticks of scenario `index`, starting a new round whenever one ends,
/// and folds the state hash every 60 ticks and at every round end.
pub fn golden_hash(index: usize) -> u64 {
    let (config, odds) = GOLDEN[index];
    let seed = 0x00C0_FFEE_0000 + index as u64;
    let mut policy = RandomPolicy::with_fire_odds(mix(seed), odds);
    let mut round = 0;
    let mut world = World::new(config, round_seed(seed, round));
    let mut h = StateHasher::new();
    for t in 1..=GOLDEN_TICKS {
        let inputs = policy.inputs(world.players());
        world.step(&inputs);
        if t % 60 == 0 {
            h = h.word(world.state_hash());
        }
        if world.is_over() {
            h = h.word(world.state_hash());
            round += 1;
            world = World::new(config, round_seed(seed, round));
        }
    }
    h.word(world.state_hash()).finish()
}

/// Puts up to four crates, of rotating kinds, on cells next to the tanks, so that random
/// play reaches the weapons before the round ends. With `spawning` off no further crates are
/// drawn: crate draws are exempt from the mirror invariant (R-CRATE-006), so symmetry checks
/// run on fixed crates. Does nothing with weapons off.
pub fn seed_crates(w: &mut World, salt: u64, spawning: bool) {
    use crate::params::CELL;
    use crate::world::{weapon, Crate, MAX_CRATES};
    if !w.config().weapons {
        return;
    }
    let map = *w.map();
    let mut crates = [Crate::default(); MAX_CRATES];
    let mut n = 0;
    for r in 0..map.rows {
        for c in 0..map.cols {
            let next_to_a_tank = w
                .tanks()
                .iter()
                .any(|t| ((t.x / CELL) - c).abs() + ((t.y / CELL) - r).abs() == 1);
            if n < MAX_CRATES && map.cell(c, r) && next_to_a_tank {
                crates[n] = Crate {
                    col: c as u8,
                    row: r as u8,
                    weapon: 1 + ((salt + n as u64) % weapon::KINDS as u64) as u8,
                };
                n += 1;
            }
        }
    }
    w.set_crates(&crates[..n], spawning);
}
