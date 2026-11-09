//! Arena grid, walls and the procedural generator (R-MAP-001 .. R-MAP-006).

use crate::geom::Aabb;
use crate::params::{CELL, HALF_CELL, HOLES_MAX, OPEN_RATE, WALL_HALF};
use crate::rng::Rng;

pub const MAX_COLS: i32 = 16;
pub const MAX_ROWS: i32 = 16;
const MAX_CELLS: usize = (MAX_COLS * MAX_ROWS) as usize;
const MAX_EDGES: usize = 2 * ((MAX_COLS + 1) * (MAX_ROWS + 1)) as usize;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Map {
    pub cols: i32,
    pub rows: i32,
    /// Bit `c` of `active[r]`: cell (c, r) belongs to the arena.
    pub active: [u32; MAX_ROWS as usize],
    /// Bit `c` of `hwall[r]`: wall on horizontal grid line `r`, spanning column `c`
    /// (between cells (c, r-1) and (c, r)).
    pub hwall: [u32; MAX_ROWS as usize + 1],
    /// Bit `c` of `vwall[r]`: wall on vertical grid line `c`, spanning row `r`
    /// (between cells (c-1, r) and (c, r)).
    pub vwall: [u32; MAX_ROWS as usize],
}

/// Walls near a region. Capacity is far above what a tank-sized region can touch.
///
/// Walls are kept as small codes (vertical << 10 | line or row << 5 | column or line) and
/// turned into boxes when iterated: the list is built for every tank sweep and every
/// projectile segment, so it stays small enough to set up and hand back cheaply.
pub struct WallList {
    codes: [u16; 24],
    len: u8,
}

impl WallList {
    fn new() -> WallList {
        WallList {
            codes: [0; 24],
            len: 0,
        }
    }

    #[inline]
    fn push(&mut self, vertical: bool, r: i32, c: i32) {
        assert!(
            (self.len as usize) < self.codes.len(),
            "wall query region too large"
        );
        self.codes[self.len as usize] = ((vertical as i32) << 10 | r << 5 | c) as u16;
        self.len += 1;
    }

    pub fn len(&self) -> usize {
        self.len as usize
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The wall boxes, in the order they were found.
    #[inline]
    pub fn iter(&self) -> impl Iterator<Item = Aabb> + '_ {
        self.codes[..self.len as usize].iter().map(|&code| {
            let (r, c) = ((code >> 5 & 31) as i32, (code & 31) as i32);
            if code >> 10 != 0 {
                vwall_box(r, c)
            } else {
                hwall_box(r, c)
            }
        })
    }
}

#[inline]
fn floor_div(n: i64, d: i64) -> i64 {
    n.div_euclid(d)
}

#[inline]
fn ceil_div(n: i64, d: i64) -> i64 {
    -((-n).div_euclid(d))
}

/// Box of the horizontal wall on grid line `r`, column `c` (R-MAP-001: ends extend by half
/// the thickness).
#[inline]
pub fn hwall_box(r: i32, c: i32) -> Aabb {
    Aabb {
        x: (2 * c + 1) as i64 * HALF_CELL as i64,
        y: r as i64 * CELL as i64,
        hx: (HALF_CELL + WALL_HALF) as i64,
        hy: WALL_HALF as i64,
    }
}

/// Box of the vertical wall on grid line `c`, row `r`.
#[inline]
pub fn vwall_box(r: i32, c: i32) -> Aabb {
    Aabb {
        x: c as i64 * CELL as i64,
        y: (2 * r + 1) as i64 * HALF_CELL as i64,
        hx: WALL_HALF as i64,
        hy: (HALF_CELL + WALL_HALF) as i64,
    }
}

impl Map {
    pub fn empty(cols: i32, rows: i32) -> Map {
        assert!((1..=MAX_COLS).contains(&cols) && (1..=MAX_ROWS).contains(&rows));
        Map {
            cols,
            rows,
            active: [0; MAX_ROWS as usize],
            hwall: [0; MAX_ROWS as usize + 1],
            vwall: [0; MAX_ROWS as usize],
        }
    }

    pub fn width(&self) -> i32 {
        self.cols * CELL
    }

    pub fn height(&self) -> i32 {
        self.rows * CELL
    }

    #[inline]
    pub fn cell(&self, c: i32, r: i32) -> bool {
        c >= 0
            && r >= 0
            && c < self.cols
            && r < self.rows
            && (self.active[r as usize] >> c) & 1 != 0
    }

    #[inline]
    pub fn hwall(&self, r: i32, c: i32) -> bool {
        r >= 0
            && c >= 0
            && r <= self.rows
            && c < self.cols
            && (self.hwall[r as usize] >> c) & 1 != 0
    }

    #[inline]
    pub fn vwall(&self, r: i32, c: i32) -> bool {
        r >= 0
            && c >= 0
            && r < self.rows
            && c <= self.cols
            && (self.vwall[r as usize] >> c) & 1 != 0
    }

    pub fn active_count(&self) -> i32 {
        let mut n = 0;
        for r in 0..self.rows {
            n += self.active[r as usize].count_ones() as i32;
        }
        n
    }

    /// Calls `f` with every wall box of the map, horizontal walls first, row-major.
    pub fn for_each_wall(&self, mut f: impl FnMut(Aabb)) {
        for r in 0..=self.rows {
            for c in 0..self.cols {
                if self.hwall(r, c) {
                    f(hwall_box(r, c));
                }
            }
        }
        for r in 0..self.rows {
            for c in 0..=self.cols {
                if self.vwall(r, c) {
                    f(vwall_box(r, c));
                }
            }
        }
    }

    /// Walls whose box may touch the closed region [x0, x1] x [y0, y1] (conservative: a
    /// few extra boxes are fine, missing one is not).
    #[inline]
    pub fn walls_in(&self, x0: i64, x1: i64, y0: i64, y1: i64) -> WallList {
        let mut out = WallList::new();
        let cell = CELL as i64;
        let h = WALL_HALF as i64;
        // Horizontal walls: line r covers y in [r*C - h, r*C + h].
        let r_lo = ceil_div(y0 - h, cell).max(0);
        let r_hi = floor_div(y1 + h, cell).min(self.rows as i64);
        let c_lo = (ceil_div(x0 - h, cell) - 1).max(0);
        let c_hi = floor_div(x1 + h, cell).min(self.cols as i64 - 1);
        for r in r_lo..=r_hi {
            for c in c_lo..=c_hi {
                if self.hwall(r as i32, c as i32) {
                    out.push(false, r as i32, c as i32);
                }
            }
        }
        // Vertical walls: line c covers x in [c*C - h, c*C + h].
        let c_lo = ceil_div(x0 - h, cell).max(0);
        let c_hi = floor_div(x1 + h, cell).min(self.cols as i64);
        let r_lo = (ceil_div(y0 - h, cell) - 1).max(0);
        let r_hi = floor_div(y1 + h, cell).min(self.rows as i64 - 1);
        for r in r_lo..=r_hi {
            for c in c_lo..=c_hi {
                if self.vwall(r as i32, c as i32) {
                    out.push(true, r as i32, c as i32);
                }
            }
        }
        out
    }

    /// Left-right mirror image.
    pub fn mirror_x(&self) -> Map {
        let mut m = Map::empty(self.cols, self.rows);
        for r in 0..self.rows {
            for c in 0..self.cols {
                if self.cell(c, r) {
                    m.active[r as usize] |= 1 << (self.cols - 1 - c);
                }
            }
        }
        for r in 0..=self.rows {
            for c in 0..self.cols {
                if self.hwall(r, c) {
                    m.hwall[r as usize] |= 1 << (self.cols - 1 - c);
                }
            }
        }
        for r in 0..self.rows {
            for c in 0..=self.cols {
                if self.vwall(r, c) {
                    m.vwall[r as usize] |= 1 << (self.cols - c);
                }
            }
        }
        m
    }

    /// Top-bottom mirror image.
    pub fn mirror_y(&self) -> Map {
        let mut m = Map::empty(self.cols, self.rows);
        for r in 0..self.rows {
            m.active[(self.rows - 1 - r) as usize] = self.active[r as usize];
            m.vwall[(self.rows - 1 - r) as usize] = self.vwall[r as usize];
        }
        for r in 0..=self.rows {
            m.hwall[(self.rows - r) as usize] = self.hwall[r as usize];
        }
        m
    }

    /// Whether all active cells are 4-connected through open (wall-free) edges.
    pub fn is_connected(&self) -> bool {
        self.flood(true)
    }

    /// Flood fill from the first active cell. With `through_walls` false, any two adjacent
    /// active cells count as connected; with true, only those without a wall between them.
    fn flood(&self, respect_walls: bool) -> bool {
        let total = self.active_count();
        if total == 0 {
            return false;
        }
        let mut seen = [false; MAX_CELLS];
        let mut stack = [0u16; MAX_CELLS];
        let mut sp = 0;
        'find: for r in 0..self.rows {
            for c in 0..self.cols {
                if self.cell(c, r) {
                    let i = (r * MAX_COLS + c) as usize;
                    seen[i] = true;
                    stack[0] = i as u16;
                    sp = 1;
                    break 'find;
                }
            }
        }
        let mut count = 0;
        while sp > 0 {
            sp -= 1;
            let i = stack[sp] as i32;
            count += 1;
            let (c, r) = (i % MAX_COLS, i / MAX_COLS);
            let steps = [
                (c, r - 1, self.hwall(r, c)),
                (c, r + 1, self.hwall(r + 1, c)),
                (c - 1, r, self.vwall(r, c)),
                (c + 1, r, self.vwall(r, c + 1)),
            ];
            for (nc, nr, wall) in steps {
                if !self.cell(nc, nr) || (respect_walls && wall) {
                    continue;
                }
                let j = (nr * MAX_COLS + nc) as usize;
                if !seen[j] {
                    seen[j] = true;
                    stack[sp] = j as u16;
                    sp += 1;
                }
            }
        }
        count == total
    }

    /// Generates a map from the round's random stream (R-MAP-005, R-MAP-006).
    pub fn generate(rng: &mut Rng, cols: [i32; 2], rows: [i32; 2], symmetric: bool) -> Map {
        let ncols = cols[0] + rng.below((cols[1] - cols[0] + 1) as u32) as i32;
        let nrows = rows[0] + rng.below((rows[1] - rows[0] + 1) as u32) as i32;
        let mut m = Map::empty(ncols, nrows);
        for r in 0..nrows {
            m.active[r as usize] = (1u32 << ncols) - 1;
        }

        // Step 2: holes on the outer ring.
        let mut ring = [(0i32, 0i32); MAX_CELLS];
        let mut ring_len = 0;
        for r in 0..nrows {
            for c in 0..ncols {
                if r == 0 || c == 0 || r == nrows - 1 || c == ncols - 1 {
                    ring[ring_len] = (c, r);
                    ring_len += 1;
                }
            }
        }
        let attempts = rng.below((HOLES_MAX + 1) as u32);
        for _ in 0..attempts {
            let (c, r) = ring[rng.below(ring_len as u32) as usize];
            if !m.cell(c, r) {
                continue;
            }
            let mut trial = m;
            trial.active[r as usize] &= !(1 << c);
            if symmetric {
                let (ic, ir) = (ncols - 1 - c, nrows - 1 - r);
                trial.active[ir as usize] &= !(1 << ic);
            }
            if trial.flood(false) {
                m = trial;
            }
        }

        // Step 3: walls everywhere an active cell borders anything else.
        for r in 0..=nrows {
            for c in 0..ncols {
                if m.cell(c, r - 1) || m.cell(c, r) {
                    m.hwall[r as usize] |= 1 << c;
                }
            }
        }
        for r in 0..nrows {
            for c in 0..=ncols {
                if m.cell(c - 1, r) || m.cell(c, r) {
                    m.vwall[r as usize] |= 1 << c;
                }
            }
        }

        // Step 4: interior walls in canonical order, one entry per symmetric pair.
        let mut edges = [0u16; MAX_EDGES];
        let mut n = 0;
        let code = |vertical: bool, r: i32, c: i32| ((vertical as i32) << 10 | r << 5 | c) as u16;
        for r in 1..nrows {
            for c in 0..ncols {
                if m.cell(c, r - 1) && m.cell(c, r) {
                    let e = code(false, r, c);
                    if !symmetric || e <= code(false, nrows - r, ncols - 1 - c) {
                        edges[n] = e;
                        n += 1;
                    }
                }
            }
        }
        for r in 0..nrows {
            for c in 1..ncols {
                if m.cell(c - 1, r) && m.cell(c, r) {
                    let e = code(true, r, c);
                    if !symmetric || e <= code(true, nrows - 1 - r, ncols - c) {
                        edges[n] = e;
                        n += 1;
                    }
                }
            }
        }
        // Fisher-Yates.
        let mut i = n;
        while i > 1 {
            i -= 1;
            let j = rng.below(i as u32 + 1) as usize;
            edges.swap(i, j);
        }

        let mut parent = [0u16; MAX_CELLS];
        for (k, p) in parent.iter_mut().enumerate() {
            *p = k as u16;
        }
        fn find(parent: &mut [u16; MAX_CELLS], mut x: usize) -> usize {
            while parent[x] as usize != x {
                parent[x] = parent[parent[x] as usize];
                x = parent[x] as usize;
            }
            x
        }
        let idx = |c: i32, r: i32| (r * MAX_COLS + c) as usize;
        for &e in &edges[..n] {
            let vertical = e >> 10 != 0;
            let r = ((e >> 5) & 31) as i32;
            let c = (e & 31) as i32;
            let (a, b) = if vertical {
                (idx(c - 1, r), idx(c, r))
            } else {
                (idx(c, r - 1), idx(c, r))
            };
            let (ia, ib) = if vertical {
                (
                    idx(ncols - c, nrows - 1 - r),
                    idx(ncols - 1 - c, nrows - 1 - r),
                )
            } else {
                (
                    idx(ncols - 1 - c, nrows - r),
                    idx(ncols - 1 - c, nrows - 1 - r),
                )
            };
            let (ra, rb) = (find(&mut parent, a), find(&mut parent, b));
            let open = if ra != rb {
                parent[ra] = rb as u16;
                if symmetric {
                    let (sa, sb) = (find(&mut parent, ia), find(&mut parent, ib));
                    if sa != sb {
                        parent[sa] = sb as u16;
                    }
                }
                true
            } else {
                rng.chance(OPEN_RATE)
            };
            if open {
                if vertical {
                    m.vwall[r as usize] &= !(1 << c);
                    if symmetric {
                        m.vwall[(nrows - 1 - r) as usize] &= !(1 << (ncols - c));
                    }
                } else {
                    m.hwall[r as usize] &= !(1 << c);
                    if symmetric {
                        m.hwall[(nrows - r) as usize] &= !(1 << (ncols - 1 - c));
                    }
                }
            }
        }
        debug_assert!(m.is_connected());
        m
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::params::{COLS_DUEL, COLS_MULTI, ROWS_DUEL, ROWS_MULTI};

    #[test]
    fn generated_maps_are_connected_and_closed() {
        for seed in 0..400u64 {
            for (cols, rows) in [(COLS_DUEL, ROWS_DUEL), (COLS_MULTI, ROWS_MULTI)] {
                for symmetric in [false, true] {
                    let m = Map::generate(&mut Rng::new(seed), cols, rows, symmetric);
                    assert!((cols[0]..=cols[1]).contains(&m.cols));
                    assert!((rows[0]..=rows[1]).contains(&m.rows));
                    assert!(m.is_connected(), "seed {seed}");
                    // Every active cell is enclosed where it borders a non-arena cell.
                    for r in 0..m.rows {
                        for c in 0..m.cols {
                            if !m.cell(c, r) {
                                continue;
                            }
                            assert!(m.cell(c, r - 1) || m.hwall(r, c));
                            assert!(m.cell(c, r + 1) || m.hwall(r + 1, c));
                            assert!(m.cell(c - 1, r) || m.vwall(r, c));
                            assert!(m.cell(c + 1, r) || m.vwall(r, c + 1));
                        }
                    }
                    if symmetric {
                        assert_eq!(m.mirror_x().mirror_y(), m, "seed {seed} not symmetric");
                    }
                }
            }
        }
    }

    #[test]
    fn mirrors_are_involutions() {
        let m = Map::generate(&mut Rng::new(3), COLS_MULTI, ROWS_MULTI, false);
        assert_eq!(m.mirror_x().mirror_x(), m);
        assert_eq!(m.mirror_y().mirror_y(), m);
        assert_ne!(m.mirror_x(), m);
    }
}
