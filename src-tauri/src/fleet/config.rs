//! Remote configuration, applied through an explicit allowlist. Anything not listed here (printer, calibration,
//! camera, PIN, API key, ffmpeg path, mode...) is ignored no matter what the server sends.

use serde_json::Value;

use super::store::Store;
use super::RemoteConfig;
use crate::booth::settings::{self, BoothSettings, MAX_TEXT_CHARS};
use crate::db::Db;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ApplyReport {
    pub applied: Vec<String>,
    /// Keys that were unknown, not allowed, or carried an invalid value.
    pub ignored: Vec<String>,
}

fn uint(v: &Value, min: u64, max: u64) -> Option<u32> {
    v.as_u64().filter(|n| (min..=max).contains(n)).map(|n| n as u32)
}

fn text(v: &Value) -> Option<String> {
    v.as_str().map(|s| s.trim().chars().take(MAX_TEXT_CHARS).collect())
}

/// Pure: patches `s` with the allowed keys of `settings`. Returns what was applied / ignored.
pub fn apply_allowlisted(s: &mut BoothSettings, settings: &Value) -> ApplyReport {
    let mut report = ApplyReport::default();
    let Some(map) = settings.as_object() else { return report };
    for (k, v) in map {
        let ok = match k.as_str() {
            "copies" => uint(v, 1, 10).map(|n| s.copies = n).is_some(),
            "countdownSeconds" => uint(v, 1, 10).map(|n| s.countdown_seconds = n).is_some(),
            "shotsPerSession" => uint(v, 1, 8).map(|n| s.shots_per_session = n).is_some(),
            "delayBetweenShotsMs" => uint(v, 0, 10_000).map(|n| s.delay_between_shots_ms = n).is_some(),
            "inactivityTimeoutSeconds" => uint(v, 10, 600).map(|n| s.inactivity_timeout_seconds = n).is_some(),
            "maxRetakes" => uint(v, 0, 5).map(|n| s.max_retakes = n).is_some(),
            "flash" => v.as_bool().map(|b| s.flash = b).is_some(),
            "welcomeText" => text(v).map(|t| s.welcome_text = t).is_some(),
            "thanksText" => text(v).map(|t| s.thanks_text = t).is_some(),
            "language" => v.as_str().filter(|l| matches!(*l, "es" | "en")).map(|l| s.language = l.to_string()).is_some(),
            _ => false,
        };
        (if ok { &mut report.applied } else { &mut report.ignored }).push(k.clone());
    }
    report
}

/// Applies a newer remote config and records its version (also when some keys were ignored, so the same document is
/// not re-processed on every heartbeat). Returns `None` when the version is not newer or nothing could be saved.
pub fn apply_remote(db: &Db, store: &Store, cfg: &RemoteConfig) -> Option<ApplyReport> {
    if cfg.version <= store.config_version() {
        return None;
    }
    let current = settings::load(db);
    let mut patched = current.clone();
    let report = apply_allowlisted(&mut patched, &cfg.settings);
    if patched != current {
        // Validation guards the whole document; a failure leaves the stored settings untouched.
        if settings::save(db, &patched).is_err() {
            return None;
        }
    }
    store.set_config_version(cfg.version).ok()?;
    Some(report)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::fleet::store::tests::store;

    #[test]
    fn applies_allowed_keys_and_ignores_everything_else() {
        let mut s = BoothSettings::default();
        let r = apply_allowlisted(
            &mut s,
            &json!({
                "copies": 3, "flash": false, "welcomeText": "  Hola  ", "language": "en",
                "printer": "Evil", "operatorPin": "0000", "apiKey": "k", "ffmpegPath": "C:/x.exe", "offsetXPct": 5, "mode": "mirror", "unknown": 1
            }),
        );
        assert_eq!((s.copies, s.flash, s.welcome_text.as_str(), s.language.as_str()), (3, false, "Hola", "en"));
        assert_eq!(s.printer, None);
        assert_eq!(s.offset_x_pct, 0.0);
        assert_eq!(s.mode, BoothSettings::default().mode);
        assert_eq!(r.applied.len(), 4);
        let mut ignored = r.ignored.clone();
        ignored.sort();
        assert_eq!(ignored, ["apiKey", "ffmpegPath", "mode", "offsetXPct", "operatorPin", "printer", "unknown"]);
    }

    #[test]
    fn out_of_range_or_wrongly_typed_values_are_ignored() {
        let mut s = BoothSettings::default();
        let before = s.clone();
        let r = apply_allowlisted(&mut s, &json!({"copies": 99, "countdownSeconds": "3", "shotsPerSession": 0, "flash": 1, "language": "xx", "maxRetakes": -1}));
        assert_eq!(s, before);
        assert!(r.applied.is_empty() && r.ignored.len() == 6);
    }

    #[test]
    fn non_object_settings_apply_nothing() {
        let mut s = BoothSettings::default();
        assert_eq!(apply_allowlisted(&mut s, &json!([1, 2])), ApplyReport::default());
    }

    #[test]
    fn remote_config_is_saved_versioned_and_not_reapplied() {
        let (st, _) = store();
        let db = crate::db::Db::open_in_memory().unwrap();
        let cfg = RemoteConfig { version: 2, settings: json!({"copies": 2, "printer": "Evil"}) };
        let r = apply_remote(&db, &st, &cfg).unwrap();
        assert_eq!((r.applied, r.ignored), (vec!["copies".to_string()], vec!["printer".to_string()]));
        assert_eq!(settings::load(&db).copies, 2);
        assert_eq!(settings::load(&db).printer, None);
        assert_eq!(st.config_version(), 2);
        assert!(apply_remote(&db, &st, &cfg).is_none(), "same version is a no-op");
        assert!(apply_remote(&db, &st, &RemoteConfig { version: 1, settings: json!({"copies": 5}) }).is_none(), "older version is ignored");
        assert_eq!(settings::load(&db).copies, 2);
    }
}
