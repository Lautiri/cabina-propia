//! In-memory printer backend with scriptable status and failures, for tests and non-Windows builds.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use super::{JobHandle, PrintError, PrintOptions, PrinterBackend, PrinterInfo, PrinterStatus};

#[derive(Debug, Clone, PartialEq)]
pub struct RecordedJob {
    pub printer: String,
    pub bytes: usize,
    pub options: PrintOptions,
}

#[derive(Default)]
struct Inner {
    printers: Vec<(String, bool)>,
    statuses: HashMap<String, PrinterStatus>,
    scripted_failures: VecDeque<PrintError>,
    jobs: Vec<RecordedJob>,
}

#[derive(Clone, Default)]
pub struct FakePrinter {
    inner: Arc<Mutex<Inner>>,
}

impl FakePrinter {
    pub fn new() -> Self {
        Self::default()
    }

    /// One default printer, ready. Matches what a single-printer booth looks like.
    pub fn with_default(name: &str) -> Self {
        let f = Self::new();
        f.add_printer(name, true);
        f
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn add_printer(&self, name: &str, is_default: bool) {
        self.lock().printers.push((name.to_string(), is_default));
    }

    pub fn set_status(&self, name: &str, status: PrinterStatus) {
        self.lock().statuses.insert(name.to_string(), status);
    }

    /// The next `print_image` calls fail with these errors, in order, then succeed again.
    pub fn fail_next(&self, errors: impl IntoIterator<Item = PrintError>) {
        self.lock().scripted_failures.extend(errors);
    }

    pub fn jobs(&self) -> Vec<RecordedJob> {
        self.lock().jobs.clone()
    }
}

impl PrinterBackend for FakePrinter {
    fn list_printers(&self) -> Result<Vec<PrinterInfo>, PrintError> {
        let g = self.lock();
        Ok(g.printers
            .iter()
            .map(|(n, d)| PrinterInfo { name: n.clone(), is_default: *d, status: g.statuses.get(n).copied().unwrap_or(PrinterStatus::Ready) })
            .collect())
    }

    fn printer_status(&self, name: &str) -> Result<PrinterStatus, PrintError> {
        let g = self.lock();
        if !g.printers.iter().any(|(n, _)| n == name) {
            return Err(PrintError::Permanent(format!("unknown printer '{name}'")));
        }
        Ok(g.statuses.get(name).copied().unwrap_or(PrinterStatus::Ready))
    }

    fn print_image(&self, name: &str, jpeg: &[u8], options: &PrintOptions) -> Result<JobHandle, PrintError> {
        let mut g = self.lock();
        if !g.printers.iter().any(|(n, _)| n == name) {
            return Err(PrintError::Permanent(format!("unknown printer '{name}'")));
        }
        if let Some(e) = g.scripted_failures.pop_front() {
            return Err(e);
        }
        g.jobs.push(RecordedJob { printer: name.to_string(), bytes: jpeg.len(), options: options.clone() });
        Ok(JobHandle(format!("fake-{}", g.jobs.len())))
    }
}
