//! Deterministic camera for tests and hardware-less development.
//!
//! Every frame is split vertically: left half red, right half blue. That makes
//! mirroring observable. The green channel carries the frame counter.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use super::{CameraSource, CaptureError, CaptureResult, DeviceInfo, Frame, Resolution};

/// Shared counters so tests can observe what the camera was asked to do.
#[derive(Debug)]
pub struct FakeState {
    pub opens: AtomicUsize,
    pub closes: AtomicUsize,
    pub frames: AtomicUsize,
    pub stills: AtomicUsize,
    pub fail_open: AtomicBool,
    pub still_resolution: Resolution,
}

impl FakeState {
    pub fn new(still_resolution: Resolution) -> Arc<Self> {
        Arc::new(Self {
            opens: AtomicUsize::new(0),
            closes: AtomicUsize::new(0),
            frames: AtomicUsize::new(0),
            stills: AtomicUsize::new(0),
            fail_open: AtomicBool::new(false),
            still_resolution,
        })
    }
}

pub struct FakeCamera {
    state: Arc<FakeState>,
    open: Option<(Resolution, Duration)>,
}

impl FakeCamera {
    pub fn new(state: Arc<FakeState>) -> Self {
        Self { state, open: None }
    }

    pub fn render(width: u32, height: u32, counter: u8) -> Frame {
        let mut rgb = Vec::with_capacity((width * height * 3) as usize);
        let row: Vec<u8> = (0..width)
            .flat_map(|x| if x < width / 2 { [255, counter, 0] } else { [0, counter, 255] })
            .collect();
        for _ in 0..height {
            rgb.extend_from_slice(&row);
        }
        Frame { width, height, rgb }
    }
}

impl CameraSource for FakeCamera {
    fn list_devices(&self) -> CaptureResult<Vec<DeviceInfo>> {
        Ok(vec![
            DeviceInfo { id: "fake-0".into(), name: "Fake Camera 0".into() },
            DeviceInfo { id: "fake-1".into(), name: "Fake Camera 1".into() },
        ])
    }

    fn open(&mut self, device_id: &str, resolution: Resolution, fps: u32) -> CaptureResult<()> {
        if self.state.fail_open.load(Ordering::SeqCst) {
            return Err(CaptureError::Camera("fake open failure".into()));
        }
        if !device_id.starts_with("fake-") {
            return Err(CaptureError::Camera(format!("unknown device {device_id}")));
        }
        self.state.opens.fetch_add(1, Ordering::SeqCst);
        self.open = Some((resolution, Duration::from_millis(1000 / u64::from(fps.max(1)))));
        Ok(())
    }

    fn next_frame(&mut self) -> CaptureResult<Frame> {
        let (res, period) = self.open.ok_or_else(|| CaptureError::Camera("not open".into()))?;
        std::thread::sleep(period);
        let n = self.state.frames.fetch_add(1, Ordering::SeqCst);
        Ok(Self::render(res.width, res.height, (n % 256) as u8))
    }

    fn capture_still(&mut self) -> CaptureResult<Frame> {
        if self.open.is_none() {
            return Err(CaptureError::Camera("not open".into()));
        }
        let n = self.state.stills.fetch_add(1, Ordering::SeqCst);
        let r = self.state.still_resolution;
        Ok(Self::render(r.width, r.height, (n % 256) as u8))
    }

    fn close(&mut self) {
        if self.open.take().is_some() {
            self.state.closes.fetch_add(1, Ordering::SeqCst);
        }
    }
}
