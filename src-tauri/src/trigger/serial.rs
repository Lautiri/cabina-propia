//! Serial sensor / button trigger. The device (Arduino, PIR sensor board...) writes text lines; any
//! line equal (trimmed, case-insensitive) to the configured token is a trigger. The worker reconnects
//! on its own when the cable is unplugged and plugged back.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use super::debounce::Debouncer;
use super::{TriggerError, TriggerKind, TriggerMessage, TriggerSink, TriggerSource};

/// Longer lines are noise (wrong baud rate, binary garbage) and are discarded.
pub const MAX_LINE_BYTES: usize = 256;

/// Splits a byte stream into text lines (`\n`, `\r\n` or `\r` terminated); partial lines wait for more bytes.
#[derive(Debug, Default)]
pub struct LineBuffer {
    buf: Vec<u8>,
    skipping: bool,
}

impl LineBuffer {
    pub fn push(&mut self, bytes: &[u8]) -> Vec<String> {
        let mut lines = Vec::new();
        for &b in bytes {
            if b == b'\n' || b == b'\r' {
                if !self.skipping && !self.buf.is_empty() {
                    lines.push(String::from_utf8_lossy(&self.buf).into_owned());
                }
                self.buf.clear();
                self.skipping = false;
            } else if !self.skipping {
                if self.buf.len() >= MAX_LINE_BYTES {
                    self.buf.clear();
                    self.skipping = true;
                } else {
                    self.buf.push(b);
                }
            }
        }
        lines
    }

    pub fn clear(&mut self) {
        self.buf.clear();
        self.skipping = false;
    }
}

pub fn line_matches(line: &str, token: &str) -> bool {
    let token = token.trim();
    !token.is_empty() && line.trim().eq_ignore_ascii_case(token)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkError {
    /// No data within the read timeout; the link is fine.
    Timeout,
    /// The device is gone (unplugged, port closed).
    Disconnected(String),
}

pub trait SerialLink: Send {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize, LinkError>;
}

pub trait SerialOpener: Send + Sync + 'static {
    fn open(&self, port: &str, baud: u32) -> Result<Box<dyn SerialLink>, String>;
}

#[derive(Debug, Clone, PartialEq)]
pub struct SerialConfig {
    pub port: String,
    pub baud: u32,
    pub token: String,
    pub debounce_ms: u64,
    pub reconnect_min_ms: u64,
    pub reconnect_max_ms: u64,
}

impl SerialConfig {
    pub fn validate(&self) -> Result<(), TriggerError> {
        if self.port.trim().is_empty() {
            return Err(TriggerError::InvalidConfig("serial port is required".into()));
        }
        if self.token.trim().is_empty() {
            return Err(TriggerError::InvalidConfig("serial token is required".into()));
        }
        Ok(())
    }
}

/// The reconnecting read loop. Time and sleeping are injected so tests run instantly.
pub fn run_serial(
    config: &SerialConfig,
    opener: &dyn SerialOpener,
    sink: &dyn TriggerSink,
    stop: &AtomicBool,
    clock: &dyn Fn() -> u64,
    sleep: &dyn Fn(Duration),
) {
    let mut debounce = Debouncer::new(config.debounce_ms);
    let mut lines = LineBuffer::default();
    let mut backoff = config.reconnect_min_ms.max(1);
    let mut reported: Option<bool> = None;
    let mut report = |connected: bool, detail: Option<String>| {
        if reported != Some(connected) {
            reported = Some(connected);
            sink.emit(TriggerMessage::Link { source: TriggerKind::Serial, connected, detail });
        }
    };
    let mut chunk = [0u8; 128];
    while !stop.load(Ordering::SeqCst) {
        match opener.open(&config.port, config.baud) {
            Ok(mut link) => {
                backoff = config.reconnect_min_ms.max(1);
                lines.clear();
                report(true, None);
                while !stop.load(Ordering::SeqCst) {
                    match link.read(&mut chunk) {
                        Ok(n) => {
                            for line in lines.push(&chunk[..n]) {
                                if line_matches(&line, &config.token) && debounce.accept(clock()) {
                                    sink.emit(TriggerMessage::Trigger { source: TriggerKind::Serial, at: clock(), detail: Some(line) });
                                }
                            }
                        }
                        Err(LinkError::Timeout) => {}
                        Err(LinkError::Disconnected(why)) => {
                            report(false, Some(why));
                            break;
                        }
                    }
                }
            }
            Err(why) => report(false, Some(why)),
        }
        if stop.load(Ordering::SeqCst) {
            break;
        }
        sleep(Duration::from_millis(backoff));
        backoff = (backoff * 2).min(config.reconnect_max_ms.max(config.reconnect_min_ms).max(1));
    }
}

pub struct SerialTrigger {
    config: SerialConfig,
    opener: Arc<dyn SerialOpener>,
    clock: Arc<dyn Fn() -> u64 + Send + Sync>,
    stop: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

impl SerialTrigger {
    pub fn new(config: SerialConfig, opener: Arc<dyn SerialOpener>, clock: Arc<dyn Fn() -> u64 + Send + Sync>) -> Self {
        Self { config, opener, clock, stop: Arc::new(AtomicBool::new(false)), join: None }
    }
}

impl TriggerSource for SerialTrigger {
    fn kind(&self) -> TriggerKind {
        TriggerKind::Serial
    }

    fn start(&mut self, sink: Arc<dyn TriggerSink>) -> Result<(), TriggerError> {
        self.config.validate()?;
        self.stop();
        self.stop = Arc::new(AtomicBool::new(false));
        let (config, opener, clock, stop) = (self.config.clone(), self.opener.clone(), self.clock.clone(), self.stop.clone());
        let join = std::thread::Builder::new()
            .name("trigger-serial".into())
            .spawn(move || {
                // Sleep in short slices so `stop` is honoured quickly.
                let sleep = |d: Duration| {
                    let mut left = d;
                    while !left.is_zero() && !stop.load(Ordering::SeqCst) {
                        let step = left.min(Duration::from_millis(50));
                        std::thread::sleep(step);
                        left -= step;
                    }
                };
                run_serial(&config, opener.as_ref(), sink.as_ref(), &stop, clock.as_ref(), &sleep);
            })
            .map_err(|e| TriggerError::Serial(e.to_string()))?;
        self.join = Some(join);
        Ok(())
    }

    fn stop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

impl Drop for SerialTrigger {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Real serial ports through the `serialport` crate.
pub struct SystemSerialOpener;

struct SystemLink(Box<dyn serialport::SerialPort>);

impl SerialLink for SystemLink {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize, LinkError> {
        use std::io::{ErrorKind, Read};
        match self.0.read(buf) {
            Ok(0) => Err(LinkError::Disconnected("port closed".into())),
            Ok(n) => Ok(n),
            Err(e) if matches!(e.kind(), ErrorKind::TimedOut | ErrorKind::WouldBlock | ErrorKind::Interrupted) => Err(LinkError::Timeout),
            Err(e) => Err(LinkError::Disconnected(e.to_string())),
        }
    }
}

impl SerialOpener for SystemSerialOpener {
    fn open(&self, port: &str, baud: u32) -> Result<Box<dyn SerialLink>, String> {
        let p = serialport::new(port, baud).timeout(Duration::from_millis(100)).open().map_err(|e| e.to_string())?;
        Ok(Box::new(SystemLink(p)))
    }
}

/// Names of the serial ports the OS currently exposes (COM3, COM4...).
pub fn list_ports() -> Vec<String> {
    serialport::available_ports().map(|ports| ports.into_iter().map(|p| p.port_name).collect()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::trigger::fake::CollectSink;
    use std::collections::VecDeque;
    use std::sync::Mutex;

    #[test]
    fn splits_lines_across_chunks_and_line_endings() {
        let mut b = LineBuffer::default();
        assert!(b.push(b"TRIG").is_empty());
        assert_eq!(b.push(b"GER\r\nOK\n"), vec!["TRIGGER", "OK"]);
        assert_eq!(b.push(b"A\rB\r\n\r\n"), vec!["A", "B"]);
    }

    #[test]
    fn discards_overlong_garbage_until_the_next_newline() {
        let mut b = LineBuffer::default();
        let junk = vec![b'x'; MAX_LINE_BYTES + 10];
        assert!(b.push(&junk).is_empty());
        assert_eq!(b.push(b"more junk\nTRIGGER\n"), vec!["TRIGGER"]);
    }

    #[test]
    fn invalid_utf8_does_not_panic() {
        let mut b = LineBuffer::default();
        let lines = b.push(&[0xff, 0xfe, b'\n']);
        assert_eq!(lines.len(), 1);
    }

    #[test]
    fn token_matching_trims_and_ignores_case() {
        assert!(line_matches("  trigger \t", "TRIGGER"));
        assert!(!line_matches("TRIGGERED", "TRIGGER"));
        assert!(!line_matches("anything", "  "));
    }

    enum Step {
        Data(&'static [u8]),
        Timeout,
        Unplug,
    }

    struct ScriptLink(VecDeque<Step>);

    impl SerialLink for ScriptLink {
        fn read(&mut self, buf: &mut [u8]) -> Result<usize, LinkError> {
            match self.0.pop_front() {
                Some(Step::Data(d)) => {
                    buf[..d.len()].copy_from_slice(d);
                    Ok(d.len())
                }
                Some(Step::Timeout) => Err(LinkError::Timeout),
                Some(Step::Unplug) | None => Err(LinkError::Disconnected("unplugged".into())),
            }
        }
    }

    /// Each `open` consumes one scripted attempt; when the script runs out the worker is told to stop.
    struct ScriptOpener {
        attempts: Mutex<VecDeque<Result<Vec<Step>, String>>>,
        opens: Mutex<u32>,
        stop: Arc<AtomicBool>,
    }

    impl SerialOpener for ScriptOpener {
        fn open(&self, _port: &str, _baud: u32) -> Result<Box<dyn SerialLink>, String> {
            *self.opens.lock().unwrap() += 1;
            match self.attempts.lock().unwrap().pop_front() {
                Some(Ok(steps)) => Ok(Box::new(ScriptLink(steps.into()))),
                Some(Err(e)) => Err(e),
                None => {
                    self.stop.store(true, Ordering::SeqCst);
                    Err("script exhausted".into())
                }
            }
        }
    }

    fn config() -> SerialConfig {
        SerialConfig { port: "COM3".into(), baud: 9600, token: "TRIGGER".into(), debounce_ms: 300, reconnect_min_ms: 100, reconnect_max_ms: 800 }
    }

    fn run(attempts: Vec<Result<Vec<Step>, String>>, clock_step: u64) -> (Arc<CollectSink>, Vec<u64>, u32) {
        let stop = Arc::new(AtomicBool::new(false));
        let opener = ScriptOpener { attempts: Mutex::new(attempts.into()), opens: Mutex::new(0), stop: stop.clone() };
        let sink = Arc::new(CollectSink::default());
        let now = std::sync::atomic::AtomicU64::new(0);
        let clock = move || now.fetch_add(clock_step, Ordering::SeqCst);
        let sleeps = Mutex::new(Vec::new());
        let sleep = |d: Duration| sleeps.lock().unwrap().push(d.as_millis() as u64);
        run_serial(&config(), &opener, sink.as_ref(), &stop, &clock, &sleep);
        let opens = *opener.opens.lock().unwrap();
        (sink, sleeps.into_inner().unwrap(), opens)
    }

    #[test]
    fn token_line_triggers_and_other_lines_do_not() {
        let (sink, _, _) = run(vec![Ok(vec![Step::Data(b"hello\nTRIGGER\n"), Step::Data(b"TRIG"), Step::Timeout, Step::Data(b"GER\n"), Step::Unplug])], 1_000);
        let triggers = sink.triggers();
        assert_eq!(triggers.len(), 2, "split-across-chunks line also counts");
        assert!(triggers.iter().all(|(k, _)| *k == TriggerKind::Serial));
    }

    #[test]
    fn line_noise_from_a_chattering_sensor_is_debounced() {
        let (sink, _, _) = run(vec![Ok(vec![Step::Data(b"TRIGGER\nTRIGGER\nTRIGGER\n"), Step::Unplug])], 10);
        assert_eq!(sink.triggers().len(), 1);
    }

    #[test]
    fn reconnects_after_unplug_with_growing_backoff_and_reports_the_link() {
        let (sink, sleeps, opens) = run(
            vec![
                Ok(vec![Step::Data(b"TRIGGER\n"), Step::Unplug]),
                Err("not found".into()),
                Err("not found".into()),
                Ok(vec![Step::Data(b"TRIGGER\n"), Step::Unplug]),
            ],
            1_000,
        );
        assert_eq!(sink.triggers().len(), 2, "the device works again after replugging");
        let links: Vec<bool> = sink
            .all()
            .iter()
            .filter_map(|m| match m {
                TriggerMessage::Link { connected, .. } => Some(*connected),
                _ => None,
            })
            .collect();
        assert_eq!(links, vec![true, false, true, false], "only transitions are reported, not every failed retry");
        assert_eq!(sleeps, vec![100, 200, 400, 100], "backoff doubles while failing and resets after a good connection");
        assert_eq!(opens, 5);
    }

    #[test]
    fn backoff_is_capped() {
        let (_, sleeps, _) = run((0..8).map(|_| Err("x".into())).collect(), 1);
        assert_eq!(sleeps.iter().max(), Some(&800));
    }

    #[test]
    fn config_validation_names_the_problem() {
        assert!(config().validate().is_ok());
        assert!(SerialConfig { port: " ".into(), ..config() }.validate().is_err());
        assert!(SerialConfig { token: "".into(), ..config() }.validate().is_err());
    }

    #[test]
    fn start_and_stop_with_a_fake_opener_is_clean() {
        let stop = Arc::new(AtomicBool::new(false));
        let opener = Arc::new(ScriptOpener {
            attempts: Mutex::new(vec![Ok(vec![Step::Data(b"TRIGGER\n"), Step::Timeout, Step::Timeout])].into()),
            opens: Mutex::new(0),
            stop,
        });
        let mut t = SerialTrigger::new(config(), opener, Arc::new(|| 0));
        let sink = Arc::new(CollectSink::default());
        t.start(sink.clone()).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while sink.triggers().is_empty() && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        t.stop();
        assert_eq!(sink.triggers().len(), 1);
    }
}
