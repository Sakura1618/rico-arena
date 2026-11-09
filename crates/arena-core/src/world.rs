//! World state and the tick pipeline (R-TICK-001).

use crate::geom;
use crate::hash::StateHasher;
use crate::map::{Map, MAX_COLS, MAX_ROWS};
use crate::params::*;
use crate::rng::Rng;
use crate::trig::{cos, sin};

pub const MAX_TANKS: usize = 4;
/// Projectile slots: normal bullets and weapon projectiles together (R-WPN-003).
pub const MAX_BULLETS: usize = WEAPON_MAX_PROJECTILES as usize;
/// Crates on the map at once: the symmetric cap (R-CRATE-003) is the larger one.
pub const MAX_CRATES: usize = 2 * CRATE_MAX_PAIRS as usize;
/// Mines on the map at once (R-WPN-009).
pub const MAX_MINES: usize = WEAPON_MAX_MINES as usize;
/// Weapons a tank can store (R-WPN-001).
pub const HOLD: usize = WEAPON_HOLD_MAX as usize;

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
    /// Crates and weapons (R-CRATE-001).
    pub weapons: bool,
}

impl Config {
    pub const fn duel(symmetric: bool) -> Config {
        Config {
            mode: Mode::Duel,
            players: 2,
            symmetric,
            weapons: false,
        }
    }
    pub const fn free_for_all(symmetric: bool) -> Config {
        Config {
            mode: Mode::FreeForAll,
            players: FFA_PLAYERS as u8,
            symmetric,
            weapons: false,
        }
    }
    pub const fn teams(symmetric: bool) -> Config {
        Config {
            mode: Mode::Teams,
            players: 2 * TEAM_SIZE as u8,
            symmetric,
            weapons: false,
        }
    }
    pub const fn deathmatch(players: u8, symmetric: bool) -> Config {
        Config {
            mode: Mode::Deathmatch,
            players,
            symmetric,
            weapons: false,
        }
    }
    /// The same configuration with crates and weapons switched on or off.
    pub const fn with_weapons(self, weapons: bool) -> Config {
        Config { weapons, ..self }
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
/// request for this tick and `hold` the trigger held down (R-FIRE-001).
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Input {
    pub mv: i16,
    pub turn: i16,
    pub fire: bool,
    pub hold: bool,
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
            ..self
        }
    }
}

/// Weapon codes (R-CRATE-004). 0 means no weapon.
pub mod weapon {
    pub const NONE: u8 = 0;
    pub const TWIN: u8 = 1;
    pub const SHOTGUN: u8 = 2;
    pub const GATLING: u8 = 3;
    pub const LASER: u8 = 4;
    pub const MISSILE: u8 = 5;
    pub const MINE: u8 = 6;
    pub const SHIELD: u8 = 7;
    pub const KINDS: u8 = 7;
}

/// Projectile kinds (R-WPN-003).
pub mod shot {
    pub const BULLET: u8 = 0;
    pub const TWIN: u8 = 1;
    pub const PELLET: u8 = 2;
    pub const GATLING: u8 = 3;
    pub const LASER: u8 = 4;
    pub const MISSILE: u8 = 5;
    pub const FRAGMENT: u8 = 6;
}

/// Radius of a projectile kind.
pub const fn shot_radius(kind: u8) -> i32 {
    match kind {
        shot::PELLET => SHOTGUN_RADIUS,
        shot::GATLING => GATLING_RADIUS,
        shot::LASER => LASER_RADIUS,
        shot::MISSILE => MISSILE_RADIUS,
        shot::FRAGMENT => MINE_FRAGMENT_RADIUS,
        _ => BULLET_RADIUS,
    }
}

/// Uses a fresh weapon of each kind allows: shots, rounds or mines (R-WPN-004 .. R-WPN-009).
pub const fn weapon_ammo(w: u8) -> u8 {
    match w {
        weapon::TWIN => (TWIN_BULLETS / 2) as u8,
        weapon::SHOTGUN => SHOTGUN_SHOTS as u8,
        weapon::GATLING => GATLING_ROUNDS as u8,
        weapon::LASER | weapon::MISSILE => 1,
        weapon::MINE => MINE_COUNT as u8,
        _ => 0,
    }
}

/// A tank's weapons and weapon timers (R-WPN-001). All zero with weapons off.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Arms {
    /// Stored weapons in pickup order; the first is in use. 0 marks an empty slot.
    pub held: [u8; HOLD],
    /// Uses left of each stored weapon.
    pub ammo: [u8; HOLD],
    /// Shotgun: ticks until the next shot is allowed.
    pub cooldown: u8,
    /// Gatling: consecutive ticks the trigger has been held, 0 when released.
    pub gun: u16,
    /// Gatling: rounds fired since the trigger was last pressed.
    pub burst: u8,
    /// Laser: ticks the tank is still frozen.
    pub freeze: u8,
    /// Ticks of shield left.
    pub shield: u16,
}

impl Arms {
    pub fn count(&self) -> usize {
        self.held.iter().filter(|&&w| w != weapon::NONE).count()
    }

    pub fn head(&self) -> u8 {
        self.held[0]
    }

    fn push(&mut self, w: u8) {
        let k = self.count();
        self.held[k] = w;
        self.ammo[k] = weapon_ammo(w);
    }

    /// Spends one use of the weapon in use, dropping it when empty.
    fn spend(&mut self) {
        self.ammo[0] -= 1;
        if self.ammo[0] == 0 {
            for k in 1..HOLD {
                self.held[k - 1] = self.held[k];
                self.ammo[k - 1] = self.ammo[k];
            }
            self.held[HOLD - 1] = weapon::NONE;
            self.ammo[HOLD - 1] = 0;
            self.cooldown = 0;
            self.gun = 0;
            self.burst = 0;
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
    pub arms: Arms,
}

/// A projectile: a normal bullet or a weapon's (R-WPN-003).
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Bullet {
    pub id: u32,
    pub x: i32,
    pub y: i32,
    pub vx: i32,
    pub vy: i32,
    pub life: u16,
    pub owner: u8,
    /// A [`shot`] kind.
    pub kind: u8,
    /// False while the bullet still overlaps its shooter (R-FIRE-006).
    pub armed: bool,
    /// Whether it has reflected off a wall. Statistics only: no rule reads it, and it is
    /// not part of the state hash.
    pub bounced: bool,
    /// Missiles: the heading the velocity is derived from (R-WPN-008); 0 otherwise.
    pub heading: u16,
    /// Seats whose shield circle contained the launch point: those shields never absorb
    /// it (R-WPN-010).
    pub exempt: u8,
}

/// Mine states (R-WPN-009).
pub mod mine {
    pub const PENDING: u8 = 0;
    pub const ARMED: u8 = 1;
    pub const TRIGGERED: u8 = 2;
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Mine {
    pub id: u32,
    pub x: i32,
    pub y: i32,
    pub owner: u8,
    /// A [`mine`] state.
    pub state: u8,
    /// Ticks since it was placed, counted up to `MINE_VISIBLE`.
    pub age: u16,
}

impl Mine {
    /// Drawn on screen and sent to bots (R-AI-003).
    pub fn visible(&self) -> bool {
        self.state == mine::TRIGGERED || (self.age as i32) < MINE_VISIBLE
    }
}

/// A crate at a cell center (R-CRATE-003).
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Crate {
    pub col: u8,
    pub row: u8,
    /// A [`weapon`] code.
    pub weapon: u8,
}

impl Crate {
    pub fn pos(&self) -> (i32, i32) {
        center(self.col as i32, self.row as i32)
    }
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
    /// Seats that picked up a crate this tick.
    pub picked: u8,
    /// Seats whose shield absorbed a projectile this tick.
    pub absorbed: u8,
    /// Mines that exploded this tick.
    pub exploded: u8,
    /// Crates that appeared this tick.
    pub spawned: u8,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct World {
    pub(crate) config: Config,
    pub(crate) map: Map,
    pub(crate) tanks: [Tank; MAX_TANKS],
    pub(crate) bullets: [Bullet; MAX_BULLETS],
    pub(crate) nb: usize,
    pub(crate) next_id: u32,
    pub(crate) crates: [Crate; MAX_CRATES],
    pub(crate) nc: usize,
    /// Ticks until the next crate draw (R-CRATE-002); 0 before play starts.
    pub(crate) crate_timer: u32,
    pub(crate) mines: [Mine; MAX_MINES],
    pub(crate) nm: usize,
    pub(crate) next_mine: u32,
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

/// `len · (cos a, sin a)`, truncated toward zero (R-TANK-008).
#[inline]
fn polar(len: i32, a: u16) -> (i32, i32) {
    (
        (len as i64 * cos(a) as i64 / geom::ONE) as i32,
        (len as i64 * sin(a) as i64 / geom::ONE) as i32,
    )
}

/// The heading after the reflections that turned velocity `v0` into `v` (R-WPN-008).
#[inline]
fn reflect_heading(h: u16, v0: (i32, i32), v: (i32, i32)) -> u16 {
    let mut h = h;
    if v.0 != v0.0 {
        h = 32_768u16.wrapping_sub(h);
    }
    if v.1 != v0.1 {
        h = h.wrapping_neg();
    }
    h
}

/// One projectile a seat launches this tick: start point, direction and kind.
#[derive(Clone, Copy, Default)]
struct Launch {
    x: i32,
    y: i32,
    angle: u16,
    speed: i32,
    kind: u8,
    life: u16,
}

/// What a seat does in the fire step (R-TICK-001 step 6).
#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Plan {
    #[default]
    None,
    Bullet,
    Twin,
    Shotgun,
    /// Gatling: the trigger is held; `true` when a round leaves this tick.
    Gatling(bool),
    /// Gatling in use but the trigger is up.
    GatlingRelease,
    Laser,
    Missile,
    Mine,
}

impl Plan {
    /// Upper bound on the projectiles this plan creates.
    fn shots(self) -> usize {
        match self {
            Plan::Bullet | Plan::Laser | Plan::Missile | Plan::Gatling(true) => 1,
            Plan::Twin => 2,
            Plan::Shotgun => SHOTGUN_PELLETS as usize,
            _ => 0,
        }
    }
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
                    crates: [Crate::default(); MAX_CRATES],
                    nc: 0,
                    crate_timer: 0,
                    mines: [Mine::default(); MAX_MINES],
                    nm: 0,
                    next_mine: 0,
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
    pub fn crates(&self) -> &[Crate] {
        &self.crates[..self.nc]
    }
    pub fn mines(&self) -> &[Mine] {
        &self.mines[..self.nm]
    }
    /// Ticks until the next crate draw.
    pub fn crate_timer(&self) -> u32 {
        self.crate_timer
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

    /// Places crates and stops further crate draws. For tests and scenarios that need fixed
    /// crates (R-INV-004 is checked this way): crates beyond the cap are ignored.
    pub fn set_crates(&mut self, crates: &[Crate], spawning: bool) {
        self.nc = crates.len().min(MAX_CRATES);
        self.crates = [Crate::default(); MAX_CRATES];
        self.crates[..self.nc].copy_from_slice(&crates[..self.nc]);
        if !spawning {
            self.crate_timer = u32::MAX;
        }
    }

    /// Test support: the same world on another map (tanks keep their places).
    #[doc(hidden)]
    pub fn with_map_for_tests(mut self, map: Map) -> World {
        self.map = map;
        self
    }

    /// Test support: puts a seat's tank, alive, at a pose.
    #[doc(hidden)]
    pub fn place_tank_for_tests(&mut self, seat: usize, x: i32, y: i32, angle: u16) {
        let t = &mut self.tanks[seat];
        t.x = x;
        t.y = y;
        t.angle = angle;
        t.alive = true;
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
                    if self.config.weapons && self.crate_timer == 0 {
                        self.crate_timer = self.draw_interval();
                    }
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

        // 3. Tank motion, each tank on its own against the walls; frozen tanks stay put.
        for (i, inp) in input.iter().enumerate().take(n) {
            if !self.tanks[i].alive {
                continue;
            }
            if self.tanks[i].arms.freeze > 0 {
                self.tanks[i].arms.freeze -= 1;
            } else {
                self.drive(i, *inp);
            }
        }
        // 4. Tank separation.
        self.separate();

        // 5. Pickups.
        if self.config.weapons {
            self.pickups();
        }

        // 6. Fire.
        let mut destroyed = 0u8;
        let mut killers = [0u8; MAX_TANKS];
        self.fire_all(&input, &mut destroyed, &mut killers);

        // 7. Projectiles: missiles steer, then everything advances and finds its first hit.
        self.steer_missiles();
        let mut shields = [(0u8, 0i32, 0i32); MAX_TANKS];
        let mut ns = 0;
        for (i, t) in self.tanks().iter().enumerate() {
            if t.alive && t.arms.shield > 0 {
                shields[ns] = (i as u8, t.x, t.y);
                ns += 1;
            }
        }
        // Tanks that can be hit; no tank moves or dies until every projectile has moved.
        let mut targets = [(0u8, 0i32, 0i32, 0u16); MAX_TANKS];
        let mut nt = 0;
        for (i, t) in self.tanks().iter().enumerate() {
            if t.alive {
                targets[nt] = (i as u8, t.x, t.y, t.angle);
                nt += 1;
            }
        }
        let mut gone = [false; MAX_BULLETS];
        for (k, gone_k) in gone.iter_mut().enumerate().take(self.nb) {
            let mut b = self.bullets[k];
            let radius = shot_radius(b.kind);
            // Shields the projectile starts outside of can absorb it (R-WPN-010).
            let mut outside = [(0u8, 0i32, 0i32); MAX_TANKS];
            let mut no = 0;
            for &(s, x, y) in &shields[..ns] {
                if b.exempt & 1 << s == 0 && !geom::in_disk(b.x, b.y, x, y, SHIELD_RADIUS) {
                    outside[no] = (s, x, y);
                    no += 1;
                }
            }
            let v0 = (b.vx, b.vy);
            let mut v = v0;
            let path = geom::trace_r(&self.map, &mut b.x, &mut b.y, b.vx, b.vy, &mut v, radius);
            b.bounced |= v != v0;
            if b.kind == shot::MISSILE {
                b.heading = reflect_heading(b.heading, v0, v);
            }
            b.vx = v.0;
            b.vy = v.1;
            b.life -= 1;
            let (hit, absorbed) = if b.armed {
                geom::first_hit_r(&path, &targets[..nt], radius, &outside[..no])
            } else {
                // A projectile that is not armed yet passes through its own tank.
                let mut others = [(0u8, 0i32, 0i32, 0u16); MAX_TANKS];
                let mut n = 0;
                for &t in &targets[..nt] {
                    if t.0 != b.owner {
                        others[n] = t;
                        n += 1;
                    }
                }
                geom::first_hit_r(&path, &others[..n], radius, &outside[..no])
            };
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
            } else if absorbed != 0 {
                self.events.absorbed |= absorbed;
                *gone_k = true;
            }
            if b.life == 0 {
                *gone_k = true;
            }
            self.bullets[k] = b;
        }

        // 8. Hits take effect together; spent bullets leave; protection updates.
        for (i, t) in self.tanks.iter_mut().enumerate().take(n) {
            if destroyed & (1 << i) != 0 {
                t.alive = false;
                t.arms = Arms::default();
            }
        }
        let mut kept = 0;
        for (k, &g) in gone.iter().enumerate().take(self.nb) {
            if g {
                continue;
            }
            if kept != k {
                self.bullets[kept] = self.bullets[k];
            }
            let b = &mut self.bullets[kept];
            if !b.armed {
                // Armed once clear of the shooter by more than it can move in a tick.
                let o = self.tanks[b.owner as usize];
                let reach = shot_radius(b.kind) + ARM_CLEARANCE;
                let near = o.alive && geom::circle_near_tank(b.x, b.y, o.x, o.y, o.angle, reach);
                b.armed = !near;
            }
            kept += 1;
        }
        // Free slots are kept zeroed so that equal states compare equal.
        for slot in &mut self.bullets[kept..self.nb] {
            *slot = Bullet::default();
        }
        self.nb = kept;
        self.events.destroyed = destroyed;
        self.events.killers = killers;

        // 9. Mines.
        if self.config.weapons {
            self.update_mines();
        }

        // 10. Timers, crates, scores, respawns, round state.
        for t in self.tanks[..n].iter_mut() {
            t.arms.shield = t.arms.shield.saturating_sub(1);
            t.arms.cooldown = t.arms.cooldown.saturating_sub(1);
        }
        if self.config.weapons && matches!(self.phase, Phase::Playing | Phase::Overtime) {
            self.crate_tick();
        }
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

    /// Step 5: a crate goes to the single eligible tank touching it (R-CRATE-005).
    fn pickups(&mut self) {
        let mut kept = 0;
        for c in 0..self.nc {
            let cr = self.crates[c];
            let (x, y) = cr.pos();
            let (mut who, mut count) = (0usize, 0);
            for (i, t) in self.tanks().iter().enumerate() {
                let room = cr.weapon == weapon::SHIELD || t.arms.count() < HOLD;
                if t.alive && room && geom::circle_near_tank(x, y, t.x, t.y, t.angle, CRATE_RADIUS)
                {
                    who = i;
                    count += 1;
                }
            }
            if count == 1 {
                let arms = &mut self.tanks[who].arms;
                if cr.weapon == weapon::SHIELD {
                    arms.shield = SHIELD_DURATION as u16;
                } else {
                    arms.push(cr.weapon);
                }
                self.events.picked |= 1 << who;
            } else {
                self.crates[kept] = cr;
                kept += 1;
            }
        }
        for slot in &mut self.crates[kept..self.nc] {
            *slot = Crate::default();
        }
        self.nc = kept;
    }

    /// What seat `i` does this tick, without changing anything.
    fn plan(&self, i: usize, inp: Input) -> Plan {
        let a = self.tanks[i].arms;
        match a.head() {
            weapon::GATLING => {
                if !(inp.hold || inp.fire) {
                    return Plan::GatlingRelease;
                }
                let gun = a.gun.saturating_add(1) as i32;
                let k = a.burst as i32;
                let due = 1
                    + GATLING_SPINUP
                    + (k / 2) * (GATLING_INTERVAL[0] + GATLING_INTERVAL[1])
                    + (k % 2) * GATLING_INTERVAL[0];
                Plan::Gatling(gun == due)
            }
            _ if !inp.fire => Plan::None,
            weapon::NONE => Plan::Bullet,
            weapon::TWIN => Plan::Twin,
            weapon::SHOTGUN if a.cooldown == 0 => Plan::Shotgun,
            weapon::SHOTGUN => Plan::None,
            weapon::LASER => Plan::Laser,
            weapon::MISSILE => Plan::Missile,
            weapon::MINE => Plan::Mine,
            _ => Plan::None,
        }
    }

    /// Step 6. Plans are made for every seat first; when the projectiles or mines they could
    /// create do not fit, nobody fires this tick (R-WPN-003, R-WPN-009).
    fn fire_all(
        &mut self,
        input: &[Input; MAX_TANKS],
        destroyed: &mut u8,
        killers: &mut [u8; MAX_TANKS],
    ) {
        let n = self.players();
        let mut plans = [Plan::None; MAX_TANKS];
        let (mut shots, mut mines) = (0, 0);
        for i in 0..n {
            if self.tanks[i].alive {
                plans[i] = self.plan(i, input[i]);
                shots += plans[i].shots();
                mines += (plans[i] == Plan::Mine) as usize;
            }
        }
        // Too many: nobody fires. A gatling still spins up or is released; one due to fire
        // waits, its count unchanged, so the round leaves on the first tick with room.
        let full = self.nb + shots > MAX_BULLETS || self.nm + mines > MAX_MINES;
        for (i, &plan) in plans.iter().enumerate().take(n) {
            let plan = match plan {
                Plan::Gatling(false) | Plan::GatlingRelease => plan,
                _ if full => Plan::None,
                _ => plan,
            };
            self.execute(i, plan, destroyed, killers);
        }
    }

    fn execute(&mut self, i: usize, plan: Plan, destroyed: &mut u8, killers: &mut [u8; MAX_TANKS]) {
        let t = self.tanks[i];
        let one = |angle, speed, kind, life| Launch {
            x: t.x,
            y: t.y,
            angle,
            speed,
            kind,
            life,
        };
        match plan {
            Plan::None => {}
            Plan::Bullet => {
                let alive = self
                    .bullets()
                    .iter()
                    .filter(|b| b.owner as usize == i && b.kind == shot::BULLET)
                    .count();
                if alive < BULLET_MAX_ALIVE as usize {
                    self.events.fired |= 1 << i;
                    let l = one(t.angle, BULLET_SPEED, shot::BULLET, BULLET_LIFETIME as u16);
                    self.launch(i, l, destroyed, killers);
                }
            }
            Plan::Twin => {
                self.events.fired |= 1 << i;
                // Both barrels at once, left and right of the axis (R-WPN-004).
                let side = t.angle.wrapping_add(16_384);
                for sign in [-1, 1] {
                    let (ox, oy) = polar(TWIN_OFFSET * sign, side);
                    let l = Launch {
                        x: t.x + ox,
                        y: t.y + oy,
                        ..one(t.angle, BULLET_SPEED, shot::TWIN, TWIN_LIFETIME as u16)
                    };
                    self.launch(i, l, destroyed, killers);
                }
                self.tanks[i].arms.spend();
            }
            Plan::Shotgun => {
                self.events.fired |= 1 << i;
                let span = (SHOTGUN_SPEED[1] - SHOTGUN_SPEED[0]) as i64;
                for k in 0..SHOTGUN_PELLETS / 2 {
                    let off = ((2 * k + 1) * SHOTGUN_SPACING / 2) as u16;
                    let speed = SHOTGUN_SPEED[0] + (span * ((7 * k) % 10) as i64 / 9) as i32;
                    for angle in [t.angle.wrapping_sub(off), t.angle.wrapping_add(off)] {
                        let l = one(angle, speed, shot::PELLET, SHOTGUN_LIFETIME as u16);
                        self.launch(i, l, destroyed, killers);
                    }
                }
                self.tanks[i].arms.cooldown = SHOTGUN_COOLDOWN as u8;
                self.tanks[i].arms.spend();
            }
            Plan::Gatling(round) => {
                let arms = &mut self.tanks[i].arms;
                arms.gun = arms.gun.saturating_add(1);
                if round {
                    arms.burst += 1;
                    self.events.fired |= 1 << i;
                    let l = one(
                        t.angle,
                        GATLING_SPEED,
                        shot::GATLING,
                        GATLING_LIFETIME as u16,
                    );
                    self.launch(i, l, destroyed, killers);
                    self.tanks[i].arms.spend();
                }
            }
            Plan::GatlingRelease => {
                let arms = &mut self.tanks[i].arms;
                arms.gun = 0;
                arms.burst = 0;
            }
            Plan::Laser => {
                self.events.fired |= 1 << i;
                let l = one(t.angle, LASER_SPEED, shot::LASER, LASER_LIFETIME as u16);
                self.launch(i, l, destroyed, killers);
                self.tanks[i].arms.freeze = LASER_FREEZE as u8;
                self.tanks[i].arms.spend();
            }
            Plan::Missile => {
                self.events.fired |= 1 << i;
                let l = one(
                    t.angle,
                    MISSILE_SPEED,
                    shot::MISSILE,
                    MISSILE_LIFETIME as u16,
                );
                self.launch(i, l, destroyed, killers);
                self.tanks[i].arms.spend();
            }
            Plan::Mine => {
                // Behind the tank, stopping short of a wall (R-WPN-009).
                let (dx, dy) = polar(-MINE_DROP, t.angle);
                let (x, y) = geom::sweep_point(&self.map, t.x, t.y, dx, dy, MINE_RADIUS);
                self.mines[self.nm] = Mine {
                    id: self.next_mine,
                    x,
                    y,
                    owner: i as u8,
                    state: mine::PENDING,
                    age: 0,
                };
                self.nm += 1;
                self.next_mine += 1;
                self.tanks[i].arms.spend();
            }
        }
    }

    /// Sweeps a new projectile from `l`'s start to its muzzle point (R-FIRE-004, R-FIRE-005)
    /// and adds it, unless it hits another tank on the way.
    fn launch(&mut self, i: usize, l: Launch, destroyed: &mut u8, killers: &mut [u8; MAX_TANKS]) {
        let mut v = polar(l.speed, l.angle);
        let (mx, my) = polar(MUZZLE_DISTANCE, l.angle);
        let (mut x, mut y) = (l.x, l.y);
        let v0 = v;
        let radius = shot_radius(l.kind);
        let path = geom::trace_r(&self.map, &mut x, &mut y, mx, my, &mut v, radius);
        let bounced = v != v0;
        // Shields around the launch point never absorb it; the others can, already on the
        // way to the muzzle (R-WPN-010).
        let mut targets = [(0u8, 0i32, 0i32, 0u16); MAX_TANKS];
        let mut shields = [(0u8, 0i32, 0i32); MAX_TANKS];
        let (mut nt, mut ns, mut exempt) = (0, 0, 0u8);
        for (s, t) in self.tanks().iter().enumerate() {
            if !t.alive {
                continue;
            }
            if s != i {
                targets[nt] = (s as u8, t.x, t.y, t.angle);
                nt += 1;
            }
            if t.arms.shield > 0 {
                if geom::in_disk(l.x, l.y, t.x, t.y, SHIELD_RADIUS) {
                    exempt |= 1 << s;
                } else {
                    shields[ns] = (s as u8, t.x, t.y);
                    ns += 1;
                }
            }
        }
        let (hit, absorbed) = geom::first_hit_r(&path, &targets[..nt], radius, &shields[..ns]);
        if absorbed != 0 && hit == 0 {
            self.events.absorbed |= absorbed;
            return;
        }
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
        let heading = if l.kind == shot::MISSILE {
            reflect_heading(l.angle, v0, v)
        } else {
            0
        };
        self.bullets[self.nb] = Bullet {
            id: self.next_id,
            x,
            y,
            vx: v.0,
            vy: v.1,
            life: l.life,
            owner: i as u8,
            kind: l.kind,
            armed: false,
            bounced,
            heading,
            exempt,
        };
        self.nb += 1;
        self.next_id += 1;
    }

    /// Missiles past their straight phase turn toward the single nearest living tank
    /// (R-WPN-008).
    fn steer_missiles(&mut self) {
        let n = self.players();
        for k in 0..self.nb {
            let b = self.bullets[k];
            if b.kind != shot::MISSILE || MISSILE_LIFETIME - (b.life as i32) < MISSILE_STRAIGHT {
                continue;
            }
            let mut best = i64::MAX;
            let mut ties = 0;
            let mut target = (0i64, 0i64);
            for t in self.tanks[..n].iter().filter(|t| t.alive) {
                let (dx, dy) = ((t.x - b.x) as i64, (t.y - b.y) as i64);
                let d2 = dx * dx + dy * dy;
                if d2 < best {
                    best = d2;
                    ties = 1;
                    target = (dx, dy);
                } else if d2 == best {
                    ties += 1;
                }
            }
            if ties != 1 {
                continue;
            }
            let cross = b.vx as i64 * target.1 - b.vy as i64 * target.0;
            let heading = match cross.signum() {
                1 => b.heading.wrapping_add(MISSILE_TURN_RATE as u16),
                -1 => b.heading.wrapping_sub(MISSILE_TURN_RATE as u16),
                _ => continue,
            };
            let (vx, vy) = polar(MISSILE_SPEED, heading);
            let m = &mut self.bullets[k];
            m.heading = heading;
            m.vx = vx;
            m.vy = vy;
        }
    }

    /// Step 9: mines arm, trigger and explode against the tanks alive now (R-WPN-009).
    fn update_mines(&mut self) {
        let n = self.players();
        let mut blow = [false; MAX_MINES];
        let mut count = 0;
        for (k, blow_k) in blow.iter_mut().enumerate().take(self.nm) {
            let m = self.mines[k];
            let over = self.tanks[..n].iter().any(|t| {
                t.alive && geom::circle_near_tank(m.x, m.y, t.x, t.y, t.angle, MINE_RADIUS)
            });
            let state = match (m.state, over) {
                (mine::PENDING, false) => mine::ARMED,
                (mine::ARMED, true) => mine::TRIGGERED,
                (mine::TRIGGERED, false) => {
                    *blow_k = true;
                    count += 1;
                    mine::TRIGGERED
                }
                (s, _) => s,
            };
            let m = &mut self.mines[k];
            m.state = state;
            m.age = (m.age + 1).min(MINE_VISIBLE as u16);
        }
        // Fragments of every mine due this tick, or none of them (R-WPN-009).
        if count == 0 || self.nb + count * MINE_FRAGMENTS as usize > MAX_BULLETS {
            return;
        }
        let mut shields = [(0i32, 0i32); MAX_TANKS];
        let mut ns = 0;
        for t in self.tanks[..n].iter() {
            if t.alive && t.arms.shield > 0 {
                shields[ns] = (t.x, t.y);
                ns += 1;
            }
        }
        let mut kept = 0;
        for (k, &b) in blow.iter().enumerate().take(self.nm) {
            let m = self.mines[k];
            if !b {
                self.mines[kept] = m;
                kept += 1;
                continue;
            }
            self.events.exploded += 1;
            // Fragments born inside a shield vanish at once (R-WPN-010).
            if shields[..ns]
                .iter()
                .any(|&(x, y)| geom::in_disk(m.x, m.y, x, y, SHIELD_RADIUS))
            {
                continue;
            }
            for f in 0..MINE_FRAGMENTS {
                let angle = (f * (ANGLE_UNITS / MINE_FRAGMENTS)) as u16;
                let (vx, vy) = polar(MINE_FRAGMENT_SPEED, angle);
                self.bullets[self.nb] = Bullet {
                    id: self.next_id,
                    x: m.x,
                    y: m.y,
                    vx,
                    vy,
                    life: MINE_FRAGMENT_LIFETIME as u16,
                    owner: m.owner,
                    kind: shot::FRAGMENT,
                    armed: true,
                    bounced: false,
                    heading: 0,
                    exempt: 0,
                };
                self.nb += 1;
                self.next_id += 1;
            }
        }
        for slot in &mut self.mines[kept..self.nm] {
            *slot = Mine::default();
        }
        self.nm = kept;
    }

    fn draw_interval(&mut self) -> u32 {
        let span = (CRATE_INTERVAL[1] - CRATE_INTERVAL[0] + 1) as u32;
        CRATE_INTERVAL[0] as u32 + self.rng.below(span)
    }

    /// Step 10: the crate timer, and a new crate (or pair) when it runs out (R-CRATE-002 ..
    /// R-CRATE-004, R-CRATE-006).
    fn crate_tick(&mut self) {
        if self.crate_timer > 1 {
            self.crate_timer -= 1;
            return;
        }
        self.crate_timer = self.draw_interval();
        let sym = self.config.symmetric;
        let (cap, need) = if sym {
            (2 * CRATE_MAX_PAIRS as usize, 2)
        } else {
            (CRATE_MAX_ALIVE as usize, 1)
        };
        if self.nc + need > cap {
            return;
        }
        let map = &self.map;
        let mirror = |c: i32, r: i32| (map.cols - 1 - c, map.rows - 1 - r);
        let free = |c: i32, r: i32| {
            let (x, y) = center(c, r);
            map.cell(c, r)
                && !self
                    .crates()
                    .iter()
                    .any(|k| (k.col as i32, k.row as i32) == (c, r))
                && !self.tanks().iter().any(|t| {
                    t.alive && geom::circle_near_tank(x, y, t.x, t.y, t.angle, CRATE_RADIUS)
                })
        };
        let mut cand = [(0u8, 0u8); (MAX_COLS * MAX_ROWS) as usize];
        let mut nc = 0;
        for r in 0..map.rows {
            for c in 0..map.cols {
                let ok = free(c, r)
                    && (!sym || {
                        let (mc, mr) = mirror(c, r);
                        free(mc, mr)
                    });
                if ok {
                    cand[nc] = (c as u8, r as u8);
                    nc += 1;
                }
            }
        }
        if nc == 0 {
            return;
        }
        let (c, r) = cand[self.rng.below(nc as u32) as usize];
        let w = 1 + self.rng.below(weapon::KINDS as u32) as u8;
        let (mc, mr) = (
            (self.map.cols - 1 - c as i32) as u8,
            (self.map.rows - 1 - r as i32) as u8,
        );
        let mut put = |col: u8, row: u8| {
            self.crates[self.nc] = Crate {
                col,
                row,
                weapon: w,
            };
            self.nc += 1;
            self.events.spawned += 1;
        };
        put(c, r);
        if sym && (mc, mr) != (c, r) {
            put(mc, mr);
        }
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
        t.arms = Arms::default();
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
            .flag(self.config.weapons)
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
            let a = &t.arms;
            for k in 0..HOLD {
                h = h.word(a.held[k] as u64).word(a.ammo[k] as u64);
            }
            h = h
                .word(a.cooldown as u64)
                .word(a.gun as u64)
                .word(a.burst as u64)
                .word(a.freeze as u64)
                .word(a.shield as u64);
        }
        h = h.word(self.nb as u64);
        for b in self.bullets() {
            h = h
                .word(b.id as u64)
                .word(b.kind as u64)
                .int(b.x as i64)
                .int(b.y as i64)
                .int(b.vx as i64)
                .int(b.vy as i64)
                .word(b.heading as u64)
                .word(b.life as u64)
                .word(b.owner as u64)
                .flag(b.armed)
                .word(b.exempt as u64);
        }
        h = h
            .word(self.next_id as u64)
            .word(self.crate_timer as u64)
            .word(self.nc as u64);
        for c in self.crates() {
            h = h
                .word(c.col as u64)
                .word(c.row as u64)
                .word(c.weapon as u64);
        }
        h = h.word(self.nm as u64);
        for m in self.mines() {
            h = h
                .word(m.id as u64)
                .int(m.x as i64)
                .int(m.y as i64)
                .word(m.owner as u64)
                .word(m.state as u64)
                .word(m.age as u64);
        }
        h.word(self.next_mine as u64).finish()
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
            ..Tank::default()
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
                ..Tank::default()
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
            ..Bullet::default()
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
