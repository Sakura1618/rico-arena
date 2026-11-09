//! The built-in scripted opponent, `basic` version 2.
//!
//! Every decision (each `AI_DECISION_TICKS` ticks) the bot, in order of priority:
//! 1. backs out with a random turn if it made no progress for a while;
//! 2. dodges the most imminent projectile whose straight-line path passes within reach;
//! 3. with a clear line to its target (the nearest enemy by path distance), turns to aim,
//!    fires when on target and keeps a middle distance;
//! 4. otherwise drives to a crate within a few cells if it has room for a weapon, or along
//!    the shortest grid path toward the target, dropping mines on the way if it has them.
//!
//! With normal bullets it keeps at most two in flight, fires at most every half second and
//! holds fire while one of its shots is already flying straight at the target. Weapons:
//! the gatling is held down while on target, the shotgun is fired only at close range, mines
//! are dropped while travelling, everything else is fired like a bullet. The trigger-held
//! flag always equals the fire flag (R-FIRE-001).
//! It aims only straight at the target: no bank shots, no leading, no planning around its
//! own rebounds. It decides with integers only and draws its few random choices from its
//! own seeded stream, so games with bots replay exactly.

use arena_core::params::{
    AI_DECISION_TICKS, BULLET_RADIUS, CELL, HALF_LENGTH, HALF_WIDTH, INPUT_LEVELS, TURN_RATE,
};
use arena_core::world::{shot, weapon, Input, Phase, Tank, World, HOLD};
use arena_core::Rng;

use crate::angle;
use crate::los;
use crate::nav::{self, NavCache};

/// Version of the bot's behavior. Any change to what it does bumps this.
pub const BOT_VERSION: u32 = 2;

/// Whether a bot (or any AI) decides on the world's current tick: on every
/// `AI_DECISION_TICKS`-th world tick once the countdown is over (R-AI-002). Inputs are
/// ignored during the countdown, so a bot asked to decide then would only see itself stuck.
/// Every driver of [`BasicBot`] uses this, so the batch environment, the debug page and
/// the golden scenarios all run the bot on the same ticks.
pub fn decides_now(world: &World) -> bool {
    world.phase() != Phase::Countdown && world.tick().is_multiple_of(AI_DECISION_TICKS as u32)
}

const FULL: i16 = INPUT_LEVELS as i16;
/// Bullets predicted to pass closer than this to the tank center are dodged.
const DANGER_RADIUS: i64 = (HALF_LENGTH + BULLET_RADIUS + CELL / 20) as i64;
/// How far ahead bullet paths are predicted, in ticks.
const DANGER_HORIZON: i64 = 45;
/// Decisions to wait between shots.
const FIRE_GAP: u8 = 15;
/// At most this many of its own bullets in flight when it fires: fewer stray rebounds.
const MAX_IN_FLIGHT: i32 = 2;
/// Progress check: window length in decisions, the displacement that counts as progress,
/// and how many decisions to back out for when stuck.
const STUCK_WINDOW: u8 = 20;
const STUCK_DIST: i64 = (CELL / 6) as i64;
const UNSTICK: u8 = 12;
/// With the target in sight: back off inside `NEAR`, close in beyond `FAR`.
const NEAR: i64 = (3 * CELL / 2) as i64;
const FAR: i64 = 3 * CELL as i64;
/// Radians to angle units, times 1: 65536 / (2 pi).
const PER_RADIAN: i64 = 10_430;
/// Crates farther than this many cells along the grid are ignored.
const CRATE_RANGE: u8 = 4;
/// Decisions between mines dropped while travelling.
const MINE_GAP: u8 = 30;

#[derive(Clone, Debug)]
pub struct BasicBot {
    rng: Rng,
    fire_wait: u8,
    anchor: (i32, i32),
    age: u8,
    pushing: u8,
    unstick: u8,
    unstick_turn: i16,
}

#[inline]
fn dist2(a: &Tank, b: &Tank) -> i64 {
    let (dx, dy) = ((b.x - a.x) as i64, (b.y - a.y) as i64);
    dx * dx + dy * dy
}

/// Turn input that covers `err` angle units over one decision, saturating at full turn.
#[inline]
fn turn_toward(err: i32) -> i16 {
    let ticks = arena_core::params::AI_DECISION_TICKS as i64;
    (err as i64 * INPUT_LEVELS as i64 / (ticks * TURN_RATE as i64)).clamp(-FULL as i64, FULL as i64)
        as i16
}

fn own_bullets(world: &World, seat: usize) -> i32 {
    world
        .bullets()
        .iter()
        .filter(|b| b.owner as usize == seat && b.kind == shot::BULLET)
        .count() as i32
}

/// An input with the trigger held exactly when firing (R-FIRE-001).
#[inline]
fn input(mv: i16, turn: i16, fire: bool) -> Input {
    Input {
        mv,
        turn,
        fire,
        hold: fire,
    }
}

impl BasicBot {
    pub fn new(seed: u64) -> BasicBot {
        BasicBot {
            rng: Rng::new(seed),
            fire_wait: 0,
            anchor: (0, 0),
            age: 0,
            pushing: 0,
            unstick: 0,
            unstick_turn: 0,
        }
    }

    /// The input for the next decision of `seat`. Call once per decision; the fire flag is
    /// meant for the decision's first tick only.
    pub fn decide(&mut self, world: &World, nav: &mut NavCache, seat: usize) -> Input {
        let me = world.tanks()[seat];
        self.fire_wait = self.fire_wait.saturating_sub(1);
        if !me.alive {
            self.restart_window(&me);
            self.unstick = 0;
            return Input::default();
        }
        if self.unstick > 0 {
            self.unstick -= 1;
            self.restart_window(&me);
            return input(-FULL, self.unstick_turn, false);
        }
        let input = self.choose(world, nav, seat);
        self.track(&me, input.mv != 0);
        input
    }

    fn restart_window(&mut self, me: &Tank) {
        self.anchor = (me.x, me.y);
        self.age = 0;
        self.pushing = 0;
    }

    fn track(&mut self, me: &Tank, pushing: bool) {
        self.age += 1;
        self.pushing += pushing as u8;
        if self.age < STUCK_WINDOW {
            return;
        }
        let (dx, dy) = ((me.x - self.anchor.0) as i64, (me.y - self.anchor.1) as i64);
        if dx * dx + dy * dy < STUCK_DIST * STUCK_DIST && self.pushing >= STUCK_WINDOW * 3 / 4 {
            self.unstick = UNSTICK;
            self.unstick_turn = if self.rng.below(2) == 0 { FULL } else { -FULL };
        }
        self.restart_window(me);
    }

    fn choose(&mut self, world: &World, nav: &mut NavCache, seat: usize) -> Input {
        let tanks = world.tanks();
        let me = tanks[seat];
        let map = world.map();
        let here = nav::cell_at(map, me.x, me.y);

        // Target: nearest enemy by path distance, then straight distance, then seat order.
        let mut target: Option<(usize, u8, i64)> = None;
        for (j, t) in tanks.iter().enumerate() {
            if j == seat || !t.alive || t.side == me.side {
                continue;
            }
            let field = nav.field(map, j, nav::cell_at(map, t.x, t.y));
            let key = (field[nav::index(here.0, here.1)], dist2(&me, t));
            if target.is_none_or(|(_, d, e)| key < (d, e)) {
                target = Some((j, key.0, key.1));
            }
        }

        let held = me.arms.head();
        let mut fire = false;
        let mut sight: Option<Input> = None;
        if let Some((j, _, d2)) = target {
            let t = tanks[j];
            if los::clear(map, me.x, me.y, t.x, t.y, BULLET_RADIUS) {
                let want = angle::atan2((t.y - me.y) as i64, (t.x - me.x) as i64);
                let err = angle::diff(want, me.angle);
                let dist = (d2 as u64).isqrt() as i64;
                let tol = (HALF_WIDTH as i64 * PER_RADIAN / dist.max(1)).clamp(150, 3000) as i32;
                let clear = !self.teammate_in_line(world, seat, want, d2);
                match held {
                    weapon::GATLING => fire = err.abs() <= 2 * tol && clear,
                    weapon::SHOTGUN => fire = err.abs() <= 3 * tol && dist < FAR && clear,
                    weapon::MINE => {}
                    _ => {
                        let room = held != weapon::NONE || own_bullets(world, seat) < MAX_IN_FLIGHT;
                        if err.abs() <= tol
                            && self.fire_wait == 0
                            && room
                            && !shot_pending(world, seat, &t)
                            && clear
                        {
                            fire = true;
                            self.fire_wait = FIRE_GAP;
                        }
                    }
                }
                let facing = err.abs() < 8192;
                let mv = if dist > FAR && facing {
                    FULL
                } else if dist < NEAR && facing {
                    -FULL
                } else {
                    0
                };
                sight = Some(input(mv, turn_toward(err), fire));
            }
        }

        if let Some((mv, turn)) = self.dodge(world, seat) {
            return input(mv, turn, fire);
        }
        if let Some(sight) = sight {
            return sight;
        }
        // A crate within reach, if there is room for its weapon (R-CRATE-005).
        let mut crate_goal = None;
        if me.arms.count() < HOLD && !world.crates().is_empty() {
            let mut from_here = [nav::FAR; nav::GRID];
            nav::bfs(map, here, &mut from_here);
            let near = world
                .crates()
                .iter()
                .map(|c| {
                    (
                        from_here[nav::index(c.col as i32, c.row as i32)],
                        c.col,
                        c.row,
                    )
                })
                .filter(|&(d, ..)| d <= CRATE_RANGE)
                .min();
            if let Some((_, c, r)) = near {
                crate_goal = Some((c as i32, r as i32));
            }
        }
        let goal = if let Some(cell) = crate_goal {
            let mut to_crate = [nav::FAR; nav::GRID];
            nav::bfs(map, cell, &mut to_crate);
            match nav::step_toward(map, &to_crate, here) {
                Some(k) => nav::cell_center(here.0 + nav::DIRS[k].0, here.1 + nav::DIRS[k].1),
                None => nav::cell_center(cell.0, cell.1),
            }
        } else {
            let Some((j, _, _)) = target else {
                return Input::default();
            };
            let t = tanks[j];
            let field = nav.field(map, j, nav::cell_at(map, t.x, t.y));
            match nav::step_toward(map, field, here) {
                Some(k) => nav::cell_center(here.0 + nav::DIRS[k].0, here.1 + nav::DIRS[k].1),
                None => (t.x, t.y),
            }
        };
        let want = angle::atan2((goal.1 - me.y) as i64, (goal.0 - me.x) as i64);
        let err = angle::diff(want, me.angle);
        let mv = if err.abs() < 6000 {
            FULL
        } else if err.abs() < 16384 {
            FULL / 2
        } else {
            0
        };
        // Mines go down behind while travelling.
        let drop = held == weapon::MINE && mv == FULL && self.fire_wait == 0;
        if drop {
            self.fire_wait = MINE_GAP;
        }
        input(mv, turn_toward(err), drop)
    }

    /// Whether a living teammate stands nearer than the target, close to the line of fire.
    fn teammate_in_line(&self, world: &World, seat: usize, aim: u16, target_d2: i64) -> bool {
        let tanks = world.tanks();
        let me = tanks[seat];
        tanks.iter().enumerate().any(|(j, t)| {
            if j == seat || !t.alive || t.side != me.side {
                return false;
            }
            let d2 = dist2(&me, t);
            if d2 >= target_d2 {
                return false;
            }
            let dist = (d2 as u64).isqrt() as i64;
            let tol = (2 * HALF_LENGTH as i64 * PER_RADIAN / dist.max(1)).clamp(300, 16384) as i32;
            let bearing = angle::atan2((t.y - me.y) as i64, (t.x - me.x) as i64);
            angle::diff(bearing, aim).abs() <= tol
        })
    }

    /// (move, turn) that steps away from the most imminent threatening bullet, if any.
    fn dodge(&self, world: &World, seat: usize) -> Option<(i16, i16)> {
        let me = world.tanks()[seat];
        let map = world.map();
        let mut best: Option<(i64, i64, i64, i64, i64)> = None;
        for b in world.bullets() {
            if b.owner as usize == seat && !b.armed {
                continue;
            }
            let (px, py) = ((b.x - me.x) as i64, (b.y - me.y) as i64);
            let (vx, vy) = (b.vx as i64, b.vy as i64);
            let vv = vx * vx + vy * vy;
            let pv = px * vx + py * vy;
            if vv == 0 || pv >= 0 {
                continue;
            }
            let t = -pv / vv;
            if t > DANGER_HORIZON {
                continue;
            }
            let (qx, qy) = (px + vx * t, py + vy * t);
            if qx * qx + qy * qy >= DANGER_RADIUS * DANGER_RADIUS {
                continue;
            }
            // A wall in between means the straight prediction does not apply.
            if !los::clear(map, b.x, b.y, me.x, me.y, BULLET_RADIUS) {
                continue;
            }
            if best.is_none_or(|(bt, ..)| t < bt) {
                best = Some((t, qx, qy, vx, vy));
            }
        }
        let (_, qx, qy, vx, vy) = best?;
        // Away from the closest-approach point, or across the path when it is dead center.
        let (mut wx, mut wy) = (-qx, -qy);
        let small = (CELL / 32) as i64;
        if wx * wx + wy * wy < small * small {
            (wx, wy) = (-vy, vx);
        }
        let want = angle::atan2(wy, wx);
        let ahead = angle::diff(want, me.angle);
        let behind = angle::diff(want.wrapping_add(32768), me.angle);
        Some(if ahead.abs() <= behind.abs() {
            (
                if ahead.abs() < 12000 { FULL } else { 0 },
                turn_toward(ahead),
            )
        } else {
            (
                if behind.abs() < 12000 { -FULL } else { 0 },
                turn_toward(behind),
            )
        })
    }
}

/// Whether one of `seat`'s bullets is already flying straight at `target`: its straight-line
/// path comes within hitting distance within two seconds, with no wall in between.
fn shot_pending(world: &World, seat: usize, target: &Tank) -> bool {
    let reach = (HALF_WIDTH + BULLET_RADIUS) as i64;
    world.bullets().iter().any(|b| {
        if b.owner as usize != seat {
            return false;
        }
        let (px, py) = ((b.x - target.x) as i64, (b.y - target.y) as i64);
        let (vx, vy) = (b.vx as i64, b.vy as i64);
        let (vv, pv) = (vx * vx + vy * vy, px * vx + py * vy);
        if vv == 0 || pv >= 0 {
            return false;
        }
        let t = (-pv / vv).min(120);
        let (qx, qy) = (px + vx * t, py + vy * t);
        qx * qx + qy * qy < reach * reach
            && los::clear(world.map(), b.x, b.y, target.x, target.y, BULLET_RADIUS)
    })
}
