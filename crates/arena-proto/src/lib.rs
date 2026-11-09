//! Bot protocol v1, shared by the host (league, runtimes) and the Rust SDK.
//!
//! Every type and constant in [`generated`] comes from `schemas/protocol-v1.json` via
//! `node scripts/gen-protocol.mjs`; CI fails when the generated files are out of date.
//! Messages are little-endian fixed-size records. Over a pipe each message travels in a
//! frame: `u32` payload length, `u32` [`frame_kind`], payload.

#![no_std]

mod generated;
pub use generated::*;

#[cfg(feature = "world")]
pub mod world;

/// Bytes before a frame's payload: length and kind.
pub const FRAME_HEADER: usize = 8;

/// Writes a frame header for a payload of `len` bytes into `b[..FRAME_HEADER]`.
pub fn write_frame_header(b: &mut [u8], kind: u32, len: usize) {
    b[..4].copy_from_slice(&(len as u32).to_le_bytes());
    b[4..8].copy_from_slice(&kind.to_le_bytes());
}

/// Reads a frame header: (kind, payload length).
pub fn read_frame_header(b: &[u8; FRAME_HEADER]) -> (u32, usize) {
    let len = u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize;
    let kind = u32::from_le_bytes([b[4], b[5], b[6], b[7]]);
    (kind, len)
}
