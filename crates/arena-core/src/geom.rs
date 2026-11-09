//! Integer geometry: tank shape vs walls, tank vs tank, bullet tracing and hit timing.
//!
//! Scales: positions are in units (1 cell = 2^20). Directions `(c, s)` are cos/sin scaled by
//! 2^20. Oriented-box centers are kept scaled by 2^20 so the barrel offset stays exact.
//! Projections on rotated axes are scaled by 2^40 and computed in i128.

use crate::map::Map;
use crate::params::{
    BARREL_CENTER, BARREL_HALF_LENGTH, BARREL_HALF_WIDTH, BARREL_REACH, BULLET_RADIUS, HALF_LENGTH,
    HALF_WIDTH, ROT_PUSH_CAP, SHIELD_RADIUS, TANK_REACH, WALL_HALF,
};
use crate::trig::{cos, sin};

pub const ONE: i64 = 1 << 20;

/// Axis-aligned box: center and half extents, in units.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Aabb {
    pub x: i64,
    pub y: i64,
    pub hx: i64,
    pub hy: i64,
}

impl Aabb {
    pub const ZERO: Aabb = Aabb {
        x: 0,
        y: 0,
        hx: 0,
        hy: 0,
    };

    /// The box grown by `r` along both axes (square corners).
    #[inline]
    pub fn inflate(self, r: i64) -> Aabb {
        Aabb {
            hx: self.hx + r,
            hy: self.hy + r,
            ..self
        }
    }

    /// Strictly inside the open box.
    #[inline]
    pub fn contains(&self, x: i64, y: i64) -> bool {
        (x - self.x).abs() < self.hx && (y - self.y).abs() < self.hy
    }
}

/// Oriented box. `cx, cy` are the center times 2^20; `(c, s)` is the long axis.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Obb {
    pub cx: i64,
    pub cy: i64,
    pub c: i64,
    pub s: i64,
    pub a: i64,
    pub b: i64,
}

/// The two parts of a tank (R-TANK-001): body, then barrel.
#[inline]
pub fn tank_parts(x: i32, y: i32, angle: u16) -> [Obb; 2] {
    let c = cos(angle) as i64;
    let s = sin(angle) as i64;
    let px = x as i64 * ONE;
    let py = y as i64 * ONE;
    let off = BARREL_CENTER as i64;
    [
        Obb {
            cx: px,
            cy: py,
            c,
            s,
            a: HALF_LENGTH as i64,
            b: HALF_WIDTH as i64,
        },
        Obb {
            cx: px + off * c,
            cy: py + off * s,
            c,
            s,
            a: BARREL_HALF_LENGTH as i64,
            b: BARREL_HALF_WIDTH as i64,
        },
    ]
}

// ---- rational helpers -------------------------------------------------------------------

#[inline]
fn floor_div(n: i128, d: i128) -> i128 {
    n.div_euclid(d)
}

#[inline]
fn ceil_div(n: i128, d: i128) -> i128 {
    -((-n).div_euclid(d))
}

/// Integer t where |f0 + k t| < e, as a closed range; `None` if empty.
#[inline]
fn axis_range(f0: i128, k: i128, e: i128) -> Option<(i128, i128)> {
    if k == 0 {
        return if f0.abs() < e {
            Some((i128::MIN, i128::MAX))
        } else {
            None
        };
    }
    let (f0, k) = if k < 0 { (-f0, -k) } else { (f0, k) };
    let lo = floor_div(-e - f0, k) + 1;
    let hi = ceil_div(e - f0, k) - 1;
    if lo > hi {
        None
    } else {
        Some((lo, hi))
    }
}

// ---- oriented box vs wall box -----------------------------------------------------------

/// The four separating-axis tests of `o` translated by `t * (dx, dy)` against `w`:
/// (f0, k, e) such that the axis overlaps iff |f0 + k t| < e.
#[inline]
fn obb_box_axes(o: &Obb, w: &Aabb, dx: i64, dy: i64) -> [(i128, i128, i128); 4] {
    let (c, s) = (o.c as i128, o.s as i128);
    let (ac, as_) = (c.abs(), s.abs());
    let (a, b) = (o.a as i128, o.b as i128);
    let (hx, hy) = (w.hx as i128, w.hy as i128);
    let one = ONE as i128;
    let px = (w.x * ONE - o.cx) as i128;
    let py = (w.y * ONE - o.cy) as i128;
    let (dx, dy) = (dx as i128, dy as i128);
    let m = c * c + s * s;
    [
        (px, -dx * one, a * ac + b * as_ + hx * one),
        (py, -dy * one, a * as_ + b * ac + hy * one),
        (
            px * c + py * s,
            -(dx * c + dy * s) * one,
            a * m + (hx * ac + hy * as_) * one,
        ),
        (
            -px * s + py * c,
            -(-dx * s + dy * c) * one,
            b * m + (hx * as_ + hy * ac) * one,
        ),
    ]
}

/// Whether the open interiors of `o` and `w` overlap.
#[inline]
pub fn obb_box_overlap(o: &Obb, w: &Aabb) -> bool {
    // World axes first: cheap i64 rejection.
    let (ac, as_) = (o.c.abs(), o.s.abs());
    let px = w.x * ONE - o.cx;
    if px.abs() >= o.a * ac + o.b * as_ + w.hx * ONE {
        return false;
    }
    let py = w.y * ONE - o.cy;
    if py.abs() >= o.a * as_ + o.b * ac + w.hy * ONE {
        return false;
    }
    let axes = obb_box_axes(o, w, 0, 0);
    axes[2].0.abs() < axes[2].2 && axes[3].0.abs() < axes[3].2
}

/// Integer translations `t` along `(dx, dy)` at which `o` overlaps `w`, as a closed range.
#[inline]
fn obb_box_range(o: &Obb, w: &Aabb, dx: i64, dy: i64) -> Option<(i128, i128)> {
    let mut lo = i128::MIN;
    let mut hi = i128::MAX;
    for (f0, k, e) in obb_box_axes(o, w, dx, dy) {
        let (l, h) = axis_range(f0, k, e)?;
        lo = lo.max(l);
        hi = hi.min(h);
        if lo > hi {
            return None;
        }
    }
    Some((lo, hi))
}

fn region(map: &Map, x: i32, y: i32, extra: i64) -> crate::map::WallList {
    let r = TANK_REACH as i64 + extra;
    let (x, y) = (x as i64, y as i64);
    map.walls_in(x - r, x + r, y - r, y + r)
}

/// Whether a tank at this pose overlaps any wall.
pub fn tank_overlaps_walls(map: &Map, x: i32, y: i32, angle: u16) -> bool {
    let parts = tank_parts(x, y, angle);
    let walls = region(map, x, y, 0);
    walls
        .as_slice()
        .iter()
        .any(|w| parts.iter().any(|p| obb_box_overlap(p, w)))
}

/// How far (0 ..= dist) a tank can move along the unit axis `(dx, dy)` before its first
/// overlap with a wall (R-TANK-009).
pub fn sweep(map: &Map, x: i32, y: i32, angle: u16, dx: i64, dy: i64, dist: i64) -> i64 {
    if dist <= 0 {
        return 0;
    }
    let parts = tank_parts(x, y, angle);
    let walls = region(map, x, y, dist);
    let mut allowed = dist as i128;
    for w in walls.as_slice() {
        for p in &parts {
            if let Some((lo, hi)) = obb_box_range(p, w, dx, dy) {
                if hi < 0 || lo > allowed {
                    continue;
                }
                allowed = allowed.min((lo - 1).max(0));
            }
        }
    }
    allowed as i64
}

/// Push needed to rotate into `angle` at (x, y), or `None` if the turn is cancelled
/// (R-TANK-010).
pub fn rotation_push(map: &Map, x: i32, y: i32, angle: u16) -> Option<(i32, i32)> {
    let parts = tank_parts(x, y, angle);
    let walls = region(map, x, y, ROT_PUSH_CAP as i64);
    // Required push per direction: +x, -x, +y, -y.
    let dirs = [(1i64, 0i64), (-1, 0), (0, 1), (0, -1)];
    let mut need = [0i128; 4];
    let mut any = false;
    for w in walls.as_slice() {
        for p in &parts {
            if !obb_box_overlap(p, w) {
                continue;
            }
            any = true;
            let mut exit = [i128::MAX; 4];
            for (k, &(dx, dy)) in dirs.iter().enumerate() {
                // The pair overlaps at t = 0, so the range contains 0.
                if let Some((_, hi)) = obb_box_range(p, w, dx, dy) {
                    exit[k] = hi + 1;
                }
            }
            let min = *exit.iter().min().unwrap();
            for k in 0..4 {
                if exit[k] == min {
                    need[k] = need[k].max(min);
                }
            }
        }
    }
    if !any {
        return Some((0, 0));
    }
    if (need[0] > 0 && need[1] > 0) || (need[2] > 0 && need[3] > 0) {
        return None;
    }
    let px = need[0] - need[1];
    let py = need[2] - need[3];
    let cap = ROT_PUSH_CAP as i128;
    if px.abs() > cap || py.abs() > cap {
        return None;
    }
    let (nx, ny) = (x + px as i32, y + py as i32);
    if tank_overlaps_walls(map, nx, ny, angle) {
        return None;
    }
    Some((px as i32, py as i32))
}

// ---- tank vs tank -----------------------------------------------------------------------

/// Overlap of two oriented boxes: (smallest axis overlap, the distinct push vectors for `q`
/// along the tied axes, unscaled). `None` if they do not overlap.
fn obb_obb(p: &Obb, q: &Obb) -> Option<(i128, PushSet)> {
    let dx = (q.cx - p.cx) as i128;
    let dy = (q.cy - p.cy) as i128;
    let axes = [
        (p.c as i128, p.s as i128),
        (-p.s as i128, p.c as i128),
        (q.c as i128, q.s as i128),
        (-q.s as i128, q.c as i128),
    ];
    let ext = |o: &Obb, wx: i128, wy: i128| {
        let (c, s) = (o.c as i128, o.s as i128);
        o.a as i128 * (c * wx + s * wy).abs() + o.b as i128 * (-s * wx + c * wy).abs()
    };
    let mut over = [0i128; 4];
    let mut proj = [0i128; 4];
    let mut min = i128::MAX;
    for (k, &(wx, wy)) in axes.iter().enumerate() {
        proj[k] = dx * wx + dy * wy;
        over[k] = ext(p, wx, wy) + ext(q, wx, wy) - proj[k].abs();
        if over[k] <= 0 {
            return None;
        }
        min = min.min(over[k]);
    }
    let mut tied = PushSet::new();
    for k in 0..4 {
        if over[k] == min && proj[k] != 0 {
            let sign = proj[k].signum();
            tied.insert(sign * over[k] * axes[k].0, sign * over[k] * axes[k].1);
        }
    }
    Some((min, tied))
}

/// Distinct push vectors: equal vectors from coinciding axes or mirror-image part pairs
/// count once (R-TANK-011). The sum does not depend on insertion order.
#[derive(Clone, Copy)]
struct PushSet {
    v: [(i128, i128); 16],
    n: usize,
}

impl PushSet {
    fn new() -> PushSet {
        PushSet {
            v: [(0, 0); 16],
            n: 0,
        }
    }

    fn insert(&mut self, x: i128, y: i128) {
        if !self.v[..self.n].contains(&(x, y)) {
            self.v[self.n] = (x, y);
            self.n += 1;
        }
    }

    fn sum(&self) -> (i128, i128) {
        self.v[..self.n]
            .iter()
            .fold((0, 0), |(sx, sy), &(x, y)| (sx + x, sy + y))
    }
}

/// Separation vector for tank `b` away from tank `a` (full depth; each side takes half).
/// Zero if they do not overlap (R-TANK-011).
pub fn pair_push(a: (i32, i32, u16), b: (i32, i32, u16)) -> (i64, i64) {
    let reach = 2 * TANK_REACH as i64;
    if (a.0 as i64 - b.0 as i64).abs() >= reach || (a.1 as i64 - b.1 as i64).abs() >= reach {
        return (0, 0);
    }
    let pa = tank_parts(a.0, a.1, a.2);
    let pb = tank_parts(b.0, b.1, b.2);
    let mut best = 0i128;
    let mut pushes = PushSet::new();
    for p in &pa {
        for q in &pb {
            if let Some((depth, tied)) = obb_obb(p, q) {
                if depth > best {
                    best = depth;
                    pushes = PushSet::new();
                }
                if depth == best {
                    for &(x, y) in &tied.v[..tied.n] {
                        pushes.insert(x, y);
                    }
                }
            }
        }
    }
    let (vx, vy) = pushes.sum();
    // overlap * axis is scaled by 2^40 (overlap) * 2^20 (axis); truncate toward zero.
    let scale = 1i128 << 60;
    ((vx / scale) as i64, (vy / scale) as i64)
}

// ---- bullets ----------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Seg {
    pub x0: i32,
    pub y0: i32,
    pub x1: i32,
    pub y1: i32,
}

pub const MAX_SEGS: usize = 16;

/// The straight pieces of a bullet's path within one tick.
pub struct Path {
    pub segs: [Seg; MAX_SEGS],
    pub len: usize,
}

impl Path {
    pub fn as_slice(&self) -> &[Seg] {
        &self.segs[..self.len]
    }
}

/// A time as the fraction `num / den` with `den > 0`.
#[derive(Clone, Copy, Debug)]
struct Frac {
    num: i128,
    den: i128,
}

impl Frac {
    #[inline]
    fn lt(self, o: Frac) -> bool {
        self.num * o.den < o.num * self.den
    }
    #[inline]
    fn eq(self, o: Frac) -> bool {
        self.num * o.den == o.num * self.den
    }
}

/// One axis of a slab test for the open interval (lo, hi) along p + t d:
/// `Ok(None)` = always inside, `Ok(Some((enter, leave)))`, `Err(())` = never inside.
#[inline]
fn slab(p: i64, d: i64, lo: i64, hi: i64) -> Result<Option<(Frac, Frac)>, ()> {
    if d == 0 {
        return if lo < p && p < hi { Ok(None) } else { Err(()) };
    }
    let (enter, leave) = if d > 0 {
        (lo - p, hi - p)
    } else {
        (p - hi, p - lo)
    };
    let den = d.abs() as i128;
    Ok(Some((
        Frac {
            num: enter as i128,
            den,
        },
        Frac {
            num: leave as i128,
            den,
        },
    )))
}

/// Entry of p + t d (t in [0, 1]) into the open box: (time, crosses an x face, crosses a
/// y face). Only entries from outside count.
fn box_entry(px: i64, py: i64, dx: i64, dy: i64, b: &Aabb) -> Option<(Frac, bool, bool)> {
    let sx = slab(px, dx, b.x - b.hx, b.x + b.hx).ok()?;
    let sy = slab(py, dy, b.y - b.hy, b.y + b.hy).ok()?;
    let (t_in, fx, fy, t_out) = match (sx, sy) {
        (None, None) => return None,
        (Some((a, b)), None) => (a, true, false, b),
        (None, Some((a, b))) => (a, false, true, b),
        (Some((ax, bx)), Some((ay, by))) => {
            let t_in = if ax.lt(ay) { ay } else { ax };
            let t_out = if bx.lt(by) { bx } else { by };
            (t_in, t_in.eq(ax), t_in.eq(ay), t_out)
        }
    };
    if !t_in.lt(t_out) || t_in.num < 0 || t_in.num > t_in.den {
        return None;
    }
    Some((t_in, fx, fy))
}

/// Moves a point by `(rx, ry)`, reflecting off walls inflated by the bullet radius
/// (R-BULLET-004). Reflections also flip `v`. Returns the path.
pub fn trace(map: &Map, x: &mut i32, y: &mut i32, rx: i32, ry: i32, v: &mut (i32, i32)) -> Path {
    trace_r(map, x, y, rx, ry, v, BULLET_RADIUS)
}

/// [`trace`] for a projectile of radius `radius` (R-WPN-003).
pub fn trace_r(
    map: &Map,
    x: &mut i32,
    y: &mut i32,
    rx: i32,
    ry: i32,
    v: &mut (i32, i32),
    radius: i32,
) -> Path {
    let mut path = Path {
        segs: [Seg::default(); MAX_SEGS],
        len: 0,
    };
    let (mut rx, mut ry) = (rx as i64, ry as i64);
    let r = radius as i64;
    while (rx != 0 || ry != 0) && path.len < MAX_SEGS {
        let (px, py) = (*x as i64, *y as i64);
        let (ex, ey) = (px + rx, py + ry);
        let walls = map.walls_in(
            px.min(ex) - r,
            px.max(ex) + r,
            py.min(ey) - r,
            py.max(ey) + r,
        );
        // Earliest entry over all boxes. A box entered through one face reports that face;
        // a box entered exactly at its corner reports a corner. Overlapping boxes at wall
        // joints bury some corners inside a neighbour's face, so corners only count when no
        // box at the same instant was hit on a face.
        let mut best: Option<Frac> = None;
        let (mut face_x, mut face_y, mut corner) = (false, false, false);
        for w in walls.as_slice() {
            if let Some((t, fx, fy)) = box_entry(px, py, rx, ry, &w.inflate(r)) {
                match best {
                    Some(b) if b.lt(t) => continue,
                    Some(b) if b.eq(t) => {}
                    _ => {
                        best = Some(t);
                        (face_x, face_y, corner) = (false, false, false);
                    }
                }
                if fx && fy {
                    corner = true;
                } else {
                    face_x |= fx;
                    face_y |= fy;
                }
            }
        }
        let (fx, fy) = if face_x || face_y {
            (face_x, face_y)
        } else {
            (corner, corner)
        };
        let (ux, uy) = match best {
            None => (rx, ry),
            Some(t) => (
                (rx as i128 * t.num / t.den) as i64,
                (ry as i128 * t.num / t.den) as i64,
            ),
        };
        path.segs[path.len] = Seg {
            x0: px as i32,
            y0: py as i32,
            x1: (px + ux) as i32,
            y1: (py + uy) as i32,
        };
        path.len += 1;
        *x = (px + ux) as i32;
        *y = (py + uy) as i32;
        rx -= ux;
        ry -= uy;
        if fx {
            rx = -rx;
            v.0 = -v.0;
        }
        if fy {
            ry = -ry;
            v.1 = -v.1;
        }
        if best.is_none() {
            break;
        }
    }
    path
}

/// Moves a point of radius `radius` by `(dx, dy)` and stops where it would first touch a
/// wall (no reflection); the stop point is truncated toward the start, so it stays outside.
pub fn sweep_point(map: &Map, x: i32, y: i32, dx: i32, dy: i32, radius: i32) -> (i32, i32) {
    let (px, py, dx, dy, r) = (x as i64, y as i64, dx as i64, dy as i64, radius as i64);
    let (ex, ey) = (px + dx, py + dy);
    let walls = map.walls_in(
        px.min(ex) - r,
        px.max(ex) + r,
        py.min(ey) - r,
        py.max(ey) + r,
    );
    let mut best: Option<Frac> = None;
    for w in walls.as_slice() {
        if let Some((t, _, _)) = box_entry(px, py, dx, dy, &w.inflate(r)) {
            if best.is_none_or(|b| t.lt(b)) {
                best = Some(t);
            }
        }
    }
    match best {
        None => (ex as i32, ey as i32),
        Some(t) => (
            (px + (dx as i128 * t.num / t.den) as i64) as i32,
            (py + (dy as i128 * t.num / t.den) as i64) as i32,
        ),
    }
}

/// Point in a tank's local frame (x along the barrel), truncated toward zero.
#[inline]
fn to_local(px: i64, py: i64, tx: i64, ty: i64, c: i64, s: i64) -> (i64, i64) {
    let (dx, dy) = (px - tx, py - ty);
    ((dx * c + dy * s) / ONE, (-dx * s + dy * c) / ONE)
}

/// Local rectangles of a tank: body and barrel, as (x0, x1, y0, y1).
const RECTS: [(i64, i64, i64, i64); 2] = [
    (
        -(HALF_LENGTH as i64),
        HALF_LENGTH as i64,
        -(HALF_WIDTH as i64),
        HALF_WIDTH as i64,
    ),
    (
        HALF_LENGTH as i64,
        BARREL_REACH as i64,
        -(BARREL_HALF_WIDTH as i64),
        BARREL_HALF_WIDTH as i64,
    ),
];

#[inline]
fn dist2_rect(px: i64, py: i64, r: &(i64, i64, i64, i64)) -> i64 {
    let dx = (r.0 - px).max(0).max(px - r.1);
    let dy = (r.2 - py).max(0).max(py - r.3);
    dx * dx + dy * dy
}

/// Whether a bullet circle at (px, py) overlaps the tank shape.
pub fn circle_hits_tank(px: i32, py: i32, tx: i32, ty: i32, angle: u16) -> bool {
    circle_near_tank(px, py, tx, ty, angle, BULLET_RADIUS)
}

/// Whether the point (px, py) lies closer than `radius` to the tank shape.
pub fn circle_near_tank(px: i32, py: i32, tx: i32, ty: i32, angle: u16, radius: i32) -> bool {
    let reach = (TANK_REACH + radius) as i64;
    let (px, py, tx, ty) = (px as i64, py as i64, tx as i64, ty as i64);
    if (px - tx).abs() >= reach || (py - ty).abs() >= reach {
        return false;
    }
    let (lx, ly) = to_local(px, py, tx, ty, cos(angle) as i64, sin(angle) as i64);
    let r2 = (radius as i64) * (radius as i64);
    RECTS.iter().any(|r| dist2_rect(lx, ly, r) < r2)
}

/// Earliest t in [0, 1] at which a circle of radius `r` moving from a to a + d enters the
/// open rounded rectangle around `rect`.
fn toi_rect(
    ax: i64,
    ay: i64,
    dx: i64,
    dy: i64,
    rect: &(i64, i64, i64, i64),
    r: i64,
) -> Option<Frac> {
    if dist2_rect(ax, ay, rect) < r * r {
        return Some(Frac { num: 0, den: 1 });
    }
    let (x0, x1, y0, y1) = *rect;
    let mut best: Option<Frac> = None;
    let mut take = |t: Frac| {
        if best.is_none_or(|b| t.lt(b)) {
            best = Some(t);
        }
    };
    // The two cross-shaped boxes.
    for (bx0, bx1, by0, by1) in [(x0 - r, x1 + r, y0, y1), (x0, x1, y0 - r, y1 + r)] {
        let (Ok(sx), Ok(sy)) = (slab(ax, dx, bx0, bx1), slab(ay, dy, by0, by1)) else {
            continue;
        };
        let zero = Frac { num: 0, den: 1 };
        let one = Frac { num: 1, den: 1 };
        let (mut t_in, mut t_out) = (zero, one);
        let mut bounded_in = false;
        for (a, b) in [sx, sy].into_iter().flatten() {
            if t_in.lt(a) {
                t_in = a;
            }
            bounded_in = true;
            if b.lt(t_out) {
                t_out = b;
            }
        }
        if bounded_in && t_in.lt(t_out) && t_in.lt(one) {
            take(t_in);
        }
    }
    // Corner disks.
    let a2 = (dx as i128) * (dx as i128) + (dy as i128) * (dy as i128);
    if a2 > 0 {
        for (qx, qy) in [(x0, y0), (x1, y0), (x0, y1), (x1, y1)] {
            let (wx, wy) = ((ax - qx) as i128, (ay - qy) as i128);
            let b = wx * dx as i128 + wy * dy as i128;
            let c = wx * wx + wy * wy - (r as i128) * (r as i128);
            let disc = b * b - a2 * c;
            if disc <= 0 {
                continue;
            }
            let root = (disc as u128).isqrt() as i128;
            if root == 0 {
                continue;
            }
            let (n1, n2) = (-b - root, -b + root);
            if n1 < a2 && n2 > 0 {
                take(Frac {
                    num: n1.max(0),
                    den: a2,
                });
            }
        }
    }
    best
}

/// Earliest time along `seg` at which a projectile of radius `radius` touches the tank.
fn seg_toi(seg: &Seg, tx: i32, ty: i32, angle: u16, radius: i32) -> Option<Frac> {
    let reach = (TANK_REACH + radius) as i64;
    let (tx, ty) = (tx as i64, ty as i64);
    let (x0, y0, x1, y1) = (seg.x0 as i64, seg.y0 as i64, seg.x1 as i64, seg.y1 as i64);
    if x0.min(x1) - tx >= reach
        || tx - x0.max(x1) >= reach
        || y0.min(y1) - ty >= reach
        || ty - y0.max(y1) >= reach
    {
        return None;
    }
    let (c, s) = (cos(angle) as i64, sin(angle) as i64);
    let (ax, ay) = to_local(x0, y0, tx, ty, c, s);
    let (bx, by) = to_local(x1, y1, tx, ty, c, s);
    let r = radius as i64;
    let mut best: Option<Frac> = None;
    for rect in &RECTS {
        if let Some(t) = toi_rect(ax, ay, bx - ax, by - ay, rect, r) {
            if best.is_none_or(|b| t.lt(b)) {
                best = Some(t);
            }
        }
    }
    best
}

/// Tanks (bit mask) first touched along `path` (R-BULLET-006, R-BULLET-007). `targets`
/// lists (seat, x, y, angle) of the tanks that can be hit.
pub fn first_hit(path: &Path, targets: &[(u8, i32, i32, u16)]) -> u8 {
    first_hit_r(path, targets, BULLET_RADIUS, &[]).0
}

/// What a projectile of radius `radius` meets first along `path`: (tanks hit, shields
/// entered), as seat masks. `shields` lists (seat, x, y) of shield circles the projectile
/// started outside of; entering one absorbs the projectile (R-WPN-010). Tanks touched at
/// the same instant as a shield is entered are still hit.
pub fn first_hit_r(
    path: &Path,
    targets: &[(u8, i32, i32, u16)],
    radius: i32,
    shields: &[(u8, i32, i32)],
) -> (u8, u8) {
    for seg in path.as_slice() {
        let mut best: Option<Frac> = None;
        let (mut mask, mut smask) = (0u8, 0u8);
        let mut take = |t: Frac, bit: u8, shield: bool| match best {
            Some(b) if b.lt(t) => {}
            Some(b) if b.eq(t) => {
                if shield {
                    smask |= bit
                } else {
                    mask |= bit
                }
            }
            _ => {
                best = Some(t);
                (mask, smask) = if shield { (0, bit) } else { (bit, 0) };
            }
        };
        for &(seat, x, y, angle) in targets {
            if let Some(t) = seg_toi(seg, x, y, angle, radius) {
                take(t, 1 << seat, false);
            }
        }
        for &(seat, x, y) in shields {
            if let Some(t) = circle_entry(seg, x, y, SHIELD_RADIUS) {
                take(t, 1 << seat, true);
            }
        }
        if mask != 0 || smask != 0 {
            return (mask, smask);
        }
    }
    (0, 0)
}

/// Earliest t in [0, 1] at which the point moving along `seg` enters the open disk of
/// radius `r` around (cx, cy); a point already inside at t = 0 does not enter.
fn circle_entry(seg: &Seg, cx: i32, cy: i32, r: i32) -> Option<Frac> {
    let (wx, wy) = ((seg.x0 - cx) as i128, (seg.y0 - cy) as i128);
    let (dx, dy) = ((seg.x1 - seg.x0) as i128, (seg.y1 - seg.y0) as i128);
    let r = r as i128;
    let c = wx * wx + wy * wy - r * r;
    if c < 0 {
        return None;
    }
    let a2 = dx * dx + dy * dy;
    if a2 == 0 {
        return None;
    }
    let b = wx * dx + wy * dy;
    let disc = b * b - a2 * c;
    if disc <= 0 {
        return None;
    }
    // Entry time n1 / a2, rounded up so that the point is inside (or on the edge) by then.
    let root = (disc as u128).isqrt() as i128;
    let n1 = -b - root;
    if n1 < 0 || n1 > a2 || -b + root <= 0 {
        return None;
    }
    Some(Frac { num: n1, den: a2 })
}

/// Whether the point (px, py) lies strictly inside the disk of radius `r` around (cx, cy).
pub fn in_disk(px: i32, py: i32, cx: i32, cy: i32, r: i32) -> bool {
    let (dx, dy) = ((px - cx) as i64, (py - cy) as i64);
    dx * dx + dy * dy < (r as i64) * (r as i64)
}

/// Whether the wall box `w` contains the bullet center after inflation by the radius.
#[inline]
pub fn bullet_in_wall(x: i32, y: i32, w: &Aabb) -> bool {
    w.inflate(BULLET_RADIUS as i64).contains(x as i64, y as i64)
}

/// Wall half thickness as i64, for callers that build boxes.
pub const WALL_HALF_I64: i64 = WALL_HALF as i64;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::Map;
    use crate::params::CELL;

    fn boxed(cols: i32, rows: i32) -> Map {
        let mut m = Map::empty(cols, rows);
        for r in 0..rows {
            m.active[r as usize] = (1 << cols) - 1;
            m.vwall[r as usize] = 1 | 1 << cols;
        }
        m.hwall[0] = (1 << cols) - 1;
        m.hwall[rows as usize] = (1 << cols) - 1;
        m
    }

    #[test]
    fn axis_range_is_strict() {
        // |0 + 1 t| < 3  ->  t in -2 ..= 2
        assert_eq!(axis_range(0, 1, 3), Some((-2, 2)));
        assert_eq!(axis_range(0, -1, 3), Some((-2, 2)));
        assert_eq!(axis_range(10, 0, 3), None);
        // |1 + 2t| < 4  ->  -2.5 < t < 1.5
        assert_eq!(axis_range(1, 2, 4), Some((-2, 1)));
    }

    #[test]
    fn sweep_stops_before_wall() {
        let m = boxed(3, 3);
        let (x, y) = (CELL + CELL / 2, CELL + CELL / 2);
        // Facing +x, the barrel tip is BARREL_REACH ahead; the wall face is at 3C - h.
        let d = sweep(&m, x, y, 0, 1, 0, 3 * CELL as i64);
        let tip = x as i64 + d + BARREL_REACH as i64;
        assert_eq!(tip, 3 * CELL as i64 - WALL_HALF as i64);
        assert!(!tank_overlaps_walls(&m, x + d as i32, y, 0));
        assert!(tank_overlaps_walls(&m, x + d as i32 + 1, y, 0));
    }

    #[test]
    fn bullet_reflects_off_wall_and_keeps_speed() {
        let m = boxed(2, 1);
        let r = BULLET_RADIUS as i64;
        let face = 2 * CELL as i64 - WALL_HALF as i64 - r;
        let (mut x, mut y) = ((face - 10) as i32, CELL / 2);
        let mut v = (30_000, 0);
        let p = trace(&m, &mut x, &mut y, v.0, v.1, &mut v);
        assert_eq!(p.len, 2);
        assert_eq!(v, (-30_000, 0));
        assert_eq!(x as i64, face - (30_000 - 10));
    }

    #[test]
    fn corner_hit_flips_both() {
        let m = boxed(2, 2);
        let r = BULLET_RADIUS as i64;
        let fx = 2 * CELL as i64 - WALL_HALF as i64 - r;
        let fy = 2 * CELL as i64 - WALL_HALF as i64 - r;
        let (mut x, mut y) = ((fx - 100) as i32, (fy - 100) as i32);
        let mut v = (1_000, 1_000);
        trace(&m, &mut x, &mut y, v.0, v.1, &mut v);
        assert_eq!(v, (-1_000, -1_000));
    }

    /// Bullet moving (+1000, +1000) that reaches the point (C - e, C - e) halfway through.
    fn diagonal_hit(m: &Map) -> (i32, i32) {
        let e = (WALL_HALF + BULLET_RADIUS) as i64;
        let p = (CELL as i64 - e - 500) as i32;
        let (mut x, mut y) = (p, p);
        let mut v = (1_000, 1_000);
        trace(m, &mut x, &mut y, v.0, v.1, &mut v);
        v
    }

    #[test]
    fn seam_in_a_straight_wall_reflects_like_a_face() {
        // Bottom wall of boxed(3, 1) is three segments; (C - e, C - e) is on the face of
        // the first and at the buried corner of the second.
        assert_eq!(diagonal_hit(&boxed(3, 1)), (1_000, -1_000));
    }

    #[test]
    fn t_junction_reflects_like_a_face() {
        // Interior vertical wall on line 1 (row 0) meets a horizontal wall on line 1 that
        // starts at column 1: the horizontal wall's corner is buried in the vertical face.
        let mut m = Map::empty(2, 2);
        m.active = [0; 16];
        m.active[0] = 0b11;
        m.active[1] = 0b11;
        m.hwall[0] = 0b11;
        m.hwall[1] = 0b10;
        m.hwall[2] = 0b11;
        m.vwall[0] = 0b111;
        m.vwall[1] = 0b101;
        assert_eq!(diagonal_hit(&m), (-1_000, 1_000));
    }

    #[test]
    fn free_wall_end_is_a_real_corner() {
        // A lone wall stub on line 1, column 1: its end corner is exposed.
        let mut m = boxed(3, 3);
        m.hwall[1] = 0b010;
        assert_eq!(diagonal_hit(&m), (-1_000, -1_000));
    }

    #[test]
    fn head_on_hit_time() {
        // Bullet moving +x toward a tank facing -x whose barrel tip is 1000 units away
        // from the bullet's leading edge.
        let (tx, ty) = (10 * CELL, 10 * CELL);
        let tip = tx as i64 - BARREL_REACH as i64;
        let start = tip - BULLET_RADIUS as i64 - 1000;
        let seg = Seg {
            x0: start as i32,
            y0: ty,
            x1: (start + 4000) as i32,
            y1: ty,
        };
        let t = seg_toi(&seg, tx, ty, 32_768, BULLET_RADIUS).unwrap();
        assert!(t.eq(Frac { num: 1, den: 4 }), "{t:?}");
    }

    #[test]
    fn separation_is_antisymmetric() {
        let a = (5 * CELL, 5 * CELL, 1000u16);
        let b = (5 * CELL + 300_000, 5 * CELL + 20_000, 9000u16);
        let (px, py) = pair_push(a, b);
        let (qx, qy) = pair_push(b, a);
        assert!(px != 0 || py != 0);
        assert_eq!((px, py), (-qx, -qy));
    }
}
