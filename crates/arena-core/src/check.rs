//! Invariant checks and symmetry transforms (R-INV-001 .. R-INV-004).
//!
//! The checks scan every wall of the map instead of the kernel's local wall queries, so a
//! bug in those queries cannot hide itself.

use crate::geom::{obb_box_overlap, tank_parts};
use crate::params::*;
use crate::world::{shot, shot_radius, Bullet, Events, Input, Mine, World, MAX_TANKS};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Violation {
    /// R-TANK-013: a tank overlaps a wall at the end of a tick.
    TankInWall { seat: u8 },
    /// R-INV-001: a bullet center is inside an inflated wall.
    BulletInWall { id: u32 },
    /// R-INV-001: a bullet's speed is not its muzzle speed.
    BulletSpeed { id: u32 },
    /// R-BULLET-003: a bullet's velocity changed other than by reflection.
    BulletVelocity { id: u32 },
    /// R-TANK-012: a tank moved farther than the per-tick bound.
    TankTooFast { seat: u8, dist2: i64 },
    /// A tank or bullet left the arena rectangle.
    OutOfArena,
    /// R-WPN-009: a mine overlaps a wall.
    MineInWall { id: u32 },
    /// R-CRATE-003: a crate is off the arena or two crates share a cell.
    BadCrate,
}

/// Nominal speed range (squared length bounds) of a projectile kind, allowing for the
/// truncation of the direction (R-TANK-008).
fn speed_bounds(kind: u8) -> (i64, i64) {
    let (lo, hi) = match kind {
        shot::PELLET => (SHOTGUN_SPEED[0], SHOTGUN_SPEED[1]),
        shot::GATLING => (GATLING_SPEED, GATLING_SPEED),
        shot::LASER => (LASER_SPEED, LASER_SPEED),
        shot::MISSILE => (MISSILE_SPEED, MISSILE_SPEED),
        shot::FRAGMENT => (MINE_FRAGMENT_SPEED, MINE_FRAGMENT_SPEED),
        _ => (BULLET_SPEED, BULLET_SPEED),
    };
    ((lo as i64 - 2).pow(2), (hi as i64 + 1).pow(2))
}

/// End-of-tick invariants of a single state.
pub fn check_state(w: &World) -> Result<(), Violation> {
    let map = w.map();
    for (i, t) in w.tanks().iter().enumerate() {
        if !t.alive {
            continue;
        }
        if t.x <= 0 || t.y <= 0 || t.x >= map.width() || t.y >= map.height() {
            return Err(Violation::OutOfArena);
        }
        let parts = tank_parts(t.x, t.y, t.angle);
        let mut bad = false;
        map.for_each_wall(|b| bad |= parts.iter().any(|p| obb_box_overlap(p, &b)));
        if bad {
            return Err(Violation::TankInWall { seat: i as u8 });
        }
    }
    for b in w.bullets() {
        if b.x <= 0 || b.y <= 0 || b.x >= map.width() || b.y >= map.height() {
            return Err(Violation::OutOfArena);
        }
        let r = shot_radius(b.kind) as i64;
        let mut bad = false;
        map.for_each_wall(|wb| bad |= wb.inflate(r).contains(b.x as i64, b.y as i64));
        if bad {
            return Err(Violation::BulletInWall { id: b.id });
        }
        let (lo, hi) = speed_bounds(b.kind);
        let v2 = (b.vx as i64).pow(2) + (b.vy as i64).pow(2);
        if v2 < lo || v2 > hi {
            return Err(Violation::BulletSpeed { id: b.id });
        }
    }
    for m in w.mines() {
        if m.x <= 0 || m.y <= 0 || m.x >= map.width() || m.y >= map.height() {
            return Err(Violation::OutOfArena);
        }
        let mut bad = false;
        map.for_each_wall(|wb| {
            bad |= wb
                .inflate(MINE_RADIUS as i64)
                .contains(m.x as i64, m.y as i64)
        });
        if bad {
            return Err(Violation::MineInWall { id: m.id });
        }
    }
    let crates = w.crates();
    for (k, c) in crates.iter().enumerate() {
        let same = crates[..k].iter().any(|o| (o.col, o.row) == (c.col, c.row));
        if !map.cell(c.col as i32, c.row as i32) || same {
            return Err(Violation::BadCrate);
        }
    }
    Ok(())
}

/// Invariants between consecutive states.
pub fn check_step(prev: &World, next: &World) -> Result<(), Violation> {
    let respawned = next.events().respawned;
    for (i, (a, b)) in prev.tanks().iter().zip(next.tanks()).enumerate() {
        if a.alive && b.alive && respawned & (1 << i) == 0 {
            let (dx, dy) = ((b.x - a.x) as i64, (b.y - a.y) as i64);
            let d2 = dx * dx + dy * dy;
            if d2 > (MAX_TANK_STEP as i64).pow(2) {
                return Err(Violation::TankTooFast {
                    seat: i as u8,
                    dist2: d2,
                });
            }
        }
    }
    for b in next.bullets() {
        if b.kind == shot::MISSILE {
            continue; // steering turns missiles (R-WPN-008); their speed is checked above
        }
        if let Some(a) = prev.bullets().iter().find(|a| a.id == b.id) {
            if a.vx.abs() != b.vx.abs() || a.vy.abs() != b.vy.abs() {
                return Err(Violation::BulletVelocity { id: b.id });
            }
        }
    }
    check_state(next)
}

/// Left-right mirror image of a state (R-INV-004).
pub fn mirror_x(w: &World) -> World {
    let mut m = w.clone();
    m.map = w.map.mirror_x();
    let width = w.map.width();
    for t in m.tanks.iter_mut() {
        t.x = width - t.x;
        t.angle = 32_768u16.wrapping_sub(t.angle);
    }
    for b in m.bullets.iter_mut().take(m.nb) {
        b.x = width - b.x;
        b.vx = -b.vx;
        if b.kind == shot::MISSILE {
            b.heading = 32_768u16.wrapping_sub(b.heading);
        }
    }
    for k in m.mines.iter_mut().take(m.nm) {
        k.x = width - k.x;
    }
    let cols = w.map.cols as u8;
    for c in m.crates.iter_mut().take(m.nc) {
        c.col = cols - 1 - c.col;
    }
    m
}

/// Top-bottom mirror image of a state.
pub fn mirror_y(w: &World) -> World {
    let mut m = w.clone();
    m.map = w.map.mirror_y();
    let height = w.map.height();
    for t in m.tanks.iter_mut() {
        t.y = height - t.y;
        t.angle = t.angle.wrapping_neg();
    }
    for b in m.bullets.iter_mut().take(m.nb) {
        b.y = height - b.y;
        b.vy = -b.vy;
        if b.kind == shot::MISSILE {
            b.heading = b.heading.wrapping_neg();
        }
    }
    for k in m.mines.iter_mut().take(m.nm) {
        k.y = height - k.y;
    }
    let rows = w.map.rows as u8;
    for c in m.crates.iter_mut().take(m.nc) {
        c.row = rows - 1 - c.row;
    }
    m
}

/// Mirrored input: either mirror reverses the sense of rotation.
pub fn mirror_input(i: Input) -> Input {
    Input { turn: -i.turn, ..i }
}

fn permute_mask(m: u8, perm: &[usize; MAX_TANKS]) -> u8 {
    let mut out = 0;
    for (i, &p) in perm.iter().enumerate() {
        if m & (1 << i) != 0 {
            out |= 1 << p;
        }
    }
    out
}

/// The same state with seat `i` moved to seat `perm[i]` (R-INV-003).
pub fn permute(w: &World, perm: &[usize; MAX_TANKS]) -> World {
    let mut m = w.clone();
    for (i, &p) in perm.iter().enumerate() {
        m.tanks[p] = w.tanks[i];
    }
    for b in m.bullets.iter_mut().take(m.nb) {
        b.owner = perm[b.owner as usize] as u8;
        b.exempt = permute_mask(b.exempt, perm);
    }
    for k in m.mines.iter_mut().take(m.nm) {
        k.owner = perm[k.owner as usize] as u8;
    }
    let e = w.events;
    m.events = Events {
        destroyed: permute_mask(e.destroyed, perm),
        fired: permute_mask(e.fired, perm),
        respawned: permute_mask(e.respawned, perm),
        killers: core::array::from_fn(|p| {
            perm.iter()
                .position(|&q| q == p)
                .map_or(0, |v| permute_mask(e.killers[v], perm))
        }),
        bounce_hits: permute_mask(e.bounce_hits, perm),
        picked: permute_mask(e.picked, perm),
        absorbed: permute_mask(e.absorbed, perm),
        ..e
    };
    m
}

pub fn permute_inputs(
    inputs: &[Input; MAX_TANKS],
    perm: &[usize; MAX_TANKS],
) -> [Input; MAX_TANKS] {
    let mut out = [Input::default(); MAX_TANKS];
    for (i, &p) in perm.iter().enumerate() {
        out[p] = inputs[i];
    }
    out
}

/// The state with bullets and mines sorted and their ids cleared: things created in the
/// same tick are numbered in seat order (and twin barrels, pellets and fragments in a fixed
/// order), so seat permutations and mirrors renumber them.
pub fn normalized(w: &World) -> World {
    let mut m = w.clone();
    for b in m.bullets.iter_mut().take(m.nb) {
        b.id = 0;
    }
    let key = |b: &Bullet| {
        (
            b.x, b.y, b.vx, b.vy, b.life, b.owner, b.kind, b.armed, b.bounced, b.heading, b.exempt,
        )
    };
    m.bullets[..w.nb].sort_unstable_by_key(key);
    for k in m.mines.iter_mut().take(m.nm) {
        k.id = 0;
    }
    let key = |k: &Mine| (k.x, k.y, k.owner, k.state, k.age);
    m.mines[..w.nm].sort_unstable_by_key(key);
    m
}
