//! Straight-line visibility through the maze.
//!
//! Walls lie on grid lines. Inflated by a body radius, the walls on grid line `k` occupy
//! the band within `m = wall half-thickness + radius` of that line, plus the ends of the
//! perpendicular walls meeting it at corners. [`clear`] takes, for every grid line whose
//! band the segment enters, the part of the segment inside the band and tests it against
//! those walls' inflated extents. That is exact for the walls' rectangles up to the
//! square corners of the inflation, i.e. slightly conservative at wall ends. It does not
//! trace reflections; bots and observations use it as a cheap "can I see it" test.

use arena_core::params::{CELL, WALL_HALF};
use arena_core::Map;

const C: i64 = CELL as i64;

#[inline]
fn floor_div(n: i64, d: i64) -> i64 {
    n.div_euclid(d)
}

#[inline]
fn ceil_div(n: i64, d: i64) -> i64 {
    -((-n).div_euclid(d))
}

/// Whether a body of radius `radius` could travel straight from (x0, y0) to (x1, y1)
/// without touching a wall.
pub fn clear(map: &Map, x0: i32, y0: i32, x1: i32, y1: i32, radius: i32) -> bool {
    let m = (WALL_HALF + radius) as i64;
    // A fixed endpoint order makes the truncated band entry points, and so the answer,
    // independent of the direction asked.
    let ((x0, y0), (x1, y1)) = if (x0, y0) <= (x1, y1) {
        ((x0 as i64, y0 as i64), (x1 as i64, y1 as i64))
    } else {
        ((x1 as i64, y1 as i64), (x0 as i64, y0 as i64))
    };
    // Vertical grid lines x = k C: walls along y, horizontal walls end at their corners.
    let vertical = blocked(
        (x0, y0, x1, y1),
        m,
        |s, k| map.vwall(s, k),
        |s, k| map.hwall(s, k - 1) || map.hwall(s, k),
    );
    // Horizontal grid lines y = k C.
    !vertical
        && !blocked(
            (y0, x0, y1, x1),
            m,
            |s, k| map.hwall(k, s),
            |s, k| map.vwall(k - 1, s) || map.vwall(k, s),
        )
}

/// Segment (u0, v0)-(u1, v1), grid lines u = k C. `on_line(s, k)`: wall on line `k`
/// spanning [s C, (s + 1) C] in v. `at_corner(s, k)`: a perpendicular wall ends at the
/// corner (u, v) = (k C, s C).
#[inline]
fn blocked(
    (u0, v0, u1, v1): (i64, i64, i64, i64),
    m: i64,
    on_line: impl Fn(i32, i32) -> bool,
    at_corner: impl Fn(i32, i32) -> bool,
) -> bool {
    let (ulo, uhi) = (u0.min(u1), u0.max(u1));
    for k in ceil_div(ulo - m, C)..=floor_div(uhi + m, C) {
        let line = k * C;
        let (ua, ub) = (ulo.max(line - m), uhi.min(line + m));
        if ua > ub {
            continue;
        }
        // The v-extent of the part of the segment inside this line's band.
        let (va, vb) = if u0 == u1 {
            (v0.min(v1), v0.max(v1))
        } else {
            let at = |u: i64| v0 + (u - u0) * (v1 - v0) / (u1 - u0);
            let (p, q) = (at(ua), at(ub));
            (p.min(q), p.max(q))
        };
        // Wall s, inflated, covers [s C - m, (s + 1) C + m] in v.
        for s in ceil_div(va - m, C) - 1..=floor_div(vb + m, C) {
            if on_line(s as i32, k as i32) {
                return true;
            }
        }
        // Perpendicular wall ends at corner s cover [s C - m, s C + m] in v.
        for s in ceil_div(va - m, C)..=floor_div(vb + m, C) {
            if at_corner(s as i32, k as i32) {
                return true;
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use arena_core::params::{BULLET_RADIUS, HALF_CELL};

    fn open_box(cols: i32, rows: i32) -> Map {
        let mut m = Map::empty(cols, rows);
        for r in 0..rows {
            m.active[r as usize] = (1 << cols) - 1;
            m.vwall[r as usize] = 1 | 1 << cols;
        }
        m.hwall[0] = (1 << cols) - 1;
        m.hwall[rows as usize] = (1 << cols) - 1;
        m
    }

    fn center(c: i32, r: i32) -> (i32, i32) {
        (c * CELL + HALF_CELL, r * CELL + HALF_CELL)
    }

    #[test]
    fn open_room_is_clear_and_walls_block() {
        let mut m = open_box(4, 3);
        let (a, b) = (center(0, 1), center(3, 1));
        assert!(clear(&m, a.0, a.1, b.0, b.1, BULLET_RADIUS));
        m.vwall[1] |= 1 << 2;
        assert!(!clear(&m, a.0, a.1, b.0, b.1, BULLET_RADIUS));
        // Going around through row 0 is still clear.
        let (c, d) = (center(0, 0), center(3, 0));
        assert!(clear(&m, c.0, c.1, d.0, d.1, BULLET_RADIUS));
    }

    #[test]
    fn oblique_path_clipping_a_wall_end_is_blocked() {
        // Wall on grid line r = 1 spanning column 0, ending at x = CELL. The path crosses
        // that line clear of the wall end, but enters the wall's inflated band while
        // still beside it (found by a bot shooting itself).
        let mut m = open_box(3, 3);
        m.hwall[1] |= 1;
        let x0 = CELL + 93_886 - HALF_CELL / 2;
        let (y0, x1, y1) = (HALF_CELL, x0 + CELL, HALF_CELL + 2 * CELL);
        assert!(!clear(&m, x0, y0, x1, y1, BULLET_RADIUS));
        // Shifted right by a little more than the overlap, it is clear.
        let dx = 60_000;
        assert!(clear(&m, x0 + dx, y0, x1 + dx, y1, BULLET_RADIUS));
    }

    #[test]
    fn grazing_a_corner_post_is_blocked() {
        let mut m = open_box(3, 3);
        // A single wall ending at corner (1, 1): along grid line r = 1, spanning column 0.
        m.hwall[1] |= 1;
        // Diagonal from (0, 0) to (2, 2) passes right through that corner.
        let (a, b) = (center(0, 0), center(2, 2));
        assert!(!clear(&m, a.0, a.1, b.0, b.1, BULLET_RADIUS));
    }

    #[test]
    fn symmetric_in_direction() {
        let mut rng = arena_core::Rng::new(3);
        for _ in 0..50 {
            let m = Map::generate(&mut rng, [6, 8], [4, 5], false);
            for i in 0..40 {
                let (a, b) = (center(i % 6, i % 4), center((i * 7) % 6, (i * 3) % 4));
                assert_eq!(
                    clear(&m, a.0, a.1, b.0, b.1, BULLET_RADIUS),
                    clear(&m, b.0, b.1, a.0, a.1, BULLET_RADIUS)
                );
            }
        }
    }
}
