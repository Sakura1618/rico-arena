//! Grid navigation: breadth-first distances between cells through open edges.

use arena_core::map::{MAX_COLS, MAX_ROWS};
use arena_core::params::{CELL, HALF_CELL};
use arena_core::world::MAX_TANKS;
use arena_core::Map;

/// Cells on the largest grid the kernel allows, indexed `r * MAX_COLS + c`.
pub const GRID: usize = (MAX_COLS * MAX_ROWS) as usize;
/// Distance of a cell that cannot be reached.
pub const FAR: u8 = u8::MAX;
/// Neighbor steps in a fixed order: east, south, west, north.
pub const DIRS: [(i32, i32); 4] = [(1, 0), (0, 1), (-1, 0), (0, -1)];

#[inline]
pub fn index(c: i32, r: i32) -> usize {
    (r * MAX_COLS + c) as usize
}

/// The cell under a point, clamped to the grid.
#[inline]
pub fn cell_at(map: &Map, x: i32, y: i32) -> (i32, i32) {
    (
        (x / CELL).clamp(0, map.cols - 1),
        (y / CELL).clamp(0, map.rows - 1),
    )
}

#[inline]
pub fn cell_center(c: i32, r: i32) -> (i32, i32) {
    (c * CELL + HALF_CELL, r * CELL + HALF_CELL)
}

/// Whether a tank can drive from cell (c, r) to its neighbor in direction `d`.
#[inline]
pub fn open(map: &Map, c: i32, r: i32, d: usize) -> bool {
    match d {
        0 => map.cell(c + 1, r) && !map.vwall(r, c + 1),
        1 => map.cell(c, r + 1) && !map.hwall(r + 1, c),
        2 => map.cell(c - 1, r) && !map.vwall(r, c),
        _ => map.cell(c, r - 1) && !map.hwall(r, c),
    }
}

/// Breadth-first distances (in cells) from `from` to every cell.
pub fn bfs(map: &Map, from: (i32, i32), dist: &mut [u8; GRID]) {
    dist.fill(FAR);
    if !map.cell(from.0, from.1) {
        return;
    }
    let mut queue = [0u16; GRID];
    let (mut head, mut tail) = (0, 1);
    queue[0] = index(from.0, from.1) as u16;
    dist[index(from.0, from.1)] = 0;
    while head < tail {
        let i = queue[head] as i32;
        head += 1;
        let (c, r) = (i % MAX_COLS, i / MAX_COLS);
        let d = dist[i as usize];
        for (k, (dc, dr)) in DIRS.iter().enumerate() {
            if !open(map, c, r, k) {
                continue;
            }
            let j = index(c + dc, r + dr);
            if dist[j] == FAR {
                dist[j] = d + 1;
                queue[tail] = j as u16;
                tail += 1;
            }
        }
    }
}

/// The first step from `from` along a shortest path toward the field's origin, as an
/// index into [`DIRS`]. `None` at the origin itself or when the origin is unreachable.
/// Ties go to the earliest direction in [`DIRS`].
pub fn step_toward(map: &Map, dist: &[u8; GRID], from: (i32, i32)) -> Option<usize> {
    let here = dist[index(from.0, from.1)];
    if here == 0 || here == FAR {
        return None;
    }
    (0..4).find(|&k| {
        open(map, from.0, from.1, k)
            && dist[index(from.0 + DIRS[k].0, from.1 + DIRS[k].1)] == here - 1
    })
}

const NONE: u16 = u16::MAX;

/// Distance fields toward each tank's current cell, recomputed only when that tank
/// changes cell. Call [`NavCache::invalidate`] whenever the map changes.
#[derive(Clone)]
pub struct NavCache {
    origin: [u16; MAX_TANKS],
    dist: [[u8; GRID]; MAX_TANKS],
}

impl Default for NavCache {
    fn default() -> Self {
        NavCache {
            origin: [NONE; MAX_TANKS],
            dist: [[FAR; GRID]; MAX_TANKS],
        }
    }
}

impl NavCache {
    pub fn invalidate(&mut self) {
        self.origin = [NONE; MAX_TANKS];
    }

    /// The distance field toward cell `cell`, cached in slot `slot` (a seat).
    pub fn field(&mut self, map: &Map, slot: usize, cell: (i32, i32)) -> &[u8; GRID] {
        let key = index(cell.0, cell.1) as u16;
        if self.origin[slot] != key {
            bfs(map, cell, &mut self.dist[slot]);
            self.origin[slot] = key;
        }
        &self.dist[slot]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn corridor() -> Map {
        // 3 x 1 strip, walls only on the outline.
        let mut m = Map::empty(3, 1);
        m.active[0] = 0b111;
        m.hwall[0] = 0b111;
        m.hwall[1] = 0b111;
        m.vwall[0] = 0b1001;
        m
    }

    #[test]
    fn distances_along_a_corridor() {
        let m = corridor();
        let mut d = [0u8; GRID];
        bfs(&m, (0, 0), &mut d);
        assert_eq!((d[index(0, 0)], d[index(1, 0)], d[index(2, 0)]), (0, 1, 2));
        assert_eq!(step_toward(&m, &d, (2, 0)), Some(2));
        assert_eq!(step_toward(&m, &d, (0, 0)), None);
    }

    #[test]
    fn walls_cut_paths() {
        let mut m = corridor();
        m.vwall[0] |= 1 << 2;
        let mut d = [0u8; GRID];
        bfs(&m, (0, 0), &mut d);
        assert_eq!(d[index(2, 0)], FAR);
        assert_eq!(step_toward(&m, &d, (2, 0)), None);
    }

    #[test]
    fn generated_maps_are_fully_reachable() {
        let mut rng = arena_core::Rng::new(9);
        for _ in 0..200 {
            let m = Map::generate(&mut rng, [6, 11], [4, 7], false);
            let mut d = [0u8; GRID];
            let start = (0..m.cols * m.rows)
                .map(|i| (i % m.cols, i / m.cols))
                .find(|&(c, r)| m.cell(c, r))
                .unwrap();
            bfs(&m, start, &mut d);
            for r in 0..m.rows {
                for c in 0..m.cols {
                    if m.cell(c, r) {
                        assert_ne!(d[index(c, r)], FAR);
                    }
                }
            }
        }
    }
}
