//! Event data model, input validation and the pure merge of global settings with an event's overrides.

use serde::{Deserialize, Serialize};

use crate::booth::mirror::AppMode;
use super::theme::EventTheme;
use crate::booth::settings::{BoothSettings, ThemeSource, ValidationIssue, MAX_SHOT_DELAY_MS, MAX_TEXT_CHARS, PHOTO_SLIDE_SECONDS, PRINT_SHOW_SECONDS};
use crate::media::settings::{MAX_VIDEO_SECONDS, MIN_VIDEO_SECONDS};
use crate::media::Experience;

pub const MAX_NAME_CHARS: usize = 80;
pub const MAX_LIMIT: u32 = 1_000_000;
pub const EVENT_TYPES: [&str; 6] = ["casamiento", "quinceanos", "cumpleanos", "egresados", "empresa", "otro"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventStatus {
    Draft,
    Active,
    Closed,
}

impl EventStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            EventStatus::Draft => "draft",
            EventStatus::Active => "active",
            EventStatus::Closed => "closed",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "active" => EventStatus::Active,
            "closed" => EventStatus::Closed,
            _ => EventStatus::Draft,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Branding {
    pub title: Option<String>,
    /// `#RRGGBB`.
    pub accent_color: Option<String>,
}

/// Per-event overrides; `None` means "use the global value". `Some("")` on a text blanks it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct EventOverrides {
    /// Guest experience for this event; `None` uses the global default.
    pub mode: Option<AppMode>,
    /// What guests take home (strip, video, gif, boomerang); `None` uses the global default.
    pub experience: Option<Experience>,
    pub video_seconds: Option<u32>,
    pub shots_per_session: Option<u32>,
    pub countdown_seconds: Option<u32>,
    pub copies: Option<u32>,
    pub welcome_text: Option<String>,
    pub thanks_text: Option<String>,
    /// Text for the phone-number slot shown to guests.
    pub phone_text: Option<String>,
    pub branding: Branding,
    /// What gets uploaded to Drive for this event.
    pub upload: UploadOverrides,
    pub start_text: Option<String>,
    pub print_show_seconds: Option<u32>,
    pub photo_slide_seconds: Option<u32>,
    pub session_video: Option<bool>,
    pub theme_source: Option<ThemeSource>,
    pub delay_between_shots_ms: Option<u32>,
}

/// Per-event Drive upload choices; `None` means the default (strips on, everything else off).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct UploadOverrides {
    pub strips: Option<bool>,
    pub raw_photos: Option<bool>,
    /// Videos and GIFs.
    pub media: Option<bool>,
    pub session_video: Option<bool>,
}

/// Resolved upload choices for an event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UploadPolicy {
    pub strips: bool,
    pub raw_photos: bool,
    pub media: bool,
    pub session_video: bool,
}

impl EventOverrides {
    pub fn upload_policy(&self) -> UploadPolicy {
        UploadPolicy {
            strips: self.upload.strips.unwrap_or(true),
            raw_photos: self.upload.raw_photos.unwrap_or(false),
            // Clips are the product of a clip event, so they are delivered unless the operator opts out.
            media: self.upload.media.unwrap_or(self.experience.is_some_and(|e| e != Experience::Strip)),
            session_video: self.upload.session_video.unwrap_or(true),
        }
    }

    /// Applies a partial JSON patch: absent keys are kept, `null` clears, `branding` and `upload` merge key by key.
    /// Unknown keys, wrong types and out-of-range results are rejected.
    pub fn patched(&self, patch: &serde_json::Value) -> Result<EventOverrides, Vec<ValidationIssue>> {
        let invalid = |message: String| vec![ValidationIssue { field: "patch", message }];
        let mut merged = serde_json::to_value(self).map_err(|e| invalid(e.to_string()))?;
        merge(&mut merged, patch).map_err(invalid)?;
        let out: EventOverrides = serde_json::from_value(merged).map_err(|e| invalid(e.to_string()))?;
        let mut issues = Vec::new();
        out.validate_into(&mut issues);
        if issues.is_empty() { Ok(out) } else { Err(issues) }
    }

    fn validate_into(&self, issues: &mut Vec<ValidationIssue>) {
        let mut bad = |field: &'static str, message: &str| issues.push(ValidationIssue { field, message: message.into() });
        if self.shots_per_session.is_some_and(|v| !(1..=8).contains(&v)) {
            bad("shotsPerSession", "must be between 1 and 8");
        }
        if self.countdown_seconds.is_some_and(|v| !(1..=10).contains(&v)) {
            bad("countdownSeconds", "must be between 1 and 10");
        }
        if self.copies.is_some_and(|v| !(1..=10).contains(&v)) {
            bad("copies", "must be between 1 and 10");
        }
        if self.video_seconds.is_some_and(|v| !(MIN_VIDEO_SECONDS..=MAX_VIDEO_SECONDS).contains(&v)) {
            bad("videoSeconds", "must be between 3 and 30");
        }
        if self.print_show_seconds.is_some_and(|v| !PRINT_SHOW_SECONDS.contains(&v)) {
            bad("printShowSeconds", "must be between 5 and 120");
        }
        if self.photo_slide_seconds.is_some_and(|v| !PHOTO_SLIDE_SECONDS.contains(&v)) {
            bad("photoSlideSeconds", "must be between 2 and 15");
        }
        if self.delay_between_shots_ms.is_some_and(|v| v > MAX_SHOT_DELAY_MS) {
            bad("delayBetweenShotsMs", "must be at most 10000");
        }
        for (field, value) in [
            ("startText", &self.start_text),
            ("welcomeText", &self.welcome_text),
            ("thanksText", &self.thanks_text),
            ("phoneText", &self.phone_text),
            ("brandingTitle", &self.branding.title),
        ] {
            if value.as_deref().is_some_and(|t| chars(t) > MAX_TEXT_CHARS) {
                bad(field, "too long");
            }
        }
        if self.branding.accent_color.as_deref().is_some_and(|c| !is_hex_color(c)) {
            bad("brandingAccentColor", "must be #RRGGBB");
        }
    }
}

/// Recursive object merge limited to the keys `target` already has (every override serializes, `null` included).
fn merge(target: &mut serde_json::Value, patch: &serde_json::Value) -> Result<(), String> {
    let (Some(target), Some(patch)) = (target.as_object_mut(), patch.as_object()) else {
        return Err("must be an object".into());
    };
    for (key, value) in patch {
        match target.get_mut(key) {
            None => return Err(format!("unknown field {key}")),
            Some(slot) if slot.is_object() => merge(slot, value).map_err(|e| format!("{key}: {e}"))?,
            Some(slot) => *slot = value.clone(),
        }
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Event {
    pub id: i64,
    pub name: String,
    pub client_name: String,
    /// Local wall-clock `YYYY-MM-DDTHH:MM[:SS]`, informational.
    pub starts_at: Option<String>,
    pub ends_at: Option<String>,
    pub layout_id: String,
    /// Remote design id and cached overlay path; filled by a later slice.
    pub design_remote_id: Option<String>,
    pub design_overlay_path: Option<String>,
    pub overrides: EventOverrides,
    pub max_prints: Option<u32>,
    pub max_sessions: Option<u32>,
    /// Unix ms; no new sessions start from this instant on.
    pub hard_stop_at: Option<i64>,
    pub status: EventStatus,
    /// Drive folder reference; filled by a later slice.
    pub drive_folder_id: Option<String>,
    pub drive_folder_url: Option<String>,
    /// One of [`EVENT_TYPES`].
    pub event_type: Option<String>,
    /// Guest screen colors derived from the assigned design.
    pub theme: Option<EventTheme>,
    /// Sessions, photos, prints, clips or uploads exist for it (a paused event is not a new one).
    pub has_data: bool,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct EventInput {
    pub name: String,
    pub client_name: String,
    pub starts_at: Option<String>,
    pub ends_at: Option<String>,
    pub layout_id: String,
    pub overrides: EventOverrides,
    pub max_prints: Option<u32>,
    pub max_sessions: Option<u32>,
    pub hard_stop_at: Option<i64>,
    pub event_type: Option<String>,
}

fn chars(s: &str) -> usize {
    s.chars().count()
}

/// `YYYY-MM-DDTHH:MM` or `YYYY-MM-DDTHH:MM:SS`. Returns the normalized `...:SS` form.
fn normalize_local_datetime(s: &str) -> Option<String> {
    let full = match s.len() {
        16 => format!("{s}:00"),
        19 => s.to_string(),
        _ => return None,
    };
    let b = full.as_bytes();
    let digit_at = |i: usize| b[i].is_ascii_digit();
    let shape = [(4, b'-'), (7, b'-'), (10, b'T'), (13, b':'), (16, b':')];
    if !shape.iter().all(|&(i, c)| b[i] == c) || !(0..19).filter(|i| ![4, 7, 10, 13, 16].contains(i)).all(digit_at) {
        return None;
    }
    let n = |r: std::ops::Range<usize>| full[r].parse::<u32>().ok();
    let (mo, d, h, mi, se) = (n(5..7)?, n(8..10)?, n(11..13)?, n(14..16)?, n(17..19)?);
    ((1..=12).contains(&mo) && (1..=31).contains(&d) && h < 24 && mi < 60 && se < 60).then_some(full)
}

fn is_hex_color(s: &str) -> bool {
    s.len() == 7 && s.starts_with('#') && s[1..].chars().all(|c| c.is_ascii_hexdigit())
}

impl EventInput {
    pub fn validate(&self) -> Result<(), Vec<ValidationIssue>> {
        let mut issues = Vec::new();
        let mut bad = |field: &'static str, message: &str| issues.push(ValidationIssue { field, message: message.into() });
        if self.name.trim().is_empty() {
            bad("name", "is required");
        } else if chars(&self.name) > MAX_NAME_CHARS {
            bad("name", "too long");
        }
        if chars(&self.client_name) > MAX_NAME_CHARS {
            bad("clientName", "too long");
        }
        if self.layout_id.trim().is_empty() {
            bad("layoutId", "is required");
        }
        if self.event_type.as_deref().is_some_and(|t| !EVENT_TYPES.contains(&t)) {
            bad("eventType", "unknown event type");
        }
        let starts = self.starts_at.as_deref().map(|s| (s, normalize_local_datetime(s)));
        let ends = self.ends_at.as_deref().map(|s| (s, normalize_local_datetime(s)));
        if matches!(starts, Some((_, None))) {
            bad("startsAt", "must be YYYY-MM-DDTHH:MM");
        }
        if matches!(ends, Some((_, None))) {
            bad("endsAt", "must be YYYY-MM-DDTHH:MM");
        }
        if let (Some((_, Some(s))), Some((_, Some(e)))) = (&starts, &ends) {
            if e < s {
                bad("endsAt", "must not be before the start");
            }
        }
        self.overrides.validate_into(&mut issues);
        let mut bad = |field: &'static str, message: &str| issues.push(ValidationIssue { field, message: message.into() });
        if self.max_prints.is_some_and(|v| !(1..=MAX_LIMIT).contains(&v)) {
            bad("maxPrints", "must be between 1 and 1000000");
        }
        if self.max_sessions.is_some_and(|v| !(1..=MAX_LIMIT).contains(&v)) {
            bad("maxSessions", "must be between 1 and 1000000");
        }
        if self.hard_stop_at.is_some_and(|v| v < 0) {
            bad("hardStopAt", "must not be negative");
        }
        if issues.is_empty() { Ok(()) } else { Err(issues) }
    }
}

/// What the guest flow runs with: global settings overlaid with the active event's overrides.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EffectiveSettings {
    #[serde(flatten)]
    pub settings: BoothSettings,
    pub event_id: Option<i64>,
    pub event_name: Option<String>,
    pub phone_text: String,
    pub branding: Branding,
    pub event_type: Option<String>,
    pub design_remote_id: Option<String>,
    pub theme: Option<EventTheme>,
}

/// Pure merge: every override that is `Some` wins over the global value.
pub fn effective_settings(global: &BoothSettings, event: Option<&Event>) -> EffectiveSettings {
    let mut s = global.clone();
    let Some(ev) = event else {
        return EffectiveSettings {
            settings: s,
            event_id: None,
            event_name: None,
            phone_text: String::new(),
            branding: Branding::default(),
            event_type: None,
            design_remote_id: None,
            theme: None,
        };
    };
    let o = &ev.overrides;
    if !ev.layout_id.trim().is_empty() {
        s.layout_id = ev.layout_id.clone();
    }
    if let Some(v) = o.mode {
        s.mode = v;
    }
    if let Some(v) = o.experience {
        s.experience = v;
    }
    if let Some(v) = o.video_seconds {
        s.video_seconds = v;
    }
    if let Some(v) = o.shots_per_session {
        s.shots_per_session = v;
    }
    if let Some(v) = o.countdown_seconds {
        s.countdown_seconds = v;
    }
    if let Some(v) = o.copies {
        s.copies = v;
    }
    if let Some(v) = &o.welcome_text {
        s.welcome_text = v.clone();
    }
    if let Some(v) = &o.thanks_text {
        s.thanks_text = v.clone();
    }
    if let Some(v) = &o.start_text {
        s.start_text = v.clone();
    }
    if let Some(v) = o.print_show_seconds {
        s.print_show_seconds = v;
    }
    if let Some(v) = o.photo_slide_seconds {
        s.photo_slide_seconds = v;
    }
    if let Some(v) = o.session_video {
        s.session_video = v;
    }
    if let Some(v) = o.theme_source {
        s.theme_source = v;
    }
    if let Some(v) = o.delay_between_shots_ms {
        s.delay_between_shots_ms = v;
    }
    EffectiveSettings {
        settings: s,
        event_id: Some(ev.id),
        event_name: Some(ev.name.clone()),
        phone_text: o.phone_text.clone().unwrap_or_default(),
        branding: o.branding.clone(),
        event_type: ev.event_type.clone(),
        design_remote_id: ev.design_remote_id.clone(),
        theme: ev.theme.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input() -> EventInput {
        EventInput { name: "Boda Ana".into(), layout_id: "10X15-1".into(), ..Default::default() }
    }

    fn fields(i: &EventInput) -> Vec<&'static str> {
        i.validate().err().unwrap_or_default().into_iter().map(|x| x.field).collect()
    }

    fn event(overrides: EventOverrides, layout_id: &str) -> Event {
        Event {
            has_data: false,
            id: 7,
            name: "Boda".into(),
            client_name: "Ana".into(),
            starts_at: None,
            ends_at: None,
            layout_id: layout_id.into(),
            design_remote_id: None,
            design_overlay_path: None,
            event_type: None,
            theme: None,
            overrides,
            max_prints: None,
            max_sessions: None,
            hard_stop_at: None,
            status: EventStatus::Active,
            drive_folder_id: None,
            drive_folder_url: None,
            created_at: String::new(),
            updated_at: String::new(),
        }
    }

    #[test]
    fn upload_policy_defaults_to_strips_only_and_honors_overrides() {
        let d = EventOverrides::default().upload_policy();
        assert_eq!((d.strips, d.raw_photos, d.media), (true, false, false));
        let o: EventOverrides = serde_json::from_str(r#"{"upload":{"strips":false,"rawPhotos":true,"media":true}}"#).unwrap();
        let p = o.upload_policy();
        assert_eq!((p.strips, p.raw_photos, p.media), (false, true, true));
        // Old stored overrides (no "upload" key) keep working.
        let old: EventOverrides = serde_json::from_str(r#"{"copies":2}"#).unwrap();
        assert!(old.upload_policy().strips);
    }

    #[test]
    fn the_event_experience_and_video_length_override_the_global_ones() {
        let g = BoothSettings { experience: Experience::Strip, video_seconds: 10, ..Default::default() };
        let o = EventOverrides { experience: Some(Experience::Video), video_seconds: Some(20), ..Default::default() };
        let e = effective_settings(&g, Some(&event(o, "10X15-1")));
        assert_eq!((e.settings.experience, e.settings.video_seconds), (Experience::Video, 20));
        let e = effective_settings(&g, Some(&event(EventOverrides::default(), "10X15-1")));
        assert_eq!((e.settings.experience, e.settings.video_seconds), (Experience::Strip, 10));
    }

    #[test]
    fn clip_events_upload_media_by_default_unless_opted_out() {
        let clip = EventOverrides { experience: Some(Experience::Gif), ..Default::default() };
        assert!(clip.upload_policy().media);
        let off: EventOverrides = serde_json::from_str(r#"{"experience":"video","upload":{"media":false}}"#).unwrap();
        assert!(!off.upload_policy().media);
        let strip = EventOverrides { experience: Some(Experience::Strip), ..Default::default() };
        assert!(!strip.upload_policy().media);
    }

    #[test]
    fn rejects_out_of_range_video_length() {
        let i = EventInput { overrides: EventOverrides { video_seconds: Some(2), ..Default::default() }, ..input() };
        assert_eq!(fields(&i), vec!["videoSeconds"]);
    }

    #[test]
    fn merge_without_event_is_the_global_settings() {
        let g = BoothSettings::default();
        let e = effective_settings(&g, None);
        assert_eq!(e.settings, g);
        assert_eq!((e.event_id, e.event_name, e.phone_text.as_str()), (None, None, ""));
    }

    #[test]
    fn merge_applies_only_the_overrides_that_are_set() {
        let g = BoothSettings { shots_per_session: 4, countdown_seconds: 3, copies: 1, welcome_text: "hola".into(), thanks_text: "chau".into(), ..Default::default() };
        let o = EventOverrides {
            shots_per_session: Some(6),
            copies: Some(2),
            thanks_text: Some("gracias Ana".into()),
            phone_text: Some("WhatsApp 11 5555".into()),
            branding: Branding { title: Some("Boda Ana".into()), accent_color: Some("#ff00aa".into()) },
            ..Default::default()
        };
        let e = effective_settings(&g, Some(&event(o, "10X15-7")));
        assert_eq!(e.settings.shots_per_session, 6);
        assert_eq!(e.settings.countdown_seconds, 3, "unset override keeps the global value");
        assert_eq!(e.settings.copies, 2);
        assert_eq!(e.settings.welcome_text, "hola");
        assert_eq!(e.settings.thanks_text, "gracias Ana");
        assert_eq!(e.settings.layout_id, "10X15-7", "the event layout wins");
        assert_eq!((e.event_id, e.event_name.as_deref()), (Some(7), Some("Boda")));
        assert_eq!(e.phone_text, "WhatsApp 11 5555");
        assert_eq!(e.branding.accent_color.as_deref(), Some("#ff00aa"));
    }

    #[test]
    fn merge_lets_an_empty_text_blank_the_global_one() {
        let g = BoothSettings { welcome_text: "hola".into(), ..Default::default() };
        let o = EventOverrides { welcome_text: Some(String::new()), ..Default::default() };
        assert_eq!(effective_settings(&g, Some(&event(o, ""))).settings.welcome_text, "");
    }

    #[test]
    fn merge_keeps_global_layout_when_the_event_has_none() {
        let g = BoothSettings { layout_id: "10X15-13".into(), ..Default::default() };
        assert_eq!(effective_settings(&g, Some(&event(EventOverrides::default(), ""))).settings.layout_id, "10X15-13");
    }

    #[test]
    fn the_event_mode_overrides_the_global_default() {
        let g = BoothSettings { mode: AppMode::Booth, ..Default::default() };
        let o = EventOverrides { mode: Some(AppMode::Mirror), ..Default::default() };
        assert_eq!(effective_settings(&g, Some(&event(o, "10X15-1"))).settings.mode, AppMode::Mirror);
        assert_eq!(effective_settings(&g, Some(&event(EventOverrides::default(), "10X15-1"))).settings.mode, AppMode::Booth);
        let g = BoothSettings { mode: AppMode::Mirror, ..Default::default() };
        assert_eq!(effective_settings(&g, None).settings.mode, AppMode::Mirror);
    }

    #[test]
    fn effective_settings_serialize_flat_with_camel_case() {
        let v = serde_json::to_value(effective_settings(&BoothSettings::default(), None)).unwrap();
        assert_eq!(v["countdownSeconds"], 3);
        assert_eq!(v["eventId"], serde_json::Value::Null);
        assert_eq!(v["phoneText"], "");
    }

    #[test]
    fn the_new_guest_flow_overrides_win_over_the_global_ones() {
        let o: EventOverrides = serde_json::from_str(
            r#"{"startText":"Dale","printShowSeconds":20,"photoSlideSeconds":3,"sessionVideo":false,"themeSource":"veko","delayBetweenShotsMs":500}"#,
        )
        .unwrap();
        let mut ev = event(o, "10X15-1");
        ev.event_type = Some("casamiento".into());
        ev.design_remote_id = Some("d1".into());
        ev.theme = Some(EventTheme::veko());
        let e = effective_settings(&BoothSettings::default(), Some(&ev));
        let s = &e.settings;
        assert_eq!((s.start_text.as_str(), s.print_show_seconds, s.photo_slide_seconds, s.delay_between_shots_ms), ("Dale", 20, 3, 500));
        assert_eq!((s.session_video, s.theme_source), (false, ThemeSource::Veko));
        assert_eq!((e.event_type.as_deref(), e.design_remote_id.as_deref(), e.theme), (Some("casamiento"), Some("d1"), Some(EventTheme::veko())));
        let none = effective_settings(&BoothSettings::default(), None);
        assert_eq!((none.event_type, none.design_remote_id, none.theme), (None, None, None));
    }

    #[test]
    fn session_video_upload_defaults_to_on() {
        assert!(EventOverrides::default().upload_policy().session_video);
        let off: EventOverrides = serde_json::from_str(r#"{"upload":{"sessionVideo":false}}"#).unwrap();
        assert!(!off.upload_policy().session_video);
    }

    #[test]
    fn rejects_bad_guest_flow_overrides_and_unknown_event_types() {
        let i = EventInput {
            event_type: Some("bautismo".into()),
            overrides: EventOverrides {
                start_text: Some("x".repeat(81)),
                print_show_seconds: Some(4),
                photo_slide_seconds: Some(16),
                delay_between_shots_ms: Some(10_001),
                ..Default::default()
            },
            ..input()
        };
        assert_eq!(fields(&i), vec!["eventType", "printShowSeconds", "photoSlideSeconds", "delayBetweenShotsMs", "startText"]);
        for t in EVENT_TYPES {
            assert!(EventInput { event_type: Some(t.into()), ..input() }.validate().is_ok(), "{t}");
        }
    }

    #[test]
    fn valid_input_passes() {
        assert!(input().validate().is_ok());
        let full = EventInput {
            client_name: "Ana".into(),
            starts_at: Some("2026-05-01T20:00".into()),
            ends_at: Some("2026-05-02T04:00:00".into()),
            max_prints: Some(300),
            max_sessions: Some(150),
            hard_stop_at: Some(1_000),
            overrides: EventOverrides { copies: Some(2), branding: Branding { title: None, accent_color: Some("#A1b2C3".into()) }, ..Default::default() },
            ..input()
        };
        assert!(full.validate().is_ok());
    }

    #[test]
    fn rejects_blank_name_and_missing_layout() {
        let i = EventInput { name: "  ".into(), layout_id: String::new(), ..Default::default() };
        assert_eq!(fields(&i), vec!["name", "layoutId"]);
    }

    #[test]
    fn rejects_bad_dates_and_inverted_windows() {
        let i = EventInput { starts_at: Some("2026-13-01T10:00".into()), ends_at: Some("mañana".into()), ..input() };
        assert_eq!(fields(&i), vec!["startsAt", "endsAt"]);
        let i = EventInput { starts_at: Some("2026-05-02T10:00".into()), ends_at: Some("2026-05-01T10:00".into()), ..input() };
        assert_eq!(fields(&i), vec!["endsAt"]);
    }

    #[test]
    fn rejects_out_of_range_overrides_and_limits() {
        let i = EventInput {
            max_prints: Some(0),
            max_sessions: Some(MAX_LIMIT + 1),
            overrides: EventOverrides {
                shots_per_session: Some(9),
                countdown_seconds: Some(0),
                copies: Some(11),
                phone_text: Some("x".repeat(MAX_TEXT_CHARS + 1)),
                branding: Branding { title: None, accent_color: Some("red".into()) },
                ..Default::default()
            },
            ..input()
        };
        assert_eq!(fields(&i), vec!["shotsPerSession", "countdownSeconds", "copies", "phoneText", "brandingAccentColor", "maxPrints", "maxSessions"]);
    }

    #[test]
    fn partial_json_input_fills_defaults() {
        let i: EventInput = serde_json::from_str(r#"{"name":"X","layoutId":"L","overrides":{"copies":3}}"#).unwrap();
        assert_eq!((i.overrides.copies, i.max_prints), (Some(3), None));
    }
}
