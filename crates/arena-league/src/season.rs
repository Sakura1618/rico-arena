//! A season: configuration, frozen manifest, schedule, parallel games and outputs.
//!
//! Output directory:
//!
//! | file | content |
//! | --- | --- |
//! | `season.json` | the configuration as given |
//! | `manifest.json` | kernel, rules, protocol and runtime versions, bot file hashes, budgets |
//! | `games.jsonl` | one [`GameRecord`] per line, in game order |
//! | `replays.bin` | every replay, in game order (`RICOSEA1`, count, then index + length + bytes) |
//! | `ratings.json`, `report.md` | ratings and the season report |

use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use arena_botrt::builtin::Builtin;
use arena_botrt::wasm::{WasmModule, WasmRuntime};
use arena_botrt::{Bot, Budget, Decision, Fault};
use arena_core::rng::{mix, Rng};
use arena_core::{round_seed, Config, World, KERNEL_VERSION, RULES_HASH};
use arena_proto::{Start, State, API_VERSION};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::game::{play, Announced, GameRecord};

/// The Wasmtime release the WebAssembly runtime is pinned to (crates/arena-botrt).
pub const WASMTIME_VERSION: &str = "50.0.1";

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct BudgetUs {
    pub decide: u32,
    pub start: u32,
}

fn default_budget() -> BudgetUs {
    BudgetUs {
        decide: 1000,
        start: 100_000,
    }
}
fn default_fuel() -> u64 {
    24_000
}
fn default_threads() -> usize {
    0
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct BotEntry {
    pub id: String,
    /// `builtin`, `wasm`, `js` or `python`.
    pub runtime: String,
    #[serde(default)]
    pub path: String,
    #[serde(default = "default_version")]
    pub version: String,
}

fn default_version() -> String {
    "1".into()
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Block {
    pub games: u32,
    #[serde(default)]
    pub symmetric: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct SeasonConfig {
    pub name: String,
    pub seed: u64,
    #[serde(default = "default_threads")]
    pub threads: usize,
    /// Nominal budgets in microseconds of the reference machine, announced to bots.
    #[serde(default = "default_budget")]
    pub budget_us: BudgetUs,
    /// WebAssembly fuel per microsecond of budget (M0: about 24 000 on the reference machine).
    #[serde(default = "default_fuel")]
    pub fuel_per_us: u64,
    pub bots: Vec<BotEntry>,
    #[serde(default)]
    pub duel: Option<Block>,
    #[serde(default)]
    pub ffa: Option<Block>,
}

/// A scheduled game.
#[derive(Clone, Debug)]
pub struct GameSpec {
    pub index: u32,
    pub config: Config,
    pub seed: u64,
    pub entrants: Vec<usize>,
}

/// Paired-seed duels across every pair of bots, seats swapped within a pair of games
/// (plan: "成对种子加换座"), then free-for-all games with rotating groups and seats.
pub fn schedule(cfg: &SeasonConfig) -> Vec<GameSpec> {
    let n = cfg.bots.len();
    let mut games = Vec::new();
    if let Some(d) = &cfg.duel {
        let pairs: Vec<(usize, usize)> = (0..n)
            .flat_map(|a| (a + 1..n).map(move |b| (a, b)))
            .collect();
        let duel_seed = mix(cfg.seed ^ 0xD0E1);
        if !pairs.is_empty() {
            for g in 0..d.games / 2 {
                let (a, b) = pairs[g as usize % pairs.len()];
                let seed = round_seed(duel_seed, g);
                for entrants in [vec![a, b], vec![b, a]] {
                    games.push(GameSpec {
                        index: games.len() as u32,
                        config: Config::duel(d.symmetric),
                        seed,
                        entrants,
                    });
                }
            }
        }
    }
    if let Some(f) = &cfg.ffa {
        let players = 4;
        if n >= players {
            let mut groups: Vec<[usize; 4]> = Vec::new();
            for a in 0..n {
                for b in a + 1..n {
                    for c in b + 1..n {
                        for d in c + 1..n {
                            groups.push([a, b, c, d]);
                        }
                    }
                }
            }
            let ffa_seed = mix(cfg.seed ^ 0xFFA0);
            let mut rng = Rng::new(ffa_seed);
            for i in (1..groups.len()).rev() {
                let j = rng.below(i as u32 + 1) as usize;
                groups.swap(i, j);
            }
            for g in 0..f.games {
                let group = groups[g as usize % groups.len()];
                let turn = (g as usize / groups.len()) % players;
                let entrants = (0..players).map(|s| group[(s + turn) % players]).collect();
                games.push(GameSpec {
                    index: games.len() as u32,
                    config: Config::free_for_all(f.symmetric),
                    seed: round_seed(ffa_seed, g),
                    entrants,
                });
            }
        }
    }
    games
}

/// A bot that could not be created: it loses at the start message.
struct Failed(Fault);

impl Bot for Failed {
    fn start(&mut self, _: &Start) -> Result<Decision, Fault> {
        Err(self.0.clone())
    }
    fn decide(&mut self, _: &World, _: &State) -> Result<Decision, Fault> {
        Err(self.0.clone())
    }
}

enum Factory {
    Builtin,
    Wasm(WasmModule),
    Missing(String),
}

struct Loaded {
    entry: BotEntry,
    factory: Factory,
    sha256: String,
}

fn sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn load_bots(cfg: &SeasonConfig, base: &Path) -> Result<Vec<Loaded>, String> {
    let wasm = WasmRuntime::new()?;
    let mut out = Vec::new();
    for e in &cfg.bots {
        let (factory, sha) = match e.runtime.as_str() {
            "builtin" => (Factory::Builtin, String::new()),
            "wasm" => {
                let path = base.join(&e.path);
                let bytes = fs::read(&path).map_err(|err| format!("{}: {err}", path.display()))?;
                let sha = sha256(&bytes);
                match wasm.load(&bytes) {
                    Ok(m) => (Factory::Wasm(m), sha),
                    Err(err) => (
                        Factory::Missing(format!("module does not load: {err}")),
                        sha,
                    ),
                }
            }
            other => return Err(format!("bot {}: unknown runtime {other:?}", e.id)),
        };
        out.push(Loaded {
            entry: e.clone(),
            factory,
            sha256: sha,
        });
    }
    Ok(out)
}

impl Loaded {
    fn spawn(&self, cfg: &SeasonConfig) -> Box<dyn Bot> {
        match &self.factory {
            Factory::Builtin => Box::new(Builtin::new()),
            Factory::Wasm(m) => {
                let budget = Budget {
                    start: cfg.budget_us.start as u64 * cfg.fuel_per_us,
                    decide: cfg.budget_us.decide as u64 * cfg.fuel_per_us,
                };
                match m.instantiate(budget) {
                    Ok(b) => Box::new(b),
                    Err(f) => Box::new(Failed(f)),
                }
            }
            Factory::Missing(why) => Box::new(Failed(Fault::Protocol(why.clone()))),
        }
    }

    fn label(&self) -> String {
        format!("{}@{}", self.entry.id, self.entry.version)
    }
}

#[derive(Serialize)]
struct ManifestBot<'a> {
    id: &'a str,
    runtime: &'a str,
    version: &'a str,
    path: &'a str,
    sha256: &'a str,
}

#[derive(Serialize)]
struct Manifest<'a> {
    season: &'a str,
    kernel_version: u32,
    rules_hash: String,
    api_version: u32,
    replay_format: u32,
    wasmtime: &'static str,
    budget_us: &'a BudgetUs,
    fuel_per_us: u64,
    bots: Vec<ManifestBot<'a>>,
}

/// What a finished season returns besides its files.
pub struct Outcome {
    pub games: Vec<GameRecord>,
    pub seconds: f64,
    pub threads: usize,
    pub out: PathBuf,
}

/// Runs the season described by `cfg` and writes its outputs to `out`.
pub fn run(cfg: &SeasonConfig, base: &Path, out: &Path, quiet: bool) -> Result<Outcome, String> {
    let bots = load_bots(cfg, base)?;
    fs::create_dir_all(out).map_err(|e| e.to_string())?;
    let write = |name: &str, text: String| {
        fs::write(out.join(name), text).map_err(|e| format!("{name}: {e}"))
    };
    write(
        "season.json",
        serde_json::to_string_pretty(cfg).map_err(|e| e.to_string())?,
    )?;
    let manifest = Manifest {
        season: &cfg.name,
        kernel_version: KERNEL_VERSION,
        rules_hash: format!("{RULES_HASH:016x}"),
        api_version: API_VERSION,
        replay_format: arena_replay::FORMAT,
        wasmtime: WASMTIME_VERSION,
        budget_us: &cfg.budget_us,
        fuel_per_us: cfg.fuel_per_us,
        bots: bots
            .iter()
            .map(|b| ManifestBot {
                id: &b.entry.id,
                runtime: &b.entry.runtime,
                version: &b.entry.version,
                path: &b.entry.path,
                sha256: &b.sha256,
            })
            .collect(),
    };
    write(
        "manifest.json",
        serde_json::to_string_pretty(&manifest).map_err(|e| e.to_string())?,
    )?;

    let games = schedule(cfg);
    let threads = if cfg.threads > 0 {
        cfg.threads
    } else {
        std::thread::available_parallelism().map_or(4, |n| n.get())
    };
    let announced = Announced {
        decide_us: cfg.budget_us.decide,
        start_us: cfg.budget_us.start,
    };
    let next = AtomicUsize::new(0);
    let done = AtomicUsize::new(0);
    let results: Mutex<Vec<Option<GameRecord>>> = Mutex::new(vec![None; games.len()]);
    let started = Instant::now();
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some(spec) = games.get(i) else { break };
                let mut seat_bots: Vec<Box<dyn Bot>> =
                    spec.entrants.iter().map(|&b| bots[b].spawn(cfg)).collect();
                let labels = spec.entrants.iter().map(|&b| bots[b].label()).collect();
                let rec = play(
                    spec.index,
                    spec.config,
                    spec.seed,
                    spec.entrants.clone(),
                    labels,
                    &mut seat_bots,
                    announced,
                );
                results.lock().unwrap()[i] = Some(rec);
                done.fetch_add(1, Ordering::Relaxed);
            });
        }
        if !quiet {
            let mut last = Instant::now();
            while done.load(Ordering::Relaxed) < games.len() {
                std::thread::sleep(Duration::from_millis(100));
                if last.elapsed() >= Duration::from_secs(5) {
                    last = Instant::now();
                    eprintln!(
                        "  {} / {} games, {:.0} s",
                        done.load(Ordering::Relaxed),
                        games.len(),
                        started.elapsed().as_secs_f64()
                    );
                }
            }
        }
    });
    let seconds = started.elapsed().as_secs_f64();
    let games: Vec<GameRecord> = results
        .into_inner()
        .unwrap()
        .into_iter()
        .map(|r| r.expect("every game ran"))
        .collect();

    let mut jsonl = Vec::new();
    for g in &games {
        serde_json::to_writer(&mut jsonl, g).map_err(|e| e.to_string())?;
        jsonl.push(b'\n');
    }
    fs::write(out.join("games.jsonl"), jsonl).map_err(|e| e.to_string())?;
    let mut replays = fs::File::create(out.join("replays.bin")).map_err(|e| e.to_string())?;
    let mut buf = Vec::new();
    buf.extend_from_slice(REPLAYS_MAGIC);
    buf.extend_from_slice(&(games.len() as u32).to_le_bytes());
    for g in &games {
        buf.extend_from_slice(&g.index.to_le_bytes());
        buf.extend_from_slice(&(g.replay.len() as u32).to_le_bytes());
        buf.extend_from_slice(&g.replay);
    }
    replays.write_all(&buf).map_err(|e| e.to_string())?;
    Ok(Outcome {
        games,
        seconds,
        threads,
        out: out.to_path_buf(),
    })
}

pub const REPLAYS_MAGIC: &[u8; 8] = b"RICOSEA1";

/// Reads `replays.bin`: (game index, replay bytes) in file order.
pub fn read_replays(path: &Path) -> Result<Vec<(u32, Vec<u8>)>, String> {
    let b = fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if b.len() < 12 || &b[..8] != REPLAYS_MAGIC {
        return Err("not a season replay file".into());
    }
    let count = u32::from_le_bytes([b[8], b[9], b[10], b[11]]) as usize;
    let mut at = 12;
    let mut out = Vec::with_capacity(count);
    let word = |at: usize| -> Result<u32, String> {
        b.get(at..at + 4)
            .map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
            .ok_or_else(|| "truncated replay file".to_string())
    };
    for _ in 0..count {
        let index = word(at)?;
        let len = word(at + 4)? as usize;
        at += 8;
        let bytes = b.get(at..at + len).ok_or("truncated replay file")?.to_vec();
        at += len;
        out.push((index, bytes));
    }
    if at != b.len() {
        return Err("trailing bytes in replay file".into());
    }
    Ok(out)
}
