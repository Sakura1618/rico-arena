//! Batched environments for training and fast evaluation.
//!
//! A [`BatchEnv`] owns many independent worlds of one configuration and advances them in
//! parallel on its own thread pool. One environment step is one AI decision: every seat's
//! action is held for `AI_DECISION_TICKS` ticks, a fire request only counts on the first
//! of them (R-FIRE-001, R-AI-002). Each world is one round; when it ends the slot reports
//! `done` and starts the next round of its match with the countdown already played out,
//! so the observation written for a finished slot belongs to the new round.
//!
//! Results never depend on the number of threads: slots share nothing.

use arena_ai::bot::BasicBot;
use arena_ai::nav::NavCache;
use arena_ai::obs;
pub use arena_ai::obs::OBS_DIM;
use arena_ai::scenario::bot_seed;
use arena_core::params::AI_DECISION_TICKS;
use arena_core::rng::mix;
use arena_core::world::MAX_TANKS;
use arena_core::{round_seed, Config, Input, Mode, Outcome, Phase, World};
use rayon::prelude::*;

/// Values per slot in the `info` buffer.
pub const INFO_DIM: usize = 4;
/// Values per seat in the `actions` buffer: move, turn, fire.
pub const ACTION_DIM: usize = 3;

/// Who drives a seat.
pub const CONTROL_EXTERNAL: u8 = 0;
pub const CONTROL_BOT: u8 = 1;
pub const CONTROL_IDLE: u8 = 2;

/// Reward weights. Terminal terms are paid on the decision that ends the round; the
/// `*_down` terms on the decision in which a tank is destroyed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reward {
    pub win: f32,
    /// Paid to each losing seat, divided by (sides - 1) when more than two sides play.
    pub loss: f32,
    pub draw: f32,
    pub enemy_down: f32,
    pub ally_down: f32,
    pub self_down: f32,
}

impl Reward {
    /// `winloss-v1`: +1 win, -1 loss, 0 draw, nothing else.
    pub const WIN_LOSS: Reward = Reward {
        win: 1.0,
        loss: -1.0,
        draw: 0.0,
        enemy_down: 0.0,
        ally_down: 0.0,
        self_down: 0.0,
    };
}

struct Slot {
    world: World,
    nav: NavCache,
    bots: [BasicBot; MAX_TANKS],
    seed: u64,
    round: u32,
    decisions: u32,
}

/// Plays out the countdown, during which inputs are ignored (R-ROUND-001).
fn skip_countdown(world: &mut World) -> u32 {
    let mut ticks = 0;
    while world.phase() == Phase::Countdown {
        world.step(&[]);
        ticks += 1;
    }
    ticks
}

impl Slot {
    fn new(config: Config, seed: u64, round: u32) -> (Slot, u32) {
        let rs = round_seed(seed, round);
        let mut world = World::new(config, rs);
        let skipped = skip_countdown(&mut world);
        let slot = Slot {
            world,
            nav: NavCache::default(),
            bots: core::array::from_fn(|s| BasicBot::new(bot_seed(rs, s))),
            seed,
            round,
            decisions: 0,
        };
        (slot, skipped)
    }

    fn observe(&mut self, obs: &mut [f32]) {
        for (seat, o) in obs.as_chunks_mut::<OBS_DIM>().0.iter_mut().enumerate() {
            obs::encode(&self.world, &mut self.nav, seat, o);
        }
    }

    /// One decision. Returns (play ticks, countdown ticks) simulated.
    #[allow(clippy::too_many_arguments)]
    fn step(
        &mut self,
        reward: &Reward,
        auto_reset: bool,
        actions: &[i16],
        control: &[u8],
        obs: &mut [f32],
        rewards: &mut [f32],
        dones: &mut [f32],
        info: &mut [i32],
    ) -> (u64, u64) {
        let config = self.world.config();
        let n = config.players as usize;
        rewards.fill(0.0);
        dones.fill(0.0);
        info.fill(0);
        if self.world.is_over() {
            // Only without auto-reset: the round stays finished until the slot is reset.
            self.observe(obs);
            return (0, 0);
        }
        let mut inputs = [Input::default(); MAX_TANKS];
        for seat in 0..n {
            inputs[seat] = match control[seat] {
                CONTROL_EXTERNAL => Input {
                    mv: actions[seat * ACTION_DIM],
                    turn: actions[seat * ACTION_DIM + 1],
                    fire: actions[seat * ACTION_DIM + 2] != 0,
                    hold: actions[seat * ACTION_DIM + 2] != 0,
                }
                .clamped(),
                CONTROL_BOT => self.bots[seat].decide(&self.world, &mut self.nav, seat),
                _ => Input::default(),
            };
        }
        let mut sides = [0u8; MAX_TANKS];
        for (seat, t) in self.world.tanks().iter().enumerate() {
            sides[seat] = t.side;
        }
        let (mut play, mut countdown) = (0u64, 0u64);
        for _ in 0..AI_DECISION_TICKS {
            self.world.step(&inputs[..n]);
            play += 1;
            for input in &mut inputs {
                input.fire = false;
            }
            let destroyed = self.world.events().destroyed;
            if destroyed != 0 {
                for (seat, r) in rewards.iter_mut().enumerate() {
                    for (victim, &side) in sides.iter().enumerate().take(n) {
                        if destroyed & (1 << victim) == 0 {
                            continue;
                        }
                        *r += if victim == seat {
                            reward.self_down
                        } else if side == sides[seat] {
                            reward.ally_down
                        } else {
                            reward.enemy_down
                        };
                    }
                }
            }
            if self.world.is_over() {
                let outcome = self.world.outcome();
                let teams = config.mode == Mode::Teams;
                let side_count = if teams { 2 } else { n };
                let loss = reward.loss / (side_count as f32 - 1.0).max(1.0);
                for (seat, r) in rewards.iter_mut().enumerate() {
                    *r += match outcome {
                        Outcome::Win(side) if side == sides[seat] => reward.win,
                        Outcome::Win(_) => loss,
                        _ => reward.draw,
                    };
                }
                dones.fill(1.0);
                info[0] = 1;
                info[1] = outcome.code() as i32;
                info[2] = self.decisions as i32 + 1;
                info[3] = self.round as i32;
                if auto_reset {
                    let (next, skipped) = Slot::new(config, self.seed, self.round + 1);
                    *self = next;
                    countdown += skipped as u64;
                }
                break;
            }
        }
        if dones[0] == 0.0 {
            self.decisions += 1;
        }
        self.observe(obs);
        (play, countdown)
    }
}

/// Totals since construction.
#[derive(Clone, Copy, Default, Debug)]
pub struct Stats {
    pub play_ticks: u64,
    pub countdown_ticks: u64,
    pub decisions: u64,
    pub rounds: u64,
}

pub struct BatchEnv {
    config: Config,
    slots: Vec<Slot>,
    reward: Reward,
    auto_reset: bool,
    pool: rayon::ThreadPool,
    chunk: usize,
    stats: Stats,
}

impl BatchEnv {
    /// `threads` 0 uses one thread per logical core. Slot `i` plays the match seeded by
    /// `mix(seed ^ mix(i))`.
    pub fn new(config: Config, num_envs: usize, seed: u64, threads: usize) -> BatchEnv {
        assert!(config.is_valid(), "invalid config {config:?}");
        assert!(num_envs > 0);
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .expect("thread pool");
        let threads = pool.current_num_threads();
        let chunk = num_envs.div_ceil(threads * 8).max(1);
        let mut stats = Stats::default();
        let slots: Vec<Slot> = pool.install(|| {
            (0..num_envs)
                .into_par_iter()
                .map(|i| Slot::new(config, Self::match_seed(seed, i), 0))
                .collect::<Vec<_>>()
                .into_iter()
                .map(|(slot, skipped)| {
                    stats.countdown_ticks += skipped as u64;
                    slot
                })
                .collect()
        });
        BatchEnv {
            config,
            slots,
            reward: Reward::WIN_LOSS,
            auto_reset: true,
            pool,
            chunk,
            stats,
        }
    }

    pub fn match_seed(seed: u64, index: usize) -> u64 {
        mix(seed ^ mix(index as u64))
    }

    pub fn config(&self) -> Config {
        self.config
    }
    pub fn num_envs(&self) -> usize {
        self.slots.len()
    }
    pub fn players(&self) -> usize {
        self.config.players as usize
    }
    pub fn agents(&self) -> usize {
        self.slots.len() * self.players()
    }
    pub fn threads(&self) -> usize {
        self.pool.current_num_threads()
    }
    pub fn stats(&self) -> Stats {
        self.stats
    }
    pub fn reward(&self) -> Reward {
        self.reward
    }
    pub fn set_reward(&mut self, reward: Reward) {
        self.reward = reward;
    }
    /// With auto-reset off, a finished slot stays finished (its observation is the final
    /// one) until [`BatchEnv::reset_slot`]. On by default.
    pub fn set_auto_reset(&mut self, on: bool) {
        self.auto_reset = on;
    }
    pub fn is_over(&self, i: usize) -> bool {
        self.slots[i].world.is_over()
    }
    pub fn world(&self, i: usize) -> &World {
        &self.slots[i].world
    }
    pub fn round(&self, i: usize) -> u32 {
        self.slots[i].round
    }
    pub fn hashes(&self) -> Vec<u64> {
        self.slots.iter().map(|s| s.world.state_hash()).collect()
    }

    /// Writes every seat's current observation (`agents * OBS_DIM`).
    pub fn observe(&mut self, obs: &mut [f32]) {
        let per = self.players() * OBS_DIM;
        assert_eq!(obs.len(), self.slots.len() * per);
        let chunk = self.chunk;
        self.pool.install(|| {
            self.slots
                .par_chunks_mut(chunk)
                .zip(obs.par_chunks_mut(chunk * per))
                .for_each(|(slots, obs)| {
                    for (slot, o) in slots.iter_mut().zip(obs.chunks_exact_mut(per)) {
                        slot.observe(o);
                    }
                });
        });
    }

    /// Restarts slot `i` at a fresh match (round 0) with seed `seed`.
    pub fn reset_slot(&mut self, i: usize, seed: u64) {
        let (slot, skipped) = Slot::new(self.config, seed, 0);
        self.slots[i] = slot;
        self.stats.countdown_ticks += skipped as u64;
    }

    /// One decision for every slot. Buffers are laid out slot-major, seat-minor:
    /// `actions` `agents * 3` (move, turn, fire in kernel units), `control` `agents`,
    /// `obs` `agents * OBS_DIM`, `rewards` and `dones` `agents`, `info` `envs * INFO_DIM`
    /// (finished, outcome code, decisions in the round, round index).
    pub fn step(
        &mut self,
        actions: &[i16],
        control: &[u8],
        obs: &mut [f32],
        rewards: &mut [f32],
        dones: &mut [f32],
        info: &mut [i32],
    ) {
        let n = self.players();
        let envs = self.slots.len();
        assert_eq!(actions.len(), envs * n * ACTION_DIM);
        assert_eq!(control.len(), envs * n);
        assert_eq!(obs.len(), envs * n * OBS_DIM);
        assert_eq!(rewards.len(), envs * n);
        assert_eq!(dones.len(), envs * n);
        assert_eq!(info.len(), envs * INFO_DIM);
        let (chunk, reward, auto_reset) = (self.chunk, self.reward, self.auto_reset);
        let (play, countdown, rounds) = self.pool.install(|| {
            self.slots
                .par_chunks_mut(chunk)
                .zip(actions.par_chunks(chunk * n * ACTION_DIM))
                .zip(control.par_chunks(chunk * n))
                .zip(obs.par_chunks_mut(chunk * n * OBS_DIM))
                .zip(rewards.par_chunks_mut(chunk * n))
                .zip(dones.par_chunks_mut(chunk * n))
                .zip(info.par_chunks_mut(chunk * INFO_DIM))
                .map(|((((((slots, a), c), o), r), d), inf)| {
                    let mut totals = (0u64, 0u64, 0u64);
                    for (k, slot) in slots.iter_mut().enumerate() {
                        let (p, cd) = slot.step(
                            &reward,
                            auto_reset,
                            &a[k * n * ACTION_DIM..(k + 1) * n * ACTION_DIM],
                            &c[k * n..(k + 1) * n],
                            &mut o[k * n * OBS_DIM..(k + 1) * n * OBS_DIM],
                            &mut r[k * n..(k + 1) * n],
                            &mut d[k * n..(k + 1) * n],
                            &mut inf[k * INFO_DIM..(k + 1) * INFO_DIM],
                        );
                        totals.0 += p;
                        totals.1 += cd;
                        totals.2 += inf[k * INFO_DIM] as u64;
                    }
                    totals
                })
                .reduce(|| (0, 0, 0), |a, b| (a.0 + b.0, a.1 + b.1, a.2 + b.2))
        });
        self.stats.play_ticks += play;
        self.stats.countdown_ticks += countdown;
        self.stats.decisions += envs as u64;
        self.stats.rounds += rounds;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(
        config: Config,
        envs: usize,
        threads: usize,
        steps: usize,
    ) -> (Vec<u64>, Vec<f32>, Stats) {
        let mut env = BatchEnv::new(config, envs, 42, threads);
        let agents = env.agents();
        let control = vec![CONTROL_BOT; agents];
        let actions = vec![0i16; agents * ACTION_DIM];
        let mut obs = vec![0f32; agents * OBS_DIM];
        let (mut rew, mut done) = (vec![0f32; agents], vec![0f32; agents]);
        let mut info = vec![0i32; envs * INFO_DIM];
        let mut total = vec![0f32; agents];
        for _ in 0..steps {
            env.step(&actions, &control, &mut obs, &mut rew, &mut done, &mut info);
            for (t, r) in total.iter_mut().zip(&rew) {
                *t += r;
            }
        }
        let mut h = env.hashes();
        h.push(obs.iter().fold(0u64, |a, v| mix(a ^ v.to_bits() as u64)));
        (h, total, env.stats())
    }

    #[test]
    fn thread_count_does_not_change_results() {
        for config in [
            Config::duel(false),
            Config::free_for_all(true),
            Config::teams(false),
        ] {
            let a = run(config, 24, 1, 1500);
            let b = run(config, 24, 5, 1500);
            assert_eq!(a.0, b.0);
            assert_eq!(a.1, b.1);
            assert!(a.2.rounds > 0, "bots should finish rounds");
        }
    }

    #[test]
    fn batch_slot_matches_a_plain_world() {
        // Idle seats: the slot is a plain world stepped 2 ticks per decision.
        let config = Config::duel(false);
        let mut env = BatchEnv::new(config, 3, 7, 2);
        let mut world = World::new(config, round_seed(BatchEnv::match_seed(7, 1), 0));
        while world.phase() == Phase::Countdown {
            world.step(&[]);
        }
        let agents = env.agents();
        let control = vec![CONTROL_EXTERNAL; agents];
        let mut actions = vec![0i16; agents * ACTION_DIM];
        let mut obs = vec![0f32; agents * OBS_DIM];
        let (mut rew, mut done) = (vec![0f32; agents], vec![0f32; agents]);
        let mut info = vec![0i32; 3 * INFO_DIM];
        let mut policy = arena_core::scenario::RandomPolicy::new(1);
        for _ in 0..400 {
            let p = policy.inputs(2);
            for seat in 0..2 {
                let a = &mut actions[(2 + seat) * ACTION_DIM..(3 + seat) * ACTION_DIM];
                (a[0], a[1], a[2]) = (p[seat].mv, p[seat].turn, p[seat].fire as i16);
            }
            env.step(&actions, &control, &mut obs, &mut rew, &mut done, &mut info);
            world.step(&p[..2]);
            let mut q = p;
            q[0].fire = false;
            q[1].fire = false;
            world.step(&q[..2]);
            if world.is_over() {
                break;
            }
            assert_eq!(env.world(1).state_hash(), world.state_hash());
        }
    }

    #[test]
    fn bot_seats_match_the_shared_bot_driver() {
        // Every seat is the built-in bot: the slot equals a world stepped tick by tick from
        // its first tick, with bots deciding where `bot::decides_now` says. The golden
        // scenarios and the debug page drive the bot that way, so all three agree.
        for config in [Config::duel(false), Config::free_for_all(true)] {
            let mut env = BatchEnv::new(config, 2, 11, 1);
            let rs = round_seed(BatchEnv::match_seed(11, 1), 0);
            let mut world = World::new(config, rs);
            let n = config.players as usize;
            let mut nav = NavCache::default();
            let mut bots: [BasicBot; MAX_TANKS] =
                core::array::from_fn(|s| BasicBot::new(bot_seed(rs, s)));
            let mut inputs = [Input::default(); MAX_TANKS];
            let tick = |world: &mut World,
                        nav: &mut NavCache,
                        bots: &mut [BasicBot; MAX_TANKS],
                        inputs: &mut [Input; MAX_TANKS]| {
                if arena_ai::bot::decides_now(world) {
                    for (seat, input) in inputs.iter_mut().enumerate().take(n) {
                        *input = bots[seat].decide(world, nav, seat);
                    }
                }
                world.step(&inputs[..n]);
                for input in inputs.iter_mut() {
                    input.fire = false;
                }
            };
            while world.phase() == Phase::Countdown {
                tick(&mut world, &mut nav, &mut bots, &mut inputs);
            }
            let agents = env.agents();
            let control = vec![CONTROL_BOT; agents];
            let actions = vec![0i16; agents * ACTION_DIM];
            let mut obs = vec![0f32; agents * OBS_DIM];
            let (mut rew, mut done) = (vec![0f32; agents], vec![0f32; agents]);
            let mut info = vec![0i32; 2 * INFO_DIM];
            let mut compared = 0;
            for _ in 0..3000 {
                env.step(&actions, &control, &mut obs, &mut rew, &mut done, &mut info);
                for _ in 0..AI_DECISION_TICKS {
                    tick(&mut world, &mut nav, &mut bots, &mut inputs);
                }
                if world.is_over() {
                    break;
                }
                assert_eq!(env.world(1).state_hash(), world.state_hash());
                compared += 1;
            }
            assert!(compared > 100, "{compared}");
        }
    }

    #[test]
    fn rounds_end_with_zero_sum_rewards() {
        let (_, total, stats) = run(Config::duel(true), 16, 4, 3000);
        assert!(stats.rounds >= 16);
        let sum: f32 = total.iter().sum();
        assert_eq!(sum, 0.0);
    }
}
