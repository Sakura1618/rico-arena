//! AI-facing helpers shared by the batch environment, the bindings and the debug page:
//! grid navigation, line of sight, the built-in scripted bot and the observation encoder.
//!
//! Everything that decides an action is integer arithmetic on kernel units, so a bot's
//! choices replay bit for bit on every target. Observations are computed in integers too
//! and only converted to `f32` when written out.
#![no_std]

pub mod angle;
pub mod bot;
pub mod los;
pub mod nav;
pub mod obs;
pub mod obs_v1;
pub mod scenario;

/// Version of the AI-facing protocol: observation layout, action encoding, bot roster.
pub const API_VERSION: u32 = 2;
