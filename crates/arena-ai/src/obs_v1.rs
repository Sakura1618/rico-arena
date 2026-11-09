//! Observation encoder, layout version 1, kept unchanged so that policies trained on it
//! (M3) still play. The layout is documented in `docs/ai/observation-v1.md`; [`LAYOUT`]
//! lists the sections. It knows nothing of weapons: with weapons on it sees only the 20
//! nearest projectiles, as if they were bullets. New policies use [`crate::obs`].
//!
//! Positions and directions are given in the observer's own frame: `forward` along its
//! barrel, `side` 90 degrees clockwise on screen (positive angles turn toward +y). Lengths
//! are in cells divided by 8 unless noted. Everything is computed in integers and
//! converted to `f32` on write, so the same state always encodes to the same bits.

use arena_core::params::{
    BULLET_LIFETIME, BULLET_MAX_ALIVE, BULLET_RADIUS, BULLET_SPEED, CELL, DM_DURATION, DM_OVERTIME,
    DM_RESPAWN_DELAY, END_DELAY, ROUND_TIMEOUT,
};
use arena_core::trig::{cos, sin};
use arena_core::world::{Mode, Phase, World, MAX_TANKS};

use crate::los;
use crate::nav::{self, NavCache, FAR};

pub const OBS_VERSION: u32 = 1;

/// Radius, in cells, of the wall window around the observer's cell.
pub const WINDOW: i32 = 3;
const SPAN: i32 = 2 * WINDOW + 1;

pub const SELF_DIM: usize = 19;
pub const WALL_DIM: usize = (2 * (SPAN + 1) * SPAN + SPAN * SPAN) as usize;
pub const TANK_SLOTS: usize = MAX_TANKS - 1;
pub const TANK_DIM: usize = 17;
/// The kernel's bullet capacity when this layout was made (4 seats x 5 bullets).
pub const BULLET_SLOTS: usize = 20;
pub const BULLET_DIM: usize = 12;

pub const SELF_AT: usize = 0;
pub const WALL_AT: usize = SELF_AT + SELF_DIM;
pub const TANK_AT: usize = WALL_AT + WALL_DIM;
pub const BULLET_AT: usize = TANK_AT + TANK_SLOTS * TANK_DIM;
pub const OBS_DIM: usize = BULLET_AT + BULLET_SLOTS * BULLET_DIM;

/// Sections as (name, offset, slots, slot width).
pub const LAYOUT: [(&str, usize, usize, usize); 4] = [
    ("self", SELF_AT, 1, SELF_DIM),
    ("walls", WALL_AT, 1, WALL_DIM),
    ("tanks", TANK_AT, TANK_SLOTS, TANK_DIM),
    ("bullets", BULLET_AT, BULLET_SLOTS, BULLET_DIM),
];

const ONE: i64 = 1 << 20;
const _: () = assert!(CELL as i64 == ONE);
/// Converts both trig values and kernel lengths (CELL == 2^20) to plain numbers.
const UNIT: f32 = 1.0 / ONE as f32;
/// Lengths in eighths of the kernel's 8-cell scale.
const POS: f32 = UNIT / 8.0;

#[inline]
fn flag(b: bool) -> f32 {
    b as u8 as f32
}

/// (dx, dy) rotated into a frame whose forward axis has direction (c, s) * 2^-20.
#[inline]
fn to_frame(dx: i64, dy: i64, c: i64, s: i64) -> (i64, i64) {
    ((dx * c + dy * s) / ONE, (dy * c - dx * s) / ONE)
}

#[inline]
fn len(x: i64, y: i64) -> i64 {
    ((x * x + y * y) as u64).isqrt() as i64
}

/// `n` bits of `word` starting at bit `from` (which may be negative: missing bits are 0).
#[inline]
fn bits(word: u32, from: i32, n: i32, out: &mut [f32]) {
    let w = if from >= 0 {
        word.checked_shr(from as u32).unwrap_or(0)
    } else {
        word << (-from) as u32
    };
    for (i, o) in out.iter_mut().enumerate().take(n as usize) {
        *o = ((w >> i) & 1) as f32;
    }
}

fn own_bullets(world: &World, seat: usize) -> i32 {
    world
        .bullets()
        .iter()
        .filter(|b| b.owner as usize == seat)
        .count() as i32
}

/// Writes the observation of `seat` into `out` (length [`OBS_DIM`]).
pub fn encode(world: &World, nav: &mut NavCache, seat: usize, out: &mut [f32]) {
    assert_eq!(out.len(), OBS_DIM);
    out.fill(0.0);
    let map = world.map();
    let tanks = world.tanks();
    let n = tanks.len();
    let me = tanks[seat];
    let (c, s) = (cos(me.angle) as i64, sin(me.angle) as i64);
    let mode = world.config().mode;
    let here = nav::cell_at(map, me.x, me.y);

    // Self.
    let o = &mut out[SELF_AT..SELF_AT + SELF_DIM];
    o[0] = flag(me.alive);
    o[1] = me.x as f32 / map.width() as f32;
    o[2] = me.y as f32 / map.height() as f32;
    o[3] = c as f32 * UNIT;
    o[4] = s as f32 * UNIT;
    o[5] = own_bullets(world, seat) as f32 / BULLET_MAX_ALIVE as f32;
    o[6] = (me.x % CELL) as f32 * UNIT - 0.5;
    o[7] = (me.y % CELL) as f32 * UNIT - 0.5;
    let phase = world.phase();
    o[8] = flag(matches!(phase, Phase::Playing | Phase::Overtime));
    o[9] = if phase == Phase::EndDelay {
        world.timer() as f32 / END_DELAY as f32
    } else {
        0.0
    };
    let limit = if mode == Mode::Deathmatch {
        DM_DURATION
    } else {
        ROUND_TIMEOUT
    };
    o[10] = world.play_ticks() as f32 / limit as f32
        + world.overtime_ticks() as f32 / DM_OVERTIME as f32;
    o[11] = me.respawn as f32 / DM_RESPAWN_DELAY as f32;
    o[12] = (me.score as f32 / 10.0).clamp(-3.0, 3.0);
    o[13 + mode as usize] = 1.0;
    o[17] = map.cols as f32 / 16.0;
    o[18] = map.rows as f32 / 16.0;

    // Wall window, world-aligned around the observer's cell: horizontal grid lines, then
    // vertical grid lines, then which cells belong to the arena.
    let (c0, r0) = (here.0 - WINDOW, here.1 - WINDOW);
    let mut k = WALL_AT;
    for r in r0..r0 + SPAN + 1 {
        if (0..=map.rows).contains(&r) {
            bits(
                map.hwall[r as usize],
                c0,
                SPAN,
                &mut out[k..k + SPAN as usize],
            );
        }
        k += SPAN as usize;
    }
    for r in r0..r0 + SPAN {
        if (0..map.rows).contains(&r) {
            bits(
                map.vwall[r as usize],
                c0,
                SPAN + 1,
                &mut out[k..k + SPAN as usize + 1],
            );
        }
        k += SPAN as usize + 1;
    }
    for r in r0..r0 + SPAN {
        if (0..map.rows).contains(&r) {
            bits(
                map.active[r as usize],
                c0,
                SPAN,
                &mut out[k..k + SPAN as usize],
            );
        }
        k += SPAN as usize;
    }
    debug_assert_eq!(k, TANK_AT);

    // Other tanks, in seat order after the observer.
    for slot in 0..TANK_SLOTS.min(n - 1) {
        let j = (seat + 1 + slot) % n;
        let t = tanks[j];
        let o = &mut out[TANK_AT + slot * TANK_DIM..TANK_AT + (slot + 1) * TANK_DIM];
        let (dx, dy) = ((t.x - me.x) as i64, (t.y - me.y) as i64);
        let (f, l) = to_frame(dx, dy, c, s);
        let d = len(dx, dy);
        o[0] = 1.0;
        o[1] = flag(t.alive);
        o[2] = flag(t.side != me.side);
        o[3] = f as f32 * POS;
        o[4] = l as f32 * POS;
        o[5] = d as f32 * POS;
        let rel = t.angle.wrapping_sub(me.angle);
        o[6] = cos(rel) as f32 * UNIT;
        o[7] = sin(rel) as f32 * UNIT;
        // Where the observer sits in the other tank's frame: is it being aimed at?
        let (tf, tl) = to_frame(-dx, -dy, cos(t.angle) as i64, sin(t.angle) as i64);
        o[8] = tf as f32 * POS;
        o[9] = tl as f32 * POS;
        o[10] = 1.0;
        if t.alive && me.alive {
            let there = nav::cell_at(map, t.x, t.y);
            let field = nav.field(map, j, there);
            let steps = field[nav::index(here.0, here.1)];
            if steps != FAR {
                o[10] = steps as f32 / 16.0;
            }
            let goal = match nav::step_toward(map, field, here) {
                Some(k) => nav::cell_center(here.0 + nav::DIRS[k].0, here.1 + nav::DIRS[k].1),
                None => (t.x, t.y),
            };
            let (gf, gl) = to_frame((goal.0 - me.x) as i64, (goal.1 - me.y) as i64, c, s);
            o[11] = gf as f32 * POS;
            o[12] = gl as f32 * POS;
            o[13] = flag(los::clear(map, me.x, me.y, t.x, t.y, BULLET_RADIUS));
        }
        o[14] = own_bullets(world, j) as f32 / BULLET_MAX_ALIVE as f32;
        o[15] = t.respawn as f32 / DM_RESPAWN_DELAY as f32;
        o[16] = (t.score as f32 / 10.0).clamp(-3.0, 3.0);
    }

    // Bullets, nearest first (ties by slot).
    let bullets = world.bullets();
    let mut order = [0u16; arena_core::world::MAX_BULLETS];
    let mut d2 = [0i64; arena_core::world::MAX_BULLETS];
    for (i, b) in bullets.iter().enumerate() {
        let (px, py) = ((b.x - me.x) as i64, (b.y - me.y) as i64);
        d2[i] = px * px + py * py;
        let mut k = i;
        while k > 0 && d2[order[k - 1] as usize] > d2[i] {
            order[k] = order[k - 1];
            k -= 1;
        }
        order[k] = i as u16;
    }
    for (slot, &i) in order[..bullets.len().min(BULLET_SLOTS)].iter().enumerate() {
        let b = bullets[i as usize];
        let o = &mut out[BULLET_AT + slot * BULLET_DIM..BULLET_AT + (slot + 1) * BULLET_DIM];
        let (px, py) = ((b.x - me.x) as i64, (b.y - me.y) as i64);
        let (vx, vy) = (b.vx as i64, b.vy as i64);
        let (f, l) = to_frame(px, py, c, s);
        let (vf, vl) = to_frame(vx, vy, c, s);
        o[0] = 1.0;
        o[1] = f as f32 * POS;
        o[2] = l as f32 * POS;
        o[3] = vf as f32 / BULLET_SPEED as f32;
        o[4] = vl as f32 / BULLET_SPEED as f32;
        let owner = b.owner as usize;
        o[5] = flag(owner == seat);
        o[6] = flag(owner != seat && tanks[owner].side == me.side);
        o[7] = flag(b.armed);
        o[8] = b.life as f32 / BULLET_LIFETIME as f32;
        // Straight-line closest approach: when (ticks / 60, at most 2 s) and where, relative
        // to the observer in its frame (cells, clamped to 2).
        let vv = vx * vx + vy * vy;
        let pv = px * vx + py * vy;
        let t = if vv > 0 && pv < 0 {
            (-pv / vv).min(120)
        } else {
            0
        };
        o[9] = t as f32 / 60.0;
        let (mf, ml) = to_frame(px + vx * t, py + vy * t, c, s);
        o[10] = (mf as f32 * UNIT).clamp(-2.0, 2.0);
        o[11] = (ml as f32 * UNIT).clamp(-2.0, 2.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use arena_core::{Config, Input};

    #[test]
    fn layout_adds_up() {
        assert_eq!(WALL_DIM, 161);
        assert_eq!(OBS_DIM, 19 + 161 + 3 * 17 + 20 * 12);
        let mut at = 0;
        for (_, off, slots, width) in LAYOUT {
            assert_eq!(off, at);
            at += slots * width;
        }
        assert_eq!(at, OBS_DIM);
    }

    #[test]
    fn values_stay_in_range_during_play() {
        let configs = [
            Config::duel(false),
            Config::free_for_all(true),
            Config::teams(false),
            Config::deathmatch(3, false),
        ];
        let mut out = [0f32; OBS_DIM];
        for (k, config) in configs.into_iter().enumerate() {
            let mut w = World::new(config, 11 + k as u64);
            let mut nav = NavCache::default();
            let mut policy = arena_core::scenario::RandomPolicy::new(k as u64);
            for _ in 0..3000 {
                let inputs: [Input; MAX_TANKS] = policy.inputs(w.players());
                w.step(&inputs[..w.players()]);
                if w.is_over() {
                    break;
                }
                for seat in 0..w.players() {
                    encode(&w, &mut nav, seat, &mut out);
                    for (i, v) in out.iter().enumerate() {
                        assert!(v.is_finite() && v.abs() <= 3.0, "obs[{i}] = {v}");
                    }
                }
            }
        }
    }

    #[test]
    fn duel_seats_see_each_other_symmetrically() {
        let w = World::new(Config::duel(true), 5);
        let mut nav = NavCache::default();
        let (mut a, mut b) = ([0f32; OBS_DIM], [0f32; OBS_DIM]);
        encode(&w, &mut nav, 0, &mut a);
        encode(&w, &mut nav, 1, &mut b);
        // On a center-symmetric map with paired spawns the relative views agree.
        let t = TANK_AT;
        for i in [3, 4, 5, 10, 13] {
            assert_eq!(a[t + i], b[t + i], "tank feature {i}");
        }
    }
}
