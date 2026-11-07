//! Sine and cosine of 16-bit angles, scaled by 2^20 (R-UNIT-003).
//!
//! The quarter-wave table is computed at compile time with 128-bit integer arithmetic, so
//! every build target gets the same bits.

/// pi * 2^61, rounded to nearest.
const PI_Q61: i128 = 7_244_019_458_077_122_842;
const Q: u32 = 61;

/// Number of entries in the quarter-wave table: angles 0 ..= 16384.
pub const TABLE_LEN: usize = 16_385;

/// sin(x) for x in [0, pi/2], both in Q61. Taylor series up to x^29, each term truncated.
const fn sin_q61(x: i128) -> i128 {
    let x2 = (x * x) >> Q;
    let mut term = x;
    let mut sum = x;
    let mut n: i128 = 1;
    while n <= 14 {
        term = -((term * x2) >> Q) / ((2 * n) * (2 * n + 1));
        sum += term;
        n += 1;
    }
    sum
}

const fn build() -> [i32; TABLE_LEN] {
    let mut t = [0i32; TABLE_LEN];
    let mut k = 0;
    while k < TABLE_LEN {
        let x = (k as i128) * PI_Q61 / 32_768;
        let s = sin_q61(x);
        // Q61 -> Q20, round half up (s is never negative here).
        t[k] = ((s + (1i128 << (Q - 21))) >> (Q - 20)) as i32;
        k += 1;
    }
    t
}

/// The table as a constant, for const evaluation (the rules hash). Only read inside const
/// fns, so it is never copied at run time.
#[allow(clippy::large_const_arrays)]
pub(crate) const TABLE: [i32; TABLE_LEN] = build();

/// `SIN_TABLE[k]` = round(sin(k * pi / 32768) * 2^20) for k in 0 ..= 16384.
pub static SIN_TABLE: [i32; TABLE_LEN] = TABLE;

/// sin(a) * 2^20.
#[inline]
pub fn sin(a: u16) -> i32 {
    let k = (a & 0x3FFF) as usize;
    match a >> 14 {
        0 => SIN_TABLE[k],
        1 => SIN_TABLE[16_384 - k],
        2 => -SIN_TABLE[k],
        _ => -SIN_TABLE[16_384 - k],
    }
}

/// cos(a) * 2^20.
#[inline]
pub fn cos(a: u16) -> i32 {
    sin(a.wrapping_add(16_384))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_end_points() {
        assert_eq!(SIN_TABLE[0], 0);
        assert_eq!(SIN_TABLE[16_384], 1 << 20);
        assert_eq!(SIN_TABLE[8_192], 741_455); // sin(pi/4) * 2^20 = 741455.2
    }

    #[test]
    fn symmetries_are_exact() {
        for a in 0..=u16::MAX {
            assert_eq!(sin(a.wrapping_neg()), -sin(a), "odd at {a}");
            assert_eq!(
                sin(32_768u16.wrapping_sub(a)),
                sin(a),
                "x-mirror sin at {a}"
            );
            assert_eq!(
                cos(32_768u16.wrapping_sub(a)),
                -cos(a),
                "x-mirror cos at {a}"
            );
            assert_eq!(cos(a.wrapping_neg()), cos(a), "y-mirror cos at {a}");
            assert_eq!(sin(a.wrapping_add(32_768)), -sin(a), "half turn at {a}");
        }
    }

    #[test]
    fn table_is_monotonic() {
        for k in 1..TABLE_LEN {
            assert!(SIN_TABLE[k] >= SIN_TABLE[k - 1]);
        }
    }
}
