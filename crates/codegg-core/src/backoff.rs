//! Policy-neutral bounded exponential backoff arithmetic.
//!
//! Callers own attempt indexing, unit conversion, jitter, deadlines, and retry
//! budgets; this module only computes the capped growth curve.

/// Return `initial * 2^attempt`, saturated and capped at `max`.
///
/// The helper is deterministic and does no sleeping or admission. It is
/// policy-neutral so each caller keeps its own attempt clamp, jitter, and cap.
pub fn capped_exponential(initial: u64, attempt: u32, max: u64) -> u64 {
    let factor = 1u128.checked_shl(attempt).unwrap_or(u128::MAX);
    let value = (initial as u128).saturating_mul(factor).min(max as u128);
    value as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capped_exponential_matches_expected_table() {
        let cases = [
            (1_000, 0, 30_000, 1_000),
            (1_000, 1, 30_000, 2_000),
            (1_000, 2, 30_000, 4_000),
            (1_000, 4, 30_000, 16_000),
            (1_000, 5, 30_000, 30_000),
            (1_000, 6, 30_000, 30_000),
            (30, 0, 600, 30),
            (30, 10, 600, 600),
            (0, 5, 5, 0),
            (5, 0, 0, 0),
            (u64::MAX, 0, u64::MAX, u64::MAX),
            (u64::MAX, 1, u64::MAX, u64::MAX),
            (1, u32::MAX, u64::MAX, u64::MAX),
        ];
        for (initial, attempt, max, expected) in cases {
            assert_eq!(
                capped_exponential(initial, attempt, max),
                expected,
                "initial={initial} attempt={attempt} max={max}"
            );
        }
    }
}
