//! Keyboard / HID button trigger. Many USB arcade buttons and Arduino HID boards emulate a keyboard,
//! so a "button press" arrives as a key. The webview forwards key presses (`trigger_key`); matching
//! and debouncing live here so they are testable and identical for every key source.

use std::sync::{Arc, Mutex};

use super::debounce::Debouncer;
use super::{TriggerError, TriggerKind, TriggerMessage, TriggerSink, TriggerSource};

#[derive(Debug, Clone, PartialEq)]
pub struct KeyboardConfig {
    /// `KeyboardEvent.key` values, e.g. `" "`, `"Enter"`, `"F13"`, `"a"`.
    pub keys: Vec<String>,
    pub debounce_ms: u64,
}

/// Single characters compare case-insensitively; names ("Enter", "F13") too. Space has aliases.
pub fn normalize_key(key: &str) -> String {
    if key == " " {
        return "space".into();
    }
    let k = key.trim().to_lowercase();
    match k.as_str() {
        "space" | "spacebar" => "space".into(),
        _ => k,
    }
}

pub struct KeyboardTrigger {
    keys: Vec<String>,
    debounce: Mutex<Debouncer>,
    sink: Mutex<Option<Arc<dyn TriggerSink>>>,
}

impl KeyboardTrigger {
    /// Starts delivering into `sink`; shared access (`&self`) so the service can keep feeding key presses.
    pub fn attach(&self, sink: Arc<dyn TriggerSink>) -> Result<(), TriggerError> {
        if self.keys.is_empty() {
            return Err(TriggerError::InvalidConfig("at least one key is required".into()));
        }
        *self.sink.lock().unwrap_or_else(|p| p.into_inner()) = Some(sink);
        Ok(())
    }

    pub fn detach(&self) {
        *self.sink.lock().unwrap_or_else(|p| p.into_inner()) = None;
    }

    pub fn new(config: &KeyboardConfig) -> Self {
        Self {
            keys: config.keys.iter().map(|k| normalize_key(k)).collect(),
            debounce: Mutex::new(Debouncer::new(config.debounce_ms)),
            sink: Mutex::new(None),
        }
    }

    pub fn matches(&self, key: &str) -> bool {
        let k = normalize_key(key);
        self.keys.contains(&k)
    }

    /// Feeds a key press. Returns `true` when it produced a trigger.
    pub fn press(&self, key: &str, now_ms: u64) -> bool {
        if !self.matches(key) {
            return false;
        }
        if !self.debounce.lock().unwrap_or_else(|p| p.into_inner()).accept(now_ms) {
            return false;
        }
        match self.sink.lock().unwrap_or_else(|p| p.into_inner()).as_ref() {
            Some(sink) => sink.emit(TriggerMessage::Trigger {
                source: TriggerKind::Keyboard,
                at: now_ms,
                detail: Some(key.to_string()),
            }),
            None => false,
        }
    }
}

impl TriggerSource for KeyboardTrigger {
    fn kind(&self) -> TriggerKind {
        TriggerKind::Keyboard
    }

    fn start(&mut self, sink: Arc<dyn TriggerSink>) -> Result<(), TriggerError> {
        self.attach(sink)
    }

    fn stop(&mut self) {
        self.detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::trigger::fake::CollectSink;

    fn started(keys: &[&str], debounce_ms: u64) -> (KeyboardTrigger, Arc<CollectSink>) {
        let mut t = KeyboardTrigger::new(&KeyboardConfig { keys: keys.iter().map(|k| k.to_string()).collect(), debounce_ms });
        let sink = Arc::new(CollectSink::default());
        t.start(sink.clone()).unwrap();
        (t, sink)
    }

    #[test]
    fn configured_key_triggers_and_others_do_not() {
        let (t, sink) = started(&["Enter"], 300);
        assert!(!t.press("a", 0));
        assert!(t.press("Enter", 10));
        assert_eq!(sink.triggers(), vec![(TriggerKind::Keyboard, 10)]);
    }

    #[test]
    fn matching_ignores_case_and_knows_space_aliases() {
        let (t, _s) = started(&["A", "Space"], 0);
        assert!(t.matches("a"));
        assert!(t.matches(" "));
        assert!(t.matches("Spacebar"));
        assert!(!t.matches("b"));
    }

    #[test]
    fn a_pressed_button_that_bounces_triggers_once() {
        let (t, sink) = started(&[" "], 300);
        for at in [1_000, 1_004, 1_011, 1_050, 1_120] {
            t.press(" ", at);
        }
        assert_eq!(sink.triggers().len(), 1);
    }

    #[test]
    fn separate_presses_each_trigger() {
        let (t, sink) = started(&["Enter"], 300);
        t.press("Enter", 0);
        t.press("Enter", 1_000);
        assert_eq!(sink.triggers().len(), 2);
    }

    #[test]
    fn rejected_non_matching_keys_do_not_extend_the_debounce() {
        let (t, sink) = started(&["Enter"], 300);
        t.press("x", 0);
        t.press("x", 200);
        assert!(t.press("Enter", 250));
        assert_eq!(sink.triggers().len(), 1);
    }

    #[test]
    fn nothing_is_delivered_before_start_or_after_stop() {
        let mut t = KeyboardTrigger::new(&KeyboardConfig { keys: vec!["Enter".into()], debounce_ms: 0 });
        assert!(!t.press("Enter", 0));
        let sink = Arc::new(CollectSink::default());
        t.start(sink.clone()).unwrap();
        t.stop();
        assert!(!t.press("Enter", 10));
        assert!(sink.triggers().is_empty());
    }

    #[test]
    fn start_refuses_an_empty_key_list() {
        let mut t = KeyboardTrigger::new(&KeyboardConfig { keys: vec![], debounce_ms: 0 });
        assert!(matches!(t.start(Arc::new(CollectSink::default())), Err(TriggerError::InvalidConfig(_))));
    }
}
