//! One game (one round, R-ROUND-009) between bots, with statistics and a replay.

use arena_ai::bot::decides_now;
use arena_ai::scenario::bot_seed;
use arena_botrt::{action_input, for_seat, start_message, state_message, Bot};
use arena_core::world::{Input, Phase, MAX_TANKS};
use arena_core::{Config, World};
use arena_proto::API_VERSION;
use arena_replay::Recorder;
use serde::Serialize;

/// Nominal budgets announced to bots in the start message, in microseconds.
#[derive(Clone, Copy, Debug)]
pub struct Announced {
    pub decide_us: u32,
    pub start_us: u32,
}

/// Per-seat statistics of one game (plan: "每局输出的量化指标").
#[derive(Clone, Debug, Default, Serialize, PartialEq, Eq)]
pub struct SeatStats {
    /// Shots fired.
    pub fired: u32,
    /// Enemy or ally tanks destroyed by this seat's bullets.
    pub kills: u32,
    /// Of those, by a bullet that had rebounded off a wall.
    pub bounce_kills: u32,
    /// Times destroyed.
    pub deaths: u32,
    /// Times destroyed by its own bullet.
    pub suicides: u32,
    /// Play ticks spent alive (countdown excluded).
    pub alive_ticks: u32,
    /// Decisions asked for, and how many ran out of budget.
    pub decisions: u32,
    pub skipped: u32,
    /// Budget used, in the runtime's unit: total and largest single decision.
    pub used_total: u64,
    pub used_max: u64,
    pub start_used: u64,
    /// Wall time of the host's calls into the bot, IPC included (microseconds): total over
    /// decisions and the slowest decision. Reporting only; never affects the game.
    pub wall_us_total: u64,
    pub wall_us_max: u64,
}

#[derive(Clone, Debug, Serialize)]
pub struct GameRecord {
    pub index: u32,
    pub mode: &'static str,
    pub players: u8,
    pub symmetric: bool,
    /// Crates and weapons were on (R-CRATE-001).
    pub weapons: bool,
    pub seed: u64,
    /// Bot index (into the season's bot list) per seat.
    pub entrants: Vec<usize>,
    /// Side of each seat.
    pub sides: Vec<u8>,
    /// `Outcome::code` (winning side, -1 draw), or -2 when a forfeit ended the game.
    pub outcome: i32,
    /// Seats that lost by fault, and why.
    pub faults: Vec<(usize, String)>,
    /// Rank per seat, 0 best: the winning side first, then by how long each tank lived.
    pub ranks: Vec<u32>,
    pub ticks: u32,
    pub play_ticks: u32,
    pub stats: Vec<SeatStats>,
    /// Diagnostic text from bots that produced any, per seat (truncated).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub logs: Vec<(usize, String)>,
    #[serde(skip)]
    pub replay: Vec<u8>,
}

pub fn mode_name(c: &Config) -> &'static str {
    match c.mode {
        arena_core::Mode::Duel => "duel",
        arena_core::Mode::FreeForAll => "ffa",
        arena_core::Mode::Teams => "teams",
        arena_core::Mode::Deathmatch => "deathmatch",
    }
}

/// Plays one round. `bots[seat]` must be fresh instances; `labels` name them in the replay.
pub fn play(
    index: u32,
    config: Config,
    seed: u64,
    entrants: Vec<usize>,
    labels: Vec<String>,
    bots: &mut [Box<dyn Bot>],
    announced: Announced,
) -> GameRecord {
    let n = config.players as usize;
    assert_eq!(bots.len(), n);
    let mut world = World::new(config, seed);
    let mut rec = Recorder::new(config, seed, API_VERSION, labels);
    let mut stats = vec![SeatStats::default(); n];
    let mut faults: Vec<(usize, String)> = Vec::new();
    let mut died_at = [u32::MAX; MAX_TANKS];
    // A bot that did not finish starting within its budget sits the game out: it is never
    // asked to decide, its tank gets no input, and every decision counts as skipped. Over
    // budget is never a loss (only faults are), but a half-started bot is not run either.
    let mut started = [false; MAX_TANKS];

    for (seat, bot) in bots.iter_mut().enumerate() {
        let start = start_message(
            &world,
            seat,
            bot_seed(seed, seat),
            announced.decide_us,
            announced.start_us,
        );
        match bot.start(&start) {
            Ok(d) => {
                stats[seat].start_used = d.used;
                started[seat] = d.action.is_some();
            }
            Err(f) => faults.push((seat, f.to_string())),
        }
    }

    let mut inputs = [Input::default(); MAX_TANKS];
    let mut skipped = [false; MAX_TANKS];
    while faults.is_empty() && !world.is_over() {
        if decides_now(&world) {
            let base = state_message(&world, false);
            for (seat, bot) in bots.iter_mut().enumerate() {
                let mut state = for_seat(base, seat);
                state.skipped = skipped[seat] as u8;
                let s = &mut stats[seat];
                s.decisions += 1;
                if !started[seat] {
                    s.skipped += 1;
                    skipped[seat] = true;
                    continue;
                }
                let asked = std::time::Instant::now();
                let answer = bot.decide(Some(&world), &state);
                let wall = asked.elapsed().as_micros() as u64;
                s.wall_us_total += wall;
                s.wall_us_max = s.wall_us_max.max(wall);
                match answer {
                    Ok(d) => {
                        s.used_total += d.used;
                        s.used_max = s.used_max.max(d.used);
                        match d.action.map(|a| action_input(&a)) {
                            Some(Ok(input)) => {
                                inputs[seat] = input;
                                skipped[seat] = false;
                            }
                            Some(Err(f)) => faults.push((seat, f.to_string())),
                            None => {
                                // Out of budget: the previous move and turn hold, no new shot.
                                s.skipped += 1;
                                skipped[seat] = true;
                                inputs[seat].fire = false;
                            }
                        }
                    }
                    Err(f) => faults.push((seat, f.to_string())),
                }
            }
            if !faults.is_empty() {
                break;
            }
            rec.decision(&inputs);
        }
        let playing = !matches!(world.phase(), Phase::Countdown | Phase::Over);
        world.step(&inputs[..n]);
        for i in &mut inputs {
            i.fire = false;
        }
        rec.tick(&world);
        if playing {
            let e = world.events();
            for (seat, s) in stats.iter_mut().enumerate() {
                let bit = 1 << seat;
                s.fired += (e.fired & bit != 0) as u32;
                if world.tanks()[seat].alive {
                    s.alive_ticks += 1;
                }
            }
            for v in 0..n {
                if e.destroyed & (1 << v) == 0 {
                    continue;
                }
                stats[v].deaths += 1;
                died_at[v] = world.tick();
                let bounced = e.bounce_hits & (1 << v) != 0;
                for (k, s) in stats.iter_mut().enumerate().take(n) {
                    if e.killers[v] & (1 << k) == 0 {
                        continue;
                    }
                    if k == v {
                        s.suicides += 1;
                    } else {
                        s.kills += 1;
                        s.bounce_kills += bounced as u32;
                    }
                }
            }
        }
    }

    let mut forfeit = 0u8;
    for (seat, _) in &faults {
        forfeit |= 1 << seat;
    }
    let sides: Vec<u8> = world.tanks().iter().map(|t| t.side).collect();
    let replay = rec.finish(&world, forfeit);
    let outcome = replay.outcome;
    let ranks = ranks(&world, &sides, outcome, forfeit, &died_at);
    let mut logs = Vec::new();
    for (seat, bot) in bots.iter_mut().enumerate() {
        let mut log = bot.take_log();
        if !log.is_empty() {
            log.truncate(4096);
            logs.push((seat, log));
        }
    }
    GameRecord {
        index,
        mode: mode_name(&config),
        players: config.players,
        symmetric: config.symmetric,
        weapons: config.weapons,
        seed,
        entrants,
        sides,
        outcome,
        faults,
        ranks,
        ticks: world.tick(),
        play_ticks: world.play_ticks(),
        stats,
        logs,
        replay: replay.encode(),
    }
}

/// Ranks per seat, 0 best. A forfeit puts the faulting seats last and the rest level.
/// Otherwise the winning side is first, and the other seats follow by how long their tank
/// lived (still alive counts longest); equal times share a rank.
fn ranks(
    world: &World,
    sides: &[u8],
    outcome: i32,
    forfeit: u8,
    died_at: &[u32; MAX_TANKS],
) -> Vec<u32> {
    let n = sides.len();
    if forfeit != 0 {
        return (0..n).map(|s| (forfeit & (1 << s) != 0) as u32).collect();
    }
    // Sort key: lower is better.
    let key = |s: usize| -> (u32, u32) {
        let won = outcome >= 0 && sides[s] as i32 == outcome;
        let lived = if world.tanks()[s].alive {
            u32::MAX
        } else {
            died_at[s]
        };
        (!won as u32, u32::MAX - lived)
    };
    (0..n)
        .map(|s| (0..n).filter(|&o| key(o) < key(s)).count() as u32)
        .collect()
}
