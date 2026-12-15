//! Owns the running trigger sources for the mirror mode and routes key presses and diagnostics to them.

use std::sync::{Arc, Mutex};
use std::time::Instant;

use super::keyboard::{KeyboardConfig, KeyboardTrigger};
use super::presence::{PresenceConfig, PresenceTap};
use super::serial::{SerialConfig, SerialOpener, SerialTrigger};
use super::{TriggerError, TriggerKind, TriggerSink, TriggerSource};
use crate::capture::service::CaptureService;

#[derive(Debug, Clone, PartialEq)]
pub struct TriggerConfig {
    pub sources: Vec<TriggerKind>,
    pub keyboard: KeyboardConfig,
    pub serial: SerialConfig,
    pub presence: PresenceConfig,
}

/// Installs the presence tap on the capture service: no second camera open, the preview thread feeds it.
struct PresenceSource {
    capture: Arc<CaptureService>,
    tap: Arc<PresenceTap>,
}

impl TriggerSource for PresenceSource {
    fn kind(&self) -> TriggerKind {
        TriggerKind::Presence
    }

    fn start(&mut self, _sink: Arc<dyn TriggerSink>) -> Result<(), TriggerError> {
        self.capture.set_frame_tap(Some(self.tap.clone()));
        Ok(())
    }

    fn stop(&mut self) {
        self.capture.set_frame_tap(None);
    }
}

struct Active {
    sources: Vec<Box<dyn TriggerSource>>,
    keyboard: Option<Arc<KeyboardTrigger>>,
    presence: Option<Arc<PresenceTap>>,
}

impl Active {
    fn stop(&mut self) {
        for s in &mut self.sources {
            s.stop();
        }
        if let Some(k) = &self.keyboard {
            k.detach();
        }
    }
}

pub struct TriggerService {
    capture: Arc<CaptureService>,
    opener: Arc<dyn SerialOpener>,
    clock: Arc<dyn Fn() -> u64 + Send + Sync>,
    active: Mutex<Option<Active>>,
}

impl TriggerService {
    pub fn new(capture: Arc<CaptureService>, opener: Arc<dyn SerialOpener>) -> Self {
        let origin = Instant::now();
        Self { capture, opener, clock: Arc::new(move || origin.elapsed().as_millis() as u64), active: Mutex::new(None) }
    }

    /// (Re)starts the configured sources; the previous set is stopped first.
    pub fn start(&self, config: &TriggerConfig, sink: Arc<dyn TriggerSink>) -> Result<(), TriggerError> {
        self.stop();
        if config.sources.is_empty() {
            return Err(TriggerError::InvalidConfig("choose at least one trigger source".into()));
        }
        let mut active = Active { sources: Vec::new(), keyboard: None, presence: None };
        let started = (|| -> Result<(), TriggerError> {
            for kind in &config.sources {
                match kind {
                    TriggerKind::Keyboard => {
                        let k = Arc::new(KeyboardTrigger::new(&config.keyboard));
                        k.attach(sink.clone())?;
                        active.keyboard = Some(k);
                    }
                    TriggerKind::Serial => {
                        let mut s = SerialTrigger::new(config.serial.clone(), self.opener.clone(), self.clock.clone());
                        s.start(sink.clone())?;
                        active.sources.push(Box::new(s));
                    }
                    TriggerKind::Presence => {
                        let tap = Arc::new(PresenceTap::new(config.presence.clone(), sink.clone(), self.clock.clone()));
                        let mut p = PresenceSource { capture: self.capture.clone(), tap: tap.clone() };
                        p.start(sink.clone())?;
                        active.presence = Some(tap);
                        active.sources.push(Box::new(p));
                    }
                }
            }
            Ok(())
        })();
        if let Err(e) = started {
            active.stop();
            return Err(e);
        }
        *self.active.lock().unwrap_or_else(|p| p.into_inner()) = Some(active);
        Ok(())
    }

    pub fn stop(&self) {
        if let Some(mut a) = self.active.lock().unwrap_or_else(|p| p.into_inner()).take() {
            a.stop();
        }
    }

    pub fn is_running(&self) -> bool {
        self.active.lock().unwrap_or_else(|p| p.into_inner()).is_some()
    }

    /// A key pressed in the webview. `true` when it produced a trigger.
    pub fn press_key(&self, key: &str) -> bool {
        let keyboard = self.active.lock().unwrap_or_else(|p| p.into_inner()).as_ref().and_then(|a| a.keyboard.clone());
        keyboard.is_some_and(|k| k.press(key, (self.clock)()))
    }

    /// Streams the live presence score while the diagnostics view is open.
    pub fn set_diagnostics(&self, on: bool) {
        if let Some(tap) = self.active.lock().unwrap_or_else(|p| p.into_inner()).as_ref().and_then(|a| a.presence.clone()) {
            tap.set_scores(on);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture::fake::{FakeCamera, FakeState};
    use crate::capture::service::{CameraFactory, PreviewOptions, PreviewSink};
    use crate::capture::Resolution;
    use crate::db::Db;
    use crate::trigger::fake::CollectSink;
    use crate::trigger::presence::Roi;
    use crate::trigger::serial::SerialLink;
    use crate::trigger::TriggerMessage;
    use std::time::Duration;

    struct NoPort;

    impl SerialOpener for NoPort {
        fn open(&self, _: &str, _: u32) -> Result<Box<dyn SerialLink>, String> {
            Err("no such port".into())
        }
    }

    struct NullSink;

    impl PreviewSink for NullSink {
        fn send(&self, _: Vec<u8>) -> bool {
            true
        }
    }

    fn capture() -> (Arc<CaptureService>, tempfile::TempDir) {
        let st = FakeState::new(Resolution { width: 64, height: 64 });
        let factory: CameraFactory = Arc::new(move || Box::new(FakeCamera::new(st.clone())));
        let dir = tempfile::tempdir().unwrap();
        (Arc::new(CaptureService::new(factory, Db::open_in_memory().unwrap(), dir.path().to_path_buf())), dir)
    }

    fn config(sources: Vec<TriggerKind>) -> TriggerConfig {
        TriggerConfig {
            sources,
            keyboard: KeyboardConfig { keys: vec!["Enter".into()], debounce_ms: 0 },
            serial: SerialConfig { port: "COM9".into(), baud: 9600, token: "TRIGGER".into(), debounce_ms: 0, reconnect_min_ms: 5, reconnect_max_ms: 10 },
            presence: PresenceConfig { roi: Roi::FULL, ..Default::default() },
        }
    }

    fn service() -> (TriggerService, Arc<CaptureService>, tempfile::TempDir) {
        let (cap, dir) = capture();
        (TriggerService::new(cap.clone(), Arc::new(NoPort)), cap, dir)
    }

    #[test]
    fn key_presses_trigger_only_while_running() {
        let (svc, ..) = service();
        let sink = Arc::new(CollectSink::default());
        assert!(!svc.press_key("Enter"), "not started");
        svc.start(&config(vec![TriggerKind::Keyboard]), sink.clone()).unwrap();
        assert!(!svc.press_key("x"));
        assert!(svc.press_key("Enter"));
        svc.stop();
        assert!(!svc.press_key("Enter"));
        assert_eq!(sink.triggers().len(), 1);
        assert!(!svc.is_running());
    }

    #[test]
    fn restarting_replaces_the_previous_sources_and_sink() {
        let (svc, ..) = service();
        let (a, b) = (Arc::new(CollectSink::default()), Arc::new(CollectSink::default()));
        svc.start(&config(vec![TriggerKind::Keyboard]), a.clone()).unwrap();
        svc.start(&config(vec![TriggerKind::Keyboard]), b.clone()).unwrap();
        svc.press_key("Enter");
        assert_eq!((a.triggers().len(), b.triggers().len()), (0, 1));
    }

    #[test]
    fn an_invalid_source_leaves_nothing_running() {
        let (svc, ..) = service();
        let mut cfg = config(vec![TriggerKind::Keyboard, TriggerKind::Serial]);
        cfg.serial.port = String::new();
        assert!(matches!(svc.start(&cfg, Arc::new(CollectSink::default())), Err(TriggerError::InvalidConfig(_))));
        assert!(!svc.is_running());
        assert!(!svc.press_key("Enter"), "the keyboard source started before the failure was rolled back");
        assert!(svc.start(&config(vec![]), Arc::new(CollectSink::default())).is_err());
    }

    #[test]
    fn a_missing_serial_port_is_reported_as_a_link_problem_not_a_crash() {
        let (svc, ..) = service();
        let sink = Arc::new(CollectSink::default());
        svc.start(&config(vec![TriggerKind::Serial]), sink.clone()).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while sink.all().is_empty() && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        svc.stop();
        assert!(matches!(sink.all().first(), Some(TriggerMessage::Link { source: TriggerKind::Serial, connected: false, .. })));
    }

    #[test]
    fn presence_rides_the_preview_and_streams_scores_only_in_diagnostics() {
        let (svc, cap, _dir) = service();
        let sink = Arc::new(CollectSink::default());
        svc.start(&config(vec![TriggerKind::Presence]), sink.clone()).unwrap();
        cap.start_preview(
            PreviewOptions { device_id: "fake-0".into(), resolution: Resolution { width: 320, height: 180 }, fps: 60, mirror: false },
            Arc::new(NullSink),
        )
        .unwrap();
        std::thread::sleep(Duration::from_millis(500));
        assert!(sink.all().is_empty(), "no scores unless diagnostics are on, and a static scene never triggers");
        svc.set_diagnostics(true);
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while !sink.all().iter().any(|m| matches!(m, TriggerMessage::Score { .. })) && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        svc.stop();
        cap.stop_preview();
        assert!(sink.all().iter().any(|m| matches!(m, TriggerMessage::Score { present: false, .. })));
        assert!(sink.triggers().is_empty());
    }
}
