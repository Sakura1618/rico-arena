//! JavaScript and TypeScript bots in a Node worker process (`runtime/js/worker.mjs`),
//! metered with gas.
//!
//! A [`JsHost`] (one Node process) serves one seat of one league thread, game after game;
//! each bot is a slot with its own fresh V8 context. Seats never share a process, so a
//! worker killed for one bot cannot take another bot of the same game down with it. Requests and replies are frames on the worker's standard
//! input and output (see the worker's header comment). If the worker dies, or does not
//! answer within [`JsConfig::reply_limit`] (work the gas meter cannot see, such as a huge
//! built-in sort), the bot whose call was in flight is charged with a crash, the worker is
//! killed and the host must be respawned.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use arena_core::World;
use arena_proto::{Start, State};

use crate::frames::{self, Frame, Reply, FAULT, OK, OUT_OF_BUDGET, RESULT};
use crate::{action_input, Bot, Budget, Decision, Fault};

const OPEN: u32 = 20;
const START: u32 = 1;
const STATE: u32 = 2;
const CLOSE: u32 = 23;
const PROBE: u32 = 24;

/// The flag that turns on Node's permission model (`--permission`, stable since Node 22.13
/// and 23.5; `--experimental-permission` before), probed once per Node executable. None
/// when this Node has neither.
pub fn permission_flag(node: &str) -> Option<&'static str> {
    static FOUND: OnceLock<Mutex<HashMap<String, Option<&'static str>>>> = OnceLock::new();
    let found = FOUND.get_or_init(Default::default);
    if let Some(f) = found.lock().unwrap().get(node) {
        return *f;
    }
    // probed without the lock held: threads starting at once may each probe, which is
    // harmless, rather than all waiting on one probe
    let flag = ["--permission", "--experimental-permission"]
        .into_iter()
        .find(|flag| {
            Command::new(node)
                .args([flag, "-e", "0"])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|s| s.success())
        });
    found.lock().unwrap().insert(node.to_string(), flag);
    flag
}

/// How to start workers.
#[derive(Clone, Debug)]
pub struct JsConfig {
    /// The Node executable.
    pub node: String,
    /// `runtime/js/worker.mjs`.
    pub worker: PathBuf,
    /// Gas per microsecond of the reference machine: converts budgets and the virtual clock.
    pub gas_per_us: u64,
    /// Heap limit of a worker, MiB.
    pub heap_mb: u32,
    /// Longest wait for one reply before the worker is killed.
    pub reply_limit: Duration,
}

/// One Node worker process.
pub struct JsHost {
    child: Child,
    stdin: ChildStdin,
    /// Frames read by the reader thread: (kind, slot, body).
    replies: Receiver<Frame>,
    next_slot: u32,
    dead: bool,
    config: JsConfig,
}

impl JsHost {
    pub fn spawn(config: &JsConfig) -> Result<JsHost, String> {
        let worker = std::path::absolute(&config.worker).map_err(|e| e.to_string())?;
        let mut cmd = Command::new(&config.node);
        cmd.arg(format!("--max-old-space-size={}", config.heap_mb))
            .arg("--no-warnings");
        // Defence in depth under the V8 context boundary (M7 security review): the worker
        // process may read only its own files and the TypeScript SDK it imports (bots
        // arrive as source text with OPEN), and may not write files, start processes or
        // threads, or load native add-ons. Node's permission model leaves the network open.
        if let Some(flag) = permission_flag(&config.node) {
            let dir = worker.parent().ok_or("worker has no directory")?;
            let root = dir
                .parent()
                .and_then(Path::parent)
                .ok_or("worker is not in <root>/runtime/js")?;
            cmd.arg(flag)
                .arg(allow("--allow-fs-read", dir))
                .arg(allow("--allow-fs-read", &root.join("sdk").join("ts")));
            if let Some(rec) = std::env::var_os("RICO_RECORD") {
                let rec = std::path::absolute(PathBuf::from(rec)).map_err(|e| e.to_string())?;
                cmd.arg(allow("--allow-fs-write", &rec));
            }
        }
        let mut child = cmd
            .arg(&worker)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("cannot start {}: {e}", config.node))?;
        let stdin = child.stdin.take().ok_or("no stdin")?;
        let replies = frames::spawn_reader(child.stdout.take().ok_or("no stdout")?);
        Ok(JsHost {
            child,
            stdin,
            replies,
            next_slot: 1,
            dead: false,
            config: config.clone(),
        })
    }

    /// What the worker process may do, as it reports it: JSON
    /// `{"permission": bool, "readTemp": bool, "childProcess": bool}`.
    pub fn probe(&mut self) -> Result<String, Fault> {
        let r = self.request(PROBE, 0, &[])?;
        Ok(r.log)
    }

    /// Whether the process died; a dead host must be replaced.
    pub fn is_dead(&self) -> bool {
        self.dead
    }

    fn send(&mut self, kind: u32, slot: u32, payload: &[u8]) -> std::io::Result<()> {
        frames::write_frame(&mut self.stdin, kind, slot, payload)
    }

    fn request(&mut self, kind: u32, slot: u32, payload: &[u8]) -> Result<Reply, Fault> {
        if self.dead {
            return Err(Fault::Crash("the JavaScript worker is gone".into()));
        }
        let r = match self.send(kind, slot, payload) {
            Err(e) => Err(format!("the JavaScript worker died: {e}")),
            Ok(()) => match self.replies.recv_timeout(self.config.reply_limit) {
                Ok((kind, from, body)) => (kind == RESULT && from == slot)
                    .then(|| frames::parse_result(&body))
                    .flatten()
                    .ok_or_else(|| "malformed reply from the worker".to_string()),
                Err(RecvTimeoutError::Timeout) => Err(format!(
                    "no reply within {:?}: work outside the gas meter",
                    self.config.reply_limit
                )),
                Err(RecvTimeoutError::Disconnected) => Err("the JavaScript worker exited".into()),
            },
        };
        r.map_err(|e| {
            self.dead = true;
            let _ = self.child.kill();
            Fault::Crash(e)
        })
    }
}

impl Drop for JsHost {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// A handle to a worker; the league keeps one per seat of each thread.
pub type SharedHost = Arc<Mutex<JsHost>>;

/// `--allow-fs-read=<path>` and the like.
fn allow(flag: &str, path: &Path) -> String {
    format!("{flag}={}", path.display())
}

/// Opens a bot from `path` in a new slot of `host`. Load and syntax errors are faults.
/// The source travels with the request: the worker cannot read files outside its own.
pub fn open(host: &SharedHost, path: &Path, budget: Budget) -> Result<JsBot, Fault> {
    let source = std::fs::read_to_string(path)
        .map_err(|e| Fault::Crash(format!("{}: {e}", path.display())))?;
    let mut h = host
        .lock()
        .map_err(|_| Fault::Crash("worker lock poisoned".into()))?;
    let slot = h.next_slot;
    h.next_slot += 1;
    let gas_per_ms = h.config.gas_per_us * 1000;
    let json = format!(
        "{{\"path\":{},\"source\":{},\"gasStart\":{},\"gasDecide\":{},\"gasPerMs\":{}}}",
        json_string(&path.to_string_lossy()),
        json_string(&source),
        budget.start,
        budget.decide,
        gas_per_ms
    );
    let r = h.request(OPEN, slot, json.as_bytes())?;
    if r.status != OK {
        return Err(Fault::Protocol(r.error));
    }
    drop(h);
    Ok(JsBot {
        host: host.clone(),
        slot,
        log: String::new(),
    })
}

fn json_string(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

/// One JavaScript bot in one game.
pub struct JsBot {
    host: SharedHost,
    slot: u32,
    log: String,
}

impl JsBot {
    fn call(&mut self, kind: u32, payload: &[u8]) -> Result<Reply, Fault> {
        let r = self
            .host
            .lock()
            .map_err(|_| Fault::Crash("worker lock poisoned".into()))?
            .request(kind, self.slot, payload)?;
        if self.log.len() < 64 << 10 {
            self.log.push_str(&r.log);
        }
        if r.status == FAULT {
            return Err(Fault::Crash(r.error));
        }
        Ok(r)
    }
}

impl Bot for JsBot {
    fn start(&mut self, start: &Start) -> Result<Decision, Fault> {
        let mut b = [0u8; Start::SIZE];
        start.write(&mut b);
        let r = self.call(START, &b)?;
        Ok(Decision::start(r.status == OK, r.used))
    }

    fn decide(&mut self, _world: Option<&World>, state: &State) -> Result<Decision, Fault> {
        let mut b = [0u8; State::SIZE];
        state.write(&mut b);
        let r = self.call(STATE, &b)?;
        if r.status == OUT_OF_BUDGET {
            return Ok(Decision {
                action: None,
                used: r.used,
            });
        }
        action_input(&r.action)?;
        Ok(Decision {
            action: Some(r.action),
            used: r.used,
        })
    }

    fn take_log(&mut self) -> String {
        std::mem::take(&mut self.log)
    }
}

impl Drop for JsBot {
    fn drop(&mut self) {
        if let Ok(mut h) = self.host.lock() {
            if !h.dead && h.send(CLOSE, self.slot, &[]).is_err() {
                h.dead = true;
            }
        }
    }
}
