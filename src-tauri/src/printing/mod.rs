//! Printing: backend abstraction (Windows GDI + fake), geometry/status helpers and the persistent queue.

pub mod fake;
pub mod geometry;
pub mod queue;
pub mod status;
pub mod testpage;
#[cfg(windows)]
pub mod windows_gdi;

use serde::{Deserialize, Serialize};

pub use status::PrinterStatus;

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum PrintError {
    /// Worth retrying (spooler hiccup, device busy).
    #[error("{0}")]
    Transient(String),
    /// Retrying cannot help (bad image, missing file, unknown printer).
    #[error("{0}")]
    Permanent(String),
}

impl PrintError {
    pub fn is_permanent(&self) -> bool {
        matches!(self, PrintError::Permanent(_))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PrinterInfo {
    pub name: String,
    pub is_default: bool,
    pub status: PrinterStatus,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum PaperSpec {
    /// Use whatever the printer's saved preferences say (recommended for borderless).
    Driver,
    A6,
    /// 10x15 cm
    P10x15,
    /// 4x6 in
    P4x6,
    CustomMm { width: f32, height: f32 },
}

impl PaperSpec {
    /// Paper size in millimetres, when the spec forces one.
    pub fn size_mm(&self) -> Option<(f32, f32)> {
        match *self {
            PaperSpec::Driver => None,
            PaperSpec::A6 => Some((105.0, 148.0)),
            PaperSpec::P10x15 => Some((100.0, 150.0)),
            PaperSpec::P4x6 => Some((101.6, 152.4)),
            PaperSpec::CustomMm { width, height } => Some((width, height)),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum Orientation {
    /// Follow the image: landscape images print landscape.
    #[default]
    Auto,
    Portrait,
    Landscape,
}

/// Per-printer fine tuning, stored in settings. Percentages of the page.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Calibration {
    pub offset_x_pct: f32,
    pub offset_y_pct: f32,
    /// Extra scale on top of overscan; 0 = none, 1.5 = +1.5%.
    pub scale_pct: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PrintOptions {
    pub copies: u32,
    pub paper: PaperSpec,
    /// Bleed: the image is enlarged by this percentage beyond the page to avoid white edges.
    pub overscan_pct: f32,
    pub calibration: Calibration,
    pub orientation: Orientation,
}

impl Default for PrintOptions {
    fn default() -> Self {
        Self { copies: 1, paper: PaperSpec::Driver, overscan_pct: 2.0, calibration: Calibration::default(), orientation: Orientation::Auto }
    }
}

/// Identifier the backend gave the submitted job (e.g. the spooler job id).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobHandle(pub String);

pub trait PrinterBackend: Send + Sync {
    fn list_printers(&self) -> Result<Vec<PrinterInfo>, PrintError>;
    fn printer_status(&self, name: &str) -> Result<PrinterStatus, PrintError>;
    /// Blocks until the page(s) are handed to the spooler.
    fn print_image(&self, name: &str, jpeg: &[u8], options: &PrintOptions) -> Result<JobHandle, PrintError>;
}
