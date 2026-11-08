//! League tool.
//!
//! ```text
//! arena-league run <season.json> [--out DIR] [--threads N]
//!     plays the season; writes manifest, games, replays, ratings and report.md to DIR
//!     (default: runs/<season name>)
//! arena-league verify <DIR> [--threads N]
//!     re-simulates every replay in DIR/replays.bin, checks every hash, and checks that
//!     each game's record in DIR/games.jsonl (which the ratings come from) matches its replay
//! ```

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::Instant;

use arena_league::report;
use arena_league::season::{self, SeasonConfig};
use arena_replay::Replay;

fn flag(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1).cloned())
}

fn threads(args: &[String]) -> usize {
    flag(args, "--threads")
        .and_then(|t| t.parse().ok())
        .unwrap_or(0)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    let result = match (args.get(1).map(String::as_str), args.get(2)) {
        (Some("run"), Some(path)) => run(Path::new(path), &args),
        (Some("verify"), Some(dir)) => verify(Path::new(dir), threads(&args)),
        _ => Err("usage: arena-league run <season.json> [--out DIR] [--threads N] | verify <DIR> [--threads N]".into()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("arena-league: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run(path: &Path, args: &[String]) -> Result<(), String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut cfg: SeasonConfig =
        serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    let t = threads(args);
    if t > 0 {
        cfg.threads = t;
    }
    let base = path.parent().unwrap_or(Path::new("."));
    let out = flag(args, "--out")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("runs").join(&cfg.name));
    let games = season::schedule(&cfg).len();
    eprintln!(
        "season {}: {} bots, {games} games",
        cfg.name,
        cfg.bots.len()
    );
    let done = season::run(&cfg, base, &out, false)?;
    let r = report::build(&cfg, &done.games, done.seconds, done.threads);
    std::fs::write(
        out.join("ratings.json"),
        serde_json::to_string_pretty(&r).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    let md = report::markdown(&r);
    std::fs::write(out.join("report.md"), &md).map_err(|e| e.to_string())?;
    let faults: usize = done.games.iter().map(|g| g.faults.len()).sum();
    println!(
        "season {}: {} games in {:.1} s on {} threads ({:.0} games/s), {} decisions, {faults} faults -> {}",
        cfg.name,
        done.games.len(),
        done.seconds,
        done.threads,
        done.games.len() as f64 / done.seconds.max(1e-9),
        r.decisions,
        out.display()
    );
    Ok(())
}

/// What a game record must share with its replay.
#[derive(Debug, PartialEq, Eq)]
struct Summary {
    index: u32,
    seed: u64,
    players: u8,
    end_tick: u32,
    outcome: i32,
    forfeit: u8,
}

/// The summaries of `games.jsonl`, in file order.
fn read_records(path: &Path) -> Result<Vec<Summary>, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    text.lines()
        .enumerate()
        .map(|(i, line)| {
            let v: serde_json::Value = serde_json::from_str(line)
                .map_err(|e| format!("games.jsonl line {}: {e}", i + 1))?;
            let num = |k: &str| {
                v[k].as_i64()
                    .or_else(|| v[k].as_u64().map(|u| u as i64))
                    .ok_or_else(|| format!("games.jsonl line {}: no {k}", i + 1))
            };
            let mut forfeit = 0u8;
            for f in v["faults"].as_array().into_iter().flatten() {
                forfeit |= 1 << f[0].as_u64().unwrap_or(0).min(7);
            }
            Ok(Summary {
                index: num("index")? as u32,
                seed: v["seed"].as_u64().ok_or("games.jsonl: no seed")?,
                players: num("players")? as u8,
                end_tick: num("ticks")? as u32,
                outcome: num("outcome")? as i32,
                forfeit,
            })
        })
        .collect()
}

fn verify(dir: &Path, threads: usize) -> Result<(), String> {
    let replays = season::read_replays(&dir.join("replays.bin"))?;
    let records = read_records(&dir.join("games.jsonl"))?;
    if records.len() != replays.len() {
        return Err(format!(
            "{} game records but {} replays",
            records.len(),
            replays.len()
        ));
    }
    let threads = if threads > 0 {
        threads
    } else {
        std::thread::available_parallelism().map_or(4, |n| n.get())
    };
    let next = AtomicUsize::new(0);
    let failures = Mutex::new(Vec::new());
    let started = Instant::now();
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some((index, bytes)) = replays.get(i) else {
                    break;
                };
                let r = Replay::decode(bytes).and_then(|r| {
                    let from_replay = Summary {
                        index: *index,
                        seed: r.seed,
                        players: r.config.players,
                        end_tick: r.end_tick,
                        outcome: r.outcome,
                        forfeit: r.forfeit,
                    };
                    if from_replay != records[i] {
                        return Err(format!(
                            "game record {:?} does not match its replay {from_replay:?}",
                            records[i]
                        ));
                    }
                    r.verify()
                });
                if let Err(e) = r {
                    failures.lock().unwrap().push((*index, e));
                }
            });
        }
    });
    let failures = failures.into_inner().unwrap();
    println!(
        "verify {}: {} replays re-simulated in {:.1} s, {} failed",
        dir.display(),
        replays.len(),
        started.elapsed().as_secs_f64(),
        failures.len()
    );
    for (i, e) in failures.iter().take(10) {
        eprintln!("  game {i}: {e}");
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(format!("{} replays do not match", failures.len()))
    }
}
