//! Baseline bot v1, Rust edition. The same strategy exists in every SDK language:
//!
//! 1. dodge the most imminent bullet whose straight path passes within reach;
//! 2. with a clear line to the nearest enemy (by path distance), aim, fire with at most
//!    two own bullets in flight, and keep a middle distance;
//! 3. otherwise drive along the shortest grid path toward it;
//! 4. back out for a moment when it made no progress.
//!
//! Integer arithmetic only, and no randomness: the same game replays exactly.

#![no_std]

use rico_bot::params as p;
use rico_bot::{action, angle, los, map_of, nav, phase, Action, Bot, Map, Start, State, Tank};

const FULL: i32 = 1024;
const FIRE_GAP: u32 = 15;
const MAX_IN_FLIGHT: usize = 2;
const DANGER_HORIZON: i64 = 45;
const DANGER_RADIUS: i64 = (p::TANK_HALF_LENGTH + p::BULLET_RADIUS + p::CELL / 20) as i64;
const NEAR: i64 = (p::CELL * 3 / 2) as i64;
const FAR: i64 = (p::CELL * 3) as i64;
const STUCK_WINDOW: u32 = 20;
const STUCK_DIST: i64 = (p::CELL / 6) as i64;
const UNSTICK: u32 = 10;
/// Angle units per radian, for the aim tolerance.
const PER_RADIAN: i64 = 10_430;

struct Basic {
    map: Map,
    seat: usize,
    side: u8,
    fire_wait: u32,
    dist: [u8; nav::GRID],
    toward: [u8; nav::GRID],
    window: u32,
    anchor: (i32, i32),
    unstick: u32,
    flips: u32,
}

fn sq(v: i64) -> i64 {
    v * v
}

fn isqrt(v: i64) -> i64 {
    if v <= 0 {
        return 0;
    }
    let mut x = v;
    let mut y = (x + 1) / 2;
    while y < x {
        x = y;
        y = (x + v / x) / 2;
    }
    x
}

/// Turn input that reaches the wanted heading within one decision without overshooting.
fn turn_toward(err: i32) -> i32 {
    let per_decision = p::AI_DECISION_TICKS as i64 * p::TANK_TURN_RATE as i64;
    (err as i64 * FULL as i64 / per_decision).clamp(-FULL as i64, FULL as i64) as i32
}

/// Drive toward a point: full speed when roughly facing it, turning in place otherwise.
fn drive_to(me: &Tank, x: i32, y: i32) -> (i32, i32) {
    let want = angle::atan2((y - me.y) as i64, (x - me.x) as i64);
    let err = angle::diff(want, me.angle);
    let mv = if err.abs() < 6000 {
        FULL
    } else if err.abs() < 12000 {
        FULL / 2
    } else {
        0
    };
    (mv, turn_toward(err))
}

impl Basic {
    fn dodge(&self, s: &State, me: &Tank) -> Option<(i32, i32)> {
        let mut best: Option<(i64, i64, i64, i64, i64)> = None;
        for b in &s.bullets[..s.bullet_count as usize] {
            if b.owner as usize == self.seat && b.armed == 0 {
                continue;
            }
            let (px, py) = ((b.x - me.x) as i64, (b.y - me.y) as i64);
            let (vx, vy) = (b.vx as i64, b.vy as i64);
            let (vv, pv) = (vx * vx + vy * vy, px * vx + py * vy);
            if vv == 0 || pv >= 0 {
                continue;
            }
            let t = -pv / vv;
            let (qx, qy) = (px + vx * t, py + vy * t);
            if t > DANGER_HORIZON || sq(qx) + sq(qy) >= sq(DANGER_RADIUS) {
                continue;
            }
            if !los::clear(&self.map, b.x, b.y, me.x, me.y, p::BULLET_RADIUS) {
                continue;
            }
            if best.is_none_or(|(bt, ..)| t < bt) {
                best = Some((t, qx, qy, vx, vy));
            }
        }
        let (_, qx, qy, vx, vy) = best?;
        let (mut wx, mut wy) = (-qx, -qy);
        if sq(wx) + sq(wy) < sq((p::CELL / 32) as i64) {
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

    /// Records progress; returns true while backing out of a stuck spot.
    fn stuck(&mut self, me: &Tank, wanted_move: bool) -> bool {
        if self.unstick > 0 {
            self.unstick -= 1;
            return true;
        }
        self.window += 1;
        if self.window >= STUCK_WINDOW {
            let moved = sq((me.x - self.anchor.0) as i64) + sq((me.y - self.anchor.1) as i64);
            if wanted_move && moved < sq(STUCK_DIST) {
                self.unstick = UNSTICK;
                self.flips += 1;
            }
            self.window = 0;
            self.anchor = (me.x, me.y);
        }
        false
    }
}

impl Bot for Basic {
    fn start(start: &Start) -> Self {
        Basic {
            map: map_of(start),
            seat: start.seat as usize,
            side: start.side,
            fire_wait: 0,
            dist: [nav::FAR; nav::GRID],
            toward: [nav::FAR; nav::GRID],
            window: 0,
            anchor: (0, 0),
            unstick: 0,
            flips: 0,
        }
    }

    fn decide(&mut self, s: &State) -> Action {
        let me = s.tanks[self.seat];
        if me.alive == 0 || s.phase == phase::COUNTDOWN || s.phase == phase::OVER {
            return Action::default();
        }
        self.fire_wait = self.fire_wait.saturating_sub(1);
        if let Some((mv, turn)) = self.dodge(s, &me) {
            return action(mv, turn, false);
        }

        let here = nav::cell_at(&self.map, me.x, me.y);
        nav::bfs(&self.map, here, &mut self.dist);
        let mut target: Option<(u8, i64, usize)> = None;
        for (i, t) in s.tanks[..s.players as usize].iter().enumerate() {
            if i == self.seat || t.alive == 0 || t.side == self.side {
                continue;
            }
            let c = nav::cell_at(&self.map, t.x, t.y);
            let key = (
                self.dist[nav::index(c.0, c.1)],
                sq((t.x - me.x) as i64) + sq((t.y - me.y) as i64),
            );
            if target.is_none_or(|(d, e, _)| key < (d, e)) {
                target = Some((key.0, key.1, i));
            }
        }
        let Some((_, e2, ti)) = target else {
            self.stuck(&me, false);
            return Action::default();
        };
        let t = s.tanks[ti];

        if self.stuck(&me, true) {
            let turn = if self.flips.is_multiple_of(2) {
                FULL
            } else {
                -FULL
            };
            return action(-FULL, turn, false);
        }

        if los::clear(&self.map, me.x, me.y, t.x, t.y, p::BULLET_RADIUS) {
            let want = angle::atan2((t.y - me.y) as i64, (t.x - me.x) as i64);
            let err = angle::diff(want, me.angle);
            let dist = isqrt(e2).max(1);
            let tolerance = (p::TANK_HALF_WIDTH as i64 * PER_RADIAN / dist).clamp(150, 3000);
            let own = s.bullets[..s.bullet_count as usize]
                .iter()
                .filter(|b| b.owner as usize == self.seat)
                .count();
            let fire =
                (err as i64).abs() <= tolerance && own < MAX_IN_FLIGHT && self.fire_wait == 0;
            if fire {
                self.fire_wait = FIRE_GAP;
            }
            let mv = if dist > FAR {
                FULL
            } else if dist < NEAR {
                -FULL
            } else {
                0
            };
            return action(mv, turn_toward(err), fire);
        }

        let tc = nav::cell_at(&self.map, t.x, t.y);
        nav::bfs(&self.map, tc, &mut self.toward);
        let (gx, gy) = match nav::step_toward(&self.map, &self.toward, here) {
            Some(d) => nav::cell_center(here.0 + nav::DIRS[d].0, here.1 + nav::DIRS[d].1),
            None => (t.x, t.y),
        };
        let (mv, turn) = drive_to(&me, gx, gy);
        action(mv, turn, false)
    }
}

rico_bot::export_bot!(Basic);
