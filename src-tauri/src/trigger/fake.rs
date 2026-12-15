//! Test doubles: a sink that records messages and a source driven by hand.

use std::sync::{Arc, Mutex};

use super::{TriggerError, TriggerKind, TriggerMessage, TriggerSink, TriggerSource};

#[derive(Default)]
pub struct CollectSink {
    pub messages: Mutex<Vec<TriggerMessage>>,
}

impl CollectSink {
    pub fn triggers(&self) -> Vec<(TriggerKind, u64)> {
        self.messages
            .lock()
            .unwrap()
            .iter()
            .filter_map(|m| match m {
                TriggerMessage::Trigger { source, at, .. } => Some((*source, *at)),
                _ => None,
            })
            .collect()
    }

    pub fn all(&self) -> Vec<TriggerMessage> {
        self.messages.lock().unwrap().clone()
    }
}

impl TriggerSink for CollectSink {
    fn emit(&self, message: TriggerMessage) -> bool {
        self.messages.lock().unwrap().push(message);
        true
    }
}

/// A source whose triggers the test fires by hand.
pub struct FakeSource {
    kind: TriggerKind,
    sink: Arc<Mutex<Option<Arc<dyn TriggerSink>>>>,
    pub fail_start: bool,
}

impl FakeSource {
    pub fn new(kind: TriggerKind) -> Self {
        Self { kind, sink: Arc::new(Mutex::new(None)), fail_start: false }
    }

    /// Handle that can fire after the source was boxed away.
    pub fn handle(&self) -> Arc<Mutex<Option<Arc<dyn TriggerSink>>>> {
        self.sink.clone()
    }

    pub fn fire(&self, at: u64) -> bool {
        match self.sink.lock().unwrap().as_ref() {
            Some(s) => s.emit(TriggerMessage::Trigger { source: self.kind, at, detail: None }),
            None => false,
        }
    }
}

impl TriggerSource for FakeSource {
    fn kind(&self) -> TriggerKind {
        self.kind
    }

    fn start(&mut self, sink: Arc<dyn TriggerSink>) -> Result<(), TriggerError> {
        if self.fail_start {
            return Err(TriggerError::Serial("boom".into()));
        }
        *self.sink.lock().unwrap() = Some(sink);
        Ok(())
    }

    fn stop(&mut self) {
        *self.sink.lock().unwrap() = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fake_source_fires_only_while_started() {
        let mut src = FakeSource::new(TriggerKind::Serial);
        let sink = Arc::new(CollectSink::default());
        assert!(!src.fire(1), "not started: nothing is delivered");
        src.start(sink.clone()).unwrap();
        assert!(src.fire(2));
        src.stop();
        assert!(!src.fire(3));
        assert_eq!(sink.triggers(), vec![(TriggerKind::Serial, 2)]);
    }
}
