// Throwaway feasibility spike. NOT the real engine: no weapons, square wall ends,
// simplified tank contact. It exists to measure order-of-magnitude throughput of an
// integer fixed-point kernel and to check native/WASM bit equality.
// All simulation state is integer. 1 cell = 1<<20 units; angles are 16-bit binary angles.

pub const Q: u32 = 20;
pub const CELL: i32 = 1 << Q;
const fn px100(p: i64) -> i32 { (p * (CELL as i64) / 9600) as i32 }
const HL: i32 = px100(1700);
const HW: i32 = px100(1600);
const BR: i32 = px100(300);
const WT: i32 = px100(250);
const FWD: i32 = px100(255);
const REV: i32 = px100(205);
const BSPD: i32 = px100(300);
const TURN: i32 = 869;
const MUZZLE: i32 = px100(3150);
const LIFE: u16 = 600;
const COOLDOWN: u8 = 9;
const MAXB: u8 = 5;
pub const MAXT: usize = 4;
pub const CAP: usize = 20;
const STRIDE: i32 = 17;
const REACH: i32 = px100(2500);
const SEP: i32 = px100(3200);

pub const OBS: usize = 12 + 3 * 10 + CAP * 6 + 98;

// Table built from basic IEEE ops only, so it is identical on every target.
fn sin_poly(x: f64) -> f64 {
    let x2 = x * x;
    let mut term = x;
    let mut sum = x;
    let mut k = 1.0;
    let mut i = 0;
    while i < 10 {
        term = -term * x2 / ((2.0 * k) * (2.0 * k + 1.0));
        sum += term;
        k += 1.0;
        i += 1;
    }
    sum
}

pub fn make_trig() -> &'static [i32; 4096] {
    let mut t = Box::new([0i32; 4096]);
    let step = 6.283185307179586_f64 / 4096.0;
    for i in 0..=1024usize {
        let v = (sin_poly(step * i as f64) * (CELL as f64) + 0.5) as i32;
        t[i] = v;
        if i <= 1024 { t[2048 - i] = v; }
    }
    for i in 1..2048usize { t[2048 + i] = -t[i]; }
    t[0] = 0;
    t[2048] = 0;
    Box::leak(t)
}

#[derive(Clone, Copy, Default)]
pub struct Tank { pub x: i32, pub y: i32, pub ang: i32, pub alive: bool, cool: u8, live: u8, mv: i32, tn: i32, fire: bool, hold: u8 }

#[derive(Clone, Copy, Default)]
pub struct Bullet { x: i32, y: i32, vx: i32, vy: i32, age: u16, owner: u8, bounced: bool }

pub struct World {
    cols: i32, rows: i32, n: usize,
    v: [u8; 289], h: [u8; 289],
    pub tanks: [Tank; MAXT],
    bullets: [Bullet; CAP], nb: usize,
    rng: u64, pub tick: u32,
    trig: &'static [i32; 4096],
    pub hash: u64, pub episodes: u64,
}

impl World {
    pub fn new(seed: u64, players: usize, trig: &'static [i32; 4096]) -> World {
        let (cols, rows) = if players <= 2 { (7, 5) } else { (10, 7) };
        let mut w = World { cols, rows, n: players, v: [0; 289], h: [0; 289], tanks: [Tank::default(); MAXT],
            bullets: [Bullet::default(); CAP], nb: 0, rng: seed.wrapping_mul(0x9E3779B97F4A7C15) | 1, tick: 0,
            trig, hash: 0xcbf29ce484222325, episodes: 0 };
        w.reset();
        w
    }

    #[inline] fn next(&mut self) -> u64 {
        let mut x = self.rng;
        x ^= x >> 12; x ^= x << 25; x ^= x >> 27;
        self.rng = x;
        x.wrapping_mul(0x2545F4914F6CDD1D)
    }
    #[inline] fn sincos(&self, a: i32) -> (i32, i32) {
        let i = ((a >> 4) & 4095) as usize;
        (self.trig[i], self.trig[(i + 1024) & 4095])
    }
    #[inline] fn vwall(&self, c: i32, r: i32) -> bool {
        if c < 0 || r < 0 || c > self.cols || r >= self.rows { return false; }
        self.v[(r * STRIDE + c) as usize] != 0
    }
    #[inline] fn hwall(&self, c: i32, r: i32) -> bool {
        if c < 0 || r < 0 || c >= self.cols || r > self.rows { return false; }
        self.h[(r * STRIDE + c) as usize] != 0
    }

    fn gen_maze(&mut self) {
        let (cols, rows) = (self.cols, self.rows);
        self.v = [0; 289];
        self.h = [0; 289];
        for r in 0..rows { for c in 0..=cols { self.v[(r * STRIDE + c) as usize] = 1; } }
        for r in 0..=rows { for c in 0..cols { self.h[(r * STRIDE + c) as usize] = 1; } }
        let mut seen = [false; 289];
        let mut stack = [0i32; 289];
        let mut sp = 1usize;
        stack[0] = 0;
        seen[0] = true;
        while sp > 0 {
            let cur = stack[sp - 1];
            let (r, c) = (cur / STRIDE, cur % STRIDE);
            let start = (self.next() & 3) as i32;
            let mut moved = false;
            for k in 0..4 {
                let d = (start + k) & 3;
                let (nr, nc) = match d { 0 => (r - 1, c), 1 => (r, c + 1), 2 => (r + 1, c), _ => (r, c - 1) };
                if nr < 0 || nc < 0 || nr >= rows || nc >= cols { continue; }
                let ni = (nr * STRIDE + nc) as usize;
                if seen[ni] { continue; }
                seen[ni] = true;
                match d {
                    0 => self.h[(r * STRIDE + c) as usize] = 0,
                    1 => self.v[(r * STRIDE + c + 1) as usize] = 0,
                    2 => self.h[((r + 1) * STRIDE + c) as usize] = 0,
                    _ => self.v[(r * STRIDE + c) as usize] = 0,
                }
                stack[sp] = ni as i32;
                sp += 1;
                moved = true;
                break;
            }
            if !moved { sp -= 1; }
        }
        for r in 0..rows { for c in 1..cols {
            if self.v[(r * STRIDE + c) as usize] != 0 && self.next() % 3 == 0 { self.v[(r * STRIDE + c) as usize] = 0; }
        } }
        for r in 1..rows { for c in 0..cols {
            if self.h[(r * STRIDE + c) as usize] != 0 && self.next() % 3 == 0 { self.h[(r * STRIDE + c) as usize] = 0; }
        } }
    }

    pub fn reset(&mut self) {
        self.gen_maze();
        self.tick = 0;
        self.nb = 0;
        let total = (self.cols * self.rows) as u64;
        let mut used = [false; 128];
        for i in 0..self.n {
            let mut cell = (self.next() % total) as i32;
            while used[cell as usize] { cell = (cell + 1) % total as i32; }
            used[cell as usize] = true;
            let (r, c) = (cell / self.cols, cell % self.cols);
            let a = (self.next() & 0xFFFF) as i32;
            self.tanks[i] = Tank { x: c * CELL + CELL / 2, y: r * CELL + CELL / 2, ang: a, alive: true, ..Tank::default() };
        }
    }

    fn policy(&mut self, i: usize) {
        if self.tanks[i].hold == 0 {
            let r = self.next();
            self.tanks[i].hold = (5 + r % 15) as u8;
            self.tanks[i].mv = [1024, 1024, 614, -1024, 0][((r >> 8) % 5) as usize];
            self.tanks[i].tn = ((r >> 16) % 2049) as i32 - 1024;
        }
        self.tanks[i].hold -= 1;
        let f = self.next() % 16 == 0;
        self.tanks[i].fire = f;
    }

    fn push(t: &mut Tank, wx: i32, wy: i32, hx: i32, hy: i32, c: i64, s: i64, ex: i32, ey: i32) -> bool {
        let dx = (t.x - wx) as i64;
        let dy = (t.y - wy) as i64;
        let ox = (ex + hx) as i64 - dx.abs();
        if ox <= 0 { return false; }
        let oy = (ey + hy) as i64 - dy.abs();
        if oy <= 0 { return false; }
        let (ac, as_) = (c.abs(), s.abs());
        let du = (dx * c + dy * s) >> Q;
        let dv = (-dx * s + dy * c) >> Q;
        let ou = HL as i64 + ((ac * hx as i64 + as_ * hy as i64) >> Q) - du.abs();
        if ou <= 0 { return false; }
        let ov = HW as i64 + ((as_ * hx as i64 + ac * hy as i64) >> Q) - dv.abs();
        if ov <= 0 { return false; }
        if ox < oy { t.x += (if dx >= 0 { ox } else { -ox }) as i32; }
        else { t.y += (if dy >= 0 { oy } else { -oy }) as i32; }
        true
    }

    fn resolve_tank(&self, t: &mut Tank) {
        let (s, c) = self.sincos(t.ang);
        let (s, c) = (s as i64, c as i64);
        let ex = ((c.abs() * HL as i64 + s.abs() * HW as i64) >> Q) as i32;
        let ey = ((s.abs() * HL as i64 + c.abs() * HW as i64) >> Q) as i32;
        for _ in 0..2 {
            let mut moved = false;
            let c0 = ((t.x - ex - WT) >> Q).max(0);
            let c1 = ((t.x + ex + WT) >> Q).min(self.cols) + 1;
            let r0 = ((t.y - ey - WT) >> Q).max(0);
            let r1 = ((t.y + ey + WT) >> Q).min(self.rows) + 1;
            for r in r0..=r1.min(self.rows) {
                for cc in c0..=c1.min(self.cols) {
                    if self.vwall(cc, r) {
                        moved |= Self::push(t, cc * CELL, r * CELL + CELL / 2, WT, CELL / 2 + WT, c, s, ex, ey);
                    }
                    if self.hwall(cc, r) {
                        moved |= Self::push(t, cc * CELL + CELL / 2, r * CELL, CELL / 2 + WT, WT, c, s, ex, ey);
                    }
                }
            }
            if !moved { break; }
        }
    }

    // Swept motion against axis-aligned wall faces with an exact time of impact.
    fn advance(&self, b: &mut Bullet, mut rem: i32) -> bool {
        let face = WT + BR;
        let mut hit_any = false;
        for _ in 0..4 {
            if rem <= 0 { break; }
            let dx = ((b.vx as i64 * rem as i64) >> 10) as i32;
            let dy = ((b.vy as i64 * rem as i64) >> 10) as i32;
            let mut best: i64 = 1 << 20;
            let mut axis = 0;
            if dx != 0 {
                let (gc, fx) = if dx > 0 {
                    let g = (b.x + face + CELL - 1) >> Q;
                    (g, g * CELL - face)
                } else {
                    let g = (b.x - face) >> Q;
                    (g, g * CELL + face)
                };
                let reach = if dx > 0 { b.x + dx >= fx } else { b.x + dx <= fx };
                if reach {
                    let t = (((fx - b.x) as i64) << 20) / dx as i64;
                    let yt = b.y + ((dy as i64 * t) >> 20) as i32;
                    if t < best && self.vwall(gc, yt >> Q) { best = t; axis = 1; }
                }
            }
            if dy != 0 {
                let (gr, fy) = if dy > 0 {
                    let g = (b.y + face + CELL - 1) >> Q;
                    (g, g * CELL - face)
                } else {
                    let g = (b.y - face) >> Q;
                    (g, g * CELL + face)
                };
                let reach = if dy > 0 { b.y + dy >= fy } else { b.y + dy <= fy };
                if reach {
                    let t = (((fy - b.y) as i64) << 20) / dy as i64;
                    let xt = b.x + ((dx as i64 * t) >> 20) as i32;
                    if t < best && self.hwall(xt >> Q, gr) { best = t; axis = 2; }
                }
            }
            if axis == 0 {
                b.x += dx;
                b.y += dy;
                break;
            }
            b.x += ((dx as i64 * best) >> 20) as i32;
            b.y += ((dy as i64 * best) >> 20) as i32;
            if axis == 1 { b.vx = -b.vx; } else { b.vy = -b.vy; }
            rem -= ((rem as i64 * best) >> 20) as i32;
            hit_any = true;
        }
        hit_any
    }

    fn fnv(h: &mut u64, v: i32) {
        *h = (*h ^ (v as u32 as u64)).wrapping_mul(0x100000001b3);
    }

    pub fn decide(&mut self) {
        for i in 0..self.n { if self.tanks[i].alive { self.policy(i); } }
    }

    // One physics tick. Returns true when the episode ended and the world was reset.
    pub fn step(&mut self) -> bool {
        for i in 0..self.n {
            if !self.tanks[i].alive { continue; }
            let mut t = self.tanks[i];
            if t.cool > 0 { t.cool -= 1; }
            t.ang = (t.ang + ((t.tn * TURN) >> 10)) & 0xFFFF;
            let (s, c) = self.sincos(t.ang);
            let dist = (t.mv * (if t.mv >= 0 { FWD } else { REV })) >> 10;
            t.x += ((c as i64 * dist as i64) >> Q) as i32;
            t.y += ((s as i64 * dist as i64) >> Q) as i32;
            self.resolve_tank(&mut t);
            self.tanks[i] = t;
        }
        for i in 0..self.n {
            for j in (i + 1)..self.n {
                if !self.tanks[i].alive || !self.tanks[j].alive { continue; }
                let dx = self.tanks[j].x - self.tanks[i].x;
                let dy = self.tanks[j].y - self.tanks[i].y;
                if dx.abs() >= SEP || dy.abs() >= SEP { continue; }
                if (dx as i64) * (dx as i64) + (dy as i64) * (dy as i64) >= (SEP as i64) * (SEP as i64) { continue; }
                if dx.abs() >= dy.abs() {
                    let p = (SEP - dx.abs()) / 2 * dx.signum().max(1);
                    self.tanks[i].x -= p; self.tanks[j].x += p;
                } else {
                    let p = (SEP - dy.abs()) / 2 * dy.signum().max(1);
                    self.tanks[i].y -= p; self.tanks[j].y += p;
                }
            }
        }
        for i in 0..self.n {
            let t = self.tanks[i];
            if !t.alive || !t.fire || t.cool > 0 || t.live >= MAXB || self.nb >= CAP { continue; }
            let (s, c) = self.sincos(t.ang);
            let mut b = Bullet { x: t.x, y: t.y, vx: ((c as i64 * MUZZLE as i64) >> Q) as i32,
                vy: ((s as i64 * MUZZLE as i64) >> Q) as i32, age: 0, owner: i as u8, bounced: false };
            // Spawn by sweeping from the hull centre, so a muzzle can never end up behind a wall.
            b.bounced = self.advance(&mut b, 1024);
            let sx = if b.vx != 0 && (b.vx < 0) != (c < 0) { -1i64 } else { 1 };
            let sy = if b.vy != 0 && (b.vy < 0) != (s < 0) { -1i64 } else { 1 };
            b.vx = ((c as i64 * BSPD as i64 * sx) >> Q) as i32;
            b.vy = ((s as i64 * BSPD as i64 * sy) >> Q) as i32;
            self.bullets[self.nb] = b;
            self.nb += 1;
            self.tanks[i].cool = COOLDOWN;
            self.tanks[i].live += 1;
        }
        let mut k = 0;
        while k < self.nb {
            let mut b = self.bullets[k];
            b.age += 1;
            let mut dead = b.age >= LIFE;
            if !dead {
                if self.advance(&mut b, 1024) { b.bounced = true; }
                for i in 0..self.n {
                    let t = self.tanks[i];
                    if !t.alive { continue; }
                    if b.owner as usize == i && !b.bounced && b.age < 15 { continue; }
                    let dx = (b.x - t.x) as i64;
                    let dy = (b.y - t.y) as i64;
                    if dx.abs() > (REACH as i64) || dy.abs() > (REACH as i64) { continue; }
                    let (s, c) = self.sincos(t.ang);
                    let (s, c) = (s as i64, c as i64);
                    let lx = (dx * c + dy * s) >> Q;
                    let ly = (-dx * s + dy * c) >> Q;
                    let qx = lx - lx.clamp(-(HL as i64), HL as i64);
                    let qy = ly - ly.clamp(-(HW as i64), HW as i64);
                    if qx * qx + qy * qy <= (BR as i64) * (BR as i64) {
                        self.tanks[i].alive = false;
                        dead = true;
                        break;
                    }
                }
            }
            if dead {
                let o = b.owner as usize;
                self.tanks[o].live = self.tanks[o].live.saturating_sub(1);
                self.nb -= 1;
                self.bullets[k] = self.bullets[self.nb];
            } else {
                self.bullets[k] = b;
                k += 1;
            }
        }
        self.tick += 1;
        let mut alive = 0;
        for i in 0..self.n { if self.tanks[i].alive { alive += 1; } }
        if alive <= 1 || self.tick >= 3600 {
            let mut h = self.hash;
            for i in 0..self.n {
                Self::fnv(&mut h, self.tanks[i].x);
                Self::fnv(&mut h, self.tanks[i].y);
                Self::fnv(&mut h, self.tanks[i].ang);
            }
            Self::fnv(&mut h, self.tick as i32);
            self.hash = h;
            self.episodes += 1;
            self.reset();
            return true;
        }
        false
    }

    // Representative agent observation: self, others, all bullets, 7x7 local wall window.
    pub fn observe(&self, i: usize, out: &mut [f32]) {
        const S: f32 = 1.0 / (CELL as f32);
        let t = self.tanks[i];
        let (s, c) = self.sincos(t.ang);
        out[0] = t.x as f32 * S; out[1] = t.y as f32 * S;
        out[2] = c as f32 * S; out[3] = s as f32 * S;
        out[4] = t.cool as f32; out[5] = t.live as f32;
        out[6] = t.mv as f32; out[7] = t.tn as f32;
        for k in 8..12 { out[k] = 0.0; }
        let mut o = 12;
        for j in 0..MAXT {
            if j == i { continue; }
            let e = self.tanks[j];
            let (es, ec) = self.sincos(e.ang);
            out[o] = (e.x - t.x) as f32 * S; out[o + 1] = (e.y - t.y) as f32 * S;
            out[o + 2] = ec as f32 * S; out[o + 3] = es as f32 * S;
            out[o + 4] = e.alive as i32 as f32; out[o + 5] = e.live as f32;
            for k in 6..10 { out[o + k] = 0.0; }
            o += 10;
        }
        for k in 0..CAP {
            if k < self.nb {
                let b = self.bullets[k];
                out[o] = (b.x - t.x) as f32 * S; out[o + 1] = (b.y - t.y) as f32 * S;
                out[o + 2] = b.vx as f32 * S; out[o + 3] = b.vy as f32 * S;
                out[o + 4] = b.age as f32; out[o + 5] = (b.owner as usize == i) as i32 as f32;
            } else {
                for q in 0..6 { out[o + q] = 0.0; }
            }
            o += 6;
        }
        let (cc, rr) = (t.x >> Q, t.y >> Q);
        for dr in -3..=3 { for dc in -3..=3 {
            out[o] = self.vwall(cc + dc, rr + dr) as i32 as f32;
            out[o + 1] = self.hwall(cc + dc, rr + dr) as i32 as f32;
            o += 2;
        } }
    }
}

// Deterministic fixed-length run used for bit-equality checks across targets.
pub fn run_fixed(seed: u64, players: usize, ticks: u64) -> u64 {
    let trig = make_trig();
    let mut w = World::new(seed, players, trig);
    let mut i = 0u64;
    while i < ticks {
        if w.tick & 1 == 0 { w.decide(); }
        w.step();
        i += 1;
    }
    let mut h = w.hash;
    World::fnv(&mut h, w.tick as i32);
    h ^ w.episodes
}
