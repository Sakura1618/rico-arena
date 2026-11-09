//! Kernel verification tool.
//!
//! ```text
//! arena-check hashes                       golden scenario hashes, one per line: kernel
//!                                          scenarios, then built-in bot games (bot-N)
//! arena-check bench [--ticks N] [--min R] [--odds K]
//!                                          single-thread 1v1 throughput, bots firing with odds
//!                                          1/K per tick (0 = never); fails below R tick/s
//! arena-check fuzz  [--ticks N] [--threads T] [--seed S]
//!                                          invariant fuzzing; any violation fails
//! arena-check batch [--mode M] [--envs E] [--threads T] [--steps S] [--bots] [--min R]
//!                   [--min-per-thread P]
//!                                          batched throughput: E worlds on T threads, one
//!                                          decision per step, observations for every seat;
//!                                          random external actions, or built-in bots with
//!                                          --bots; fails below R play tick/s, or below P
//!                                          per thread in use
//! ```
//! Build the fuzzer with `--profile fuzz` so integer overflow is caught as a failure.

use arena_core::check::{
    check_state, check_step, mirror_input, mirror_x, mirror_y, normalized, permute, permute_inputs,
};
use arena_core::rng::{mix, round_seed};
use arena_core::scenario::{golden_hash, seed_crates, RandomPolicy, GOLDEN};
use arena_core::world::MAX_TANKS;
use arena_core::{Config, Input, Mode, World, KERNEL_VERSION, RULES_HASH};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::process::ExitCode;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Instant;

fn arg(args: &[String], name: &str) -> Option<u64> {
    let i = args.iter().position(|a| a == name)?;
    let v = args.get(i + 1)?.replace('_', "");
    Some(
        v.parse::<f64>()
            .unwrap_or_else(|_| panic!("bad value for {name}")) as u64,
    )
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("hashes") => hashes(),
        Some("bench") => bench(
            arg(&args, "--ticks").unwrap_or(20_000_000),
            arg(&args, "--min"),
            arg(&args, "--odds").unwrap_or(16) as u32,
        ),
        Some("batch") => batch(
            args.iter()
                .position(|a| a == "--mode")
                .and_then(|i| args.get(i + 1))
                .map_or("duel", String::as_str),
            arg(&args, "--envs").unwrap_or(4096) as usize,
            arg(&args, "--threads").unwrap_or(0) as usize,
            arg(&args, "--steps").unwrap_or(2000),
            args.iter().any(|a| a == "--bots"),
            arg(&args, "--min"),
            arg(&args, "--min-per-thread"),
        ),
        Some("fuzz") => fuzz(
            arg(&args, "--ticks").unwrap_or(100_000_000),
            arg(&args, "--threads").map(|t| t as usize),
            arg(&args, "--seed").unwrap_or(1),
        ),
        _ => {
            eprintln!("usage: arena-check hashes | bench [--ticks N] [--min R] [--odds K] | fuzz [--ticks N] [--threads T] [--seed S] | batch [--mode duel|ffa|teams|dm] [--envs E] [--threads T] [--steps S] [--bots] [--min R] [--min-per-thread R]");
            ExitCode::from(2)
        }
    }
}

fn hashes() -> ExitCode {
    for i in 0..GOLDEN.len() {
        println!("{i} {:016x}", golden_hash(i));
    }
    for i in 0..arena_ai::scenario::BOT_GOLDEN.len() {
        println!("bot-{i} {:016x}", arena_ai::scenario::bot_golden_hash(i));
    }
    ExitCode::SUCCESS
}

fn bench(ticks: u64, min: Option<u64>, odds: u32) -> ExitCode {
    let config = Config::duel(false);
    let mut policy = RandomPolicy::with_fire_odds(1, odds);
    let mut round = 0;
    let mut world = World::new(config, round_seed(42, round));
    let mut episodes = 1u64;
    let mut sink = 0u64;
    let start = Instant::now();
    for _ in 0..ticks {
        let inputs = policy.inputs(2);
        world.step(&inputs);
        if world.is_over() {
            sink ^= world.state_hash();
            round += 1;
            episodes += 1;
            world = World::new(config, round_seed(42, round));
        }
    }
    let secs = start.elapsed().as_secs_f64();
    let rate = ticks as f64 / secs;
    println!(
        "bench: kernel v{KERNEL_VERSION}, 1v1 random play (fire odds 1/{odds}), {ticks} ticks, {episodes} rounds, {secs:.2} s, {:.0} tick/s (avg {:.0} ticks/round, sink {:x})",
        rate,
        ticks as f64 / episodes as f64,
        sink & 0xff
    );
    match min {
        Some(m) if rate < m as f64 => {
            eprintln!("bench: below the {m} tick/s floor");
            ExitCode::FAILURE
        }
        _ => ExitCode::SUCCESS,
    }
}

fn batch(
    mode: &str,
    envs: usize,
    threads: usize,
    steps: u64,
    bots: bool,
    min: Option<u64>,
    min_per_thread: Option<u64>,
) -> ExitCode {
    use arena_batch::{BatchEnv, ACTION_DIM, CONTROL_BOT, CONTROL_EXTERNAL, INFO_DIM};
    let config = match mode {
        "duel" => Config::duel(false),
        "ffa" => Config::free_for_all(false),
        "teams" => Config::teams(false),
        "dm" => Config::deathmatch(4, false),
        _ => {
            eprintln!("batch: unknown mode {mode}");
            return ExitCode::from(2);
        }
    };
    let mut env = BatchEnv::new(config, envs, 1, threads);
    let agents = env.agents();
    let control = vec![if bots { CONTROL_BOT } else { CONTROL_EXTERNAL }; agents];
    let mut actions = vec![0i16; agents * ACTION_DIM];
    let mut obs = vec![0f32; agents * arena_batch::OBS_DIM];
    let (mut rew, mut done) = (vec![0f32; agents], vec![0f32; agents]);
    let mut info = vec![0i32; envs * INFO_DIM];
    // Random external play: each seat keeps a random action for a few decisions and fires
    // with odds 1/8 per decision, like an untrained policy.
    let mut rng = arena_core::Rng::new(5);
    let mut randomize = |actions: &mut [i16]| {
        for a in actions.as_chunks_mut::<ACTION_DIM>().0 {
            if rng.below(6) == 0 {
                a[0] = [-1024, 0, 1024, 1024][rng.below(4) as usize];
                a[1] = [-1024, -384, 0, 384, 1024][rng.below(5) as usize];
            }
            a[2] = (rng.below(8) == 0) as i16;
        }
    };
    // Warm-up, then measure.
    for _ in 0..50 {
        randomize(&mut actions);
        env.step(&actions, &control, &mut obs, &mut rew, &mut done, &mut info);
    }
    let before = env.stats();
    let start = Instant::now();
    for _ in 0..steps {
        randomize(&mut actions);
        env.step(&actions, &control, &mut obs, &mut rew, &mut done, &mut info);
    }
    let secs = start.elapsed().as_secs_f64();
    let after = env.stats();
    let play = after.play_ticks - before.play_ticks;
    let rate = play as f64 / secs;
    println!(
        "batch: {mode}, {envs} envs on {} threads, {}, {steps} decisions: {play} play ticks in {secs:.2} s = {rate:.0} tick/s, {:.0} agent-decisions/s, {} rounds ({} countdown ticks skipped, not counted)",
        env.threads(),
        if bots { "built-in bots" } else { "random external actions" },
        (steps * agents as u64) as f64 / secs,
        after.rounds - before.rounds,
        after.countdown_ticks - before.countdown_ticks,
    );
    // A per-thread floor follows the machine: CI runners have as few as 2 cores.
    let floor = [min, min_per_thread.map(|m| m * env.threads() as u64)]
        .into_iter()
        .flatten()
        .max();
    match floor {
        Some(m) if rate < m as f64 => {
            eprintln!(
                "batch: below the {m} tick/s floor ({} threads)",
                env.threads()
            );
            ExitCode::FAILURE
        }
        _ => ExitCode::SUCCESS,
    }
}

/// Configurations the fuzzer cycles through.
fn fuzz_configs() -> Vec<Config> {
    let mut v = Vec::new();
    for symmetric in [false, true] {
        v.push(Config::duel(symmetric));
        v.push(Config::free_for_all(symmetric));
        v.push(Config::teams(symmetric));
        for p in 2..=4 {
            v.push(Config::deathmatch(p, symmetric));
        }
    }
    let with: Vec<Config> = v.iter().map(|c| c.with_weapons(true)).collect();
    v.extend(with);
    v
}

struct Failure {
    episode: u64,
    config: Config,
    seed: u64,
    tick: u32,
    what: String,
}

/// Config, fire odds and whether to run symmetry lockstep, for round `index`.
fn plan(index: u64) -> (Config, u32, bool) {
    let configs = fuzz_configs();
    let config = configs[(index % configs.len() as u64) as usize];
    let odds = [16, 64, 0, 8][((index / configs.len() as u64) % 4) as usize];
    let lockstep = config.mode != Mode::Deathmatch && mix(index ^ 0x010C_57E9).is_multiple_of(8);
    (config, odds, lockstep)
}

/// Plays one round with per-tick invariant checks. About one round-mode episode in eight,
/// picked by hashing its index so that every config and fire rate gets some, also runs
/// mirrored and permuted copies in lockstep. Returns ticks simulated.
fn episode(index: u64, base: u64) -> Result<u64, Failure> {
    let (config, odds, lockstep) = plan(index);
    let seed = mix(base ^ index.wrapping_mul(0x9E37_79B9_7F4A_7C15));
    let fail = |tick: u32, what: String| Failure {
        episode: index,
        config,
        seed,
        tick,
        what,
    };
    let perm: [usize; MAX_TANKS] = match config.mode {
        Mode::Duel => [1, 0, 2, 3],
        Mode::Teams => [2, 3, 0, 1],
        _ => [3, 0, 1, 2],
    };
    let run = || -> Result<u64, Failure> {
        let mut w = World::new(config, seed);
        // Crates next to the tanks; lockstep runs keep them fixed (R-CRATE-006).
        seed_crates(&mut w, seed, !lockstep);
        check_state(&w).map_err(|v| fail(0, format!("{v:?}")))?;
        let mut mx = mirror_x(&w);
        let mut my = mirror_y(&w);
        let mut pw = permute(&w, &perm);
        let mut policy = RandomPolicy::with_fire_odds(mix(seed), odds);
        let mut ticks = 0;
        while !w.is_over() {
            let prev = w.clone();
            let inputs = policy.inputs(w.players());
            w.step(&inputs);
            ticks += 1;
            check_step(&prev, &w).map_err(|v| fail(w.tick(), format!("{v:?}")))?;
            if lockstep {
                let mirrored: [Input; MAX_TANKS] = inputs.map(mirror_input);
                mx.step(&mirrored);
                my.step(&mirrored);
                pw.step(&permute_inputs(&inputs, &perm));
                if normalized(&mirror_x(&w)) != normalized(&mx) {
                    return Err(fail(w.tick(), "left-right mirror diverged".into()));
                }
                if normalized(&mirror_y(&w)) != normalized(&my) {
                    return Err(fail(w.tick(), "top-bottom mirror diverged".into()));
                }
                if normalized(&permute(&w, &perm)) != normalized(&pw) {
                    return Err(fail(w.tick(), "seat permutation diverged".into()));
                }
            }
        }
        Ok(ticks)
    };
    match catch_unwind(AssertUnwindSafe(run)) {
        Ok(r) => r,
        Err(e) => {
            let msg = e
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string()))
                .unwrap_or_default();
            Err(fail(0, format!("panic: {msg}")))
        }
    }
}

const MAX_FAILURES: usize = 20;

fn fuzz(target: u64, threads: Option<usize>, base: u64) -> ExitCode {
    let threads =
        threads.unwrap_or_else(|| std::thread::available_parallelism().map_or(4, |n| n.get()));
    let overflow_checks = cfg!(debug_assertions) || {
        let r = catch_unwind(|| {
            let x = std::hint::black_box(i32::MAX);
            x + 1
        });
        r.is_err()
    };
    println!(
        "fuzz: kernel v{KERNEL_VERSION}, rules {RULES_HASH:016x}, target {target} ticks, {threads} threads, seed {base}, overflow checks {}",
        if overflow_checks { "on" } else { "OFF" }
    );
    std::panic::set_hook(Box::new(|_| {}));
    let ticks = AtomicU64::new(0);
    let next = AtomicU64::new(0);
    let failures: Mutex<Vec<Failure>> = Mutex::new(Vec::new());
    // Stop early once enough failures are in: a regression that breaks every round must
    // still end with a report.
    let running =
        || ticks.load(Ordering::Relaxed) < target && failures.lock().unwrap().len() < MAX_FAILURES;
    let start = Instant::now();
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                while running() {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    match episode(i, base) {
                        Ok(t) => {
                            ticks.fetch_add(t, Ordering::Relaxed);
                        }
                        Err(f) => failures.lock().unwrap().push(f),
                    }
                }
            });
        }
        // Progress report every ~10 s.
        s.spawn(|| {
            let mut last = 0;
            while running() {
                std::thread::sleep(std::time::Duration::from_millis(500));
                let secs = start.elapsed().as_secs();
                if secs >= last + 10 {
                    last = secs;
                    let t = ticks.load(Ordering::Relaxed);
                    eprintln!(
                        "  {secs:>5} s  {t:>13} ticks  {:>6} rounds  {} failures",
                        next.load(Ordering::Relaxed),
                        failures.lock().unwrap().len()
                    );
                }
            }
        });
    });
    let secs = start.elapsed().as_secs_f64();
    let t = ticks.load(Ordering::Relaxed);
    let failures = failures.into_inner().unwrap();
    println!(
        "fuzz: {t} ticks in {} rounds, {secs:.1} s ({:.0} tick/s with checks), {} violations",
        next.load(Ordering::Relaxed),
        t as f64 / secs,
        failures.len()
    );
    for f in failures.iter().take(20) {
        println!(
            "  round {} {:?} seed {:#x} tick {}: {}",
            f.episode, f.config, f.seed, f.tick, f.what
        );
    }
    if failures.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

#[cfg(test)]
mod tests {
    use arena_core::trig::{SIN_TABLE, TABLE_LEN};

    /// R-UNIT-003: the integer table equals correctly rounded sin values. Floats are fine
    /// here: this crate is a checker, not the kernel.
    #[test]
    fn sine_table_is_correctly_rounded() {
        for (k, &v) in SIN_TABLE.iter().enumerate().take(TABLE_LEN) {
            let exact = (k as f64 * std::f64::consts::PI / 32_768.0).sin() * 1_048_576.0;
            assert_eq!(v, exact.round() as i32, "k = {k}");
        }
    }

    /// Symmetry lockstep must reach every round-mode config at every fire rate.
    #[test]
    fn lockstep_covers_every_round_config() {
        let mut seen = std::collections::HashSet::new();
        for i in 0..20_000 {
            let (c, odds, lockstep) = super::plan(i);
            if lockstep {
                seen.insert((c.mode as u8, c.symmetric, odds));
            }
        }
        assert_eq!(seen.len(), 3 * 2 * 4, "{seen:?}");
    }

    #[test]
    fn short_fuzz_is_clean() {
        let mut ticks = 0;
        for i in 0..96 {
            match super::episode(i, 7) {
                Ok(t) => ticks += t,
                Err(f) => panic!(
                    "round {} {:?} tick {}: {}",
                    f.episode, f.config, f.tick, f.what
                ),
            }
        }
        assert!(ticks > 50_000);
    }
}
