//! Pure scheduling math for the heartbeat worker: interval + jitter online, exponential backoff offline.

pub const HEARTBEAT_INTERVAL_MS: u64 = 30_000;
pub const MAX_BACKOFF_MS: u64 = 5 * 60_000;
/// Jitter spread: the delay is scaled by `1 + JITTER_FRAC * j` with `j` in `[0, 1)`.
pub const JITTER_FRAC: f64 = 0.2;

/// Delay until the next heartbeat. `failures` = consecutive failed heartbeats (0 = healthy).
/// `jitter` in `[0, 1)` desynchronizes booths that went offline together.
pub fn heartbeat_delay_ms(failures: u32, jitter: f64) -> u64 {
    let j = jitter.clamp(0.0, 0.999_999);
    let base = if failures == 0 {
        HEARTBEAT_INTERVAL_MS
    } else {
        HEARTBEAT_INTERVAL_MS.saturating_mul(1u64 << failures.min(10)).min(MAX_BACKOFF_MS)
    };
    (base as f64 * (1.0 + JITTER_FRAC * j)) as u64
}

/// Backoff for one outbox item that the server could not take (5xx / malformed), by attempt number (1-based).
pub fn outbox_retry_delay_ms(attempts: u32) -> u64 {
    (5_000u64.saturating_mul(1u64 << attempts.saturating_sub(1).min(10))).min(MAX_BACKOFF_MS)
}

/// A random value in `[0, 1)`.
pub fn random_unit() -> f64 {
    let mut b = [0u8; 2];
    let _ = getrandom::fill(&mut b);
    f64::from(u16::from_le_bytes(b)) / 65_536.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn healthy_heartbeat_is_thirty_seconds_plus_bounded_jitter() {
        assert_eq!(heartbeat_delay_ms(0, 0.0), 30_000);
        let max = heartbeat_delay_ms(0, 0.999_999);
        assert!((35_900..36_000).contains(&max), "{max}");
    }

    #[test]
    fn offline_backs_off_exponentially_and_caps() {
        let d: Vec<u64> = (1..=5).map(|f| heartbeat_delay_ms(f, 0.0)).collect();
        assert_eq!(d, vec![60_000, 120_000, 240_000, 300_000, 300_000]);
        assert!(heartbeat_delay_ms(60, 0.0) <= MAX_BACKOFF_MS, "huge failure counts must not overflow");
    }

    #[test]
    fn jitter_is_clamped() {
        assert_eq!(heartbeat_delay_ms(0, -5.0), 30_000);
        assert!(heartbeat_delay_ms(0, 7.0) < 36_000);
    }

    #[test]
    fn outbox_retry_grows_then_caps() {
        assert_eq!(outbox_retry_delay_ms(1), 5_000);
        assert_eq!(outbox_retry_delay_ms(2), 10_000);
        assert_eq!(outbox_retry_delay_ms(30), MAX_BACKOFF_MS);
    }

    #[test]
    fn random_unit_is_in_range() {
        for _ in 0..50 {
            assert!((0.0..1.0).contains(&random_unit()));
        }
    }
}
