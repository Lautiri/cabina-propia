//! The session video: what happens between the photos of one guest session.
//!
//! Frames are tapped from the running preview and streamed straight into ffmpeg's stdin, so nothing but the
//! compressed output ever reaches the disk (spooling 720p frames for three minutes would take gigabytes raw,
//! or a second encode pass as JPEG). The camera thread only copies a frame into a bounded channel and drops it
//! when the encoder is behind: photo capture never waits for the video.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use super::ffmpeg::{self, VideoParams};
use super::settings::MediaSettings;
use super::{EncodeProc, MediaEncoder, MediaError};
use crate::capture::service::FrameTap;
use crate::capture::Frame;

/// Enough for a behind-the-scenes clip, at half the CPU of the preview rate.
pub const SESSION_FPS: u32 = 15;
/// Hard cap on a recording: it bounds the output file (a few tens of MB) whatever the UI does.
pub const SESSION_MAX_SECONDS: u32 = 180;
pub const SESSION_MAX_HEIGHT: u32 = 720;
/// Frames waiting for the writer thread; beyond this they are dropped.
const QUEUE: usize = 4;

type Timed = (Frame, Instant);
/// Told the ffmpeg process id and the frame size once the recording really starts.
pub type OnSpawn = Box<dyn Fn(Option<u32>, (u32, u32)) + Send>;

struct FeedState {
    next_due: Option<Instant>,
    tx: Option<SyncSender<Timed>>,
}

/// The preview-thread end of a recording.
pub struct SessionFeed {
    interval: Duration,
    state: Mutex<FeedState>,
    queued: Arc<AtomicUsize>,
}

impl SessionFeed {
    /// Never blocks: paces the preview down to the video rate and drops what the writer cannot take.
    pub fn offer(&self, frame: &Frame, now: Instant) {
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        if state.tx.is_none() {
            return;
        }
        let due = state.next_due.unwrap_or(now);
        // A quarter frame of slack absorbs camera jitter.
        if now + self.interval / 4 < due {
            return;
        }
        state.next_due = Some((due + self.interval).max(now + self.interval / 2));
        if self.queued.load(Ordering::SeqCst) >= QUEUE {
            return;
        }
        self.queued.fetch_add(1, Ordering::SeqCst);
        if let Some(tx) = &state.tx
            && tx.try_send((frame.clone(), now)).is_err()
        {
            self.queued.fetch_sub(1, Ordering::SeqCst);
        }
    }

    /// Ends the input: the writer drains what is queued and finishes.
    fn close(&self) {
        self.state.lock().unwrap_or_else(|p| p.into_inner()).tx = None;
    }
}

impl FrameTap for SessionFeed {
    fn on_frame(&self, frame: &Frame) {
        self.offer(frame, Instant::now());
    }
}

/// What the writer thread leaves behind. ffmpeg's input is already closed; the caller waits or kills.
pub struct Recording {
    pub proc: Option<Box<dyn EncodeProc>>,
    /// Frames written, including the repeats that keep the timeline at wall-clock speed.
    pub frames: u32,
    pub size: (u32, u32),
    pub error: Option<MediaError>,
}

pub struct SessionRecorder {
    feed: Arc<SessionFeed>,
    abort: Arc<AtomicBool>,
    writer: JoinHandle<Recording>,
}

impl SessionRecorder {
    /// ffmpeg starts with the first frame, which tells the real frame size.
    pub fn start(
        encoder: Arc<dyn MediaEncoder>,
        settings: MediaSettings,
        out: PathBuf,
        on_spawn: OnSpawn,
    ) -> Result<Self, MediaError> {
        let (tx, rx) = mpsc::sync_channel(QUEUE);
        let queued = Arc::new(AtomicUsize::new(0));
        let feed = Arc::new(SessionFeed {
            interval: Duration::from_secs(1) / SESSION_FPS,
            state: Mutex::new(FeedState { next_due: None, tx: Some(tx) }),
            queued: queued.clone(),
        });
        let abort = Arc::new(AtomicBool::new(false));
        let writer = {
            let (feed, abort) = (feed.clone(), abort.clone());
            std::thread::Builder::new().name("session-video".into()).spawn(move || {
                let recording = write_frames(&rx, encoder.as_ref(), &settings, &out, &queued, &abort, on_spawn);
                feed.close();
                recording
            })?
        };
        Ok(Self { feed, abort, writer })
    }

    pub fn tap(&self) -> Arc<dyn FrameTap> {
        self.feed.clone()
    }

    pub fn feed(&self) -> Arc<SessionFeed> {
        self.feed.clone()
    }

    /// Returns at once; ffmpeg finalizes the file in the background.
    pub fn finish_input(&self) {
        self.feed.close();
    }

    pub fn wait(self) -> Recording {
        self.feed.close();
        self.writer.join().unwrap_or_else(|_| Recording {
            proc: None,
            frames: 0,
            size: (0, 0),
            error: Some(MediaError::Encoder("the session video writer panicked".into())),
        })
    }

    /// Stops writing and kills ffmpeg.
    pub fn abort(self) {
        self.abort.store(true, Ordering::SeqCst);
        if let Some(mut proc) = self.wait().proc {
            proc.kill();
        }
    }
}

fn video_params(st: &MediaSettings, width: u32, height: u32) -> VideoParams {
    let max_height = st.max_height.min(SESSION_MAX_HEIGHT);
    VideoParams {
        in_width: width,
        in_height: height,
        fps: SESSION_FPS,
        crf: st.crf,
        preset: st.preset.clone(),
        max_width: max_height * 16 / 9,
        max_height,
        mirror: false,
        slow_motion: None,
        overlay: st.overlay_opt(),
        audio_device: None,
        seconds: SESSION_MAX_SECONDS,
    }
}

/// Output size of a recording made from frames of `width x height`.
pub fn output_size(st: &MediaSettings, width: u32, height: u32) -> (u32, u32) {
    let p = video_params(st, width, height);
    ffmpeg::capped_size(width, height, p.max_width, p.max_height)
}

fn write_frames(
    rx: &Receiver<Timed>,
    encoder: &dyn MediaEncoder,
    st: &MediaSettings,
    out: &std::path::Path,
    queued: &AtomicUsize,
    abort: &AtomicBool,
    on_spawn: OnSpawn,
) -> Recording {
    let cap = SESSION_FPS * SESSION_MAX_SECONDS;
    let mut rec = Recording { proc: None, frames: 0, size: (0, 0), error: None };
    let mut started: Option<Instant> = None;
    for (frame, at) in rx {
        queued.fetch_sub(1, Ordering::SeqCst);
        if abort.load(Ordering::SeqCst) || rec.frames >= cap {
            break;
        }
        if rec.proc.is_none() {
            let args = ffmpeg::build_session_args(&video_params(st, frame.width, frame.height), out);
            match encoder.spawn(args, true) {
                Ok(p) => {
                    on_spawn(p.pid(), (frame.width, frame.height));
                    rec.proc = Some(p);
                    rec.size = (frame.width, frame.height);
                }
                Err(e) => {
                    rec.error = Some(e);
                    break;
                }
            }
        }
        // Raw video has no timestamps, so a camera that changed size cannot be mixed in.
        if (frame.width, frame.height) != rec.size {
            continue;
        }
        // Dropped frames and pauses (stills) are filled by repeating, so the clip runs at wall-clock speed.
        let start = *started.get_or_insert(at);
        let index = (at.saturating_duration_since(start).as_secs_f64() * f64::from(SESSION_FPS)).round() as u32;
        let target = index.saturating_add(1).min(cap);
        let Some(proc) = rec.proc.as_mut() else { break };
        while rec.frames < target && !abort.load(Ordering::SeqCst) {
            if let Err(e) = proc.write_frame(&frame.rgb) {
                rec.error = Some(e);
                break;
            }
            rec.frames += 1;
        }
        if rec.error.is_some() || rec.frames >= cap {
            break;
        }
    }
    if let Some(proc) = rec.proc.as_mut()
        && !abort.load(Ordering::SeqCst)
    {
        proc.close_input();
    }
    rec
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture::fake::FakeCamera;
    use crate::media::fake::FakeEncoder;

    fn start(encoder: Arc<dyn MediaEncoder>) -> SessionRecorder {
        SessionRecorder::start(encoder, MediaSettings::default(), PathBuf::from("out.mp4"), Box::new(|_, _| {})).unwrap()
    }

    fn feed_at(r: &SessionRecorder, millis: &[u64]) {
        let feed = r.feed();
        let t0 = Instant::now();
        let f = FakeCamera::render(64, 36, 0);
        for ms in millis {
            feed.offer(&f, t0 + Duration::from_millis(*ms));
            while feed.queued.load(Ordering::SeqCst) > 0 {
                std::thread::yield_now();
            }
        }
    }

    #[test]
    fn a_30_fps_preview_is_paced_down_and_a_pause_is_filled_to_keep_wall_clock_speed() {
        let enc = FakeEncoder::new(vec![]);
        let r = start(enc.clone());
        let second: Vec<u64> = (0..30).map(|i| i * 1000 / 30).collect();
        feed_at(&r, &second);
        feed_at(&r, &[]);
        let rec = r.wait();
        assert!((14..=16).contains(&rec.frames), "{}", rec.frames);
        assert_eq!(rec.size, (64, 36));

        let r = start(enc.clone());
        feed_at(&r, &[0, 2000]);
        assert_eq!(r.wait().frames, 31, "the gap repeats a frame");
    }

    #[test]
    fn the_recording_stops_at_the_duration_cap() {
        let r = start(FakeEncoder::new(vec![]));
        feed_at(&r, &[0, 10 * 60 * 1000]);
        assert_eq!(r.wait().frames, SESSION_FPS * SESSION_MAX_SECONDS);
    }

    #[test]
    fn nothing_is_spawned_without_frames() {
        let enc = FakeEncoder::new(vec![]);
        assert!(start(enc.clone()).wait().proc.is_none());
        assert!(enc.calls().is_empty());
    }

    struct Stuck;
    struct StuckProc(Arc<AtomicBool>);
    impl MediaEncoder for Stuck {
        fn spawn(&self, _: Vec<String>, _: bool) -> Result<Box<dyn EncodeProc>, MediaError> {
            Ok(Box::new(StuckProc(Arc::default())))
        }
    }
    impl EncodeProc for StuckProc {
        fn pid(&self) -> Option<u32> {
            None
        }
        fn write_frame(&mut self, _: &[u8]) -> Result<(), MediaError> {
            std::thread::sleep(Duration::from_millis(300));
            Ok(())
        }
        fn close_input(&mut self) {}
        fn wait(&mut self, _: Duration, _: &AtomicBool, _: &mut dyn FnMut(u64)) -> Result<(), MediaError> {
            Ok(())
        }
        fn kill(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    #[test]
    fn a_stuck_encoder_never_blocks_the_camera_thread() {
        let r = start(Arc::new(Stuck));
        let feed = r.feed();
        let f = FakeCamera::render(64, 36, 0);
        let t0 = Instant::now();
        for i in 0..300u64 {
            feed.offer(&f, t0 + Duration::from_millis(i * 70));
        }
        assert!(t0.elapsed() < Duration::from_millis(250), "{:?}", t0.elapsed());
        assert!(feed.queued.load(Ordering::SeqCst) <= QUEUE);
        r.abort();
    }
}
