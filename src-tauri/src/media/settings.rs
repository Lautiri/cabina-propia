//! Technical media settings (encoder, GIF, disk, retention). Stored as one JSON document, separate from the
//! guest-facing booth settings: the guest flow only chooses the experience and the clip length.

use serde::{Deserialize, Serialize};

use crate::booth::settings::ValidationIssue;
use crate::db::Db;

pub const SETTINGS_KEY: &str = "media.settings";

pub const MIN_VIDEO_SECONDS: u32 = 3;
pub const MAX_VIDEO_SECONDS: u32 = 30;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct MediaSettings {
    /// Explicit ffmpeg path; empty = bundled sidecar, then PATH.
    pub ffmpeg_path: String,
    pub preset: String,
    pub crf: u32,
    pub video_fps: u32,
    /// Resolution cap (height; the width cap follows 16:9).
    pub max_height: u32,
    /// Slow-motion factor for videos; 1.0 = real time.
    pub slow_motion: f32,
    /// PNG composited over clips; empty = none.
    pub overlay_path: String,
    /// dshow audio device; empty = no audio (default).
    pub audio_device: String,
    pub gif_fps: u32,
    pub gif_width: u32,
    pub gif_seconds: u32,
    /// 0 = loop forever, -1 = once, n = repeat n times.
    pub gif_loop: i32,
    pub gif_max_mb: u32,
    pub boomerang_frames: u32,
    pub boomerang_fps: u32,
    pub boomerang_width: u32,
    pub boomerang_also_gif: bool,
    /// Use still-resolution frames (slower, sharper) for GIF and boomerang.
    pub high_quality: bool,
    /// Refuse to record when the drive has less free space than this.
    pub min_free_mb: u32,
    /// Local files older than this are deleted once uploaded; 0 keeps them forever.
    pub retention_days: u32,
    /// Kill ffmpeg when it takes longer than this after the input ended.
    pub encode_timeout_seconds: u32,
}

impl Default for MediaSettings {
    fn default() -> Self {
        Self {
            ffmpeg_path: String::new(),
            preset: "veryfast".into(),
            crf: 23,
            video_fps: 30,
            max_height: 1080,
            slow_motion: 1.0,
            overlay_path: String::new(),
            audio_device: String::new(),
            gif_fps: 10,
            gif_width: 480,
            gif_seconds: 3,
            gif_loop: 0,
            gif_max_mb: 8,
            boomerang_frames: 16,
            boomerang_fps: 12,
            boomerang_width: 720,
            boomerang_also_gif: false,
            high_quality: false,
            min_free_mb: 1024,
            retention_days: 0,
            encode_timeout_seconds: 120,
        }
    }
}

const PRESETS: [&str; 9] = ["ultrafast", "superfast", "veryfast", "faster", "fast", "medium", "slow", "slower", "veryslow"];

impl MediaSettings {
    pub fn validate(&self) -> Result<(), Vec<ValidationIssue>> {
        let mut issues = Vec::new();
        let mut bad = |field: &'static str, message: &str| issues.push(ValidationIssue { field, message: message.into() });
        if !PRESETS.contains(&self.preset.as_str()) {
            bad("preset", "unknown x264 preset");
        }
        if !(10..=40).contains(&self.crf) {
            bad("crf", "must be between 10 and 40");
        }
        if !(10..=60).contains(&self.video_fps) {
            bad("videoFps", "must be between 10 and 60");
        }
        if !(240..=2160).contains(&self.max_height) {
            bad("maxHeight", "must be between 240 and 2160");
        }
        if !(self.slow_motion.is_finite() && (1.0..=4.0).contains(&self.slow_motion)) {
            bad("slowMotion", "must be between 1 and 4");
        }
        if !(2..=30).contains(&self.gif_fps) {
            bad("gifFps", "must be between 2 and 30");
        }
        if !(160..=1280).contains(&self.gif_width) {
            bad("gifWidth", "must be between 160 and 1280");
        }
        if !(1..=10).contains(&self.gif_seconds) {
            bad("gifSeconds", "must be between 1 and 10");
        }
        if !(-1..=100).contains(&self.gif_loop) {
            bad("gifLoop", "must be between -1 and 100");
        }
        if !(1..=50).contains(&self.gif_max_mb) {
            bad("gifMaxMb", "must be between 1 and 50");
        }
        if !(3..=40).contains(&self.boomerang_frames) {
            bad("boomerangFrames", "must be between 3 and 40");
        }
        if !(2..=30).contains(&self.boomerang_fps) {
            bad("boomerangFps", "must be between 2 and 30");
        }
        if !(160..=1920).contains(&self.boomerang_width) {
            bad("boomerangWidth", "must be between 160 and 1920");
        }
        if self.min_free_mb > 1_000_000 {
            bad("minFreeMb", "too large");
        }
        if self.retention_days > 3650 {
            bad("retentionDays", "must be at most 3650");
        }
        if !(10..=3600).contains(&self.encode_timeout_seconds) {
            bad("encodeTimeoutSeconds", "must be between 10 and 3600");
        }
        if issues.is_empty() { Ok(()) } else { Err(issues) }
    }

    pub fn audio_device_opt(&self) -> Option<String> {
        Some(self.audio_device.trim().to_string()).filter(|s| !s.is_empty())
    }

    pub fn overlay_opt(&self) -> Option<String> {
        Some(self.overlay_path.trim().to_string()).filter(|s| !s.is_empty())
    }
}

pub fn load(db: &Db) -> MediaSettings {
    match db.get_setting::<MediaSettings>(SETTINGS_KEY) {
        Ok(Some(s)) if s.validate().is_ok() => s,
        _ => MediaSettings::default(),
    }
}

pub fn save(db: &Db, settings: &MediaSettings) -> Result<(), crate::booth::settings::SettingsError> {
    settings.validate().map_err(crate::booth::settings::SettingsError::Invalid)?;
    db.set_setting(SETTINGS_KEY, settings)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fields(s: &MediaSettings) -> Vec<&'static str> {
        s.validate().err().unwrap_or_default().into_iter().map(|i| i.field).collect()
    }

    #[test]
    fn defaults_are_valid_audio_off_and_8mb_gif_cap() {
        let d = MediaSettings::default();
        assert!(d.validate().is_ok());
        assert_eq!(d.audio_device_opt(), None, "audio is off by default");
        assert_eq!((d.gif_max_mb, d.max_height, d.preset.as_str()), (8, 1080, "veryfast"));
    }

    #[test]
    fn rejects_out_of_range_values_and_names_the_field() {
        let s = MediaSettings { crf: 5, preset: "turbo".into(), gif_max_mb: 0, boomerang_frames: 2, slow_motion: f32::NAN, ..Default::default() };
        assert_eq!(fields(&s), vec!["preset", "crf", "slowMotion", "gifMaxMb", "boomerangFrames"]);
    }

    #[test]
    fn partial_json_fills_defaults_and_save_refuses_invalid() {
        let s: MediaSettings = serde_json::from_str(r#"{"crf":28}"#).unwrap();
        assert_eq!((s.crf, s.gif_fps), (28, 10));
        let db = Db::open_in_memory().unwrap();
        assert_eq!(load(&db), MediaSettings::default());
        save(&db, &s).unwrap();
        assert_eq!(load(&db), s);
        assert!(save(&db, &MediaSettings { crf: 99, ..Default::default() }).is_err());
        assert_eq!(load(&db), s);
    }
}
