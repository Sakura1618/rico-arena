//! Deterministic game kernel. The rules land here in M2, after the rulebook exists.
#![no_std]

/// Bumped whenever a change can alter a simulation result.
pub const KERNEL_VERSION: u32 = 0;

#[cfg(test)]
mod tests {
    use super::KERNEL_VERSION;

    #[test]
    fn kernel_version_starts_at_zero() {
        assert_eq!(KERNEL_VERSION, 0);
    }
}
