//! Python bots: one subprocess per bot per game, `python -m rico_bot.host bot.py` (see
//! `sdk/python/rico_bot/host.py` for the frames).
//!
//! The plan treats Python as trusted local code with loose reproducibility: compute is
//! the wall time of each call measured inside the bot process (`perf_counter`; CPU time
//! ticks in 15.6 ms steps on Windows), and a wall-clock limit is the insurance. A decision
//! that does not answer within [`PyConfig::decide_limit`] is skipped (the previous action
//! holds) and its late reply is discarded by sequence number. A bot that has not answered
//! anything for [`PyConfig::kill_after`] is killed and loses.

use std::io::{BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use arena_core::World;
use arena_proto::{Action, Start, State};

use crate::{action_input, Bot, Decision, Fault};

const START: u32 = 1;
const STATE: u32 = 2;
const RESULT: u32 = 22;

#[derive(Clone, Debug)]
pub struct PyConfig {
    /// The Python executable.
    pub python: PathBuf,
    /// The directory holding the `rico_bot` package (`sdk/python`).
    pub sdk: PathBuf,
    /// Wall-clock limit of the start message (process start and imports included).
    pub start_limit: Duration,
    /// Wall-clock limit of one decision before it is skipped.
    pub decide_limit: Duration,
    /// Silence after which the bot is killed and loses.
    pub kill_after: Duration,
}

pub struct PyBot {
    child: Child,
    stdin: ChildStdin,
    replies: Receiver<(u32, u32, Vec<u8>)>,
    seq: u32,
    last_heard: Instant,
    config: PyConfig,
    log: String,
}

struct Reply {
    status: u8,
    used_us: u64,
    action: Action,
    error: String,
    log: String,
}

/// Starts a bot process.
pub fn spawn(config: &PyConfig, bot: &Path) -> Result<PyBot, Fault> {
    let mut child = Command::new(&config.python)
        .args(["-s", "-u", "-m", "rico_bot.host"])
        .arg(bot)
        .env("PYTHONPATH", &config.sdk)
        .env("PYTHONDONTWRITEBYTECODE", "1")
        .env("PYTHONHASHSEED", "0")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| Fault::Crash(format!("cannot start {}: {e}", config.python.display())))?;
    let stdin = child.stdin.take().ok_or(Fault::Crash("no stdin".into()))?;
    let mut stdout = BufReader::new(
        child
            .stdout
            .take()
            .ok_or(Fault::Crash("no stdout".into()))?,
    );
    let (tx, replies) = channel();
    std::thread::spawn(move || loop {
        let mut head = [0u8; 12];
        if stdout.read_exact(&mut head).is_err() {
            break;
        }
        let word = |i: usize| u32::from_le_bytes([head[i], head[i + 1], head[i + 2], head[i + 3]]);
        let mut body = vec![0u8; word(0) as usize];
        if stdout.read_exact(&mut body).is_err() || tx.send((word(4), word(8), body)).is_err() {
            break;
        }
    });
    Ok(PyBot {
        child,
        stdin,
        replies,
        seq: 0,
        last_heard: Instant::now(),
        config: config.clone(),
        log: String::new(),
    })
}

fn parse(body: &[u8]) -> Option<Reply> {
    if body.len() < 28 {
        return None;
    }
    let w =
        |i: usize| u32::from_le_bytes([body[i], body[i + 1], body[i + 2], body[i + 3]]) as usize;
    let (err_len, log_len) = (w(20), w(24));
    if 28 + err_len + log_len != body.len() {
        return None;
    }
    let mut used = [0u8; 8];
    used.copy_from_slice(&body[4..12]);
    Some(Reply {
        status: body[0],
        used_us: u64::from_le_bytes(used),
        action: Action::read(&body[12..20])?,
        error: String::from_utf8_lossy(&body[28..28 + err_len]).into_owned(),
        log: String::from_utf8_lossy(&body[28 + err_len..]).into_owned(),
    })
}

impl PyBot {
    fn die(&mut self, why: String) -> Fault {
        let _ = self.child.kill();
        Fault::Crash(why)
    }

    fn keep_log(&mut self, log: &str) {
        if self.log.len() < 64 << 10 {
            self.log.push_str(log);
        }
    }

    /// `Ok(None)`: no answer within `limit`, so the request is skipped.
    fn request(
        &mut self,
        kind: u32,
        payload: &[u8],
        limit: Duration,
    ) -> Result<Option<Reply>, Fault> {
        self.seq += 1;
        let mut frame = Vec::with_capacity(12 + payload.len());
        frame.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        frame.extend_from_slice(&kind.to_le_bytes());
        frame.extend_from_slice(&self.seq.to_le_bytes());
        frame.extend_from_slice(payload);
        if let Err(e) = self
            .stdin
            .write_all(&frame)
            .and_then(|_| self.stdin.flush())
        {
            return Err(self.die(format!("the Python bot exited: {e}")));
        }
        let deadline = Instant::now() + limit;
        loop {
            let wait = deadline.saturating_duration_since(Instant::now());
            match self.replies.recv_timeout(wait) {
                Ok((kind, seq, body)) => {
                    self.last_heard = Instant::now();
                    let Some(reply) = (kind == RESULT).then(|| parse(&body)).flatten() else {
                        return Err(self.die("malformed reply from the Python bot".into()));
                    };
                    self.keep_log(&reply.log);
                    if seq < self.seq {
                        continue; // the late answer to a skipped decision
                    }
                    return Ok(Some(reply));
                }
                Err(RecvTimeoutError::Timeout) => {
                    if self.last_heard.elapsed() >= self.config.kill_after {
                        return Err(self.die(format!(
                            "the Python bot has not answered for {:?}",
                            self.config.kill_after
                        )));
                    }
                    return Ok(None);
                }
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(self.die("the Python bot exited".into()));
                }
            }
        }
    }
}

impl Bot for PyBot {
    fn start(&mut self, start: &Start) -> Result<Decision, Fault> {
        let mut b = [0u8; Start::SIZE];
        start.write(&mut b);
        let limit = self.config.start_limit;
        match self.request(START, &b, limit)? {
            None => Err(self.die(format!("no answer to the start message within {limit:?}"))),
            Some(r) if r.status == 2 => Err(Fault::Crash(r.error)),
            Some(r) => Ok(Decision {
                action: None,
                used: r.used_us,
            }),
        }
    }

    fn decide(&mut self, _world: &World, state: &State) -> Result<Decision, Fault> {
        let mut b = [0u8; State::SIZE];
        state.write(&mut b);
        let limit = self.config.decide_limit;
        match self.request(STATE, &b, limit)? {
            None => Ok(Decision {
                action: None,
                used: limit.as_micros() as u64,
            }),
            Some(r) if r.status == 2 => Err(Fault::Crash(r.error)),
            Some(r) => {
                action_input(&r.action)?;
                Ok(Decision {
                    action: Some(r.action),
                    used: r.used_us,
                })
            }
        }
    }

    fn take_log(&mut self) -> String {
        std::mem::take(&mut self.log)
    }
}

impl Drop for PyBot {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
