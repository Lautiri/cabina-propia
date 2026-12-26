//! Native camera capture. Hardware access is isolated behind [`CameraSource`]
//! so the orchestrator ([`service::CaptureService`]) is testable with [`fake::FakeCamera`].

#[cfg(target_os = "macos")]
pub mod avfoundation_camera;
pub mod clip;
pub mod fake;
pub mod imaging;
#[cfg(windows)]
pub mod nokhwa_camera;
pub mod service;
pub mod thumbnail;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DeviceInfo {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Resolution {
    pub width: u32,
    pub height: u32,
}

/// Packed RGB8 frame (`width * height * 3` bytes).
#[derive(Debug, Clone)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub rgb: Vec<u8>,
}

#[derive(Debug, thiserror::Error)]
pub enum CaptureError {
    #[error("no camera devices found")]
    NoDevices,
    #[error("camera error: {0}")]
    Camera(String),
    #[error("invalid argument: {0}")]
    InvalidArgument(String),
    #[error("image error: {0}")]
    Image(String),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Db(#[from] crate::db::DbError),
    #[error("preview worker is not running")]
    PreviewStopped,
}

pub type CaptureResult<T> = Result<T, CaptureError>;

/// A camera backend. Instances are created and used on a single thread
/// (not required to be `Send`), which matches Media Foundation's COM threading.
pub trait CameraSource {
    fn list_devices(&self) -> CaptureResult<Vec<DeviceInfo>>;
    /// Opens the device and starts streaming at (or closest to) the requested format.
    fn open(&mut self, device_id: &str, resolution: Resolution, fps: u32) -> CaptureResult<()>;
    /// Blocks until the next frame is available.
    fn next_frame(&mut self) -> CaptureResult<Frame>;
    /// Captures one frame at the highest resolution the device supports,
    /// restoring the streaming format afterwards.
    fn capture_still(&mut self) -> CaptureResult<Frame>;
    fn close(&mut self);
}
