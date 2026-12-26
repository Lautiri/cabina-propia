//! macOS camera backend (built-in, USB and Continuity cameras) via AVFoundation.
//!
//! The session always streams at the best mode up to 1080p, so a still is simply the next fresh frame: no mode
//! switch, no gap in the preview or in the session video. AVFoundation delivers frames on its own serial queue;
//! only the newest one is kept, so a slow consumer never builds up latency or memory.
//!
//! Hardware access is not exercised by the regular tests; see the ignored test below.

use std::sync::mpsc;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use block2::RcBlock;
use dispatch2::DispatchQueue;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{define_class, msg_send, AllocAnyThread, DefinedClass};
use objc2_av_foundation::{
    AVAuthorizationStatus, AVCaptureConnection, AVCaptureDevice, AVCaptureDeviceInput, AVCaptureDeviceTypeBuiltInWideAngleCamera,
    AVCaptureOutput, AVCaptureSession, AVCaptureSessionPreset1920x1080, AVCaptureSessionPresetHigh, AVCaptureVideoDataOutput,
    AVCaptureVideoDataOutputSampleBufferDelegate, AVMediaType, AVMediaTypeVideo,
};
use objc2_core_media::CMSampleBuffer;
use objc2_core_video::{
    kCVPixelBufferPixelFormatTypeKey, kCVPixelFormatType_32BGRA, kCVReturnSuccess, CVPixelBufferGetBaseAddress,
    CVPixelBufferGetBytesPerRow, CVPixelBufferGetHeight, CVPixelBufferGetWidth, CVPixelBufferLockBaseAddress,
    CVPixelBufferLockFlags, CVPixelBufferUnlockBaseAddress,
};
use objc2_foundation::{NSDictionary, NSNumber, NSString};

use super::{CameraSource, CaptureError, CaptureResult, DeviceInfo, Frame, Resolution};

/// The first frame may take a while (a phone used as a camera connects over the air); later ones never do.
const FIRST_FRAME_TIMEOUT: Duration = Duration::from_secs(8);
const FRAME_TIMEOUT: Duration = Duration::from_secs(2);
/// How long the operator has to answer the system permission dialog.
const PERMISSION_TIMEOUT: Duration = Duration::from_secs(120);

fn cam_err(e: impl std::fmt::Display) -> CaptureError {
    CaptureError::Camera(e.to_string())
}

/// Packs BGRA rows (padded to `stride` bytes) into RGB8. `None` when the buffer is smaller than it claims.
fn bgra_to_rgb(src: &[u8], width: usize, height: usize, stride: usize) -> Option<Vec<u8>> {
    let row = width.checked_mul(4)?;
    if width == 0 || height == 0 || stride < row || src.len() < stride.checked_mul(height - 1)?.checked_add(row)? {
        return None;
    }
    let mut rgb = vec![0u8; width * height * 3];
    for (out, line) in rgb.chunks_exact_mut(width * 3).zip(src.chunks(stride)) {
        for (d, s) in out.chunks_exact_mut(3).zip(line[..row].chunks_exact(4)) {
            d[0] = s[2];
            d[1] = s[1];
            d[2] = s[0];
        }
    }
    Some(rgb)
}

/// Hands the newest frame from the capture queue to the camera thread.
#[derive(Default)]
struct Mailbox {
    slot: Mutex<Option<Frame>>,
    arrived: Condvar,
}

impl Mailbox {
    fn lock(&self) -> MutexGuard<'_, Option<Frame>> {
        self.slot.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn put(&self, frame: Frame) {
        *self.lock() = Some(frame);
        self.arrived.notify_one();
    }

    fn clear(&self) {
        self.lock().take();
    }

    fn take(&self, timeout: Duration) -> Option<Frame> {
        let deadline = Instant::now() + timeout;
        let mut slot = self.lock();
        loop {
            if let Some(frame) = slot.take() {
                return Some(frame);
            }
            let left = deadline.checked_duration_since(Instant::now())?;
            slot = self.arrived.wait_timeout(slot, left).unwrap_or_else(|p| p.into_inner()).0;
        }
    }
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements and the class does not implement Drop.
    #[unsafe(super(NSObject))]
    #[name = "CabinaFrameDelegate"]
    #[ivars = Arc<Mailbox>]
    struct FrameDelegate;

    unsafe impl NSObjectProtocol for FrameDelegate {}

    unsafe impl AVCaptureVideoDataOutputSampleBufferDelegate for FrameDelegate {
        #[unsafe(method(captureOutput:didOutputSampleBuffer:fromConnection:))]
        fn did_output(&self, _output: &AVCaptureOutput, sample: &CMSampleBuffer, _connection: &AVCaptureConnection) {
            if let Some(frame) = copy_frame(sample) {
                self.ivars().put(frame);
            }
        }
    }
);

impl FrameDelegate {
    fn new(mailbox: Arc<Mailbox>) -> Retained<Self> {
        let this = Self::alloc().set_ivars(mailbox);
        // SAFETY: plain NSObject initializer.
        unsafe { msg_send![super(this), init] }
    }
}

fn copy_frame(sample: &CMSampleBuffer) -> Option<Frame> {
    // SAFETY: the sample buffer is valid for the duration of the callback.
    let buffer = unsafe { sample.image_buffer() }?;
    // SAFETY: balanced with the unlock below.
    if unsafe { CVPixelBufferLockBaseAddress(&buffer, CVPixelBufferLockFlags::ReadOnly) } != kCVReturnSuccess {
        return None;
    }
    let (width, height, stride) =
        (CVPixelBufferGetWidth(&buffer), CVPixelBufferGetHeight(&buffer), CVPixelBufferGetBytesPerRow(&buffer));
    let base = CVPixelBufferGetBaseAddress(&buffer).cast::<u8>();
    let rgb = if base.is_null() {
        None
    } else {
        // SAFETY: a locked, non-planar buffer spans `stride * height` bytes from its base address.
        bgra_to_rgb(unsafe { std::slice::from_raw_parts(base, stride * height) }, width, height, stride)
    };
    // SAFETY: locked above with the same flags.
    unsafe { CVPixelBufferUnlockBaseAddress(&buffer, CVPixelBufferLockFlags::ReadOnly) };
    Some(Frame { width: width as u32, height: height as u32, rgb: rgb? })
}

fn video_type() -> CaptureResult<&'static AVMediaType> {
    // SAFETY: immutable framework constant.
    unsafe { AVMediaTypeVideo }.ok_or_else(|| cam_err("AVFoundation has no video media type"))
}

/// Asks once; macOS remembers the answer. Runs on the camera thread, never on the UI thread.
fn ensure_permission() -> CaptureResult<()> {
    let media = video_type()?;
    let denied = || cam_err("camera access is off; allow it in System Settings > Privacy & Security > Camera");
    // SAFETY: `media` is a valid media type.
    match unsafe { AVCaptureDevice::authorizationStatusForMediaType(media) } {
        AVAuthorizationStatus::Authorized => Ok(()),
        AVAuthorizationStatus::NotDetermined => {
            let (tx, rx) = mpsc::channel();
            let answer = RcBlock::new(move |granted: Bool| {
                let _ = tx.send(granted.as_bool());
            });
            // SAFETY: the block is copied by the framework and only touches a thread-safe sender.
            unsafe { AVCaptureDevice::requestAccessForMediaType_completionHandler(media, &answer) };
            match rx.recv_timeout(PERMISSION_TIMEOUT) {
                Ok(true) => Ok(()),
                Ok(false) => Err(denied()),
                Err(_) => Err(cam_err("camera permission was not answered")),
            }
        }
        _ => Err(denied()),
    }
}

struct Streaming {
    session: Retained<AVCaptureSession>,
    output: Retained<AVCaptureVideoDataOutput>,
    /// The output only holds a weak reference to its delegate.
    _delegate: Retained<FrameDelegate>,
    mailbox: Arc<Mailbox>,
}

impl Drop for Streaming {
    fn drop(&mut self) {
        // SAFETY: `stopRunning` blocks until the session is stopped; no callback uses the delegate afterwards.
        unsafe {
            self.session.stopRunning();
            self.output.setSampleBufferDelegate_queue(None, None);
        }
    }
}

#[derive(Default)]
pub struct AvFoundationCamera {
    streaming: Option<Streaming>,
}

impl AvFoundationCamera {
    pub fn new() -> Self {
        Self::default()
    }

    fn frame(&self, timeout: Duration) -> CaptureResult<Frame> {
        let s = self.streaming.as_ref().ok_or_else(|| cam_err("camera not open"))?;
        s.mailbox.take(timeout).ok_or_else(|| cam_err("the camera stopped sending frames"))
    }
}

fn start(device: &AVCaptureDevice) -> CaptureResult<Streaming> {
    let mailbox = Arc::new(Mailbox::default());
    let delegate = FrameDelegate::new(mailbox.clone());
    // SAFETY: every object is used from this thread only, and each input/output is checked before it is added.
    unsafe {
        let input = AVCaptureDeviceInput::deviceInputWithDevice_error(device).map_err(|e| cam_err(e.localizedDescription()))?;
        let output = AVCaptureVideoDataOutput::new();
        // The key is a CFString, toll-free bridged to NSString.
        let key = &*(kCVPixelBufferPixelFormatTypeKey as *const _ as *const NSString);
        let format = NSNumber::new_u32(kCVPixelFormatType_32BGRA);
        let value: &AnyObject = &format;
        output.setVideoSettings(Some(&NSDictionary::from_slices(&[key], &[value])));
        output.setAlwaysDiscardsLateVideoFrames(true);
        let queue = DispatchQueue::new("com.lauti.cabina.camera", None);
        output.setSampleBufferDelegate_queue(Some(ProtocolObject::from_ref(&*delegate)), Some(&queue));

        let session = AVCaptureSession::new();
        session.beginConfiguration();
        let fits = session.canAddInput(&input) && session.canAddOutput(&output);
        if fits {
            session.addInput(&input);
            session.addOutput(&output);
            let preset = if session.canSetSessionPreset(AVCaptureSessionPreset1920x1080) {
                AVCaptureSessionPreset1920x1080
            } else {
                AVCaptureSessionPresetHigh
            };
            session.setSessionPreset(preset);
        }
        session.commitConfiguration();
        if !fits {
            return Err(cam_err("the camera cannot be used by this app right now"));
        }
        session.startRunning();
        Ok(Streaming { session, output, _delegate: delegate, mailbox })
    }
}

impl CameraSource for AvFoundationCamera {
    fn list_devices(&self) -> CaptureResult<Vec<DeviceInfo>> {
        // SAFETY: read-only queries. The discovery session that replaces this call names device types that older
        // macOS versions do not export.
        #[allow(deprecated)]
        let devices = unsafe { AVCaptureDevice::devicesWithMediaType(video_type()?) };
        let mut found: Vec<(bool, DeviceInfo)> = devices
            .iter()
            .map(|d| unsafe {
                let built_in = *d.deviceType() == *AVCaptureDeviceTypeBuiltInWideAngleCamera;
                (built_in, DeviceInfo { id: d.uniqueID().to_string(), name: d.localizedName().to_string() })
            })
            .collect();
        // The first camera is the default one: a phone that happens to be near must not take its place.
        found.sort_by_key(|(built_in, _)| !built_in);
        Ok(found.into_iter().map(|(_, d)| d).collect())
    }

    /// The requested mode is a lower bound here: see the module notes.
    fn open(&mut self, device_id: &str, _resolution: Resolution, _fps: u32) -> CaptureResult<()> {
        self.close();
        ensure_permission()?;
        // SAFETY: plain lookup by id.
        let device = unsafe { AVCaptureDevice::deviceWithUniqueID(&NSString::from_str(device_id)) }
            .ok_or_else(|| cam_err(format!("camera {device_id} is not connected")))?;
        self.streaming = Some(start(&device)?);
        // Wait for a real frame, so a camera that is busy or blocked is reported now and not as a black preview.
        match self.frame(FIRST_FRAME_TIMEOUT) {
            Ok(_) => Ok(()),
            Err(_) => {
                self.close();
                Err(cam_err("the camera is not sending any image"))
            }
        }
    }

    fn next_frame(&mut self) -> CaptureResult<Frame> {
        self.frame(FRAME_TIMEOUT)
    }

    fn capture_still(&mut self) -> CaptureResult<Frame> {
        // Drop what was captured before the shutter.
        if let Some(s) = &self.streaming {
            s.mailbox.clear();
        }
        self.frame(FRAME_TIMEOUT)
    }

    fn close(&mut self) {
        self.streaming = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bgra_rows_are_repacked_without_their_padding() {
        // 2x2, stride 12: four padding bytes per row.
        let src = [1, 2, 3, 255, 4, 5, 6, 255, 9, 9, 9, 9, 7, 8, 9, 255, 10, 11, 12, 255, 9, 9, 9, 9];
        assert_eq!(bgra_to_rgb(&src, 2, 2, 12).unwrap(), [3, 2, 1, 6, 5, 4, 9, 8, 7, 12, 11, 10]);
        // The last row may come without padding.
        assert_eq!(bgra_to_rgb(&src[..20], 2, 2, 12).unwrap().len(), 12);
    }

    #[test]
    fn a_buffer_smaller_than_it_claims_is_rejected() {
        assert!(bgra_to_rgb(&[0; 19], 2, 2, 12).is_none());
        assert!(bgra_to_rgb(&[0; 64], 4, 1, 12).is_none(), "stride shorter than a row");
        assert!(bgra_to_rgb(&[], 0, 0, 0).is_none());
    }

    fn frame(tag: u8) -> Frame {
        Frame { width: 1, height: 1, rgb: vec![tag; 3] }
    }

    #[test]
    fn only_the_newest_frame_waits_and_each_is_delivered_once() {
        let m = Mailbox::default();
        m.put(frame(1));
        m.put(frame(2));
        assert_eq!(m.take(Duration::ZERO).unwrap().rgb[0], 2);
        assert!(m.take(Duration::from_millis(5)).is_none());
        m.put(frame(3));
        m.clear();
        assert!(m.take(Duration::ZERO).is_none());
    }

    #[test]
    fn a_waiting_reader_wakes_up_when_a_frame_arrives() {
        let m = Arc::new(Mailbox::default());
        let writer = m.clone();
        let t = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(20));
            writer.put(frame(7));
        });
        assert_eq!(m.take(Duration::from_secs(5)).unwrap().rgb[0], 7);
        t.join().unwrap();
    }

    /// Needs a camera and permission: `cargo test -- --ignored real_camera`.
    #[test]
    #[ignore]
    fn real_camera_streams_and_takes_a_still() {
        let mut cam = AvFoundationCamera::new();
        let devices = cam.list_devices().unwrap();
        eprintln!("{devices:?}");
        cam.open(&devices[0].id, Resolution { width: 1280, height: 720 }, 30).unwrap();
        let start = Instant::now();
        for _ in 0..30 {
            cam.next_frame().unwrap();
        }
        let still = cam.capture_still().unwrap();
        eprintln!("30 frames in {:?}, still {}x{}", start.elapsed(), still.width, still.height);
        assert_eq!(still.rgb.len(), (still.width * still.height * 3) as usize);
        cam.close();
        assert!(cam.next_frame().is_err());
    }
}
