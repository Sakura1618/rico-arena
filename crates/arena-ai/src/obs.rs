//! Observation encoder, layout version 2: version 1 plus weapons, crates and mines. The
//! layout is documented in `docs/ai/observation-v2.md`; [`LAYOUT`] lists the sections.
//!
//! Positions and directions are given in the observer's own frame: `forward` along its
//! barrel, `side` 90 degrees clockwise on screen (positive angles turn toward +y). Lengths
//! are in cells divided by 8 unless noted. Everything is computed in integers and
//! converted to `f32` on write, so the same state always encodes to the same bits.
//!
//! Only what a player sees on screen is encoded (R-AI-003): hidden mines are left out.

use arena_core::params::{
    BULLET_LIFETIME, BULLET_MAX_ALIVE, BULLET_RADIUS, BULLET_SPEED, CELL, DM_DURATION, DM_OVERTIME,
    DM_RESPAWN_DELAY, END_DELAY, GATLING_LIFETIME, GATLING_SPINUP, LASER_FREEZE, LASER_LIFETIME,
    MINE_FRAGMENT_LIFETIME, MISSILE_LIFETIME, ROUND_TIMEOUT, SHIELD_DURATION, SHOTGUN_COOLDOWN,
    SHOTGUN_LIFETIME, TWIN_LIFETIME,
};
use arena_core::trig::{cos, sin};
use arena_core::world::{
    mine, shot, weapon, weapon_ammo, Mode, Phase, World, HOLD, MAX_CRATES, MAX_TANKS,
};

use crate::los;
use crate::nav::{self, NavCache, FAR};

pub const OBS_VERSION: u32 = 2;

/// Radius, in cells, of the wall window around the observer's cell.
pub const WINDOW: i32 = 3;
const SPAN: i32 = 2 * WINDOW + 1;
/// Weapon kinds, one-hot encoded (weapon codes 1..=7).
const KINDS: usize = weapon::KINDS as usize;
/// Projectile kinds, one-hot encoded (shot codes 0..=6).
const SHOTS: usize = 7;

pub const SELF_DIM: usize = 19 + KINDS + 7;
pub const WALL_DIM: usize = (2 * (SPAN + 1) * SPAN + SPAN * SPAN) as usize;
pub const TANK_SLOTS: usize = MAX_TANKS - 1;
pub const TANK_DIM: usize = 17 + KINDS + 1;
/// The nearest projectiles are encoded; farther ones are left out.
pub const BULLET_SLOTS: usize = 32;
pub const BULLET_DIM: usize = 13 + SHOTS;
pub const CRATE_SLOTS: usize = MAX_CRATES;
pub const CRATE_DIM: usize = 5 + KINDS;
/// The nearest visible mines are encoded.
pub const MINE_SLOTS: usize = 8;
pub const MINE_DIM: usize = 6;

pub const SELF_AT: usize = 0;
pub const WALL_AT: usize = SELF_AT + SELF_DIM;
pub const TANK_AT: usize = WALL_AT + WALL_DIM;
pub const BULLET_AT: usize = TANK_AT + TANK_SLOTS * TANK_DIM;
pub const CRATE_AT: usize = BULLET_AT + BULLET_SLOTS * BULLET_DIM;
pub const MINE_AT: usize = CRATE_AT + CRATE_SLOTS * CRATE_DIM;
pub const OBS_DIM: usize = MINE_AT + MINE_SLOTS * MINE_DIM;

/// Sections as (name, offset, slots, slot width).
pub const LAYOUT: [(&str, usize, usize, usize); 6] = [
    ("self", SELF_AT, 1, SELF_DIM),
    ("walls", WALL_AT, 1, WALL_DIM),
    ("tanks", TANK_AT, TANK_SLOTS, TANK_DIM),
    ("bullets", BULLET_AT, BULLET_SLOTS, BULLET_DIM),
    ("crates", CRATE_AT, CRATE_SLOTS, CRATE_DIM),
    ("mines", MINE_AT, MINE_SLOTS, MINE_DIM),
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

/// Normal bullets of `seat` in flight (the 5-bullet cap counts only these, R-FIRE-003).
fn own_bullets(world: &World, seat: usize) -> i32 {
    world
        .bullets()
        .iter()
        .filter(|b| b.owner as usize == seat && b.kind == shot::BULLET)
        .count() as i32
}

fn lifetime(kind: u8) -> i32 {
    match kind {
        shot::TWIN => TWIN_LIFETIME,
        shot::PELLET => SHOTGUN_LIFETIME,
        shot::GATLING => GATLING_LIFETIME,
        shot::LASER => LASER_LIFETIME,
        shot::MISSILE => MISSILE_LIFETIME,
        shot::FRAGMENT => MINE_FRAGMENT_LIFETIME,
        _ => BULLET_LIFETIME,
    }
}

/// One-hot of a weapon code into `out[..KINDS]` (nothing for no weapon).
#[inline]
fn weapon_hot(w: u8, out: &mut [f32]) {
    if (1..=weapon::KINDS).contains(&w) {
        out[w as usize - 1] = 1.0;
    }
}

/// The (up to) `K` items with the smallest keys, ascending, ties by index: the first `K`
/// of a stable sort by key, without sorting or storing the rest. Items come as (index,
/// key) in index order. Returns the indices and how many there are.
fn nearest_k<const K: usize>(items: impl Iterator<Item = (u16, i64)>) -> ([u16; K], usize) {
    let mut keys = [0i64; K];
    let mut order = [0u16; K];
    let mut n = 0;
    for (i, key) in items {
        if n == K && keys[K - 1] <= key {
            continue;
        }
        // Later items go after earlier ones with the same key.
        let mut k = n.min(K - 1);
        while k > 0 && keys[k - 1] > key {
            keys[k] = keys[k - 1];
            order[k] = order[k - 1];
            k -= 1;
        }
        keys[k] = key;
        order[k] = i;
        n = (n + 1).min(K);
    }
    (order, n)
}

/// Indices of `n` items sorted by key, ascending, ties by index (insertion sort).
fn nearest<const N: usize>(keys: &[i64]) -> [u16; N] {
    let mut order = [0u16; N];
    for i in 0..keys.len() {
        let mut k = i;
        while k > 0 && keys[order[k - 1] as usize] > keys[i] {
            order[k] = order[k - 1];
            k -= 1;
        }
        order[k] = i as u16;
    }
    order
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
    // Weapons (R-WPN-001): the one in use, how many are stored, its uses left, timers.
    let a = me.arms;
    weapon_hot(a.head(), &mut o[19..19 + KINDS]);
    let w = 19 + KINDS;
    o[w] = a.count() as f32 / HOLD as f32;
    let full = weapon_ammo(a.head()).max(1);
    o[w + 1] = a.ammo[0] as f32 / full as f32;
    o[w + 2] = a.shield as f32 / SHIELD_DURATION as f32;
    o[w + 3] = a.freeze as f32 / LASER_FREEZE as f32;
    o[w + 4] = a.cooldown as f32 / SHOTGUN_COOLDOWN as f32;
    o[w + 5] = (a.gun as i32).min(3 * GATLING_SPINUP) as f32 / (3 * GATLING_SPINUP) as f32;
    o[w + 6] = flag(world.config().weapons);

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
        // Its weapon in use (the turret shows it) and its shield.
        weapon_hot(t.arms.head(), &mut o[17..17 + KINDS]);
        o[17 + KINDS] = t.arms.shield as f32 / SHIELD_DURATION as f32;
    }

    // Projectiles, nearest first (ties by slot).
    let bullets = world.bullets();
    let (order, nb) = nearest_k::<BULLET_SLOTS>(bullets.iter().enumerate().map(|(i, b)| {
        let (px, py) = ((b.x - me.x) as i64, (b.y - me.y) as i64);
        (i as u16, px * px + py * py)
    }));
    for (slot, &i) in order[..nb].iter().enumerate() {
        let b = bullets[i as usize];
        let o = &mut out[BULLET_AT + slot * BULLET_DIM..BULLET_AT + (slot + 1) * BULLET_DIM];
        let (px, py) = ((b.x - me.x) as i64, (b.y - me.y) as i64);
        let (vx, vy) = (b.vx as i64, b.vy as i64);
        let (f, l) = to_frame(px, py, c, s);
        let (vf, vl) = to_frame(vx, vy, c, s);
        let speed = len(vx, vy).max(1);
        o[0] = 1.0;
        o[1] = f as f32 * POS;
        o[2] = l as f32 * POS;
        o[3] = vf as f32 / speed as f32;
        o[4] = vl as f32 / speed as f32;
        let owner = b.owner as usize;
        o[5] = flag(owner == seat);
        o[6] = flag(owner != seat && tanks[owner].side == me.side);
        o[7] = flag(b.armed);
        o[8] = b.life as f32 / lifetime(b.kind) as f32;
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
        // Speed in bullet speeds, scaled down (the laser is 10).
        o[12] = speed as f32 / BULLET_SPEED as f32 / 4.0;
        o[13 + b.kind as usize] = 1.0;
    }

    // Crates, nearest by straight distance (ties by slot).
    let crates = world.crates();
    let mut cd = [0i64; MAX_CRATES];
    for (i, k) in crates.iter().enumerate() {
        let (x, y) = k.pos();
        let (dx, dy) = ((x - me.x) as i64, (y - me.y) as i64);
        cd[i] = dx * dx + dy * dy;
    }
    let order = nearest::<MAX_CRATES>(&cd[..crates.len()]);
    let mut steps_from_here = None;
    for (slot, &i) in order[..crates.len().min(CRATE_SLOTS)].iter().enumerate() {
        let k = crates[i as usize];
        let (x, y) = k.pos();
        let o = &mut out[CRATE_AT + slot * CRATE_DIM..CRATE_AT + (slot + 1) * CRATE_DIM];
        let (dx, dy) = ((x - me.x) as i64, (y - me.y) as i64);
        let (f, l) = to_frame(dx, dy, c, s);
        o[0] = 1.0;
        o[1] = f as f32 * POS;
        o[2] = l as f32 * POS;
        o[3] = len(dx, dy) as f32 * POS;
        let steps = steps_from_here.get_or_insert_with(|| {
            let mut d = [FAR; nav::GRID];
            nav::bfs(map, here, &mut d);
            d
        })[nav::index(k.col as i32, k.row as i32)];
        o[4] = if steps == FAR {
            1.0
        } else {
            steps as f32 / 16.0
        };
        weapon_hot(k.weapon, &mut o[5..5 + KINDS]);
    }

    // Visible mines, nearest first (ties by slot); hidden ones are not on screen.
    let visible = world
        .mines()
        .iter()
        .enumerate()
        .filter(|(_, m)| m.visible());
    let (order, nm) = nearest_k::<MINE_SLOTS>(visible.map(|(i, m)| {
        let (dx, dy) = ((m.x - me.x) as i64, (m.y - me.y) as i64);
        (i as u16, dx * dx + dy * dy)
    }));
    for (slot, &k) in order[..nm].iter().enumerate() {
        let m = world.mines()[k as usize];
        let o = &mut out[MINE_AT + slot * MINE_DIM..MINE_AT + (slot + 1) * MINE_DIM];
        let (dx, dy) = ((m.x - me.x) as i64, (m.y - me.y) as i64);
        let (f, l) = to_frame(dx, dy, c, s);
        o[0] = 1.0;
        o[1] = f as f32 * POS;
        o[2] = l as f32 * POS;
        o[3] = len(dx, dy) as f32 * POS;
        o[4] = flag(m.owner as usize == seat);
        o[5] = flag(m.state == mine::TRIGGERED);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use arena_core::{Config, Input};

    #[test]
    fn nearest_k_is_the_head_of_the_stable_sort() {
        // Keys with many ties, lengths below, at and far above K.
        let mut x = 12_345u32;
        for len in [0usize, 1, 5, 8, 9, 31, 32, 33, 100, 384] {
            for _ in 0..50 {
                let keys: [i64; 384] = core::array::from_fn(|_| {
                    x = x.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                    (x >> 16) as i64 % 7
                });
                let keys = &keys[..len];
                let all = nearest::<384>(keys);
                let items = keys.iter().enumerate().map(|(i, &k)| (i as u16, k));
                let (head, n) = nearest_k::<BULLET_SLOTS>(items.clone());
                assert_eq!(n, len.min(BULLET_SLOTS));
                assert_eq!(head[..n], all[..n]);
                let (head, n) = nearest_k::<MINE_SLOTS>(items);
                assert_eq!(n, len.min(MINE_SLOTS));
                assert_eq!(head[..n], all[..n]);
            }
        }
    }

    /// Where each v1 dimension sits in v2. Without crates, v2 holds the v1 observation
    /// bit for bit at these positions (the rest is zero or weapon state), which lets a v1
    /// policy's weights be carried over to a v2 network.
    pub(crate) fn v1_position(i: usize) -> usize {
        use crate::obs_v1 as v1;
        if i < v1::WALL_AT {
            i
        } else if i < v1::TANK_AT {
            WALL_AT + (i - v1::WALL_AT)
        } else if i < v1::BULLET_AT {
            let (slot, d) = (
                (i - v1::TANK_AT) / v1::TANK_DIM,
                (i - v1::TANK_AT) % v1::TANK_DIM,
            );
            TANK_AT + slot * TANK_DIM + d
        } else {
            let (slot, d) = (
                (i - v1::BULLET_AT) / v1::BULLET_DIM,
                (i - v1::BULLET_AT) % v1::BULLET_DIM,
            );
            BULLET_AT + slot * BULLET_DIM + d
        }
    }

    #[test]
    fn v2_holds_v1_without_crates() {
        use crate::obs_v1 as v1;
        let configs = [
            Config::duel(false),
            Config::duel(true),
            Config::free_for_all(false),
            Config::teams(true),
            Config::deathmatch(4, false),
        ];
        let (mut a, mut b) = ([0f32; v1::OBS_DIM], [0f32; OBS_DIM]);
        let (mut checked, mut bullets) = (0, 0);
        for (k, config) in configs.into_iter().enumerate() {
            let mut w = World::new(config, 40 + k as u64);
            let (mut nav1, mut nav2) = (NavCache::default(), NavCache::default());
            let mut policy = arena_core::scenario::RandomPolicy::with_fire_odds(k as u64, 8);
            for _ in 0..2000 {
                let inputs: [Input; MAX_TANKS] = policy.inputs(w.players());
                w.step(&inputs[..w.players()]);
                if w.is_over() {
                    break;
                }
                for seat in 0..w.players() {
                    v1::encode(&w, &mut nav1, seat, &mut a);
                    encode(&w, &mut nav2, seat, &mut b);
                    for (i, &x) in a.iter().enumerate() {
                        let j = v1_position(i);
                        // A bullet's direction: v1 divides by the bullet speed, v2 by its
                        // length, which differ by the rounding of the integer velocity.
                        let direction = i >= v1::BULLET_AT
                            && matches!((i - v1::BULLET_AT) % v1::BULLET_DIM, 3 | 4);
                        if direction {
                            assert!((x - b[j]).abs() < 1e-3, "v1[{i}] = {x}, v2[{j}] = {}", b[j]);
                        } else {
                            assert_eq!(
                                x.to_bits(),
                                b[j].to_bits(),
                                "v1[{i}] = {x}, v2[{j}] = {}",
                                b[j]
                            );
                        }
                    }
                    checked += 1;
                    bullets += w.bullets().len();
                }
            }
        }
        assert!(
            checked > 5000 && bullets > 5000,
            "{checked} observations, {bullets} bullets"
        );
    }

    #[test]
    fn layout_adds_up() {
        assert_eq!(WALL_DIM, 161);
        assert_eq!(
            OBS_DIM,
            33 + 161 + 3 * 25 + 32 * 20 + 4 * 12 + 8 * 6,
            "observation v2 is {OBS_DIM} wide"
        );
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
            Config::free_for_all(true).with_weapons(true),
            Config::teams(false).with_weapons(true),
            Config::deathmatch(3, false).with_weapons(true),
            Config::duel(false).with_weapons(true),
        ];
        let mut out = [0f32; OBS_DIM];
        for (k, config) in configs.into_iter().enumerate() {
            let mut w = World::new(config, 11 + k as u64);
            arena_core::scenario::seed_crates(&mut w, k as u64, true);
            let mut nav = NavCache::default();
            let mut policy = arena_core::scenario::RandomPolicy::with_fire_odds(k as u64, 30);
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
