use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::*;
use crate::capture::fake::{FakeCamera, FakeState};

#[derive(Default)]
struct CollectSink {
    frames: Mutex<Vec<Vec<u8>>>,
    closed: AtomicBool,
}

impl CollectSink {
    fn count(&self) -> usize {
        self.frames.lock().unwrap().len()
    }
}

impl PreviewSink for CollectSink {
    fn send(&self, jpeg: Vec<u8>) -> bool {
        if self.closed.load(Ordering::SeqCst) {
            return false;
        }
        self.frames.lock().unwrap().push(jpeg);
        true
    }
}

/// Sink that acks every frame immediately, like a healthy UI.
struct AckSink {
    inner: CollectSink,
    service: Mutex<Option<Arc<CaptureService>>>,
}

impl PreviewSink for AckSink {
    fn send(&self, jpeg: Vec<u8>) -> bool {
        let ok = self.inner.send(jpeg);
        if let Some(s) = self.service.lock().unwrap().as_ref() {
            s.ack_frame();
        }
        ok
    }
}

fn setup(still: (u32, u32)) -> (Arc<CaptureService>, Arc<FakeState>, tempfile::TempDir, Db) {
    let state = FakeState::new(Resolution { width: still.0, height: still.1 });
    let st = state.clone();
    let factory: CameraFactory = Arc::new(move || Box::new(FakeCamera::new(st.clone())));
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open_in_memory().unwrap();
    let svc = Arc::new(CaptureService::new(factory, db.clone(), dir.path().to_path_buf()));
    (svc, state, dir, db)
}

fn opts(mirror: bool) -> PreviewOptions {
    PreviewOptions {
        device_id: "fake-0".into(),
        resolution: Resolution { width: 1280, height: 720 },
        fps: 60,
        mirror,
    }
}

fn wait_for(cond: impl Fn() -> bool, ms: u64) -> bool {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        if cond() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    cond()
}

fn decode(jpeg: &[u8]) -> image::RgbImage {
    image::load_from_memory_with_format(jpeg, image::ImageFormat::Jpeg).unwrap().to_rgb8()
}

#[test]
fn lists_cameras() {
    let (svc, ..) = setup((64, 64));
    let cams = svc.list_cameras().unwrap();
    assert_eq!(cams.len(), 2);
    assert_eq!(cams[0].id, "fake-0");
}

#[test]
fn preview_pushes_downscaled_jpeg_frames() {
    let (svc, _st, _d, _db) = setup((64, 64));
    let sink = Arc::new(AckSink { inner: CollectSink::default(), service: Mutex::new(Some(svc.clone())) });
    svc.start_preview(opts(false), sink.clone()).unwrap();
    assert!(svc.is_previewing());
    assert!(wait_for(|| sink.inner.count() >= 5, 3000));
    svc.stop_preview();
    let frame = sink.inner.frames.lock().unwrap()[0].clone();
    assert_eq!(decode(&frame).dimensions(), (960, 540));
}

#[test]
fn preview_drops_frames_when_ui_does_not_ack() {
    let (svc, st, _d, _db) = setup((64, 64));
    let sink = Arc::new(CollectSink::default());
    svc.start_preview(opts(false), sink.clone()).unwrap();
    // Camera keeps producing, but the sink only receives the in-flight budget.
    assert!(wait_for(|| st.frames.load(Ordering::SeqCst) > 6, 5000));
    assert_eq!(sink.count(), 2);
    svc.ack_frame();
    svc.ack_frame();
    assert!(wait_for(|| sink.count() >= 3, 2000));
    svc.stop_preview();
}

#[test]
fn mirror_applies_to_preview_only() {
    let (svc, ..) = setup((64, 64));
    let sink = Arc::new(CollectSink::default());
    svc.start_preview(opts(true), sink.clone()).unwrap();
    assert!(wait_for(|| sink.count() >= 1, 3000));
    svc.stop_preview();
    let img = decode(&sink.frames.lock().unwrap()[0]);
    let left = img.get_pixel(10, 100);
    assert!(left[2] > 200 && left[0] < 60, "mirrored preview left should be blue: {left:?}");
}

#[test]
fn stop_preview_closes_camera_and_stops_frames() {
    let (svc, st, ..) = setup((64, 64));
    let sink = Arc::new(CollectSink::default());
    svc.start_preview(opts(false), sink).unwrap();
    svc.stop_preview();
    assert!(!svc.is_previewing());
    assert_eq!(st.closes.load(Ordering::SeqCst), 1);
    let frames = st.frames.load(Ordering::SeqCst);
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(st.frames.load(Ordering::SeqCst), frames);
}

#[test]
fn starting_preview_twice_replaces_the_first() {
    let (svc, st, ..) = setup((64, 64));
    svc.start_preview(opts(false), Arc::new(CollectSink::default())).unwrap();
    svc.start_preview(opts(false), Arc::new(CollectSink::default())).unwrap();
    assert_eq!(st.opens.load(Ordering::SeqCst), 2);
    assert_eq!(st.closes.load(Ordering::SeqCst), 1);
    svc.stop_preview();
    assert_eq!(st.closes.load(Ordering::SeqCst), 2);
}

/// A real camera takes about a second to open; the fake one is instant and hides ordering bugs.
struct SlowCamera(FakeCamera);

impl CameraSource for SlowCamera {
    fn list_devices(&self) -> CaptureResult<Vec<DeviceInfo>> {
        self.0.list_devices()
    }
    fn open(&mut self, id: &str, resolution: Resolution, fps: u32) -> CaptureResult<()> {
        std::thread::sleep(Duration::from_millis(80));
        self.0.open(id, resolution, fps)
    }
    fn next_frame(&mut self) -> CaptureResult<Frame> {
        self.0.next_frame()
    }
    fn capture_still(&mut self) -> CaptureResult<Frame> {
        self.0.capture_still()
    }
    fn close(&mut self) {
        self.0.close();
    }
}

#[test]
fn a_screen_that_reopens_the_preview_while_it_is_opening_keeps_it() {
    let state = FakeState::new(Resolution { width: 64, height: 64 });
    let st = state.clone();
    let factory: CameraFactory = Arc::new(move || Box::new(SlowCamera(FakeCamera::new(st.clone()))));
    let dir = tempfile::tempdir().unwrap();
    let svc = Arc::new(CaptureService::new(factory, Db::open_in_memory().unwrap(), dir.path().to_path_buf()));

    let start = |sink: Arc<CollectSink>| {
        let svc = svc.clone();
        std::thread::spawn(move || svc.start_preview(opts(false), sink).unwrap())
    };
    let first = start(Arc::new(CollectSink::default()));
    std::thread::sleep(Duration::from_millis(20));
    let sink = Arc::new(CollectSink::default());
    let second = start(sink.clone());
    // The first screen is gone, so it stops its own preview as soon as it learns that it opened.
    let old = first.join().unwrap();
    svc.stop_preview_if(old);
    let current = second.join().unwrap();
    svc.stop_preview_if(old);

    assert_ne!(old, current);
    assert!(svc.is_previewing());
    assert!(wait_for(|| sink.count() >= 2, 2000), "the current screen gets frames");
    assert_eq!(state.opens.load(Ordering::SeqCst) - state.closes.load(Ordering::SeqCst), 1, "one camera stays open");
    svc.stop_preview_if(current);
    assert!(!svc.is_previewing());
    assert_eq!(state.opens.load(Ordering::SeqCst), state.closes.load(Ordering::SeqCst));
}

#[test]
fn start_preview_reports_open_failure() {
    let (svc, st, ..) = setup((64, 64));
    st.fail_open.store(true, Ordering::SeqCst);
    let err = svc.start_preview(opts(false), Arc::new(CollectSink::default()));
    assert!(err.is_err());
    assert!(!svc.is_previewing());
}

#[test]
fn preview_stops_by_itself_when_sink_is_closed() {
    let (svc, st, ..) = setup((64, 64));
    let sink = Arc::new(CollectSink::default());
    svc.start_preview(opts(false), sink.clone()).unwrap();
    sink.closed.store(true, Ordering::SeqCst);
    assert!(wait_for(|| !svc.is_previewing(), 2000));
    assert!(wait_for(|| st.closes.load(Ordering::SeqCst) == 1, 2000));
}

#[test]
fn still_during_preview_is_full_res_saved_and_registered() {
    let (svc, st, dir, db) = setup((1920, 1080));
    let sink = Arc::new(AckSink { inner: CollectSink::default(), service: Mutex::new(Some(svc.clone())) });
    svc.start_preview(opts(false), sink.clone()).unwrap();
    assert!(wait_for(|| sink.inner.count() >= 1, 3000));
    let rec = svc.capture_still(None, None).unwrap();
    assert_eq!((rec.width, rec.height), (1920, 1080));
    assert_eq!(rec.kind, "still");
    let path = std::path::PathBuf::from(&rec.path);
    assert!(path.starts_with(dir.path()));
    assert_eq!(image::image_dimensions(&path).unwrap(), (1920, 1080));
    // No extra open: the preview camera was reused.
    assert_eq!(st.opens.load(Ordering::SeqCst), 1);
    let row: (String, u32, u32) = db
        .conn()
        .query_row("SELECT path, width, height FROM captures WHERE id=?1", [rec.id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap();
    assert_eq!(row, (rec.path.clone(), 1920, 1080));
    // Preview keeps flowing afterwards.
    let n = sink.inner.count();
    assert!(wait_for(|| sink.inner.count() > n, 3000));
    svc.stop_preview();
}

#[test]
fn still_without_preview_opens_captures_and_closes() {
    let (svc, st, _d, _db) = setup((640, 360));
    let rec = svc.capture_still(Some("fake-1"), None).unwrap();
    assert_eq!((rec.width, rec.height), (640, 360));
    assert_eq!(st.opens.load(Ordering::SeqCst), 1);
    assert_eq!(st.closes.load(Ordering::SeqCst), 1);
}

#[test]
fn still_defaults_to_first_device() {
    let (svc, ..) = setup((64, 36));
    assert!(svc.capture_still(None, None).is_ok());
}

#[test]
fn still_links_to_event() {
    let (svc, _st, _d, db) = setup((64, 36));
    db.conn().execute("INSERT INTO events (name) VALUES ('boda')", []).unwrap();
    let rec = svc.capture_still(None, Some(1)).unwrap();
    assert_eq!(rec.event_id, Some(1));
    assert!(svc.capture_still(None, Some(999)).is_err());
}

#[test]
fn still_records_the_guest_session_it_was_taken_for() {
    let (svc, _st, _d, db) = setup((64, 36));
    db.conn().execute("INSERT INTO events (id, name) VALUES (1, 'boda')", []).unwrap();
    db.conn().execute("INSERT INTO sessions (id, event_id, started_at) VALUES (7, 1, 1)", []).unwrap();
    let session_of = |id: i64| -> Option<i64> {
        db.conn().query_row("SELECT session_id FROM captures WHERE id = ?1", [id], |r| r.get(0)).unwrap()
    };
    let rec = svc.capture_still_for_session(None, Some(1), Some(7)).unwrap();
    assert_eq!(session_of(rec.id), Some(7));
    // A session that no longer exists must not fail the guest's photo.
    let rec = svc.capture_still_for_session(None, Some(1), Some(999)).unwrap();
    assert_eq!(session_of(rec.id), None);
    let rec = svc.capture_still(None, Some(1)).unwrap();
    assert_eq!(session_of(rec.id), None);
}

#[test]
fn burst_captures_n_frames_spaced_by_interval() {
    let (svc, st, _d, db) = setup((64, 36));
    let t = Instant::now();
    let recs = svc.capture_burst(None, None, 3, 80).unwrap();
    assert!(t.elapsed() >= Duration::from_millis(160));
    assert_eq!(recs.len(), 3);
    assert!(recs.iter().all(|r| r.kind == "burst"));
    let mut paths: Vec<_> = recs.iter().map(|r| r.path.clone()).collect();
    paths.dedup();
    assert_eq!(paths.len(), 3);
    // Camera opened once for the whole burst.
    assert_eq!(st.opens.load(Ordering::SeqCst), 1);
    let n: i64 = db.conn().query_row("SELECT COUNT(*) FROM captures", [], |r| r.get(0)).unwrap();
    assert_eq!(n, 3);
}

#[test]
fn burst_rejects_zero_frames() {
    let (svc, ..) = setup((64, 36));
    assert!(svc.capture_burst(None, None, 0, 10).is_err());
}

struct CountTap(std::sync::atomic::AtomicUsize);

impl FrameTap for CountTap {
    fn on_frame(&self, frame: &Frame) {
        assert_eq!((frame.width, frame.height), (1280, 720), "the tap sees the raw, unmirrored frame");
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

#[test]
fn frame_tap_sees_frames_without_opening_the_camera_again() {
    let (svc, st, ..) = setup((64, 64));
    let tap = Arc::new(CountTap(Default::default()));
    svc.set_frame_tap(Some(tap.clone()));
    // Even with a UI that never acks (frames dropped before encoding), the tap keeps observing.
    svc.start_preview(opts(true), Arc::new(CollectSink::default())).unwrap();
    assert!(wait_for(|| tap.0.load(Ordering::SeqCst) > 8, 5000));
    assert_eq!(st.opens.load(Ordering::SeqCst), 1);
    svc.set_frame_tap(None);
    let seen = tap.0.load(Ordering::SeqCst);
    std::thread::sleep(Duration::from_millis(100));
    assert!(tap.0.load(Ordering::SeqCst) <= seen + 1, "removing the tap while previewing stops delivery");
    svc.stop_preview();
}

#[test]
fn the_session_tap_observes_next_to_the_presence_tap_without_delaying_stills() {
    let (svc, st, ..) = setup((64, 64));
    let (presence, session) = (Arc::new(CountTap(Default::default())), Arc::new(CountTap(Default::default())));
    svc.set_frame_tap(Some(presence.clone()));
    svc.set_session_tap(Some(session.clone()));
    svc.start_preview(opts(true), Arc::new(CollectSink::default())).unwrap();
    assert!(wait_for(|| presence.0.load(Ordering::SeqCst) > 4 && session.0.load(Ordering::SeqCst) > 4, 5000));
    assert_eq!(svc.capture_still(None, None).unwrap().width, 64);
    assert_eq!(st.opens.load(Ordering::SeqCst), 1);
    svc.set_session_tap(None);
    let seen = session.0.load(Ordering::SeqCst);
    let before = presence.0.load(Ordering::SeqCst);
    assert!(wait_for(|| presence.0.load(Ordering::SeqCst) > before + 3, 5000));
    assert!(session.0.load(Ordering::SeqCst) <= seen + 1);
    svc.stop_preview();
}

// ---- clip recording -----------------------------------------------------------------------------------

use crate::capture::clip::{ClipSink, ClipSpec};

#[derive(Default)]
struct ClipCollect(Mutex<Vec<(u32, u32)>>);

impl ClipSink for ClipCollect {
    fn push(&self, frame: &crate::capture::Frame) -> Result<(), String> {
        self.0.lock().unwrap().push((frame.width, frame.height));
        Ok(())
    }
}

fn start(svc: &Arc<CaptureService>) {
    svc.start_preview(opts(false), Arc::new(CollectSink::default())).unwrap();
}

#[test]
fn record_clip_taps_the_preview_stream_without_reopening_the_camera() {
    let (svc, state, _dir, _db) = setup((1920, 1080));
    start(&svc);
    let sink = Arc::new(ClipCollect::default());
    let cancel = Arc::new(AtomicBool::new(false));
    let stats = svc.record_clip(&ClipSpec { frames: 4, fps: 20, high_quality: false }, sink.clone(), &cancel).unwrap();
    assert_eq!((stats.frames, stats.width, stats.height), (4, 1280, 720), "preview-resolution frames");
    assert_eq!(sink.0.lock().unwrap().len(), 4);
    assert_eq!(state.opens.load(Ordering::SeqCst), 1, "a single camera owner");
    assert!(svc.is_previewing(), "recording leaves the preview running");
    svc.stop_preview();
}

#[test]
fn high_quality_clips_use_still_resolution_through_the_same_owner() {
    let (svc, state, _dir, _db) = setup((1920, 1080));
    start(&svc);
    let sink = Arc::new(ClipCollect::default());
    let stats = svc.record_clip(&ClipSpec { frames: 3, fps: 50, high_quality: true }, sink.clone(), &Arc::new(AtomicBool::new(false))).unwrap();
    assert_eq!((stats.frames, stats.width, stats.height), (3, 1920, 1080));
    assert_eq!(state.opens.load(Ordering::SeqCst), 1);
    assert_eq!(state.stills.load(Ordering::SeqCst), 3);
    svc.stop_preview();
}

#[test]
fn a_preview_rate_clip_needs_the_preview_running() {
    let (svc, _state, _dir, _db) = setup((640, 480));
    let sink = Arc::new(ClipCollect::default());
    let err = svc.record_clip(&ClipSpec { frames: 2, fps: 10, high_quality: false }, sink, &Arc::new(AtomicBool::new(false))).unwrap_err();
    assert!(matches!(err, CaptureError::PreviewStopped), "{err:?}");
    let err = svc.record_clip(&ClipSpec { frames: 0, fps: 10, high_quality: false }, Arc::new(ClipCollect::default()), &Arc::new(AtomicBool::new(false))).unwrap_err();
    assert!(matches!(err, CaptureError::InvalidArgument(_)));
}

#[test]
fn cancelling_a_clip_returns_the_frames_gathered_so_far() {
    let (svc, _state, _dir, _db) = setup((640, 480));
    start(&svc);
    let sink = Arc::new(ClipCollect::default());
    let cancel = Arc::new(AtomicBool::new(false));
    let flag = cancel.clone();
    let canceller = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(150));
        flag.store(true, Ordering::SeqCst);
    });
    let started = Instant::now();
    let stats = svc.record_clip(&ClipSpec { frames: 200, fps: 20, high_quality: false }, sink, &cancel).unwrap();
    canceller.join().unwrap();
    assert!(stats.frames < 200 && started.elapsed() < Duration::from_secs(3));
    svc.stop_preview();
}

#[test]
fn stopping_the_preview_mid_clip_fails_the_recording_instead_of_hanging() {
    let (svc, _state, _dir, _db) = setup((640, 480));
    start(&svc);
    let s2 = svc.clone();
    let stopper = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(100));
        s2.stop_preview();
    });
    let res = svc.record_clip(&ClipSpec { frames: 400, fps: 20, high_quality: false }, Arc::new(ClipCollect::default()), &Arc::new(AtomicBool::new(false)));
    stopper.join().unwrap();
    assert!(matches!(res, Err(CaptureError::PreviewStopped)), "{res:?}");
}

#[test]
fn only_one_clip_can_record_at_a_time() {
    let (svc, _state, _dir, _db) = setup((640, 480));
    start(&svc);
    let s2 = svc.clone();
    let first = std::thread::spawn(move || s2.record_clip(&ClipSpec { frames: 6, fps: 20, high_quality: false }, Arc::new(ClipCollect::default()), &Arc::new(AtomicBool::new(false))));
    assert!(wait_for(|| svc.recorder.lock().unwrap().is_some(), 1000));
    let second = svc.record_clip(&ClipSpec { frames: 2, fps: 20, high_quality: false }, Arc::new(ClipCollect::default()), &Arc::new(AtomicBool::new(false)));
    assert!(matches!(second, Err(CaptureError::InvalidArgument(_))));
    assert!(first.join().unwrap().is_ok());
    svc.stop_preview();
}
