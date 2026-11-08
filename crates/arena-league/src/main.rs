//! League tool.
//!
//! ```text
//! arena-league run <season.json> [--out DIR] [--threads N]
//!     plays the season; writes manifest, games, replays, ratings and report.md to DIR
//!     (default: runs/<season name>)
//! arena-league verify <DIR> [--threads N]
//!     re-simulates every replay in DIR/replays.bin and checks every hash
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

fn verify(dir: &Path, threads: usize) -> Result<(), String> {
    let replays = season::read_replays(&dir.join("replays.bin"))?;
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
                let r = Replay::decode(bytes).and_then(|r| r.verify());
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
