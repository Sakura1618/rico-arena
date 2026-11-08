//! Framing shared by the out-of-process runtimes (the JavaScript worker and Python bots):
//! `u32 payload length | u32 kind | u32 slot or sequence | payload`, little-endian, and the
//! RESULT reply both send back.

use std::io::{BufReader, Read, Write};
use std::process::ChildStdout;
use std::sync::mpsc::{channel, Receiver};

use arena_proto::Action;

/// The reply to every request.
pub const RESULT: u32 = 22;

/// A frame: (kind, slot or sequence, payload).
pub type Frame = (u32, u32, Vec<u8>);

/// Reads frames from a child's standard output on a thread of its own; the channel closes
/// when the child exits or writes something that is not a frame.
pub fn spawn_reader(stdout: ChildStdout) -> Receiver<Frame> {
    let mut stdout = BufReader::new(stdout);
    let (tx, rx) = channel();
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
    rx
}

/// Writes one frame and flushes.
pub fn write_frame(
    w: &mut impl Write,
    kind: u32,
    slot: u32,
    payload: &[u8],
) -> std::io::Result<()> {
    let mut frame = Vec::with_capacity(12 + payload.len());
    frame.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    frame.extend_from_slice(&kind.to_le_bytes());
    frame.extend_from_slice(&slot.to_le_bytes());
    frame.extend_from_slice(payload);
    w.write_all(&frame)?;
    w.flush()
}

/// RESULT status: the call finished.
pub const OK: u8 = 0;
/// RESULT status: the call ran out of budget and was stopped.
pub const OUT_OF_BUDGET: u8 = 1;
/// RESULT status: the bot threw, or the request failed.
pub const FAULT: u8 = 2;

/// A RESULT payload: `status u8 | 3 pad | used u64 | action 8 bytes | error length u32 |
/// log length u32 | error UTF-8 | log UTF-8`.
pub struct Reply {
    pub status: u8,
    /// Budget used, in the runtime's unit (gas, or microseconds for Python).
    pub used: u64,
    pub action: Action,
    pub error: String,
    pub log: String,
}

/// Parses a RESULT payload; `None` if it is malformed.
pub fn parse_result(body: &[u8]) -> Option<Reply> {
    if body.len() < 28 {
        return None;
    }
    let w =
        |i: usize| u32::from_le_bytes([body[i], body[i + 1], body[i + 2], body[i + 3]]) as usize;
    let (err_len, log_len) = (w(20), w(24));
    if 28usize.checked_add(err_len)?.checked_add(log_len)? != body.len() {
        return None;
    }
    let mut used = [0u8; 8];
    used.copy_from_slice(&body[4..12]);
    Some(Reply {
        status: body[0],
        used: u64::from_le_bytes(used),
        action: Action::read(&body[12..20])?,
        error: String::from_utf8_lossy(&body[28..28 + err_len]).into_owned(),
        log: String::from_utf8_lossy(&body[28 + err_len..]).into_owned(),
    })
}
