use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::*;
use crate::media::fake::{Behavior, FakeDisk, FakeEncoder, FakeKiller, FakeSource, FakeUploader};
use crate::media::settings::MediaSettings;

struct ManualClock(AtomicI64);

impl Clock for ManualClock {
    fn now_ms(&self) -> i64 {
        self.0.load(Ordering::SeqCst)
    }
}

#[derive(Default)]
struct Recorded(Mutex<Vec<MediaEvent>>);

impl MediaListener for Recorded {
    fn on_event(&self, event: &MediaEvent) -> bool {
        self.0.lock().unwrap().push(event.clone());
        true
    }
}

struct Fx {
    q: Arc<MediaQueue>,
    db: Db,
    enc: Arc<FakeEncoder>,
    up: Arc<FakeUploader>,
    killer: Arc<FakeKiller>,
    disk: Arc<FakeDisk>,
    clock: Arc<ManualClock>,
    events: Arc<Recorded>,
    source: Arc<FakeSource>,
    dir: tempfile::TempDir,
}

fn fx_with(script: Vec<Behavior>, source: Arc<FakeSource>, timeout: Option<Duration>) -> Fx {
    let db = Db::open_in_memory().unwrap();
    db.conn().execute("INSERT INTO events (name, layout_id) VALUES ('Boda', 'l')", []).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let enc = FakeEncoder::new(script);
    let up = Arc::new(FakeUploader::with_db(db.clone()));
    let killer = Arc::new(FakeKiller::default());
    let disk = FakeDisk::with_free(500 * 1024 * 1024 * 1024);
    let clock = Arc::new(ManualClock(AtomicI64::new(1_000_000)));
    let mut config = MediaConfig::new(dir.path().to_path_buf());
    config.timeout_override = timeout;
    let q = Arc::new(MediaQueue::new(db.clone(), enc.clone(), source.clone(), up.clone(), disk.clone(), killer.clone(), clock.clone(), config));
    let events = Arc::new(Recorded::default());
    q.set_listener(events.clone());
    Fx { q, db, enc, up, killer, disk, clock, events, source, dir }
}

fn fx(script: Vec<Behavior>) -> Fx {
    fx_with(script, FakeSource::new(), None)
}

fn job(kind: ClipKind) -> NewMediaJob {
    NewMediaJob { kind, event_id: Some(1), session_id: Some(9), seconds: Some(3), mirror: false }
}

fn set(db: &Db, f: impl FnOnce(&mut MediaSettings)) {
    let mut s = settings::load(db);
    f(&mut s);
    settings::save(db, &s).unwrap();
}

fn arg_after<'a>(args: &'a [String], flag: &str) -> &'a str {
    let i = args.iter().position(|a| a == flag).unwrap_or_else(|| panic!("{flag} not in {args:?}"));
    &args[i + 1]
}

fn graph_width(args: &[String]) -> u32 {
    let g = arg_after(args, "-filter_complex");
    let start = g.find("scale=").unwrap() + 6;
    g[start..].split(':').next().unwrap().parse().unwrap()
}

const MB: usize = 1024 * 1024;

#[test]
fn a_video_streams_raw_frames_into_ffmpeg_and_is_registered_and_queued_for_upload() {
    let f = fx(vec![Behavior::Ok { bytes: 5000 }]);
    let queued = f.q.enqueue(&job(ClipKind::Video)).unwrap();
    assert_eq!(queued.state, JobState::Queued);
    assert_eq!(f.q.tick().unwrap(), TickOutcome::Done { job_id: queued.id });

    let done = f.q.get(queued.id).unwrap();
    assert_eq!(done.state, JobState::Done);
    assert!(done.encode_ms.is_some());
    let calls = f.enc.calls();
    assert_eq!(calls.len(), 1);
    assert!(calls[0].stdin, "video frames travel through stdin");
    assert_eq!(arg_after(&calls[0].args, "-video_size"), "640x360", "the size of the first frame");
    assert_eq!(f.enc.frames_written.load(Ordering::SeqCst), 90, "3 s at 30 fps");
    assert_eq!(f.source.specs.lock().unwrap()[0], ClipSpec { frames: 90, fps: 30, high_quality: false });

    let out = &done.outputs[0];
    assert_eq!((out.kind.as_str(), out.mime.as_str(), out.size), ("video", "video/mp4", 5000));
    assert!(std::path::Path::new(&out.path).is_file());
    assert!(out.path.contains("event_1"), "{}", out.path);
    assert!(!f.dir.path().join("tmp").join(format!("job_{}", queued.id)).exists(), "scratch is cleaned");
    assert_eq!(f.up.calls.lock().unwrap().as_slice(), &[(1, UploadKind::Video, out.path.clone())]);
    assert_eq!(out.upload_id, Some(1));
    assert_eq!(f.q.output_path(out.id).unwrap(), out.path);
}

#[test]
fn progress_reaches_the_ui_for_recording_and_processing_and_the_final_state() {
    let f = fx(vec![Behavior::Ok { bytes: 10 }]);
    let j = f.q.enqueue(&job(ClipKind::Video)).unwrap();
    f.q.tick().unwrap();
    let ev = f.events.0.lock().unwrap().clone();
    let recording: Vec<u32> = ev.iter().filter_map(|e| match e {
        MediaEvent::Progress { phase, percent, .. } if phase == "recording" => Some(*percent),
        _ => None,
    }).collect();
    assert_eq!(recording.last(), Some(&100));
    assert!(recording.windows(2).all(|w| w[0] < w[1]), "monotonic, no repeats: {recording:?}");
    assert!(ev.iter().any(|e| matches!(e, MediaEvent::Progress { phase, .. } if phase == "processing")));
    let states: Vec<JobState> = ev.iter().filter_map(|e| match e { MediaEvent::Job { job } if job.id == j.id => Some(job.state), _ => None }).collect();
    assert_eq!(states.first(), Some(&JobState::Queued));
    assert!(states.contains(&JobState::Encoding));
    assert_eq!(states.last(), Some(&JobState::Done));
}

#[test]
fn video_options_reach_the_ffmpeg_command() {
    let f = fx(vec![Behavior::Ok { bytes: 10 }]);
    set(&f.db, |s| {
        s.crf = 28;
        s.slow_motion = 2.0;
        s.max_height = 270;
    });
    f.q.enqueue(&NewMediaJob { mirror: true, ..job(ClipKind::Video) }).unwrap();
    f.q.tick().unwrap();
    let a = f.enc.calls()[0].args.clone();
    assert_eq!(arg_after(&a, "-crf"), "28");
    let vf = arg_after(&a, "-vf");
    assert!(vf.contains("hflip") && vf.contains("setpts=2*PTS") && vf.contains("scale=480:270"), "{vf}");
}

#[test]
fn a_gif_is_retried_smaller_until_it_fits_the_size_cap() {
    let f = fx(vec![Behavior::Ok { bytes: 3 * MB }, Behavior::Ok { bytes: MB + MB / 2 }, Behavior::Ok { bytes: 600 * 1024 }]);
    set(&f.db, |s| s.gif_max_mb = 1);
    let j = f.q.enqueue(&job(ClipKind::Gif)).unwrap();
    assert_eq!(f.q.tick().unwrap(), TickOutcome::Done { job_id: j.id });
    let calls = f.enc.calls();
    assert_eq!(calls.len(), 3, "two retries");
    assert!(calls.iter().all(|c| !c.stdin), "gifs read the frame sequence from disk");
    let widths: Vec<u32> = calls.iter().map(|c| graph_width(&c.args)).collect();
    assert_eq!(widths[0], 480);
    assert!(widths[0] > widths[1] && widths[1] > widths[2], "{widths:?}");
    let out = &f.q.get(j.id).unwrap().outputs;
    assert_eq!(out.len(), 1);
    assert_eq!((out[0].kind.as_str(), out[0].size, out[0].mime.as_str()), ("gif", 600 * 1024, "image/gif"));
    assert_eq!(out[0].width, widths[2]);
    assert_eq!(f.up.calls.lock().unwrap()[0].1, UploadKind::Gif);
    assert_eq!(f.source.specs.lock().unwrap()[0], ClipSpec { frames: 30, fps: 10, high_quality: false });
}

#[test]
fn a_gif_that_never_fits_stops_after_the_attempt_budget_and_keeps_the_smallest() {
    let f = fx(vec![Behavior::Ok { bytes: 20 * MB }]);
    set(&f.db, |s| s.gif_max_mb = 1);
    let j = f.q.enqueue(&job(ClipKind::Gif)).unwrap();
    assert_eq!(f.q.tick().unwrap(), TickOutcome::Done { job_id: j.id });
    let attempts = f.enc.calls().len() as u32;
    assert!((3..=sizecap::MAX_ATTEMPTS).contains(&attempts), "bounded retries, got {attempts}");
    assert_eq!(f.q.get(j.id).unwrap().outputs.len(), 1);
    let leftovers = std::fs::read_dir(f.dir.path().join("tmp")).map(|d| d.count()).unwrap_or(0);
    assert_eq!(leftovers, 0, "attempt files are removed");
}

#[test]
fn the_gif_frame_sequence_is_written_to_scratch_for_ffmpeg() {
    let f = fx(vec![Behavior::Ok { bytes: 10 }]);
    f.q.enqueue(&job(ClipKind::Gif)).unwrap();
    f.q.tick().unwrap();
    let input = arg_after(&f.enc.calls()[0].args, "-i").to_string();
    assert!(input.ends_with("frame_%04d.jpg"), "{input}");
}

#[test]
fn a_boomerang_exports_an_mp4_and_optionally_a_gif() {
    let f = fx(vec![Behavior::Ok { bytes: 4000 }, Behavior::Ok { bytes: 900 }]);
    set(&f.db, |s| s.boomerang_also_gif = true);
    let j = f.q.enqueue(&job(ClipKind::Boomerang)).unwrap();
    assert_eq!(f.q.tick().unwrap(), TickOutcome::Done { job_id: j.id });
    let calls = f.enc.calls();
    assert_eq!(calls.len(), 2);
    assert!(arg_after(&calls[0].args, "-filter_complex").contains("reverse"));
    assert!(calls[0].args.contains(&"libx264".to_string()) && !calls[1].args.contains(&"libx264".to_string()));
    let out = f.q.get(j.id).unwrap().outputs;
    assert_eq!(out.iter().map(|o| o.kind.as_str()).collect::<Vec<_>>(), vec!["video", "gif"]);
    let kinds: Vec<UploadKind> = f.up.calls.lock().unwrap().iter().map(|c| c.1).collect();
    assert_eq!(kinds, vec![UploadKind::Video, UploadKind::Gif]);
    assert_eq!(f.source.specs.lock().unwrap()[0], ClipSpec { frames: 16, fps: 12, high_quality: false });
}

#[test]
fn a_boomerang_without_the_gif_option_is_a_single_mp4() {
    let f = fx(vec![Behavior::Ok { bytes: 4000 }]);
    let j = f.q.enqueue(&job(ClipKind::Boomerang)).unwrap();
    f.q.tick().unwrap();
    assert_eq!(f.q.get(j.id).unwrap().outputs.len(), 1);
    assert_eq!(f.enc.calls().len(), 1);
}

#[test]
fn high_quality_is_requested_from_the_source_for_gifs() {
    let f = fx(vec![Behavior::Ok { bytes: 10 }]);
    set(&f.db, |s| s.high_quality = true);
    f.q.enqueue(&job(ClipKind::Gif)).unwrap();
    f.q.tick().unwrap();
    assert!(f.source.specs.lock().unwrap()[0].high_quality);
}

#[test]
fn a_hung_encoder_is_killed_when_the_timeout_expires() {
    let f = fx_with(vec![Behavior::Hang], FakeSource::new(), Some(Duration::from_millis(80)));
    let j = f.q.enqueue(&job(ClipKind::Gif)).unwrap();
    let started = Instant::now();
    assert_eq!(f.q.tick().unwrap(), TickOutcome::Failed { job_id: j.id });
    assert!(started.elapsed() < Duration::from_secs(5));
    let failed = f.q.get(j.id).unwrap();
    assert_eq!(failed.state, JobState::Failed);
    assert!(failed.last_error.unwrap().contains("timed out"));
    assert_eq!(f.enc.kills.load(Ordering::SeqCst), 1, "ffmpeg was killed");
    assert!(failed.outputs.is_empty() && f.up.calls.lock().unwrap().is_empty());
    assert!(!f.dir.path().join("tmp").join(format!("job_{}", j.id)).exists());
}

#[test]
fn a_hung_video_encoder_times_out_after_the_input_ends() {
    let f = fx_with(vec![Behavior::Hang], FakeSource::new(), Some(Duration::from_millis(80)));
    let j = f.q.enqueue(&job(ClipKind::Video)).unwrap();
    assert_eq!(f.q.tick().unwrap(), TickOutcome::Failed { job_id: j.id });
    assert!(f.q.get(j.id).unwrap().last_error.unwrap().contains("timed out"));
    assert_eq!(f.enc.kills.load(Ordering::SeqCst), 1);
}

#[test]
fn cancelling_while_recording_stops_the_job_and_kills_ffmpeg() {
    let f = fx_with(vec![Behavior::Ok { bytes: 10 }], FakeSource::blocking(), None);
    let j = f.q.enqueue(&job(ClipKind::Video)).unwrap();
    let q = f.q.clone();
    let worker = std::thread::spawn(move || q.tick().unwrap());
    let end = Instant::now() + Duration::from_secs(5);
    while f.enc.frames_written.load(Ordering::SeqCst) == 0 && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(f.q.get(j.id).unwrap().state, JobState::Encoding);
    f.q.cancel(j.id).unwrap();
    assert_eq!(worker.join().unwrap(), TickOutcome::Cancelled { job_id: j.id });
    assert_eq!(f.q.get(j.id).unwrap().state, JobState::Cancelled);
    assert_eq!(f.enc.kills.load(Ordering::SeqCst), 1);
    assert!(f.q.get(j.id).unwrap().outputs.is_empty());
    assert!(f.up.calls.lock().unwrap().is_empty());
}

#[test]
fn cancelling_while_encoding_a_gif_ends_the_ffmpeg_wait() {
    let f = fx_with(vec![Behavior::Hang], FakeSource::new(), Some(Duration::from_secs(30)));
    let j = f.q.enqueue(&job(ClipKind::Gif)).unwrap();
    let q = f.q.clone();
    let worker = std::thread::spawn(move || q.tick().unwrap());
    let end = Instant::now() + Duration::from_secs(5);
    while f.enc.calls().is_empty() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(5));
    }
    f.q.cancel(j.id).unwrap();
    assert_eq!(worker.join().unwrap(), TickOutcome::Cancelled { job_id: j.id });
    assert_eq!(f.enc.kills.load(Ordering::SeqCst), 1);
}

#[test]
fn a_queued_job_cancels_immediately_and_is_never_run() {
    let f = fx(vec![Behavior::Ok { bytes: 10 }]);
    let j = f.q.enqueue(&job(ClipKind::Video)).unwrap();
    assert_eq!(f.q.cancel(j.id).unwrap().state, JobState::Cancelled);
    assert_eq!(f.q.tick().unwrap(), TickOutcome::Idle);
    assert!(f.enc.calls().is_empty());
    assert!(matches!(f.q.cancel(j.id), Err(MediaError::InvalidState { .. })), "already cancelled");
    assert!(matches!(f.q.cancel(999), Err(MediaError::NotFound(999))));
}

#[test]
fn jobs_run_oldest_first() {
    let f = fx(vec![Behavior::Ok { bytes: 10 }]);
    let a = f.q.enqueue(&job(ClipKind::Gif)).unwrap();
    let b = f.q.enqueue(&job(ClipKind::Gif)).unwrap();
    assert_eq!(f.q.tick().unwrap(), TickOutcome::Done { job_id: a.id });
    assert_eq!(f.q.tick().unwrap(), TickOutcome::Done { job_id: b.id });
    assert_eq!(f.q.tick().unwrap(), TickOutcome::Idle);
    assert_eq!(f.q.list(10).unwrap().iter().map(|j| j.id).collect::<Vec<_>>(), vec![b.id, a.id], "newest first");
}

#[test]
fn a_nearly_full_disk_refuses_to_record() {
    let f = fx(vec![Behavior::Ok { bytes: 10 }]);
    *f.disk.0.lock().unwrap() = Some(100 * 1024 * 1024);
    let err = f.q.enqueue(&job(ClipKind::Video)).unwrap_err();
    assert!(matches!(err, MediaError::LowDisk { free_mb: 100, needed_mb: 1024 }), "{err:?}");
    assert!(f.q.list(10).unwrap().is_empty(), "nothing queued");
    // The threshold is configurable.
    set(&f.db, |s| s.min_free_mb = 50);
    assert!(f.q.enqueue(&job(ClipKind::Video)).is_ok());
    // Unknown free space never blocks the booth.
    *f.disk.0.lock().unwrap() = None;
    set(&f.db, |s| s.min_free_mb = 999_999);
    assert!(f.q.enqueue(&job(ClipKind::Video)).is_ok());
}

#[test]
fn video_length_must_be_between_3_and_30_seconds() {
    let f = fx(vec![]);
    for bad in [0, 2, 31, 600] {
        assert!(matches!(f.q.enqueue(&NewMediaJob { seconds: Some(bad), ..job(ClipKind::Video) }), Err(MediaError::Invalid(_))), "{bad}");
    }
    for ok in [3, 30] {
        assert!(f.q.enqueue(&NewMediaJob { seconds: Some(ok), ..job(ClipKind::Video) }).is_ok(), "{ok}");
    }
    assert!(f.q.enqueue(&NewMediaJob { seconds: Some(99), ..job(ClipKind::Gif) }).is_ok(), "the length only applies to videos");
}

#[test]
fn startup_recovery_kills_orphan_ffmpeg_fails_stale_jobs_and_clears_scratch() {
    let f = fx(vec![]);
    for (state, pid) in [("encoding", Some(777i64)), ("encoding", None), ("queued", None), ("done", Some(5))] {
        f.db.conn().execute("INSERT INTO media_jobs (kind, spec, state, pid) VALUES ('video', '{}', ?1, ?2)", rusqlite::params![state, pid]).unwrap();
    }
    let scratch = f.dir.path().join("tmp").join("job_1");
    std::fs::create_dir_all(&scratch).unwrap();
    std::fs::write(scratch.join("frame_0001.jpg"), b"x").unwrap();

    assert_eq!(f.q.recover().unwrap(), 3);
    assert_eq!(f.killer.0.lock().unwrap().as_slice(), &[777], "only the orphan with a pid is killed");
    let states: Vec<(JobState, Option<String>)> = f.q.list(10).unwrap().into_iter().rev().map(|j| (j.state, j.last_error)).collect();
    assert_eq!(states[0].0, JobState::Failed);
    assert_eq!(states[0].1.as_deref(), Some("interrupted by a restart"));
    assert_eq!(states[3].0, JobState::Done, "finished jobs are untouched");
    assert!(!f.dir.path().join("tmp").exists(), "scratch removed");
    assert_eq!(f.q.recover().unwrap(), 0, "idempotent");
}

#[test]
fn an_encoder_crash_fails_the_job_with_its_message_and_cleans_up() {
    let f = fx(vec![Behavior::Fail("Invalid argument".into())]);
    let j = f.q.enqueue(&job(ClipKind::Gif)).unwrap();
    assert_eq!(f.q.tick().unwrap(), TickOutcome::Failed { job_id: j.id });
    let failed = f.q.get(j.id).unwrap();
    assert!(failed.last_error.unwrap().contains("Invalid argument"));
    assert!(failed.outputs.is_empty());
    assert!(!f.dir.path().join("tmp").join(format!("job_{}", j.id)).exists());
    let pid: Option<i64> = f.db.conn().query_row("SELECT pid FROM media_jobs WHERE id=?1", [j.id], |r| r.get(0)).unwrap();
    assert_eq!(pid, None);
}

#[test]
fn a_missing_ffmpeg_and_a_camera_failure_fail_the_job_with_a_clear_reason() {
    let f = fx(vec![Behavior::SpawnFails]);
    let j = f.q.enqueue(&job(ClipKind::Video)).unwrap();
    assert_eq!(f.q.tick().unwrap(), TickOutcome::Failed { job_id: j.id });
    assert!(f.q.get(j.id).unwrap().last_error.unwrap().contains("ffmpeg was not found"));

    let f = fx_with(vec![Behavior::Ok { bytes: 1 }], FakeSource::failing("camera unplugged"), None);
    let j = f.q.enqueue(&job(ClipKind::Gif)).unwrap();
    assert_eq!(f.q.tick().unwrap(), TickOutcome::Failed { job_id: j.id });
    assert!(f.q.get(j.id).unwrap().last_error.unwrap().contains("camera unplugged"));
    assert!(f.enc.calls().is_empty(), "ffmpeg never started");
}

#[test]
fn clips_without_an_event_are_kept_locally_and_not_uploaded() {
    let f = fx(vec![Behavior::Ok { bytes: 10 }]);
    let j = f.q.enqueue(&NewMediaJob { event_id: None, ..job(ClipKind::Gif) }).unwrap();
    f.q.tick().unwrap();
    let out = f.q.get(j.id).unwrap().outputs;
    assert!(out[0].path.contains("no_event") && out[0].upload_id.is_none());
    assert!(f.up.calls.lock().unwrap().is_empty());
}

#[test]
fn a_declined_upload_still_completes_the_job() {
    let f = fx(vec![Behavior::Ok { bytes: 10 }]);
    f.up.decline.store(true, Ordering::SeqCst);
    let j = f.q.enqueue(&job(ClipKind::Gif)).unwrap();
    assert_eq!(f.q.tick().unwrap(), TickOutcome::Done { job_id: j.id });
    assert_eq!(f.q.get(j.id).unwrap().outputs[0].upload_id, None);
}

#[test]
fn a_job_keeps_the_settings_it_was_queued_with() {
    let f = fx(vec![Behavior::Ok { bytes: 10 }]);
    let j = f.q.enqueue(&job(ClipKind::Video)).unwrap();
    set(&f.db, |s| s.crf = 35);
    f.q.tick().unwrap();
    assert_eq!(arg_after(&f.enc.calls()[0].args, "-crf"), "23");
    let _ = j;
}

#[test]
fn retention_deletes_old_local_files_but_keeps_ones_still_waiting_to_upload() {
    let f = fx(vec![Behavior::Ok { bytes: 10 }]);
    set(&f.db, |s| s.retention_days = 7);
    let a = f.q.enqueue(&job(ClipKind::Gif)).unwrap();
    f.q.tick().unwrap();
    let b = f.q.enqueue(&job(ClipKind::Gif)).unwrap();
    f.q.tick().unwrap();
    let path_a = f.q.get(a.id).unwrap().outputs[0].path.clone();
    let path_b = f.q.get(b.id).unwrap().outputs[0].path.clone();
    assert_eq!(f.q.purge_expired().unwrap(), 0, "nothing is old yet");

    f.db.conn().execute("INSERT INTO uploads (file_path, state) VALUES (?1, 'uploading')", [&path_b]).unwrap();
    f.clock.0.fetch_add(8 * 86_400_000, Ordering::SeqCst);
    assert_eq!(f.q.purge_expired().unwrap(), 1);
    assert!(!std::path::Path::new(&path_a).exists());
    assert!(std::path::Path::new(&path_b).exists(), "still uploading");
    assert!(f.q.get(a.id).unwrap().outputs.is_empty());

    f.db.conn().execute("UPDATE uploads SET state='done'", []).unwrap();
    assert_eq!(f.q.purge_expired().unwrap(), 1);
    assert!(!std::path::Path::new(&path_b).exists());
}

#[test]
fn retention_zero_keeps_everything() {
    let f = fx(vec![Behavior::Ok { bytes: 10 }]);
    let a = f.q.enqueue(&job(ClipKind::Gif)).unwrap();
    f.q.tick().unwrap();
    f.clock.0.fetch_add(4000 * 86_400_000, Ordering::SeqCst);
    assert_eq!(f.q.purge_expired().unwrap(), 0);
    assert_eq!(f.q.get(a.id).unwrap().outputs.len(), 1);
}

#[test]
fn the_worker_thread_drains_the_queue_and_stops_on_drop() {
    let f = fx(vec![Behavior::Ok { bytes: 10 }]);
    let worker = MediaWorker::spawn(f.q.clone());
    let j = f.q.enqueue(&job(ClipKind::Gif)).unwrap();
    let end = Instant::now() + Duration::from_secs(10);
    while f.q.get(j.id).unwrap().state != JobState::Done && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(f.q.get(j.id).unwrap().state, JobState::Done);
    drop(worker);
}

// ---- session video ---------------------------------------------------------------------------------

fn camera_frames(source: &FakeSource, n: usize) {
    let tap = source.session_tap.lock().unwrap().clone().expect("tap installed");
    for i in 0..n {
        tap.on_frame(&crate::capture::fake::FakeCamera::render(64, 36, i as u8));
        std::thread::sleep(Duration::from_millis(70));
    }
}

fn open_session(db: &Db) -> i64 {
    db.conn().execute("INSERT INTO sessions (event_id, started_at) VALUES (1, 1)", []).unwrap();
    db.conn().last_insert_rowid()
}

fn tapped(f: &Fx) -> bool {
    f.source.session_tap.lock().unwrap().is_some()
}

#[test]
fn a_session_video_records_from_the_tap_and_is_finished_by_the_worker() {
    let f = fx(vec![Behavior::Ok { bytes: 500 }]);
    let session = open_session(&f.db);
    let id = f.q.start_session_video(Some(1), Some(session)).unwrap();
    let live = f.q.get(id).unwrap();
    assert_eq!((live.kind.as_str(), live.state, live.phase.as_deref(), live.session_id), ("session", JobState::Encoding, Some("recording"), Some(session)));
    camera_frames(&f.source, 3);
    assert_eq!(f.q.tick().unwrap(), TickOutcome::Idle, "nothing to do while recording");

    assert_eq!(f.q.finish_session_video(id).unwrap(), id);
    assert!(!tapped(&f));
    assert_eq!(f.q.get(id).unwrap().state, JobState::Queued);
    f.q.release_session_video(id).unwrap();
    assert_eq!(f.q.tick().unwrap(), TickOutcome::Done { job_id: id });

    let done = f.q.get(id).unwrap();
    let out = &done.outputs[0];
    assert_eq!((out.kind.as_str(), out.size, out.upload_id.is_some()), ("video", 500, true));
    assert!(out.path.ends_with(&format!("session_{id}.mp4")) && out.duration_ms >= 100, "{out:?}");
    assert_eq!(*f.up.session_videos.lock().unwrap(), vec![(1, Some(session), out.path.clone())]);
    let call = &f.enc.calls()[0];
    assert!(call.stdin);
    assert_eq!((arg_after(&call.args, "-framerate"), arg_after(&call.args, "-threads")), ("15", "2"));
    assert!(!call.args.iter().any(|a| a == "dshow"), "no audio");
    assert!(!f.dir.path().join("tmp").join(format!("job_{id}")).exists());
    assert!(matches!(f.q.finish_session_video(id), Err(MediaError::InvalidState { .. })));
    assert!(matches!(f.q.finish_session_video(999), Err(MediaError::NotFound(999))));
}

#[test]
fn a_session_video_belongs_to_the_session_it_was_started_for_and_never_to_another_open_one() {
    let f = fx(vec![Behavior::Ok { bytes: 500 }]);
    let own = open_session(&f.db);
    let _someone_else = open_session(&f.db);
    let id = f.q.start_session_video(Some(1), Some(own)).unwrap();
    assert_eq!(f.q.get(id).unwrap().session_id, Some(own));
    let unknown = f.q.start_session_video(Some(1), None).unwrap();
    assert_eq!(f.q.get(unknown).unwrap().session_id, None);
}

#[test]
fn a_session_video_is_uploaded_only_once_the_guest_accepts_it() {
    let f = fx(vec![Behavior::Ok { bytes: 500 }]);
    let id = f.q.start_session_video(Some(1), None).unwrap();
    camera_frames(&f.source, 2);
    f.q.finish_session_video(id).unwrap();
    assert_eq!(f.q.tick().unwrap(), TickOutcome::Done { job_id: id });
    assert_eq!(f.q.get(id).unwrap().outputs[0].upload_id, None, "held until accepted");
    assert!(f.up.session_videos.lock().unwrap().is_empty());

    let released = f.q.release_session_video(id).unwrap();
    assert!(released.outputs[0].upload_id.is_some());
    f.q.release_session_video(id).unwrap();
    assert_eq!(f.up.session_videos.lock().unwrap().len(), 1, "released twice, uploaded once");
}

#[test]
fn an_accepted_session_video_still_uploads_when_encoding_ends_after_the_next_guest_started() {
    let f = fx(vec![Behavior::Ok { bytes: 500 }, Behavior::Ok { bytes: 500 }]);
    let accepted = f.q.start_session_video(Some(1), None).unwrap();
    camera_frames(&f.source, 2);
    f.q.finish_session_video(accepted).unwrap();
    assert!(f.q.release_session_video(accepted).unwrap().outputs.is_empty());
    let next = f.q.start_session_video(Some(1), None).unwrap();

    assert_eq!(f.q.tick().unwrap(), TickOutcome::Done { job_id: accepted });
    assert!(f.q.get(accepted).unwrap().outputs[0].upload_id.is_some());
    assert_eq!(f.q.get(next).unwrap().state, JobState::Encoding, "the next recording goes on");
}

#[test]
fn only_session_videos_are_released() {
    let f = fx(vec![]);
    let video = f.q.enqueue(&job(ClipKind::Video)).unwrap();
    assert!(matches!(f.q.release_session_video(video.id), Err(MediaError::Invalid(_))));
    assert!(matches!(f.q.release_session_video(999), Err(MediaError::NotFound(999))));
}

#[test]
fn cancelling_a_session_video_before_or_after_finish_kills_ffmpeg_and_cleans_up() {
    for finish_first in [false, true] {
        let f = fx(vec![Behavior::Ok { bytes: 500 }]);
        let id = f.q.start_session_video(Some(1), None).unwrap();
        camera_frames(&f.source, 2);
        if finish_first {
            f.q.finish_session_video(id).unwrap();
        }
        assert_eq!(f.q.cancel(id).unwrap().state, JobState::Cancelled);
        assert!(!tapped(&f));
        assert_eq!(f.enc.kills.load(Ordering::SeqCst), 1);
        assert!(!f.dir.path().join("tmp").join(format!("job_{id}")).exists());
        assert_eq!(f.q.tick().unwrap(), TickOutcome::Idle);
        assert!(f.up.calls.lock().unwrap().is_empty());
    }
}

#[test]
fn a_new_session_video_replaces_a_stale_one() {
    let f = fx(vec![Behavior::Ok { bytes: 500 }]);
    let first = f.q.start_session_video(Some(1), None).unwrap();
    let second = f.q.start_session_video(Some(1), None).unwrap();
    assert_eq!(f.q.get(first).unwrap().state, JobState::Cancelled);
    assert_eq!(f.q.get(second).unwrap().state, JobState::Encoding);
    assert!(tapped(&f));
}

#[test]
fn app_exit_kills_unfinished_session_videos_and_removes_their_files() {
    let f = fx(vec![Behavior::Ok { bytes: 500 }]);
    let waiting = f.q.start_session_video(Some(1), None).unwrap();
    camera_frames(&f.source, 2);
    f.q.finish_session_video(waiting).unwrap();
    let live = f.q.start_session_video(Some(1), None).unwrap();
    camera_frames(&f.source, 2);
    f.q.shutdown_sessions();
    assert!(!tapped(&f));
    assert_eq!(f.enc.kills.load(Ordering::SeqCst), 2);
    for id in [waiting, live] {
        assert_eq!(f.q.get(id).unwrap().state, JobState::Failed);
        assert!(!f.dir.path().join("tmp").join(format!("job_{id}")).exists());
    }
}

/// The same database and media folder as a new run of the app.
fn restart(f: &Fx) -> Arc<MediaQueue> {
    let config = MediaConfig::new(f.dir.path().to_path_buf());
    Arc::new(MediaQueue::new(f.db.clone(), f.enc.clone(), f.source.clone(), f.up.clone(), f.disk.clone(), f.killer.clone(), f.clock.clone(), config))
}

fn part_file(f: &Fx, id: i64) -> std::path::PathBuf {
    f.dir.path().join("tmp").join(format!("job_{id}")).join("session.part.mp4")
}

fn finished_take(f: &Fx) -> i64 {
    let id = f.q.start_session_video(Some(1), None).unwrap();
    camera_frames(&f.source, 3);
    f.q.finish_session_video(id).unwrap();
    id
}

fn assert_finished_and_uploaded(f: &Fx, q: &MediaQueue, id: i64) {
    let job = q.get(id).unwrap();
    assert_eq!(job.state, JobState::Done, "{:?}", job.last_error);
    let out = &job.outputs[0];
    assert_eq!((out.width, out.height), (64, 36));
    assert!(out.path.ends_with(&format!("session_{id}.mp4")) && out.upload_id.is_some() && out.duration_ms > 0, "{out:?}");
    assert_eq!(f.up.session_videos.lock().unwrap().len(), 1);
    assert!(!part_file(f, id).exists(), "scratch is cleaned");
}

#[test]
fn an_accepted_take_survives_app_exit_and_is_finished_at_the_next_start() {
    let f = fx(vec![Behavior::Ok { bytes: 500 }]);
    let id = finished_take(&f);
    f.q.release_session_video(id).unwrap();
    f.q.shutdown_sessions();
    assert_eq!(f.enc.kills.load(Ordering::SeqCst), 0, "ffmpeg is left to close its file");
    assert!(part_file(&f, id).is_file());
    assert_eq!(f.q.tick().unwrap(), TickOutcome::Idle, "a closing app starts nothing");

    let next = restart(&f);
    next.recover().unwrap();
    assert_eq!(next.tick().unwrap(), TickOutcome::Done { job_id: id });
    assert_finished_and_uploaded(&f, &next, id);
}

#[test]
fn an_accepted_take_survives_a_crash() {
    let f = fx(vec![Behavior::Ok { bytes: 500 }]);
    let id = finished_take(&f);
    f.q.release_session_video(id).unwrap();
    // What ffmpeg had already written when the app died.
    std::fs::write(part_file(&f, id), [1u8; 64]).unwrap();
    std::thread::sleep(Duration::from_millis(50));

    let next = restart(&f);
    next.recover().unwrap();
    assert_eq!(next.get(id).unwrap().state, JobState::Queued);
    assert_eq!(next.tick().unwrap(), TickOutcome::Done { job_id: id });
    assert_finished_and_uploaded(&f, &next, id);
}

#[test]
fn a_crash_discards_takes_never_accepted_and_accepted_ones_with_nothing_on_disk() {
    let f = fx(vec![Behavior::Ok { bytes: 500 }]);
    let rejected = finished_take(&f);
    std::fs::write(part_file(&f, rejected), [1u8; 64]).unwrap();
    let empty = finished_take(&f);
    f.q.release_session_video(empty).unwrap();
    let _ = std::fs::remove_file(part_file(&f, empty));

    let next = restart(&f);
    next.recover().unwrap();
    for id in [rejected, empty] {
        assert_eq!(next.get(id).unwrap().state, JobState::Failed);
        assert!(!f.dir.path().join("tmp").join(format!("job_{id}")).exists());
    }
    assert!(f.up.session_videos.lock().unwrap().is_empty());
}

#[test]
fn an_accepted_take_already_encoded_is_handed_to_the_uploader_once_after_a_restart() {
    let f = fx(vec![Behavior::Ok { bytes: 500 }]);
    let id = finished_take(&f);
    assert_eq!(f.q.tick().unwrap(), TickOutcome::Done { job_id: id });
    // The app died between storing the acceptance and queueing the upload.
    f.db.conn().execute("UPDATE media_jobs SET accepted=1 WHERE id=?1", [id]).unwrap();

    let next = restart(&f);
    next.recover().unwrap();
    next.hand_off_accepted().unwrap();
    next.hand_off_accepted().unwrap();
    assert!(next.get(id).unwrap().outputs[0].upload_id.is_some());
    assert_eq!(f.up.session_videos.lock().unwrap().len(), 1);
}

#[test]
fn a_crash_after_the_file_was_registered_does_not_encode_it_twice() {
    let f = fx(vec![Behavior::Ok { bytes: 500 }]);
    let id = finished_take(&f);
    f.q.release_session_video(id).unwrap();
    f.q.tick().unwrap();
    f.db.conn().execute("UPDATE media_jobs SET state='encoding' WHERE id=?1", [id]).unwrap();

    let next = restart(&f);
    next.recover().unwrap();
    assert_eq!(next.get(id).unwrap().state, JobState::Done);
    assert_eq!(next.get(id).unwrap().outputs.len(), 1);
}

#[test]
fn a_session_video_without_frames_fails_and_enqueue_refuses_the_kind() {
    let f = fx(vec![Behavior::Ok { bytes: 500 }]);
    let id = f.q.start_session_video(Some(1), None).unwrap();
    f.q.finish_session_video(id).unwrap();
    assert_eq!(f.q.tick().unwrap(), TickOutcome::Failed { job_id: id });
    assert!(f.q.get(id).unwrap().last_error.unwrap().contains("no frames"));
    assert!(matches!(f.q.enqueue(&job(ClipKind::Session)), Err(MediaError::Invalid(_))));
}

#[test]
fn a_session_video_is_refused_when_the_disk_is_nearly_full() {
    let f = fx(vec![]);
    *f.disk.0.lock().unwrap() = Some(1024);
    assert!(matches!(f.q.start_session_video(Some(1), None), Err(MediaError::LowDisk { .. })));
    assert!(!tapped(&f));
}

/// Real ffmpeg. Run on demand: `cargo test -- --ignored session_video_real`.
#[test]
#[ignore = "needs ffmpeg on PATH"]
fn session_video_real() {
    use crate::media::locate::locate_system;
    use crate::media::process::FfmpegEncoder;
    use crate::printing::queue::SystemClock;

    let exe = locate_system(None).expect("ffmpeg must be on PATH for this test").path;
    let probe = exe.with_file_name("ffprobe");
    let resolver: crate::media::process::FfmpegResolver = Arc::new(move || Some(exe.clone()));
    let db = Db::open_in_memory().unwrap();
    db.conn().execute("INSERT INTO events (name, layout_id) VALUES ('Real', 'l')", []).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let source = FakeSource::new();
    let q = MediaQueue::new(
        db.clone(),
        Arc::new(FfmpegEncoder::new(resolver)),
        source.clone(),
        Arc::new(FakeUploader::with_db(db.clone())),
        FakeDisk::with_free(500 * 1024 * 1024 * 1024),
        Arc::new(FakeKiller::default()),
        Arc::new(SystemClock),
        MediaConfig::new(dir.path().to_path_buf()),
    );
    let id = q.start_session_video(Some(1), None).unwrap();
    let tap = source.session_tap.lock().unwrap().clone().unwrap();
    for i in 0..90u32 {
        tap.on_frame(&crate::capture::fake::FakeCamera::render(1920, 1080, i as u8));
        std::thread::sleep(Duration::from_millis(33));
    }
    q.finish_session_video(id).unwrap();
    assert_eq!(q.tick().unwrap(), TickOutcome::Done { job_id: id }, "{:?}", q.get(id).unwrap().last_error);
    let out = q.get(id).unwrap().outputs.remove(0);
    assert_eq!((out.width, out.height), (1280, 720));
    let info = std::process::Command::new(probe)
        .args(["-v", "error", "-show_entries", "stream=codec_type,codec_name,width,height,r_frame_rate:format=duration", "-of", "compact"])
        .arg(&out.path)
        .output()
        .unwrap();
    let info = String::from_utf8_lossy(&info.stdout).into_owned();
    eprintln!("session_video_real: {} bytes, {} ms reported\n{info}", out.size, out.duration_ms);
    assert!(info.contains("h264") && !info.contains("audio"), "{info}");
}

/// Real ffmpeg on synthetic frames. Run on demand: `cargo test -j 2 -- --ignored media_real`.
#[test]
#[ignore = "needs ffmpeg on PATH"]
fn media_real() {
    use crate::media::locate::locate_system;
    use crate::media::process::FfmpegEncoder;
    use crate::printing::queue::SystemClock;

    let found = locate_system(None).expect("ffmpeg must be on PATH for this test");
    let exe = found.path.clone();
    let resolver: crate::media::process::FfmpegResolver = Arc::new(move || Some(exe.clone()));
    let db = Db::open_in_memory().unwrap();
    db.conn().execute("INSERT INTO events (name, layout_id) VALUES ('Real', 'l')", []).unwrap();
    set(&db, |s| {
        s.gif_seconds = 1;
        s.boomerang_also_gif = true;
    });
    let dir = tempfile::tempdir().unwrap();
    let q = MediaQueue::new(
        db.clone(),
        Arc::new(FfmpegEncoder::new(resolver)),
        FakeSource::new(),
        Arc::new(FakeUploader::with_db(db.clone())),
        FakeDisk::with_free(500 * 1024 * 1024 * 1024),
        Arc::new(FakeKiller::default()),
        Arc::new(SystemClock),
        MediaConfig::new(dir.path().to_path_buf()),
    );

    let mut new_video = job(ClipKind::Video);
    new_video.seconds = Some(3);
    for (nj, min_outputs) in [(new_video, 1), (job(ClipKind::Gif), 1), (job(ClipKind::Boomerang), 2)] {
        let queued = q.enqueue(&nj).unwrap();
        let outcome = q.tick().unwrap();
        let done = q.get(queued.id).unwrap();
        assert_eq!(outcome, TickOutcome::Done { job_id: queued.id }, "{:?} failed: {:?}", nj.kind, done.last_error);
        assert!(done.outputs.len() >= min_outputs, "{:?}: {:?}", nj.kind, done.outputs);
        for o in &done.outputs {
            let len = std::fs::metadata(&o.path).unwrap_or_else(|e| panic!("{}: {e}", o.path)).len();
            assert!(len > 0, "{} is empty", o.path);
            eprintln!("media_real: {:?} -> {} ({} bytes, {}x{})", nj.kind, o.path, len, o.width, o.height);
        }
    }
}

/// Real ffmpeg: an accepted take stays readable after a normal app exit and after ffmpeg is killed mid-recording.
/// Run on demand: `cargo test -- --ignored session_video_recovery_real`.
#[test]
#[ignore = "needs ffmpeg on PATH"]
fn session_video_recovery_real() {
    use crate::media::locate::locate_system;
    use crate::media::process::FfmpegEncoder;
    use crate::printing::queue::SystemClock;

    let exe = locate_system(None).expect("ffmpeg must be on PATH for this test").path;
    let probe = exe.with_file_name("ffprobe");
    let resolver: crate::media::process::FfmpegResolver = Arc::new(move || Some(exe.clone()));
    let db = Db::open_in_memory().unwrap();
    db.conn().execute("INSERT INTO events (name, layout_id) VALUES ('Real', 'l')", []).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let source = FakeSource::new();
    let app = || {
        MediaQueue::new(
            db.clone(),
            Arc::new(FfmpegEncoder::new(resolver.clone())),
            source.clone(),
            Arc::new(FakeUploader::with_db(db.clone())),
            FakeDisk::with_free(500 * 1024 * 1024 * 1024),
            Arc::new(FakeKiller::default()),
            Arc::new(SystemClock),
            MediaConfig::new(dir.path().to_path_buf()),
        )
    };
    for kill in [false, true] {
        let q = app();
        let id = q.start_session_video(Some(1), None).unwrap();
        let tap = source.session_tap.lock().unwrap().clone().unwrap();
        for i in 0..90u32 {
            tap.on_frame(&crate::capture::fake::FakeCamera::render(1280, 720, i as u8));
            std::thread::sleep(Duration::from_millis(33));
        }
        if kill {
            std::thread::sleep(Duration::from_millis(500));
            let pid: i64 = db.conn().query_row("SELECT pid FROM media_jobs WHERE id=?1", [id], |r| r.get(0)).unwrap();
            let status = if cfg!(windows) {
                std::process::Command::new("taskkill").args(["/F", "/PID", &pid.to_string()]).status()
            } else {
                std::process::Command::new("kill").args(["-9", &pid.to_string()]).status()
            };
            assert!(status.unwrap().success());
            q.release_session_video(id).unwrap();
        } else {
            q.finish_session_video(id).unwrap();
            q.release_session_video(id).unwrap();
            let exit = Instant::now();
            q.shutdown_sessions();
            eprintln!("session_video_recovery_real: exit waited {:?}", exit.elapsed());
        }
        let next = app();
        next.recover().unwrap();
        assert_eq!(next.tick().unwrap(), TickOutcome::Done { job_id: id }, "{:?}", next.get(id).unwrap().last_error);
        let out = next.get(id).unwrap().outputs.remove(0);
        let info = std::process::Command::new(&probe)
            .args(["-v", "error", "-show_entries", "stream=codec_name,width,height,nb_frames:format=duration", "-of", "compact"])
            .arg(&out.path)
            .output()
            .unwrap();
        let info = String::from_utf8_lossy(&info.stdout).into_owned();
        eprintln!("session_video_recovery_real: kill={kill}, {} ms reported, {info}", out.duration_ms);
        assert!(info.contains("h264") && out.duration_ms >= 1000, "{info}");
    }
}
