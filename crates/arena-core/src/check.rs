//! Invariant checks and symmetry transforms (R-INV-001 .. R-INV-004).
//!
//! The checks scan every wall of the map instead of the kernel's local wall queries, so a
//! bug in those queries cannot hide itself.

use crate::geom::{self, obb_box_overlap, tank_parts};
use crate::params::{BULLET_SPEED, MAX_TANK_STEP};
use crate::world::{Bullet, Events, Input, World, MAX_TANKS};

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
    let lo = (BULLET_SPEED as i64 - 2).pow(2);
    let hi = (BULLET_SPEED as i64 + 1).pow(2);
    for b in w.bullets() {
        if b.x <= 0 || b.y <= 0 || b.x >= map.width() || b.y >= map.height() {
            return Err(Violation::OutOfArena);
        }
        let mut bad = false;
        map.for_each_wall(|wb| bad |= geom::bullet_in_wall(b.x, b.y, &wb));
        if bad {
            return Err(Violation::BulletInWall { id: b.id });
        }
        let v2 = (b.vx as i64).pow(2) + (b.vy as i64).pow(2);
        if v2 < lo || v2 > hi {
            return Err(Violation::BulletSpeed { id: b.id });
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

/// The state with bullets sorted and their ids cleared: bullets fired in the same tick are
/// numbered in seat order, so seat permutations renumber them.
pub fn normalized(w: &World) -> World {
    let mut m = w.clone();
    for b in m.bullets.iter_mut().take(m.nb) {
        b.id = 0;
    }
    let key = |b: &Bullet| (b.x, b.y, b.vx, b.vy, b.life, b.owner, b.armed, b.bounced);
    m.bullets[..w.nb].sort_unstable_by_key(key);
    m
}
