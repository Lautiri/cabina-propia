//! Pure decision rules of the operator console: print-limit overrides and the soft-delete undo window.

use serde::Serialize;

/// Operator undo window for a soft delete. Past it the item stays in the trash until restored or purged.
pub const DEFAULT_UNDO_WINDOW_MS: i64 = 10_000;

/// A print limit the requested copies would exceed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Breach {
    pub limit: u32,
    pub used: u32,
}

/// `None` limit means unlimited.
pub fn breach(limit: Option<u32>, used: u32, copies: u32) -> Option<Breach> {
    let limit = limit?;
    (used.saturating_add(copies) > limit).then_some(Breach { limit, used })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reprint {
    /// Within limits.
    Proceed,
    /// Over the limit and the operator explicitly confirmed: allowed, and it must be audited.
    Override(Breach),
    /// Over the limit without confirmation: the UI must ask first.
    NeedsConfirm(Breach),
}

pub fn resolve_reprint(breach: Option<Breach>, override_confirmed: bool) -> Reprint {
    match breach {
        None => Reprint::Proceed,
        Some(b) if override_confirmed => Reprint::Override(b),
        Some(b) => Reprint::NeedsConfirm(b),
    }
}

/// Undo is only offered for `window_ms` after the soft delete; a clock that went backwards never extends it.
pub fn undo_allowed(hidden_at_ms: i64, now_ms: i64, window_ms: i64) -> bool {
    now_ms >= hidden_at_ms && now_ms - hidden_at_ms <= window_ms
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn breach_only_when_the_copies_overflow_a_set_limit() {
        assert_eq!(breach(None, 999, 5), None);
        assert_eq!(breach(Some(10), 8, 2), None, "exactly at the limit is fine");
        assert_eq!(breach(Some(10), 8, 3), Some(Breach { limit: 10, used: 8 }));
        assert_eq!(breach(Some(10), u32::MAX, 1), Some(Breach { limit: 10, used: u32::MAX }), "no overflow panic");
    }

    #[test]
    fn override_requires_explicit_confirmation_and_is_flagged() {
        let b = Breach { limit: 5, used: 5 };
        assert_eq!(resolve_reprint(None, false), Reprint::Proceed);
        assert_eq!(resolve_reprint(None, true), Reprint::Proceed, "confirming without a breach is not an override");
        assert_eq!(resolve_reprint(Some(b), false), Reprint::NeedsConfirm(b));
        assert_eq!(resolve_reprint(Some(b), true), Reprint::Override(b));
    }

    #[test]
    fn undo_window_is_inclusive_and_never_negative() {
        assert!(undo_allowed(1_000, 1_000, 10_000));
        assert!(undo_allowed(1_000, 11_000, 10_000));
        assert!(!undo_allowed(1_000, 11_001, 10_000));
        assert!(!undo_allowed(1_000, 999, 10_000), "clock going back is not an extension");
    }
}
