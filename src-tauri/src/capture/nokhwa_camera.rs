//! Windows Media Foundation camera backend (Logitech C920 and friends) via `nokhwa`.
//!
//! Not exercised by automated tests (needs hardware); it is only reachable
//! through the [`CameraSource`] trait.

use nokhwa::pixel_format::RgbFormat;
use nokhwa::utils::{
    ApiBackend, CameraFormat, CameraIndex, FrameFormat, RequestedFormat, RequestedFormatType,
    Resolution as NkResolution,
};
use nokhwa::{query, Camera};

use super::{CameraSource, CaptureError, CaptureResult, DeviceInfo, Frame, Resolution};

const BACKEND: ApiBackend = ApiBackend::MediaFoundation;
/// Frames discarded after switching resolution so auto exposure / white balance settle.
const STILL_WARMUP_FRAMES: usize = 4;

fn cam_err(e: impl std::fmt::Display) -> CaptureError {
    CaptureError::Camera(e.to_string())
}

#[derive(Default)]
pub struct NokhwaCamera {
    camera: Option<Camera>,
    index: Option<u32>,
    preview: Option<CameraFormat>,
}

impl NokhwaCamera {
    pub fn new() -> Self {
        Self::default()
    }

    fn open_at(index: u32, format: CameraFormat) -> CaptureResult<Camera> {
        let req = RequestedFormat::new::<RgbFormat>(RequestedFormatType::Exact(format));
        let mut cam = Camera::with_backend(CameraIndex::Index(index), req, BACKEND).map_err(cam_err)?;
        cam.open_stream().map_err(cam_err)?;
        Ok(cam)
    }

    fn grab(cam: &mut Camera) -> CaptureResult<Frame> {
        let buf = cam.frame().map_err(cam_err)?;
        let img = buf.decode_image::<RgbFormat>().map_err(cam_err)?;
        let (width, height) = (img.width(), img.height());
        Ok(Frame { width, height, rgb: img.into_raw() })
    }
}

impl CameraSource for NokhwaCamera {
    fn list_devices(&self) -> CaptureResult<Vec<DeviceInfo>> {
        let infos = query(BACKEND).map_err(cam_err)?;
        Ok(infos
            .into_iter()
            .map(|i| DeviceInfo { id: i.index().to_string(), name: i.human_name() })
            .collect())
    }

    fn open(&mut self, device_id: &str, resolution: Resolution, fps: u32) -> CaptureResult<()> {
        self.close();
        let index: u32 = device_id
            .parse()
            .map_err(|_| CaptureError::InvalidArgument(format!("bad device id {device_id}")))?;
        let fmt = CameraFormat::new(
            NkResolution::new(resolution.width, resolution.height),
            FrameFormat::MJPEG,
            fps,
        );
        // Closest lets MSMF pick the nearest supported mode if the exact one is missing.
        let req = RequestedFormat::new::<RgbFormat>(RequestedFormatType::Closest(fmt));
        let mut cam = Camera::with_backend(CameraIndex::Index(index), req, BACKEND).map_err(cam_err)?;
        cam.open_stream().map_err(cam_err)?;
        self.preview = Some(cam.camera_format());
        self.index = Some(index);
        self.camera = Some(cam);
        Ok(())
    }

    fn next_frame(&mut self) -> CaptureResult<Frame> {
        let cam = self.camera.as_mut().ok_or_else(|| cam_err("camera not open"))?;
        Self::grab(cam)
    }

    fn capture_still(&mut self) -> CaptureResult<Frame> {
        let (index, preview) = match (self.index, self.preview) {
            (Some(i), Some(p)) => (i, p),
            _ => return Err(cam_err("camera not open")),
        };
        let cam = self.camera.as_mut().ok_or_else(|| cam_err("camera not open"))?;
        let best = cam
            .compatible_camera_formats()
            .map_err(cam_err)?
            .into_iter()
            .filter(|f| f.format() == FrameFormat::MJPEG)
            .max_by_key(|f| (u64::from(f.width()) * u64::from(f.height()), f.frame_rate()));
        let Some(best) = best.filter(|b| b.width() * b.height() > preview.width() * preview.height()) else {
            // Already streaming at the highest resolution.
            return Self::grab(cam);
        };
        // Switch to the highest mode, grab, then restore the preview format.
        self.camera = None;
        let result = (|| {
            let mut hi = Self::open_at(index, best)?;
            for _ in 0..STILL_WARMUP_FRAMES {
                let _ = hi.frame();
            }
            let frame = Self::grab(&mut hi);
            let _ = hi.stop_stream();
            frame
        })();
        self.camera = Some(Self::open_at(index, preview)?);
        result
    }

    fn close(&mut self) {
        if let Some(mut cam) = self.camera.take() {
            let _ = cam.stop_stream();
        }
        self.index = None;
        self.preview = None;
    }
}
