//! World state and the tick pipeline (R-TICK-001).

use crate::geom::{self, Path};
use crate::hash::StateHasher;
use crate::map::{Map, MAX_COLS, MAX_ROWS};
use crate::params::*;
use crate::rng::Rng;
use crate::trig::{cos, sin};

pub const MAX_TANKS: usize = 4;
pub const MAX_BULLETS: usize = MAX_TANKS * BULLET_MAX_ALIVE as usize;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum Mode {
    Duel = 0,
    FreeForAll = 1,
    Teams = 2,
    Deathmatch = 3,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Config {
    pub mode: Mode,
    pub players: u8,
    /// Center-symmetric map with paired spawns (R-MAP-006).
    pub symmetric: bool,
}

impl Config {
    pub const fn duel(symmetric: bool) -> Config {
        Config {
            mode: Mode::Duel,
            players: 2,
            symmetric,
        }
    }
    pub const fn free_for_all(symmetric: bool) -> Config {
        Config {
            mode: Mode::FreeForAll,
            players: FFA_PLAYERS as u8,
            symmetric,
        }
    }
    pub const fn teams(symmetric: bool) -> Config {
        Config {
            mode: Mode::Teams,
            players: 2 * TEAM_SIZE as u8,
            symmetric,
        }
    }
    pub const fn deathmatch(players: u8, symmetric: bool) -> Config {
        Config {
            mode: Mode::Deathmatch,
            players,
            symmetric,
        }
    }

    pub fn is_valid(&self) -> bool {
        match self.mode {
            Mode::Duel => self.players == 2,
            Mode::FreeForAll => self.players as i32 == FFA_PLAYERS,
            Mode::Teams => self.players as i32 == 2 * TEAM_SIZE,
            Mode::Deathmatch => (2..=4).contains(&self.players),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum Phase {
    Countdown = 0,
    Playing = 1,
    EndDelay = 2,
    Overtime = 3,
    Over = 4,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Outcome {
    Pending,
    Draw,
    /// The winning side: a seat, or a team (0 or 1) in team mode.
    Win(u8),
}

impl Outcome {
    pub fn code(self) -> i64 {
        match self {
            Outcome::Pending => -2,
            Outcome::Draw => -1,
            Outcome::Win(s) => s as i64,
        }
    }
}

/// One tick of input for one seat, already quantized (R-TANK-006). `fire` is a fire
/// request for this tick (R-FIRE-001).
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Input {
    pub mv: i16,
    pub turn: i16,
    pub fire: bool,
}

impl Input {
    pub fn is_valid(self) -> bool {
        let l = INPUT_LEVELS as i16;
        (-l..=l).contains(&self.mv) && (-l..=l).contains(&self.turn)
    }

    pub fn clamped(self) -> Input {
        let l = INPUT_LEVELS as i16;
        Input {
            mv: self.mv.clamp(-l, l),
            turn: self.turn.clamp(-l, l),
            fire: self.fire,
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Tank {
    pub x: i32,
    pub y: i32,
    pub angle: u16,
    pub alive: bool,
    /// Seat in free-for-all modes, team in team mode.
    pub side: u8,
    /// Ticks until respawn in deathmatch; 0 otherwise.
    pub respawn: u16,
    pub score: i32,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Bullet {
    pub id: u32,
    pub x: i32,
    pub y: i32,
    pub vx: i32,
    pub vy: i32,
    pub life: u16,
    pub owner: u8,
    /// False while the bullet still overlaps its shooter (R-FIRE-006).
    pub armed: bool,
    /// Whether it has reflected off a wall. Statistics only: no rule reads it, and it is
    /// not part of the state hash.
    pub bounced: bool,
}

/// What happened during the last tick. Derived data: not part of the state hash.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Events {
    /// Seats destroyed this tick.
    pub destroyed: u8,
    /// Seats that fired this tick (including shots that hit at the muzzle).
    pub fired: u8,
    /// Seats that respawned this tick.
    pub respawned: u8,
    /// Bit `k` of `killers[v]`: a bullet of seat `k` destroyed seat `v` this tick (`k == v`
    /// is a tank hit by its own bullet).
    pub killers: [u8; MAX_TANKS],
    /// Seats destroyed this tick by a bullet that had reflected off a wall (by the end of
    /// the tick that hit).
    pub bounce_hits: u8,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct World {
    pub(crate) config: Config,
    pub(crate) map: Map,
    pub(crate) tanks: [Tank; MAX_TANKS],
    pub(crate) bullets: [Bullet; MAX_BULLETS],
    pub(crate) nb: usize,
    pub(crate) next_id: u32,
    pub(crate) rng: Rng,
    pub(crate) tick: u32,
    pub(crate) phase: Phase,
    pub(crate) timer: u32,
    pub(crate) play_ticks: u32,
    pub(crate) overtime_ticks: u32,
    pub(crate) outcome: Outcome,
    pub(crate) events: Events,
}

#[inline]
fn cheb(a: (i32, i32), b: (i32, i32)) -> i32 {
    (a.0 - b.0).abs().max((a.1 - b.1).abs())
}

#[inline]
fn center(c: i32, r: i32) -> (i32, i32) {
    (c * CELL + HALF_CELL, r * CELL + HALF_CELL)
}

/// Ceiling of the Euclidean length.
fn len_ceil(x: i64, y: i64) -> i64 {
    let l2 = (x as i128 * x as i128 + y as i128 * y as i128) as u128;
    let r = l2.isqrt();
    (if r * r < l2 { r + 1 } else { r }) as i64
}

impl World {
    /// A new round: map, spawns and countdown, all from `seed` (R-UNIT-006, R-MAP-*).
    pub fn new(config: Config, seed: u64) -> World {
        assert!(config.is_valid(), "invalid config {config:?}");
        let mut rng = Rng::new(seed);
        let (cols, rows) = if config.players <= 2 {
            (COLS_DUEL, ROWS_DUEL)
        } else {
            (COLS_MULTI, ROWS_MULTI)
        };
        loop {
            let map = Map::generate(&mut rng, cols, rows, config.symmetric);
            if let Some(tanks) = place_spawns(&map, &mut rng, config) {
                return World {
                    config,
                    map,
                    tanks,
                    bullets: [Bullet::default(); MAX_BULLETS],
                    nb: 0,
                    next_id: 0,
                    rng,
                    tick: 0,
                    phase: Phase::Countdown,
                    timer: COUNTDOWN as u32,
                    play_ticks: 0,
                    overtime_ticks: 0,
                    outcome: Outcome::Pending,
                    events: Events::default(),
                };
            }
        }
    }

    pub fn config(&self) -> Config {
        self.config
    }
    pub fn map(&self) -> &Map {
        &self.map
    }
    pub fn players(&self) -> usize {
        self.config.players as usize
    }
    pub fn tanks(&self) -> &[Tank] {
        &self.tanks[..self.players()]
    }
    pub fn bullets(&self) -> &[Bullet] {
        &self.bullets[..self.nb]
    }
    pub fn tick(&self) -> u32 {
        self.tick
    }
    pub fn phase(&self) -> Phase {
        self.phase
    }
    /// Countdown or end-delay ticks left, depending on the phase.
    pub fn timer(&self) -> u32 {
        self.timer
    }
    pub fn play_ticks(&self) -> u32 {
        self.play_ticks
    }
    pub fn overtime_ticks(&self) -> u32 {
        self.overtime_ticks
    }
    pub fn outcome(&self) -> Outcome {
        self.outcome
    }
    pub fn events(&self) -> Events {
        self.events
    }
    pub fn is_over(&self) -> bool {
        self.phase == Phase::Over
    }

    /// Advances one tick. Missing inputs count as idle; out-of-range values are clamped.
    pub fn step(&mut self, inputs: &[Input]) {
        self.events = Events::default();
        match self.phase {
            Phase::Over => return,
            Phase::Countdown => {
                self.timer -= 1;
                if self.timer == 0 {
                    self.phase = Phase::Playing;
                }
                self.tick += 1;
                return;
            }
            _ => {}
        }
        let n = self.players();
        let mut input = [Input::default(); MAX_TANKS];
        for (i, slot) in input.iter_mut().enumerate().take(n) {
            *slot = inputs.get(i).copied().unwrap_or_default().clamped();
        }

        // 3. Tank motion, each tank on its own against the walls.
        for (i, inp) in input.iter().enumerate().take(n) {
            if self.tanks[i].alive {
                self.drive(i, *inp);
            }
        }
        // 4. Tank separation.
        self.separate();

        // 5. Fire.
        let mut destroyed = 0u8;
        let mut killers = [0u8; MAX_TANKS];
        for (i, inp) in input.iter().enumerate().take(n) {
            if self.tanks[i].alive && inp.fire {
                self.fire(i, &mut destroyed, &mut killers);
            }
        }

        // 6. Bullets: advance, age and find their first hit.
        let mut gone = [false; MAX_BULLETS];
        for (k, gone_k) in gone.iter_mut().enumerate().take(self.nb) {
            let mut b = self.bullets[k];
            let mut v = (b.vx, b.vy);
            let path = geom::trace(&self.map, &mut b.x, &mut b.y, b.vx, b.vy, &mut v);
            b.bounced |= v != (b.vx, b.vy);
            b.vx = v.0;
            b.vy = v.1;
            b.life -= 1;
            let skip = if b.armed { None } else { Some(b.owner) };
            let hit = self.first_hit(&path, skip);
            if hit != 0 {
                destroyed |= hit;
                if b.bounced {
                    self.events.bounce_hits |= hit;
                }
                for (v, killer) in killers.iter_mut().enumerate() {
                    if hit & (1 << v) != 0 {
                        *killer |= 1 << b.owner;
                    }
                }
                *gone_k = true;
            }
            if b.life == 0 {
                *gone_k = true;
            }
            self.bullets[k] = b;
        }

        // 7. Hits take effect together; spent bullets leave; protection updates.
        for (i, t) in self.tanks.iter_mut().enumerate().take(n) {
            if destroyed & (1 << i) != 0 {
                t.alive = false;
            }
        }
        let mut kept = 0;
        for (k, &g) in gone.iter().enumerate().take(self.nb) {
            if !g {
                self.bullets[kept] = self.bullets[k];
                kept += 1;
            }
        }
        // Free slots are kept zeroed so that equal states compare equal.
        for slot in &mut self.bullets[kept..self.nb] {
            *slot = Bullet::default();
        }
        self.nb = kept;
        for k in 0..self.nb {
            let b = self.bullets[k];
            if !b.armed {
                // Armed once clear of the shooter by more than it can move in a tick.
                let o = self.tanks[b.owner as usize];
                let reach = BULLET_RADIUS + ARM_CLEARANCE;
                let near = o.alive && geom::circle_near_tank(b.x, b.y, o.x, o.y, o.angle, reach);
                self.bullets[k].armed = !near;
            }
        }
        self.events.destroyed = destroyed;
        self.events.killers = killers;

        // 8. Scores, respawns, round state.
        if self.config.mode == Mode::Deathmatch {
            self.finish_deathmatch_tick(destroyed, &killers);
        } else {
            self.finish_round_tick();
        }
        self.tick += 1;
    }

    fn drive(&mut self, i: usize, inp: Input) {
        let map = &self.map;
        let t = &mut self.tanks[i];
        let turn = inp.turn as i32 * TURN_RATE / INPUT_LEVELS;
        if turn != 0 {
            let angle = t.angle.wrapping_add(turn as u16);
            if let Some((px, py)) = geom::rotation_push(map, t.x, t.y, angle) {
                t.x += px;
                t.y += py;
                t.angle = angle;
            }
        }
        let speed = if inp.mv >= 0 {
            FORWARD_SPEED
        } else {
            REVERSE_SPEED
        };
        let v = inp.mv as i64 * speed as i64 / INPUT_LEVELS as i64;
        if v != 0 {
            let dx = v * cos(t.angle) as i64 / geom::ONE;
            let dy = v * sin(t.angle) as i64 / geom::ONE;
            translate(map, t, dx, dy);
        }
    }

    fn separate(&mut self) {
        let n = self.players();
        let mut used = [0i64; MAX_TANKS];
        for _ in 0..SEP_PASSES {
            let mut corr = [(0i64, 0i64); MAX_TANKS];
            let mut any = false;
            for i in 0..n {
                if !self.tanks[i].alive {
                    continue;
                }
                for j in i + 1..n {
                    if !self.tanks[j].alive {
                        continue;
                    }
                    let (a, b) = (&self.tanks[i], &self.tanks[j]);
                    let (px, py) = geom::pair_push((a.x, a.y, a.angle), (b.x, b.y, b.angle));
                    let (hx, hy) = (px / 2, py / 2);
                    if hx != 0 || hy != 0 {
                        any = true;
                        corr[i].0 -= hx;
                        corr[i].1 -= hy;
                        corr[j].0 += hx;
                        corr[j].1 += hy;
                    }
                }
            }
            if !any {
                break;
            }
            for (i, &(cx, cy)) in corr.iter().enumerate().take(n) {
                let budget = SEP_CAP as i64 - used[i];
                if (cx == 0 && cy == 0) || budget <= 0 {
                    continue;
                }
                let (cx, cy) = clamp_len(cx, cy, budget);
                let t = &mut self.tanks[i];
                let (x0, y0) = (t.x, t.y);
                translate(&self.map, t, cx, cy);
                used[i] += len_ceil((t.x - x0) as i64, (t.y - y0) as i64);
            }
        }
    }

    fn fire(&mut self, i: usize, destroyed: &mut u8, killers: &mut [u8; MAX_TANKS]) {
        let alive = self
            .bullets()
            .iter()
            .filter(|b| b.owner as usize == i)
            .count();
        if alive >= BULLET_MAX_ALIVE as usize {
            return;
        }
        self.events.fired |= 1 << i;
        let t = self.tanks[i];
        let (c, s) = (cos(t.angle) as i64, sin(t.angle) as i64);
        let mut v = (
            (BULLET_SPEED as i64 * c / geom::ONE) as i32,
            (BULLET_SPEED as i64 * s / geom::ONE) as i32,
        );
        let mx = (MUZZLE_DISTANCE as i64 * c / geom::ONE) as i32;
        let my = (MUZZLE_DISTANCE as i64 * s / geom::ONE) as i32;
        let (mut x, mut y) = (t.x, t.y);
        let v0 = v;
        let path = geom::trace(&self.map, &mut x, &mut y, mx, my, &mut v);
        let bounced = v != v0;
        let hit = self.first_hit(&path, Some(i as u8));
        if hit != 0 {
            *destroyed |= hit;
            if bounced {
                self.events.bounce_hits |= hit;
            }
            for (v, killer) in killers.iter_mut().enumerate() {
                if hit & (1 << v) != 0 {
                    *killer |= 1 << i;
                }
            }
            return;
        }
        self.bullets[self.nb] = Bullet {
            id: self.next_id,
            x,
            y,
            vx: v.0,
            vy: v.1,
            life: BULLET_LIFETIME as u16,
            owner: i as u8,
            armed: false,
            bounced,
        };
        self.nb += 1;
        self.next_id += 1;
    }

    fn first_hit(&self, path: &Path, skip: Option<u8>) -> u8 {
        let mut targets = [(0u8, 0i32, 0i32, 0u16); MAX_TANKS];
        let mut n = 0;
        for (i, t) in self.tanks().iter().enumerate() {
            if t.alive && skip != Some(i as u8) {
                targets[n] = (i as u8, t.x, t.y, t.angle);
                n += 1;
            }
        }
        geom::first_hit(path, &targets[..n])
    }

    fn alive_sides(&self) -> u8 {
        self.tanks()
            .iter()
            .filter(|t| t.alive)
            .fold(0u8, |m, t| m | 1 << t.side)
    }

    fn finish_round_tick(&mut self) {
        let sides = self.alive_sides();
        match self.phase {
            Phase::Playing => {
                self.play_ticks += 1;
                if sides.count_ones() <= 1 {
                    self.phase = Phase::EndDelay;
                    self.timer = END_DELAY as u32;
                } else if self.play_ticks >= ROUND_TIMEOUT as u32 {
                    self.end(Outcome::Draw);
                }
            }
            Phase::EndDelay => {
                self.timer -= 1;
                if self.timer == 0 {
                    if sides.count_ones() == 1 {
                        let side = sides.trailing_zeros() as u8;
                        let n = self.players();
                        for t in self.tanks[..n].iter_mut() {
                            if t.side == side {
                                t.score += SURVIVOR_POINTS;
                            }
                        }
                        self.end(Outcome::Win(side));
                    } else {
                        self.end(Outcome::Draw);
                    }
                }
            }
            _ => {}
        }
    }

    fn finish_deathmatch_tick(&mut self, destroyed: u8, killers: &[u8; MAX_TANKS]) {
        let n = self.players();
        for (v, &kill) in killers.iter().enumerate().take(n) {
            if destroyed & (1 << v) == 0 {
                continue;
            }
            for k in 0..n {
                if kill & (1 << k) != 0 {
                    self.tanks[k].score += if k == v {
                        DM_SUICIDE_POINTS
                    } else {
                        DM_KILL_POINTS
                    };
                }
            }
        }
        // Timers already running count down first; this tick's victims start a full wait.
        for i in 0..n {
            let t = self.tanks[i];
            if !t.alive && t.respawn > 0 && destroyed & (1 << i) == 0 {
                self.tanks[i].respawn -= 1;
                if self.tanks[i].respawn == 0 {
                    self.respawn(i);
                }
            }
        }
        for i in 0..n {
            if destroyed & (1 << i) != 0 {
                self.tanks[i].respawn = DM_RESPAWN_DELAY as u16;
            }
        }
        let leader = self.unique_leader();
        match self.phase {
            Phase::Playing => {
                self.play_ticks += 1;
                if self.play_ticks >= DM_DURATION as u32 {
                    match leader {
                        Some(s) => self.end(Outcome::Win(s)),
                        None => self.phase = Phase::Overtime,
                    }
                }
            }
            Phase::Overtime => {
                self.overtime_ticks += 1;
                if let Some(s) = leader {
                    self.end(Outcome::Win(s));
                } else if self.overtime_ticks >= DM_OVERTIME as u32 {
                    self.end(Outcome::Draw);
                }
            }
            _ => {}
        }
    }

    fn unique_leader(&self) -> Option<u8> {
        let tanks = self.tanks();
        let best = tanks.iter().map(|t| t.score).max()?;
        let mut it = tanks.iter().filter(|t| t.score == best);
        let first = it.next()?;
        if it.next().is_some() {
            None
        } else {
            Some(first.side)
        }
    }

    /// Respawn at the cell center farthest from the nearest living opponent (R-MODE-004).
    fn respawn(&mut self, i: usize) {
        let n = self.players();
        let mut best = -1i64;
        let mut cands = [(0u8, 0u8); (MAX_COLS * MAX_ROWS) as usize];
        let mut nc = 0;
        for r in 0..self.map.rows {
            for c in 0..self.map.cols {
                if !self.map.cell(c, r) {
                    continue;
                }
                let (x, y) = center(c, r);
                let mut d = i64::MAX;
                for (j, o) in self.tanks[..n].iter().enumerate() {
                    if j != i && o.alive {
                        let (dx, dy) = ((x - o.x) as i64, (y - o.y) as i64);
                        d = d.min(dx * dx + dy * dy);
                    }
                }
                if d == i64::MAX {
                    d = 0;
                }
                if d > best {
                    best = d;
                    nc = 0;
                }
                if d == best {
                    cands[nc] = (c as u8, r as u8);
                    nc += 1;
                }
            }
        }
        let (c, r) = cands[self.rng.below(nc as u32) as usize];
        let angle = self.rng.angle();
        let (x, y) = center(c as i32, r as i32);
        let t = &mut self.tanks[i];
        t.x = x;
        t.y = y;
        t.angle = angle;
        t.alive = true;
        t.respawn = 0;
        self.events.respawned |= 1 << i;
    }

    fn end(&mut self, outcome: Outcome) {
        self.phase = Phase::Over;
        self.timer = 0;
        self.outcome = outcome;
    }

    /// State hash (R-TICK-003).
    pub fn state_hash(&self) -> u64 {
        let mut h = StateHasher::new()
            .word(crate::KERNEL_VERSION as u64)
            .word(self.config.mode as u64)
            .word(self.config.players as u64)
            .flag(self.config.symmetric)
            .word(self.tick as u64)
            .word(self.rng.state)
            .word(self.phase as u64)
            .word(self.timer as u64)
            .word(self.play_ticks as u64)
            .word(self.overtime_ticks as u64)
            .int(self.outcome.code())
            .int(self.map.cols as i64)
            .int(self.map.rows as i64);
        for r in 0..self.map.rows as usize {
            h = h.word(self.map.active[r] as u64);
        }
        for r in 0..=self.map.rows as usize {
            h = h.word(self.map.hwall[r] as u64);
        }
        for r in 0..self.map.rows as usize {
            h = h.word(self.map.vwall[r] as u64);
        }
        h = h.word(self.players() as u64);
        for t in self.tanks() {
            h = h
                .int(t.x as i64)
                .int(t.y as i64)
                .word(t.angle as u64)
                .flag(t.alive)
                .word(t.side as u64)
                .word(t.respawn as u64)
                .int(t.score as i64);
        }
        h = h.word(self.nb as u64);
        for b in self.bullets() {
            h = h
                .word(b.id as u64)
                .int(b.x as i64)
                .int(b.y as i64)
                .int(b.vx as i64)
                .int(b.vy as i64)
                .word(b.life as u64)
                .word(b.owner as u64)
                .flag(b.armed);
        }
        h.word(self.next_id as u64).finish()
    }
}

/// Moves a tank along x, then y, stopping before walls (R-TANK-009).
fn translate(map: &Map, t: &mut Tank, dx: i64, dy: i64) {
    if dx != 0 {
        let d = geom::sweep(map, t.x, t.y, t.angle, dx.signum(), 0, dx.abs());
        t.x += (d * dx.signum()) as i32;
    }
    if dy != 0 {
        let d = geom::sweep(map, t.x, t.y, t.angle, 0, dy.signum(), dy.abs());
        t.y += (d * dy.signum()) as i32;
    }
}

/// Scales (x, y) down so its length is at most `max`, truncating toward zero.
fn clamp_len(x: i64, y: i64, max: i64) -> (i64, i64) {
    let l = len_ceil(x, y);
    if l <= max {
        (x, y)
    } else {
        (x * max / l, y * max / l)
    }
}

/// Spawns for every seat, or `None` if this map cannot hold them (R-MAP-007 .. R-MAP-009).
fn place_spawns(map: &Map, rng: &mut Rng, config: Config) -> Option<[Tank; MAX_TANKS]> {
    let n = config.players as usize;
    let mut cells = [(0i32, 0i32); (MAX_COLS * MAX_ROWS) as usize];
    let mut ncells = 0;
    for r in 0..map.rows {
        for c in 0..map.cols {
            if map.cell(c, r) {
                cells[ncells] = (c, r);
                ncells += 1;
            }
        }
    }
    let mirror = |p: (i32, i32)| (map.cols - 1 - p.0, map.rows - 1 - p.1);
    let mut placed = [(0i32, 0i32); MAX_TANKS];
    let mut tanks = [Tank::default(); MAX_TANKS];
    let mut seat = 0;
    while seat < n {
        let pair = config.symmetric && seat + 1 < n;
        let far = |p: (i32, i32), k: usize| placed[..k].iter().all(|&q| cheb(p, q) >= 2);
        let mut cand = [(0i32, 0i32); (MAX_COLS * MAX_ROWS) as usize];
        let mut nc = 0;
        for &p in &cells[..ncells] {
            let ok = if pair {
                let m = mirror(p);
                cheb(p, m) >= 2 && far(p, seat) && far(m, seat)
            } else {
                far(p, seat)
            };
            if ok {
                cand[nc] = p;
                nc += 1;
            }
        }
        if nc == 0 {
            return None;
        }
        let p = cand[rng.below(nc as u32) as usize];
        let angle = rng.angle();
        let side = |s: usize| {
            if config.mode == Mode::Teams {
                (s % 2) as u8
            } else {
                s as u8
            }
        };
        let (x, y) = center(p.0, p.1);
        placed[seat] = p;
        tanks[seat] = Tank {
            x,
            y,
            angle,
            alive: true,
            side: side(seat),
            respawn: 0,
            score: 0,
        };
        if pair {
            let m = mirror(p);
            let (x, y) = center(m.0, m.1);
            placed[seat + 1] = m;
            tanks[seat + 1] = Tank {
                x,
                y,
                angle: angle.wrapping_add(32_768),
                alive: true,
                side: side(seat + 1),
                respawn: 0,
                score: 0,
            };
            seat += 2;
        } else {
            seat += 1;
        }
    }
    Some(tanks)
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;

    /// A corridor 4 cells long, 1 cell high, walled all round.
    fn corridor() -> Map {
        let mut m = Map::empty(4, 1);
        m.active[0] = 0b1111;
        m.hwall[0] = 0b1111;
        m.hwall[1] = 0b1111;
        m.vwall[0] = 1 | 1 << 4;
        m
    }

    fn duel_on(map: Map, a: (i32, i32, u16), b: (i32, i32, u16)) -> World {
        let mut w = World::new(Config::duel(false), 1);
        w.map = map;
        w.phase = Phase::Playing;
        w.timer = 0;
        for (t, p) in w.tanks.iter_mut().zip([a, b]) {
            t.x = p.0;
            t.y = p.1;
            t.angle = p.2;
            t.alive = true;
        }
        w
    }

    #[test]
    fn pushing_a_pinned_tank_leaves_little_overlap() {
        // B sits with its barrel against the east wall; A drives into B's back for 3 s.
        let y = HALF_CELL;
        let bx = 4 * CELL - WALL_HALF - BARREL_REACH - 1;
        let mut w = duel_on(corridor(), (bx - 600_000, y, 0), (bx, y, 0));
        let push = [
            Input {
                mv: 1024,
                ..Input::default()
            },
            Input::default(),
        ];
        let mut worst = 0;
        for tick in 0..180 {
            w.step(&push);
            crate::check::check_state(&w).unwrap();
            let (a, b) = (w.tanks[0], w.tanks[1]);
            let (px, py) = geom::pair_push((a.x, a.y, a.angle), (b.x, b.y, b.angle));
            if tick > 60 {
                worst = worst.max(len_ceil(px, py));
            }
        }
        // B may close the 1-unit gap to the wall, no more.
        assert!(
            w.tanks[1].x <= bx + 1,
            "the pinned tank moved into the wall"
        );
        std::println!("steady-state overlap: {worst} units");
        // Steady state: A re-enters by one tick of motion and three passes win most of it back.
        assert!(worst < 6_000, "overlap {worst} units");
    }

    #[test]
    fn point_blank_shot_into_wall() {
        // Barrel touching the east wall; fire once and stand still.
        let y = HALF_CELL;
        let x = 4 * CELL - WALL_HALF - BARREL_REACH - 1;
        // Two open rows; the other tank waits in row 1, out of the line of fire.
        let mut m = Map::empty(4, 2);
        m.active[0] = 0b1111;
        m.active[1] = 0b1111;
        m.hwall[0] = 0b1111;
        m.hwall[2] = 0b1111;
        m.vwall[0] = 1 | 1 << 4;
        m.vwall[1] = 1 | 1 << 4;
        let mut w = duel_on(m, (x, y, 0), (HALF_CELL, CELL + HALF_CELL, 16_384));
        let fire = [
            Input {
                fire: true,
                ..Input::default()
            },
            Input::default(),
        ];
        w.step(&fire);
        // The muzzle sweep reflected off the wall: the bullet heads back through the shooter.
        let b = w.bullets()[0];
        assert!(b.vx < 0 && !b.armed);
        let mut died = None;
        for t in 1..600 {
            w.step(&[Input::default(); 2]);
            if !w.tanks[0].alive {
                died = Some(t);
                break;
            }
        }
        // Protection covers the pass through the shooter (R-FIRE-006); the bullet comes back
        // from the far wall armed and destroys a shooter that never moved (R-BULLET-008).
        let died = died.expect("the returning bullet should hit the shooter");
        assert!(died > 100, "destroyed after only {died} ticks");
    }

    #[test]
    fn bullet_lives_exactly_its_lifetime() {
        // Two rows sealed from each other: tanks idle in row 0, a bullet bounces in row 1.
        let mut m = Map::empty(4, 2);
        m.active[0] = 0b1111;
        m.active[1] = 0b1111;
        m.hwall[0] = 0b1111;
        m.hwall[1] = 0b1111;
        m.hwall[2] = 0b1111;
        m.vwall[0] = 1 | 1 << 4;
        m.vwall[1] = 1 | 1 << 4;
        let y = HALF_CELL;
        let mut w = duel_on(m, (HALF_CELL, y, 0), (3 * CELL + HALF_CELL, y, 0));
        let a: u16 = 5_000;
        w.bullets[0] = Bullet {
            id: 0,
            x: 2 * CELL,
            y: CELL + HALF_CELL,
            vx: (BULLET_SPEED as i64 * cos(a) as i64 / geom::ONE) as i32,
            vy: (BULLET_SPEED as i64 * sin(a) as i64 / geom::ONE) as i32,
            life: BULLET_LIFETIME as u16,
            owner: 0,
            armed: true,
            bounced: false,
        };
        w.nb = 1;
        w.next_id = 1;
        let mut ticks = 0;
        while !w.bullets().is_empty() {
            let prev = w.clone();
            w.step(&[Input::default(); 2]);
            crate::check::check_step(&prev, &w).unwrap();
            ticks += 1;
            assert!(ticks <= BULLET_LIFETIME, "bullet outlived its lifetime");
        }
        assert_eq!(ticks, BULLET_LIFETIME);
    }

    #[test]
    fn head_on_tanks_stop_without_bouncing() {
        let y = HALF_CELL;
        let mut w = duel_on(corridor(), (CELL, y, 0), (3 * CELL, y, 32_768));
        let both = [Input {
            mv: 1024,
            ..Input::default()
        }; 2];
        for _ in 0..240 {
            let prev = w.clone();
            w.step(&both);
            crate::check::check_step(&prev, &w).unwrap();
        }
        // Symmetric start, symmetric inputs: they meet in the middle and stay there.
        assert_eq!(w.tanks[0].x + w.tanks[1].x, 4 * CELL);
        assert!(w.tanks[1].x - w.tanks[0].x > 2 * HALF_LENGTH);
    }
}
