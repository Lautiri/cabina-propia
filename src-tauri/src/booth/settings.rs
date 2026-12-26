//! Typed booth settings: defaults, validation and persistence.
//!
//! Stored as one JSON document under [`SETTINGS_KEY`] and carries a schema version so future
//! releases can migrate it. A few values are mirrored into the legacy per-feature keys that the
//! preview and print queue already read.

use serde::{Deserialize, Serialize};

use super::mirror::{AppMode, MirrorSettings};
use crate::media::settings::{MAX_VIDEO_SECONDS, MIN_VIDEO_SECONDS};
use crate::media::Experience;
use crate::db::{Db, DbError};
use crate::printing::queue::{calibration_key, SETTING_OVERSCAN_PCT};
use crate::printing::Calibration;

/// Where the guest screens take their colors from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeSource {
    /// The theme extracted from the event design (falls back to Veko when there is none).
    #[default]
    Design,
    Veko,
}

pub const SETTINGS_KEY: &str = "booth.settings";
pub const SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct BoothSettings {
    pub schema_version: u32,
    pub camera_device_id: Option<String>,
    pub camera_width: u32,
    pub camera_height: u32,
    pub mirror_preview: bool,
    pub countdown_seconds: u32,
    pub shots_per_session: u32,
    pub delay_between_shots_ms: u32,
    pub flash: bool,
    pub layout_id: String,
    pub printer: Option<String>,
    pub copies: u32,
    pub overscan_pct: f32,
    pub offset_x_pct: f32,
    pub offset_y_pct: f32,
    pub inactivity_timeout_seconds: u32,
    pub max_retakes: u32,
    pub welcome_text: String,
    pub thanks_text: String,
    pub language: String,
    /// Default guest experience; an event may override it.
    pub mode: AppMode,
    /// What guests take home: the photo strip (default), a video, a GIF or a boomerang.
    pub experience: Experience,
    /// Length of the video experience.
    pub video_seconds: u32,
    /// Skip the launcher on boot and start the last mode (kiosk reboot-safe).
    pub auto_start_last_mode: bool,
    pub mirror: MirrorSettings,
    /// Label of the start button; empty means the default copy.
    pub start_text: String,
    /// How long the photos are shown while printing.
    pub print_show_seconds: u32,
    pub photo_slide_seconds: u32,
    /// Record what happens between photos.
    pub session_video: bool,
    pub theme_source: ThemeSource,
}

impl Default for BoothSettings {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            camera_device_id: None,
            camera_width: 1280,
            camera_height: 720,
            mirror_preview: true,
            countdown_seconds: 3,
            shots_per_session: 4,
            delay_between_shots_ms: 1500,
            flash: true,
            layout_id: "10X15-1".into(),
            printer: None,
            copies: 1,
            overscan_pct: 2.0,
            offset_x_pct: 0.0,
            offset_y_pct: 0.0,
            inactivity_timeout_seconds: 60,
            max_retakes: 1,
            welcome_text: String::new(),
            thanks_text: String::new(),
            language: "es".into(),
            mode: AppMode::default(),
            experience: Experience::default(),
            video_seconds: 10,
            auto_start_last_mode: false,
            mirror: MirrorSettings::default(),
            start_text: String::new(),
            print_show_seconds: 45,
            photo_slide_seconds: 4,
            session_video: true,
            theme_source: ThemeSource::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ValidationIssue {
    pub field: &'static str,
    pub message: String,
}

#[derive(Debug, thiserror::Error)]
pub enum SettingsError {
    #[error("invalid settings: {}", .0.iter().map(|i| format!("{}: {}", i.field, i.message)).collect::<Vec<_>>().join("; "))]
    Invalid(Vec<ValidationIssue>),
    #[error(transparent)]
    Db(#[from] DbError),
}

pub const MAX_TEXT_CHARS: usize = 80;
pub const MAX_SHOT_DELAY_MS: u32 = 10_000;
pub const PRINT_SHOW_SECONDS: std::ops::RangeInclusive<u32> = 5..=120;
pub const PHOTO_SLIDE_SECONDS: std::ops::RangeInclusive<u32> = 2..=15;

impl BoothSettings {
    pub fn validate(&self) -> Result<(), Vec<ValidationIssue>> {
        let mut issues = Vec::new();
        let mut bad = |field: &'static str, message: &str| issues.push(ValidationIssue { field, message: message.into() });
        if self.schema_version != SCHEMA_VERSION {
            bad("schemaVersion", "unsupported schema version");
        }
        if !(320..=7680).contains(&self.camera_width) {
            bad("cameraWidth", "must be between 320 and 7680");
        }
        if !(240..=4320).contains(&self.camera_height) {
            bad("cameraHeight", "must be between 240 and 4320");
        }
        if !(1..=10).contains(&self.countdown_seconds) {
            bad("countdownSeconds", "must be between 1 and 10");
        }
        if !(1..=8).contains(&self.shots_per_session) {
            bad("shotsPerSession", "must be between 1 and 8");
        }
        if self.delay_between_shots_ms > MAX_SHOT_DELAY_MS {
            bad("delayBetweenShotsMs", "must be at most 10000");
        }
        if self.layout_id.trim().is_empty() {
            bad("layoutId", "is required");
        }
        if !(1..=10).contains(&self.copies) {
            bad("copies", "must be between 1 and 10");
        }
        if !(self.overscan_pct.is_finite() && (0.0..=10.0).contains(&self.overscan_pct)) {
            bad("overscanPct", "must be between 0 and 10");
        }
        if !(self.offset_x_pct.is_finite() && (-10.0..=10.0).contains(&self.offset_x_pct)) {
            bad("offsetXPct", "must be between -10 and 10");
        }
        if !(self.offset_y_pct.is_finite() && (-10.0..=10.0).contains(&self.offset_y_pct)) {
            bad("offsetYPct", "must be between -10 and 10");
        }
        if !(10..=600).contains(&self.inactivity_timeout_seconds) {
            bad("inactivityTimeoutSeconds", "must be between 10 and 600");
        }
        if self.max_retakes > 5 {
            bad("maxRetakes", "must be at most 5");
        }
        if self.welcome_text.chars().count() > MAX_TEXT_CHARS {
            bad("welcomeText", "too long");
        }
        if self.thanks_text.chars().count() > MAX_TEXT_CHARS {
            bad("thanksText", "too long");
        }
        if !matches!(self.language.as_str(), "es" | "en") {
            bad("language", "must be es or en");
        }
        if !(MIN_VIDEO_SECONDS..=MAX_VIDEO_SECONDS).contains(&self.video_seconds) {
            bad("videoSeconds", "must be between 3 and 30");
        }
        if self.start_text.chars().count() > MAX_TEXT_CHARS {
            bad("startText", "too long");
        }
        if !PRINT_SHOW_SECONDS.contains(&self.print_show_seconds) {
            bad("printShowSeconds", "must be between 5 and 120");
        }
        if !PHOTO_SLIDE_SECONDS.contains(&self.photo_slide_seconds) {
            bad("photoSlideSeconds", "must be between 2 and 15");
        }
        self.mirror.validate_into(&mut issues);
        if issues.is_empty() { Ok(()) } else { Err(issues) }
    }
}

/// Stored settings, or defaults when nothing valid is stored (a corrupt document must never brick the booth).
pub fn load(db: &Db) -> BoothSettings {
    match db.get_setting::<BoothSettings>(SETTINGS_KEY) {
        Ok(Some(mut s)) if s.schema_version <= SCHEMA_VERSION => {
            s.schema_version = SCHEMA_VERSION; // no migrations yet
            if s.validate().is_ok() { s } else { BoothSettings::default() }
        }
        _ => BoothSettings::default(),
    }
}

pub fn save(db: &Db, settings: &BoothSettings) -> Result<(), SettingsError> {
    settings.validate().map_err(SettingsError::Invalid)?;
    db.set_setting(SETTINGS_KEY, settings)?;
    // Mirror into the keys the preview and print queue already read.
    db.set_setting(crate::commands::SETTING_PREVIEW_MIRROR, &settings.mirror_preview)?;
    db.set_setting(SETTING_OVERSCAN_PCT, &settings.overscan_pct)?;
    if let Some(printer) = &settings.printer {
        let key = calibration_key(printer);
        let mut cal = db.get_setting::<Calibration>(&key).ok().flatten().unwrap_or_default();
        cal.offset_x_pct = settings.offset_x_pct;
        cal.offset_y_pct = settings.offset_y_pct;
        db.set_setting(&key, &cal)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fields(s: &BoothSettings) -> Vec<&'static str> {
        s.validate().err().unwrap_or_default().into_iter().map(|i| i.field).collect()
    }

    #[test]
    fn defaults_are_valid() {
        assert!(BoothSettings::default().validate().is_ok());
        assert_eq!(BoothSettings::default().schema_version, SCHEMA_VERSION);
    }

    #[test]
    fn rejects_out_of_range_values_and_names_the_field() {
        let s = BoothSettings { countdown_seconds: 0, shots_per_session: 9, copies: 0, ..Default::default() };
        assert_eq!(fields(&s), vec!["countdownSeconds", "shotsPerSession", "copies"]);
        let s = BoothSettings { inactivity_timeout_seconds: 5, language: "fr".into(), ..Default::default() };
        assert_eq!(fields(&s), vec!["inactivityTimeoutSeconds", "language"]);
    }

    #[test]
    fn rejects_non_finite_percentages() {
        let s = BoothSettings { overscan_pct: f32::NAN, offset_x_pct: f32::INFINITY, ..Default::default() };
        assert_eq!(fields(&s), vec!["overscanPct", "offsetXPct"]);
    }

    #[test]
    fn rejects_too_long_texts_by_chars_not_bytes() {
        let ok = BoothSettings { welcome_text: "ñ".repeat(MAX_TEXT_CHARS), ..Default::default() };
        assert!(ok.validate().is_ok());
        let bad = BoothSettings { welcome_text: "ñ".repeat(MAX_TEXT_CHARS + 1), ..Default::default() };
        assert_eq!(fields(&bad), vec!["welcomeText"]);
    }

    #[test]
    fn partial_json_fills_defaults() {
        let s: BoothSettings = serde_json::from_str(r#"{"countdownSeconds":5}"#).unwrap();
        assert_eq!(s.countdown_seconds, 5);
        assert_eq!(s.shots_per_session, BoothSettings::default().shots_per_session);
    }

    #[test]
    fn load_returns_defaults_when_missing_or_invalid() {
        let db = Db::open_in_memory().unwrap();
        assert_eq!(load(&db), BoothSettings::default());
        db.set_setting_json(SETTINGS_KEY, &serde_json::json!({"countdownSeconds": 99})).unwrap();
        assert_eq!(load(&db), BoothSettings::default());
        db.set_setting_json(SETTINGS_KEY, &serde_json::json!({"schemaVersion": 99})).unwrap();
        assert_eq!(load(&db), BoothSettings::default());
    }

    #[test]
    fn save_roundtrips_and_refuses_invalid() {
        let db = Db::open_in_memory().unwrap();
        let s = BoothSettings { countdown_seconds: 5, language: "en".into(), ..Default::default() };
        save(&db, &s).unwrap();
        assert_eq!(load(&db), s);
        let bad = BoothSettings { copies: 99, ..Default::default() };
        assert!(matches!(save(&db, &bad), Err(SettingsError::Invalid(_))));
        assert_eq!(load(&db), s, "a rejected save must not overwrite the stored value");
    }

    #[test]
    fn mode_and_launcher_defaults_keep_the_booth_behaviour() {
        let d = BoothSettings::default();
        assert_eq!(d.mode, AppMode::Booth);
        assert!(!d.auto_start_last_mode);
        let old: BoothSettings = serde_json::from_str(r#"{"countdownSeconds":4}"#).unwrap();
        assert_eq!((old.mode, old.mirror), (AppMode::Booth, MirrorSettings::default()), "settings stored before the mirror existed still load");
    }

    #[test]
    fn experience_defaults_to_the_strip_and_video_length_is_validated() {
        let d = BoothSettings::default();
        assert_eq!((d.experience, d.video_seconds), (Experience::Strip, 10));
        let old: BoothSettings = serde_json::from_str(r#"{"countdownSeconds":4}"#).unwrap();
        assert_eq!(old.experience, Experience::Strip, "settings stored before clips existed still load");
        assert_eq!(fields(&BoothSettings { video_seconds: 2, ..Default::default() }), vec!["videoSeconds"]);
        assert_eq!(fields(&BoothSettings { video_seconds: 31, ..Default::default() }), vec!["videoSeconds"]);
        assert!(BoothSettings { video_seconds: 30, experience: Experience::Boomerang, ..Default::default() }.validate().is_ok());
    }

    #[test]
    fn mirror_problems_are_reported_with_their_own_field_names() {
        let mut s = BoothSettings::default();
        s.mirror.sources.clear();
        s.copies = 0;
        assert_eq!(fields(&s), vec!["copies", "mirror.sources"]);
    }

    #[test]
    fn mirror_mode_and_auto_start_roundtrip() {
        let db = Db::open_in_memory().unwrap();
        let mut s = BoothSettings { mode: AppMode::Mirror, auto_start_last_mode: true, ..Default::default() };
        s.mirror.cooldown_seconds = 20;
        save(&db, &s).unwrap();
        assert_eq!(load(&db), s);
    }

    #[test]
    fn veko_guest_flow_defaults_load_from_old_stored_settings() {
        let old: BoothSettings = serde_json::from_str(r#"{"countdownSeconds":4}"#).unwrap();
        for s in [old, BoothSettings::default()] {
            assert_eq!((s.start_text.as_str(), s.print_show_seconds, s.photo_slide_seconds), ("", 45, 4));
            assert_eq!((s.session_video, s.theme_source), (true, ThemeSource::Design));
        }
        let v = serde_json::to_value(BoothSettings::default()).unwrap();
        assert_eq!((&v["themeSource"], &v["sessionVideo"], &v["startText"]), (&"design".into(), &true.into(), &"".into()));
    }

    #[test]
    fn validates_the_start_label_and_the_printing_slideshow_timings() {
        let ok = BoothSettings { start_text: "ñ".repeat(80), print_show_seconds: 5, photo_slide_seconds: 15, theme_source: ThemeSource::Veko, ..Default::default() };
        assert!(ok.validate().is_ok());
        let bad = BoothSettings { start_text: "x".repeat(81), print_show_seconds: 121, photo_slide_seconds: 1, ..Default::default() };
        assert_eq!(fields(&bad), vec!["startText", "printShowSeconds", "photoSlideSeconds"]);
    }

    #[test]
    fn save_mirrors_legacy_keys_and_keeps_calibration_scale() {
        let db = Db::open_in_memory().unwrap();
        db.set_setting(&calibration_key("P1"), &Calibration { offset_x_pct: 0.0, offset_y_pct: 0.0, scale_pct: 1.5 }).unwrap();
        let s = BoothSettings {
            mirror_preview: false,
            overscan_pct: 3.0,
            offset_x_pct: 0.5,
            offset_y_pct: -1.0,
            printer: Some("P1".into()),
            ..Default::default()
        };
        save(&db, &s).unwrap();
        assert_eq!(db.get_setting::<bool>(crate::commands::SETTING_PREVIEW_MIRROR).unwrap(), Some(false));
        assert_eq!(db.get_setting::<f32>(SETTING_OVERSCAN_PCT).unwrap(), Some(3.0));
        let cal = db.get_setting::<Calibration>(&calibration_key("P1")).unwrap().unwrap();
        assert_eq!((cal.offset_x_pct, cal.offset_y_pct, cal.scale_pct), (0.5, -1.0, 1.5));
    }
}
