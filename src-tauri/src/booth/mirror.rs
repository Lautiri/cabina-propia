//! Magic-mirror settings (trigger sources, presence detection, guest-flow options) and the app mode.

use serde::{Deserialize, Serialize};

use super::settings::ValidationIssue;
use crate::trigger::keyboard::KeyboardConfig;
use crate::trigger::presence::{PresenceConfig, Roi};
use crate::trigger::serial::SerialConfig;
use crate::trigger::service::TriggerConfig;
use crate::trigger::TriggerKind;

/// Which guest experience the app runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AppMode {
    #[default]
    Booth,
    Mirror,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct MirrorSettings {
    pub sources: Vec<TriggerKind>,
    /// `KeyboardEvent.key` values that count as the button.
    pub keys: Vec<String>,
    pub debounce_ms: u32,
    pub serial_port: String,
    pub serial_baud: u32,
    pub serial_token: String,
    /// 0..=100.
    pub presence_sensitivity: u32,
    pub presence_roi: Roi,
    pub presence_dwell_ms: u32,
    pub presence_leave_ms: u32,
    /// Seconds after a session ends during which new triggers are ignored.
    pub cooldown_seconds: u32,
    pub print: bool,
    /// Show the per-shot "pose" prompts of the script.
    pub pose_prompts: bool,
    pub sound: bool,
}

impl Default for MirrorSettings {
    fn default() -> Self {
        Self {
            sources: vec![TriggerKind::Keyboard],
            keys: vec![" ".into(), "Enter".into()],
            debounce_ms: 300,
            serial_port: String::new(),
            serial_baud: 9600,
            serial_token: "TRIGGER".into(),
            presence_sensitivity: 50,
            presence_roi: Roi::FULL,
            presence_dwell_ms: 800,
            presence_leave_ms: 3_000,
            cooldown_seconds: 10,
            print: false,
            pose_prompts: true,
            sound: true,
        }
    }
}

const COMMON_BAUDS: [u32; 8] = [1200, 2400, 4800, 9600, 19200, 38400, 57600, 115200];

impl MirrorSettings {
    pub fn validate_into(&self, issues: &mut Vec<ValidationIssue>) {
        let mut bad = |field: &'static str, message: &str| issues.push(ValidationIssue { field, message: message.into() });
        if self.sources.is_empty() {
            bad("mirror.sources", "choose at least one trigger source");
        }
        let has = |k: TriggerKind| self.sources.contains(&k);
        if has(TriggerKind::Keyboard) && (self.keys.is_empty() || self.keys.iter().any(|k| k.is_empty() || k.chars().count() > 32)) {
            bad("mirror.keys", "needs 1+ keys of up to 32 characters");
        }
        if !(50..=5_000).contains(&self.debounce_ms) {
            bad("mirror.debounceMs", "must be between 50 and 5000");
        }
        if has(TriggerKind::Serial) {
            if self.serial_port.trim().is_empty() {
                bad("mirror.serialPort", "is required for the serial source");
            }
            if self.serial_token.trim().is_empty() || self.serial_token.chars().count() > 64 {
                bad("mirror.serialToken", "must be 1 to 64 characters");
            }
        }
        if !COMMON_BAUDS.contains(&self.serial_baud) {
            bad("mirror.serialBaud", "unsupported baud rate");
        }
        if self.presence_sensitivity > 100 {
            bad("mirror.presenceSensitivity", "must be between 0 and 100");
        }
        if !self.presence_roi.is_valid() {
            bad("mirror.presenceRoi", "must stay inside the frame");
        }
        if !(100..=10_000).contains(&self.presence_dwell_ms) {
            bad("mirror.presenceDwellMs", "must be between 100 and 10000");
        }
        if !(500..=60_000).contains(&self.presence_leave_ms) {
            bad("mirror.presenceLeaveMs", "must be between 500 and 60000");
        }
        if self.cooldown_seconds > 300 {
            bad("mirror.cooldownSeconds", "must be at most 300");
        }
    }

    /// What the trigger service needs. `mirror_preview` tells the detector which way the operator sees the ROI.
    pub fn trigger_config(&self, mirror_preview: bool) -> TriggerConfig {
        TriggerConfig {
            sources: self.sources.clone(),
            keyboard: KeyboardConfig { keys: self.keys.clone(), debounce_ms: u64::from(self.debounce_ms) },
            serial: SerialConfig {
                port: self.serial_port.clone(),
                baud: self.serial_baud,
                token: self.serial_token.clone(),
                debounce_ms: u64::from(self.debounce_ms),
                reconnect_min_ms: 500,
                reconnect_max_ms: 5_000,
            },
            presence: PresenceConfig {
                sensitivity: self.presence_sensitivity,
                roi: self.presence_roi,
                mirror: mirror_preview,
                dwell_ms: u64::from(self.presence_dwell_ms),
                leave_ms: u64::from(self.presence_leave_ms),
                cooldown_ms: u64::from(self.cooldown_seconds) * 1000,
                min_interval_ms: 100,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fields(m: &MirrorSettings) -> Vec<&'static str> {
        let mut v = Vec::new();
        m.validate_into(&mut v);
        v.into_iter().map(|i| i.field).collect()
    }

    #[test]
    fn defaults_are_valid() {
        assert!(fields(&MirrorSettings::default()).is_empty());
    }

    #[test]
    fn a_source_is_required() {
        let m = MirrorSettings { sources: vec![], ..Default::default() };
        assert_eq!(fields(&m), vec!["mirror.sources"]);
    }

    #[test]
    fn serial_needs_a_port_and_token_only_when_enabled() {
        let off = MirrorSettings { serial_port: String::new(), serial_token: String::new(), ..Default::default() };
        assert!(fields(&off).is_empty());
        let on = MirrorSettings { sources: vec![TriggerKind::Serial], serial_port: String::new(), serial_token: " ".into(), ..Default::default() };
        assert_eq!(fields(&on), vec!["mirror.serialPort", "mirror.serialToken"]);
    }

    #[test]
    fn keys_are_required_only_when_the_keyboard_source_is_enabled() {
        let on = MirrorSettings { keys: vec![], ..Default::default() };
        assert_eq!(fields(&on), vec!["mirror.keys"]);
        let off = MirrorSettings { sources: vec![TriggerKind::Presence], keys: vec![], ..Default::default() };
        assert!(fields(&off).is_empty());
    }

    #[test]
    fn numeric_ranges_name_the_field() {
        let m = MirrorSettings {
            debounce_ms: 1,
            serial_baud: 1234,
            presence_sensitivity: 101,
            presence_roi: Roi { x: 0.9, y: 0.0, w: 0.5, h: 1.0 },
            presence_dwell_ms: 5,
            presence_leave_ms: 5,
            cooldown_seconds: 301,
            ..Default::default()
        };
        assert_eq!(
            fields(&m),
            vec!["mirror.debounceMs", "mirror.serialBaud", "mirror.presenceSensitivity", "mirror.presenceRoi", "mirror.presenceDwellMs", "mirror.presenceLeaveMs", "mirror.cooldownSeconds"]
        );
    }

    #[test]
    fn mode_serializes_lowercase_and_defaults_to_booth() {
        assert_eq!(serde_json::to_string(&AppMode::Mirror).unwrap(), "\"mirror\"");
        assert_eq!(AppMode::default(), AppMode::Booth);
        assert!(serde_json::from_str::<AppMode>("\"kiosk\"").is_err());
    }

    #[test]
    fn partial_json_fills_defaults() {
        let m: MirrorSettings = serde_json::from_str(r#"{"cooldownSeconds":20,"sources":["presence"]}"#).unwrap();
        assert_eq!((m.cooldown_seconds, m.sources.clone()), (20, vec![TriggerKind::Presence]));
        assert_eq!(m.serial_baud, 9600);
    }

    #[test]
    fn trigger_config_carries_the_mirror_flag_and_cooldown() {
        let c = MirrorSettings { cooldown_seconds: 7, ..Default::default() }.trigger_config(true);
        assert!(c.presence.mirror);
        assert_eq!(c.presence.cooldown_ms, 7_000);
        assert_eq!(c.keyboard.keys.len(), 2);
    }
}
