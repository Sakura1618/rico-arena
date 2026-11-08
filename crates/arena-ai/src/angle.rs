//! Integer angle helpers on the kernel's 16-bit circle (R-UNIT-003).

use arena_core::trig::{cos, sin};

/// Signed difference `a - b`, wrapped to [-32768, 32767].
#[inline]
pub fn diff(a: u16, b: u16) -> i32 {
    a.wrapping_sub(b) as i16 as i32
}

/// Direction of the vector (dx, dy) on the 16-bit circle, 0 for the zero vector.
///
/// The result is the table angle closest from below to the true direction within the
/// first octant, mirrored into place, so it is exact to the sine table's resolution.
pub fn atan2(dy: i64, dx: i64) -> u16 {
    if dx == 0 && dy == 0 {
        return 0;
    }
    let (ax, ay) = (dx.abs(), dy.abs());
    let (x, y, swap) = if ay > ax {
        (ay, ax, true)
    } else {
        (ax, ay, false)
    };
    // Largest a in [0, 8192] with tan(a) <= y / x, i.e. y cos(a) >= x sin(a).
    let (mut lo, mut hi) = (0i32, 8192i32);
    while lo < hi {
        let mid = (lo + hi + 1) / 2;
        let lhs = y as i128 * cos(mid as u16) as i128;
        let rhs = x as i128 * sin(mid as u16) as i128;
        if lhs >= rhs {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    let a = if swap { 16384 - lo } else { lo };
    let a = match (dx >= 0, dy >= 0) {
        (true, true) => a,
        (false, true) => 32768 - a,
        (false, false) => 32768 + a,
        (true, false) => 65536 - a,
    };
    (a & 0xFFFF) as u16
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cardinal_and_diagonal_directions() {
        assert_eq!(atan2(0, 5), 0);
        assert_eq!(atan2(5, 0), 16384);
        assert_eq!(atan2(0, -5), 32768);
        assert_eq!(atan2(-5, 0), 49152);
        assert_eq!(atan2(7, 7), 8192);
        assert_eq!(atan2(-7, -7), 40960);
    }

    #[test]
    fn inverts_the_table() {
        for a in (0..65536u32).step_by(97) {
            let a = a as u16;
            let (c, s) = (cos(a) as i64, sin(a) as i64);
            let back = atan2(s << 4, c << 4);
            assert!(diff(back, a).abs() <= 1, "angle {a} came back as {back}");
        }
    }

    #[test]
    fn diff_wraps() {
        assert_eq!(diff(10, 65530), 16);
        assert_eq!(diff(65530, 10), -16);
        assert_eq!(diff(0, 32768), -32768);
    }
}
