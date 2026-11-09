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

use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use arena_core::World;
use arena_proto::{Start, State};

use crate::frames::{self, Frame, Reply, FAULT, OK, OUT_OF_BUDGET, RESULT};
use crate::{action_input, Bot, Budget, Decision, Fault};

const OPEN: u32 = 20;
const START: u32 = 1;
const STATE: u32 = 2;
const CLOSE: u32 = 23;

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
        let mut child = Command::new(&config.node)
            .arg(format!("--max-old-space-size={}", config.heap_mb))
            .arg("--no-warnings")
            .arg(&config.worker)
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

/// Opens a bot from `path` in a new slot of `host`. Load and syntax errors are faults.
pub fn open(host: &SharedHost, path: &Path, budget: Budget) -> Result<JsBot, Fault> {
    let mut h = host
        .lock()
        .map_err(|_| Fault::Crash("worker lock poisoned".into()))?;
    let slot = h.next_slot;
    h.next_slot += 1;
    let gas_per_ms = h.config.gas_per_us * 1000;
    let json = format!(
        "{{\"path\":{},\"gasStart\":{},\"gasDecide\":{},\"gasPerMs\":{}}}",
        json_string(&path.to_string_lossy()),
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
