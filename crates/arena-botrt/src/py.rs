//! Python bots: one subprocess per bot per game, `python -m rico_bot.host bot.py` (see
//! `sdk/python/rico_bot/host.py` for the frames).
//!
//! The plan treats Python as trusted local code with loose reproducibility: compute is
//! the wall time of each call measured inside the bot process (`perf_counter`; CPU time
//! ticks in 15.6 ms steps on Windows). A decision that took longer than the announced
//! budget ([`PyConfig::decide_budget_us`]) is skipped like any other runtime's: the
//! previous action holds. A start over [`PyConfig::start_budget_us`] counts as not
//! finished. The wall-clock limits are the insurance against a bot that does not answer
//! at all: a decision with no answer within [`PyConfig::decide_limit`] is skipped and its
//! late reply discarded by sequence number, and a bot that has not answered anything for
//! [`PyConfig::kill_after`] is killed and loses.

use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use arena_core::World;
use arena_proto::{Start, State};

use crate::frames::{self, Frame, Reply, FAULT, RESULT};
use crate::{action_input, Bot, Decision, Fault};

const START: u32 = 1;
const STATE: u32 = 2;

#[derive(Clone, Debug)]
pub struct PyConfig {
    /// The Python executable.
    pub python: PathBuf,
    /// The directory holding the `rico_bot` package (`sdk/python`).
    pub sdk: PathBuf,
    /// The announced budgets, microseconds of the bot's own measured time.
    pub start_budget_us: u64,
    pub decide_budget_us: u64,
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
    replies: Receiver<Frame>,
    seq: u32,
    last_heard: Instant,
    config: PyConfig,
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
    let stdout = child
        .stdout
        .take()
        .ok_or(Fault::Crash("no stdout".into()))?;
    let replies = frames::spawn_reader(stdout);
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
        if let Err(e) = frames::write_frame(&mut self.stdin, kind, self.seq, payload) {
            return Err(self.die(format!("the Python bot exited: {e}")));
        }
        let deadline = Instant::now() + limit;
        loop {
            let wait = deadline.saturating_duration_since(Instant::now());
            match self.replies.recv_timeout(wait) {
                Ok((kind, seq, body)) => {
                    self.last_heard = Instant::now();
                    let Some(reply) = (kind == RESULT)
                        .then(|| frames::parse_result(&body))
                        .flatten()
                    else {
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
            Some(r) if r.status == FAULT => Err(Fault::Crash(r.error)),
            Some(r) => Ok(Decision::start(
                r.used <= self.config.start_budget_us,
                r.used,
            )),
        }
    }

    fn decide(&mut self, _world: Option<&World>, state: &State) -> Result<Decision, Fault> {
        let mut b = [0u8; State::SIZE];
        state.write(&mut b);
        let limit = self.config.decide_limit;
        match self.request(STATE, &b, limit)? {
            None => Ok(Decision {
                action: None,
                used: limit.as_micros() as u64,
            }),
            Some(r) if r.status == FAULT => Err(Fault::Crash(r.error)),
            Some(r) => {
                action_input(&r.action)?;
                Ok(Decision {
                    // Over budget: skipped, as in every runtime.
                    action: (r.used <= self.config.decide_budget_us).then_some(r.action),
                    used: r.used,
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
