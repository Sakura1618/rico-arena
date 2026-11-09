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
use arena_botrt::{js, policy, py};
use arena_botrt::{Bot, Budget, Decision, Fault};
use arena_core::rng::{mix, Rng};
use arena_core::world::MAX_TANKS;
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
fn default_gas() -> u64 {
    1_500
}
fn default_node() -> String {
    "node".into()
}
fn default_js_worker() -> String {
    "runtime/js/worker.mjs".into()
}
fn default_python() -> Vec<String> {
    if cfg!(windows) {
        vec!["py".into(), "-3".into()]
    } else {
        vec!["python3".into()]
    }
}
fn default_python_sdk() -> String {
    "sdk/python".into()
}
fn default_python_decide_ms() -> u64 {
    50
}
fn default_threads() -> usize {
    0
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct BotEntry {
    pub id: String,
    /// `builtin`, `policy` (a trained policy, `.policy` file), `wasm`, `js` or `python`.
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
    /// Crates and weapons (rulebook v2, R-CRATE-001).
    #[serde(default)]
    pub weapons: bool,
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
    /// JavaScript gas per microsecond of budget (`node runtime/js/calibrate.mjs`).
    #[serde(default = "default_gas")]
    pub gas_per_us: u64,
    /// The Node executable for JavaScript and TypeScript bots.
    #[serde(default = "default_node")]
    pub node: String,
    /// The JavaScript worker, relative to the working directory.
    #[serde(default = "default_js_worker")]
    pub js_worker: String,
    /// The Python command (resolved once to the interpreter's path).
    #[serde(default = "default_python")]
    pub python: Vec<String>,
    /// The directory holding the `rico_bot` package, relative to the working directory.
    #[serde(default = "default_python_sdk")]
    pub python_sdk: String,
    /// Wall-clock limit of one Python decision before it is skipped, milliseconds.
    #[serde(default = "default_python_decide_ms")]
    pub python_decide_ms: u64,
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
                        config: Config::duel(d.symmetric).with_weapons(d.weapons),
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
                    config: Config::free_for_all(f.symmetric).with_weapons(f.weapons),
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
    fn decide(&mut self, _: Option<&World>, _: &State) -> Result<Decision, Fault> {
        Err(self.0.clone())
    }
}

enum Factory {
    Builtin,
    Wasm(WasmModule),
    Js(PathBuf),
    Python(PathBuf, py::PyConfig),
    Policy(policy::SharedPolicy),
    Missing(String),
}

/// Runtime resources owned by one league thread: a JavaScript worker per seat, started on
/// demand and replaced if it dies. Seats do not share a worker, so a worker killed because
/// of one bot never costs another bot of the same game anything.
#[derive(Default)]
pub struct ThreadCtx {
    js: [Option<js::SharedHost>; MAX_TANKS],
}

impl ThreadCtx {
    fn js_host(&mut self, cfg: &SeasonConfig, seat: usize) -> Result<js::SharedHost, Fault> {
        let slot = &mut self.js[seat];
        let alive = slot
            .as_ref()
            .is_some_and(|h| h.lock().is_ok_and(|h| !h.is_dead()));
        if !alive {
            let host = js::JsHost::spawn(&js_config(cfg)).map_err(Fault::Crash)?;
            *slot = Some(std::sync::Arc::new(std::sync::Mutex::new(host)));
        }
        Ok(slot.clone().expect("host just set"))
    }
}

fn js_config(cfg: &SeasonConfig) -> js::JsConfig {
    js::JsConfig {
        node: cfg.node.clone(),
        worker: PathBuf::from(&cfg.js_worker),
        gas_per_us: cfg.gas_per_us,
        heap_mb: 512,
        reply_limit: std::time::Duration::from_secs(5),
    }
}

struct Loaded {
    entry: BotEntry,
    factory: Factory,
    sha256: String,
}

fn sha256(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// SHA-256 of the JavaScript runtime: the worker and the two modules beside it that define
/// the sandbox and the gas meter, with carriage returns dropped so Windows and Unix checkouts
/// agree. A JavaScript bot's gas and behaviour can change with the runtime, so seasons with
/// different values are not comparable.
fn js_runtime_sha256(worker: &Path) -> Option<String> {
    let dir = worker.parent()?;
    let mut h = Sha256::new();
    for name in ["worker.mjs", "sandbox.mjs", "instrument.mjs"] {
        let text: Vec<u8> = std::fs::read(dir.join(name))
            .ok()?
            .into_iter()
            .filter(|&b| b != 13 /* CR */)
            .collect();
        h.update(name.as_bytes());
        h.update((text.len() as u64).to_le_bytes());
        h.update(&text);
    }
    Some(hex(&h.finalize()))
}

fn load_bots(cfg: &SeasonConfig, base: &Path) -> Result<Vec<Loaded>, String> {
    let wasm = WasmRuntime::new()?;
    let mut python: Option<PathBuf> = None;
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
            "python" => {
                let path = base.join(&e.path);
                let bytes = fs::read(&path).map_err(|err| format!("{}: {err}", path.display()))?;
                let abs = fs::canonicalize(&path).map_err(|err| err.to_string())?;
                let config = python_config(cfg, &mut python)?;
                (Factory::Python(abs, config), sha256(&bytes))
            }
            "policy" => {
                let path = base.join(&e.path);
                let bytes = fs::read(&path).map_err(|err| format!("{}: {err}", path.display()))?;
                let sha = sha256(&bytes);
                match policy::load(&bytes) {
                    Ok(p) => (Factory::Policy(p), sha),
                    Err(err) => (
                        Factory::Missing(format!("policy does not load: {err}")),
                        sha,
                    ),
                }
            }
            "js" => {
                let path = base.join(&e.path);
                let bytes = fs::read(&path).map_err(|err| format!("{}: {err}", path.display()))?;
                // The worker resolves paths itself, from its own working directory.
                let abs = fs::canonicalize(&path).map_err(|err| err.to_string())?;
                (Factory::Js(abs), sha256(&bytes))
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
    fn spawn(&self, cfg: &SeasonConfig, ctx: &mut ThreadCtx, seat: usize) -> Box<dyn Bot> {
        match &self.factory {
            Factory::Js(path) => {
                let budget = Budget {
                    start: cfg.budget_us.start as u64 * cfg.gas_per_us,
                    decide: cfg.budget_us.decide as u64 * cfg.gas_per_us,
                };
                match ctx
                    .js_host(cfg, seat)
                    .and_then(|h| js::open(&h, path, budget))
                {
                    Ok(b) => Box::new(b),
                    Err(f) => Box::new(Failed(f)),
                }
            }
            Factory::Builtin => Box::new(Builtin::new()),
            Factory::Policy(p) => Box::new(policy::PolicyRt::new(p.clone())),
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
            Factory::Python(path, config) => match py::spawn(config, path) {
                Ok(b) => Box::new(b),
                Err(f) => Box::new(Failed(f)),
            },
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
    gas_per_us: u64,
    /// Node and V8 versions, when JavaScript bots play (strict reruns need the same V8).
    node: Option<String>,
    /// The JavaScript runtime's sources, when JavaScript bots play (`js_runtime_sha256`).
    js_runtime: Option<String>,
    python: Option<String>,
    bots: Vec<ManifestBot<'a>>,
}

/// What a finished season returns besides its files.
pub struct Outcome {
    pub games: Vec<GameRecord>,
    pub seconds: f64,
    pub threads: usize,
    pub out: PathBuf,
}

/// Runs the season described by `cfg` and writes its outputs to `out`; unless `quiet`,
/// prints progress every five seconds.
pub fn run(cfg: &SeasonConfig, base: &Path, out: &Path, quiet: bool) -> Result<Outcome, String> {
    let started = Instant::now();
    let last = Mutex::new(Instant::now());
    run_with(cfg, base, out, &|done, total| {
        let mut last = last.lock().unwrap();
        if !quiet && last.elapsed() >= Duration::from_secs(5) {
            *last = Instant::now();
            eprintln!(
                "  {done} / {total} games, {:.0} s",
                started.elapsed().as_secs_f64()
            );
        }
    })
}

/// Runs a season like [`run`], calling `progress(done, total)` about four times a second
/// while games are played (the local server reports it to the web app).
pub fn run_with(
    cfg: &SeasonConfig,
    base: &Path,
    out: &Path,
    progress: &(dyn Fn(usize, usize) + Sync),
) -> Result<Outcome, String> {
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
        gas_per_us: cfg.gas_per_us,
        node: bots
            .iter()
            .any(|b| matches!(b.factory, Factory::Js(_)))
            .then(|| node_version(&cfg.node))
            .flatten(),
        js_runtime: bots
            .iter()
            .any(|b| matches!(b.factory, Factory::Js(_)))
            .then(|| js_runtime_sha256(Path::new(&cfg.js_worker)))
            .flatten(),
        python: python_version(&bots),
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
            s.spawn(|| {
                let mut ctx = ThreadCtx::default();
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(spec) = games.get(i) else { break };
                    let mut seat_bots: Vec<Box<dyn Bot>> = spec
                        .entrants
                        .iter()
                        .enumerate()
                        .map(|(seat, &b)| bots[b].spawn(cfg, &mut ctx, seat))
                        .collect();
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
                    drop(seat_bots);
                    results.lock().unwrap()[i] = Some(rec);
                    done.fetch_add(1, Ordering::Relaxed);
                }
            });
        }
        while done.load(Ordering::Relaxed) < games.len() {
            std::thread::sleep(Duration::from_millis(250));
            progress(done.load(Ordering::Relaxed), games.len());
        }
    });
    progress(games.len(), games.len());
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

/// One game's replay from `replays.bin`, reading only the record headers before it.
pub fn read_replay(path: &Path, game: u32) -> Result<Vec<u8>, String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut head = [0u8; 12];
    f.read_exact(&mut head).map_err(|e| e.to_string())?;
    if &head[..8] != REPLAYS_MAGIC {
        return Err("not a season replay file".into());
    }
    let count = u32::from_le_bytes([head[8], head[9], head[10], head[11]]);
    for _ in 0..count {
        let mut rec = [0u8; 8];
        f.read_exact(&mut rec)
            .map_err(|_| "truncated replay file")?;
        let index = u32::from_le_bytes([rec[0], rec[1], rec[2], rec[3]]);
        let len = u32::from_le_bytes([rec[4], rec[5], rec[6], rec[7]]) as usize;
        if index == game {
            let mut bytes = vec![0u8; len];
            f.read_exact(&mut bytes)
                .map_err(|_| "truncated replay file")?;
            return Ok(bytes);
        }
        f.seek(SeekFrom::Current(len as i64))
            .map_err(|e| e.to_string())?;
    }
    Err(format!("no game {game} in {}", path.display()))
}

/// One bot outside a season: the local server runs it for a game played in the browser,
/// with the season's runtimes and budgets. `ctx` holds the JavaScript worker, so a
/// caller that plays several games with JavaScript bots keeps it between them.
pub fn spawn_bot(
    entry: &BotEntry,
    cfg: &SeasonConfig,
    base: &Path,
    ctx: &mut ThreadCtx,
    seat: usize,
) -> Result<Box<dyn Bot>, String> {
    let one = SeasonConfig {
        bots: vec![entry.clone()],
        ..cfg.clone()
    };
    let loaded = load_bots(&one, base)?;
    Ok(loaded[0].spawn(&one, ctx, seat))
}

/// `node vX (V8 Y)` of the given Node executable.
fn node_version(node: &str) -> Option<String> {
    let out = std::process::Command::new(node)
        .args([
            "-p",
            "process.version + ' (V8 ' + process.versions.v8 + ')'",
        ])
        .output()
        .ok()?;
    Some(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// The Python runtime settings; resolves the interpreter's path once per season.
fn python_config(cfg: &SeasonConfig, cache: &mut Option<PathBuf>) -> Result<py::PyConfig, String> {
    if cache.is_none() {
        let (cmd, args) = cfg.python.split_first().ok_or("empty python command")?;
        let out = std::process::Command::new(cmd)
            .args(args)
            .args(["-c", "import sys; print(sys.executable)"])
            .output()
            .map_err(|e| format!("cannot run {cmd}: {e}"))?;
        let exe = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if exe.is_empty() {
            return Err(format!("{cmd} did not report its executable"));
        }
        *cache = Some(PathBuf::from(exe));
    }
    let sdk = fs::canonicalize(&cfg.python_sdk).map_err(|e| format!("{}: {e}", cfg.python_sdk))?;
    Ok(py::PyConfig {
        python: cache.clone().expect("resolved above"),
        sdk,
        start_budget_us: cfg.budget_us.start as u64,
        decide_budget_us: cfg.budget_us.decide as u64,
        start_limit: Duration::from_secs(10),
        decide_limit: Duration::from_millis(cfg.python_decide_ms),
        kill_after: Duration::from_secs(5),
    })
}

/// `Python X.Y.Z` of the season's interpreter.
fn python_version(bots: &[Loaded]) -> Option<String> {
    bots.iter().find_map(|b| match &b.factory {
        Factory::Python(_, c) => std::process::Command::new(&c.python)
            .arg("--version")
            .output()
            .ok()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()),
        _ => None,
    })
}
