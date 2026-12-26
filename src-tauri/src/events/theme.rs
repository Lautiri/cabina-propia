//! Colors of the guest screens for one event. Mirrors `src/lib/booth/theme.ts`; both load `fixtures/theme-contract.json`.

use serde::{Deserialize, Serialize};

use crate::booth::settings::ValidationIssue;
use crate::compositor::layout::parse_hex_color;

/// Contrast for normal text on its background (WCAG AA).
pub const MIN_TEXT_CONTRAST: f64 = 4.5;
/// The mirror pair is only used for large bold button text.
pub const MIN_LARGE_TEXT_CONTRAST: f64 = 3.0;
pub const MAX_SWATCHES: usize = 8;

/// Every color is `#rrggbb`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EventTheme {
    pub bg: String,
    pub ink: String,
    pub accent: String,
    pub accent_ink: String,
    pub secondary: String,
    pub mirror: String,
    pub mirror_ink: String,
    pub swatches: Vec<String>,
}

fn luminance(rgb: [u8; 3]) -> f64 {
    let lin = |c: u8| {
        let s = f64::from(c) / 255.0;
        if s <= 0.04045 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * lin(rgb[0]) + 0.7152 * lin(rgb[1]) + 0.0722 * lin(rgb[2])
}

/// WCAG contrast ratio (1..=21) of two `#rrggbb` colors; `None` when either is not a color.
pub fn contrast_ratio(a: &str, b: &str) -> Option<f64> {
    let (a, b) = (luminance(parse_hex_color(a)?), luminance(parse_hex_color(b)?));
    Some((a.max(b) + 0.05) / (a.min(b) + 0.05))
}

impl EventTheme {
    pub fn veko() -> Self {
        let s = String::from;
        Self {
            bg: s("#b80d1a"),
            ink: s("#ffffff"),
            accent: s("#16241c"),
            accent_ink: s("#ffffff"),
            secondary: s("#ffb800"),
            mirror: s("#e23333"),
            mirror_ink: s("#ffffff"),
            swatches: vec![s("#e23333"), s("#ffb800"), s("#16241c")],
        }
    }

    pub fn validate(&self) -> Result<(), Vec<ValidationIssue>> {
        let mut issues = Vec::new();
        let mut bad = |field: &'static str, message: &str| issues.push(ValidationIssue { field, message: message.into() });
        let is_color = |c: &str| parse_hex_color(c).is_some();
        for (field, color) in [
            ("theme.bg", &self.bg),
            ("theme.ink", &self.ink),
            ("theme.accent", &self.accent),
            ("theme.accentInk", &self.accent_ink),
            ("theme.secondary", &self.secondary),
            ("theme.mirror", &self.mirror),
            ("theme.mirrorInk", &self.mirror_ink),
        ] {
            if !is_color(color) {
                bad(field, "must be #rrggbb");
            }
        }
        for (field, ink, bg, min) in [
            ("theme.ink", &self.ink, &self.bg, MIN_TEXT_CONTRAST),
            ("theme.accentInk", &self.accent_ink, &self.accent, MIN_TEXT_CONTRAST),
            ("theme.mirrorInk", &self.mirror_ink, &self.mirror, MIN_LARGE_TEXT_CONTRAST),
        ] {
            if contrast_ratio(ink, bg).is_some_and(|r| r < min) {
                bad(field, "not readable on its background");
            }
        }
        if self.swatches.len() > MAX_SWATCHES || !self.swatches.iter().all(|c| is_color(c)) {
            bad("theme.swatches", "must be at most 8 #rrggbb colors");
        }
        if issues.is_empty() { Ok(()) } else { Err(issues) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &str = include_str!("../../../fixtures/theme-contract.json");

    #[test]
    fn veko_matches_the_shared_fixture_and_is_valid() {
        let fx: serde_json::Value = serde_json::from_str(FIXTURE).unwrap();
        assert_eq!(serde_json::to_value(EventTheme::veko()).unwrap(), fx["veko"]);
        assert_eq!(EventTheme::veko().validate(), Ok(()));
    }

    #[test]
    fn rejects_bad_colors_and_unreadable_pairs() {
        let fx: serde_json::Value = serde_json::from_str(FIXTURE).unwrap();
        for case in fx["invalid"].as_array().unwrap() {
            let mut v = fx["veko"].clone();
            v.as_object_mut().unwrap().extend(case["patch"].as_object().unwrap().clone());
            let theme: EventTheme = serde_json::from_value(v).unwrap();
            let fields: Vec<_> = theme.validate().unwrap_err().into_iter().map(|i| i.field).collect();
            assert_eq!(serde_json::json!(fields), case["fields"], "{}", case["name"]);
        }
    }

    #[test]
    fn contrast_ratio_spans_one_to_twenty_one() {
        assert!((contrast_ratio("#000000", "#ffffff").unwrap() - 21.0).abs() < 1e-9);
        assert!((contrast_ratio("#777777", "#777777").unwrap() - 1.0).abs() < 1e-9);
        assert_eq!(contrast_ratio("x", "#ffffff"), None);
    }
}
