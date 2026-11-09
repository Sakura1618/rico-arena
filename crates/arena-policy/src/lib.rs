//! Trained policies as bots (decision 0007). The trainer (`python/rico_arena/train`) writes
//! a `.policy` file next to each checkpoint; the league (`arena-botrt`'s `policy` runtime)
//! and the browser (`arena-wasm`) load it here and act without PyTorch.
//!
//! The network is the trainer's `Policy`: an MLP trunk of `layers` ReLU layers of width
//! `hidden` over an observation (version 2, `arena_ai::obs`, or version 1 for policies
//! trained before weapons, `arena_ai::obs_v1`), then one linear layer of logits split into
//! move, turn and fire heads. The bot takes the most likely choice of each head; the
//! trigger is held exactly while it fires.
//!
//! File layout (little-endian), format 1:
//!
//! ```text
//! magic "RICOPOL1" | format u32 | obs_version u32 | obs_dim u32 | hidden u32 | layers u32
//! heads: count u32, then size u32 each (move, turn, fire)
//! move bins: count u32, then i16 each | turn bins: count u32, then i16 each
//! meta: len u32, then UTF-8 (free-form JSON from the trainer: run, iteration, evaluation)
//! weights f32: per trunk layer W [hidden x in] row-major then b [hidden];
//!              then the logits layer W [sum(heads) x hidden] then b [sum(heads)]
//! ```
//!
//! The forward pass adds products in a fixed order, so a policy acts the same on every
//! run of the same build; it is a bot's computation, not part of the kernel.

#![no_std]

extern crate alloc;

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;

use arena_ai::bot::decides_now;
use arena_ai::nav::NavCache;
use arena_ai::{obs, obs_v1};
use arena_core::params::INPUT_LEVELS;
use arena_core::world::{Input, World};

pub const MAGIC: &[u8; 8] = b"RICOPOL1";
pub const FORMAT: u32 = 1;

/// One dense layer, stored input-major (`w[i * out + o]`) so the forward pass runs over
/// outputs in the inner loop: each output's sum still adds its terms in input order.
#[derive(Clone, Debug, PartialEq)]
struct Dense {
    inputs: usize,
    outputs: usize,
    w: Vec<f32>,
    b: Vec<f32>,
}

impl Dense {
    /// Reads a PyTorch `Linear` (weight `[out, in]` row-major, then bias).
    fn read(r: &mut Reader, inputs: usize, outputs: usize) -> Result<Dense, String> {
        let rows = r.f32s(inputs * outputs)?;
        let mut w = vec![0.0; inputs * outputs];
        for o in 0..outputs {
            for i in 0..inputs {
                w[i * outputs + o] = rows[o * inputs + i];
            }
        }
        Ok(Dense {
            inputs,
            outputs,
            w,
            b: r.f32s(outputs)?,
        })
    }

    fn forward(&self, x: &[f32], y: &mut [f32], relu: bool) {
        y[..self.outputs].copy_from_slice(&self.b);
        for (i, &xi) in x[..self.inputs].iter().enumerate() {
            // Observations are mostly zeros; adding 0 * w leaves every sum unchanged.
            if xi == 0.0 {
                continue;
            }
            let row = &self.w[i * self.outputs..(i + 1) * self.outputs];
            for (yo, &w) in y[..self.outputs].iter_mut().zip(row) {
                *yo += w * xi;
            }
        }
        if relu {
            for v in &mut y[..self.outputs] {
                *v = v.max(0.0);
            }
        }
    }
}

/// A loaded policy.
#[derive(Clone, Debug, PartialEq)]
pub struct Policy {
    trunk: Vec<Dense>,
    logits: Dense,
    heads: [usize; 3],
    move_bins: Vec<i16>,
    turn_bins: Vec<i16>,
    /// Observation layout the policy reads: 1 or 2.
    pub obs_version: u32,
    /// The trainer's description of the checkpoint (JSON text).
    pub meta: String,
}

/// Width of observation `version`, if this build encodes it.
pub fn obs_dim(version: u32) -> Option<usize> {
    match version {
        1 => Some(obs_v1::OBS_DIM),
        obs::OBS_VERSION => Some(obs::OBS_DIM),
        _ => None,
    }
}

/// Working memory for [`Policy::act`].
#[derive(Clone, Debug, Default)]
pub struct Scratch {
    obs: Vec<f32>,
    a: Vec<f32>,
    b: Vec<f32>,
}

impl Policy {
    pub fn decode(bytes: &[u8]) -> Result<Policy, String> {
        let mut r = Reader { b: bytes, at: 0 };
        if r.take(8)? != MAGIC {
            return Err("not a policy file".into());
        }
        let format = r.u32()?;
        if format != FORMAT {
            return Err(format!("policy format {format}, expected {FORMAT}"));
        }
        let obs_version = r.u32()?;
        let Some(want) = obs_dim(obs_version) else {
            return Err(format!(
                "policy reads observation v{obs_version}; this build encodes v1 and v{}",
                obs::OBS_VERSION
            ));
        };
        let obs_dim = r.u32()? as usize;
        if obs_dim != want {
            return Err(format!(
                "policy expects {obs_dim} inputs, observation v{obs_version} has {want}"
            ));
        }
        let hidden = r.u32()? as usize;
        let layers = r.u32()? as usize;
        if hidden == 0 || hidden > 4096 || layers == 0 || layers > 16 {
            return Err(format!("unsupported trunk: {layers} layers of {hidden}"));
        }
        if r.u32()? != 3 {
            return Err("expected three heads (move, turn, fire)".into());
        }
        let heads = [r.u32()? as usize, r.u32()? as usize, r.u32()? as usize];
        let move_bins = r.bins()?;
        let turn_bins = r.bins()?;
        if move_bins.len() != heads[0] || turn_bins.len() != heads[1] || heads[2] != 2 {
            return Err("head sizes do not match the action bins".into());
        }
        let range = -(INPUT_LEVELS as i16)..=INPUT_LEVELS as i16;
        if !move_bins
            .iter()
            .chain(&turn_bins)
            .all(|v| range.contains(v))
        {
            return Err("action bin out of range".into());
        }
        let meta_len = r.u32()? as usize;
        let meta = String::from_utf8_lossy(r.take(meta_len)?).to_string();
        let mut trunk = Vec::with_capacity(layers);
        let mut width = obs_dim;
        for _ in 0..layers {
            trunk.push(Dense::read(&mut r, width, hidden)?);
            width = hidden;
        }
        let logits = Dense::read(&mut r, hidden, heads.iter().sum())?;
        if r.at != bytes.len() {
            return Err("trailing bytes".into());
        }
        let all = trunk.iter().chain([&logits]);
        if !all
            .flat_map(|d| d.w.iter().chain(&d.b))
            .all(|v| v.is_finite())
        {
            return Err("weights are not all finite".into());
        }
        Ok(Policy {
            trunk,
            logits,
            heads,
            move_bins,
            turn_bins,
            obs_version,
            meta,
        })
    }

    /// The most likely action for an encoded observation.
    pub fn act_on(&self, obs: &[f32], s: &mut Scratch) -> Input {
        let width = self.trunk[0].outputs.max(self.logits.outputs);
        s.a.resize(width, 0.0);
        s.b.resize(width, 0.0);
        self.trunk[0].forward(obs, &mut s.a, true);
        for layer in &self.trunk[1..] {
            layer.forward(&s.a, &mut s.b, true);
            core::mem::swap(&mut s.a, &mut s.b);
        }
        self.logits.forward(&s.a, &mut s.b, false);
        let logits = &s.b[..self.logits.outputs];
        let (m, rest) = logits.split_at(self.heads[0]);
        let (t, f) = rest.split_at(self.heads[1]);
        let fire = argmax(f) == 1;
        Input {
            mv: self.move_bins[argmax(m)],
            turn: self.turn_bins[argmax(t)],
            fire,
            hold: fire,
        }
    }

    /// The action of `seat` in `world`.
    pub fn act(&self, world: &World, nav: &mut NavCache, seat: usize, s: &mut Scratch) -> Input {
        let mut o = core::mem::take(&mut s.obs);
        if self.obs_version == 1 {
            o.resize(obs_v1::OBS_DIM, 0.0);
            obs_v1::encode(world, nav, seat, &mut o);
        } else {
            o.resize(obs::OBS_DIM, 0.0);
            obs::encode(world, nav, seat, &mut o);
        }
        let input = self.act_on(&o, s);
        s.obs = o;
        input
    }
}

/// The first index of the largest value (ties go to the lower index, as `argmax` does).
fn argmax(v: &[f32]) -> usize {
    let mut best = 0;
    for (i, &x) in v.iter().enumerate() {
        if x > v[best] {
            best = i;
        }
    }
    best
}

/// A policy driving one seat, with the decision cadence of the built-in bot: it decides
/// on decision ticks ([`decides_now`]) and holds its input otherwise (fire only once).
#[derive(Default)]
pub struct PolicyBot {
    nav: NavCache,
    scratch: Scratch,
}

impl PolicyBot {
    pub fn decide(&mut self, policy: &Policy, world: &World, seat: usize) -> Input {
        policy.act(world, &mut self.nav, seat, &mut self.scratch)
    }

    /// True when a decision is due this tick.
    pub fn due(world: &World) -> bool {
        decides_now(world)
    }
}

struct Reader<'a> {
    b: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let end = self.at.checked_add(n).ok_or("length overflow")?;
        let s = self
            .b
            .get(self.at..end)
            .ok_or_else(|| String::from("truncated policy file"))?;
        self.at = end;
        Ok(s)
    }
    fn u32(&mut self) -> Result<u32, String> {
        let s = self.take(4)?;
        Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
    }
    fn bins(&mut self) -> Result<Vec<i16>, String> {
        let n = self.u32()? as usize;
        if n == 0 || n > 64 {
            return Err(format!("{n} action bins"));
        }
        let s = self.take(2 * n)?;
        Ok(s.as_chunks::<2>()
            .0
            .iter()
            .map(|c| i16::from_le_bytes(*c))
            .collect())
    }
    fn f32s(&mut self, n: usize) -> Result<Vec<f32>, String> {
        let s = self.take(n.checked_mul(4).ok_or("length overflow")?)?;
        Ok(s.as_chunks::<4>()
            .0
            .iter()
            .map(|c| f32::from_le_bytes(*c))
            .collect())
    }
}

/// Writes a policy file; the trainer writes the same layout from Python. Used by tests and
/// tools that build small policies.
pub fn encode(
    hidden: usize,
    layers: &[(&[f32], &[f32])],
    logits: (&[f32], &[f32]),
    heads: [usize; 3],
    move_bins: &[i16],
    turn_bins: &[i16],
    meta: &str,
) -> Vec<u8> {
    let mut b = Vec::new();
    let u = |b: &mut Vec<u8>, v: u32| b.extend_from_slice(&v.to_le_bytes());
    b.extend_from_slice(MAGIC);
    u(&mut b, FORMAT);
    u(&mut b, obs::OBS_VERSION);
    u(&mut b, obs::OBS_DIM as u32);
    u(&mut b, hidden as u32);
    u(&mut b, layers.len() as u32);
    u(&mut b, 3);
    for h in heads {
        u(&mut b, h as u32);
    }
    for bins in [move_bins, turn_bins] {
        u(&mut b, bins.len() as u32);
        for v in bins {
            b.extend_from_slice(&v.to_le_bytes());
        }
    }
    u(&mut b, meta.len() as u32);
    b.extend_from_slice(meta.as_bytes());
    for (w, bias) in layers.iter().copied().chain([logits]) {
        for v in w.iter().chain(bias) {
            b.extend_from_slice(&v.to_le_bytes());
        }
    }
    b
}
