//! The real ffmpeg sidecar: process spawning, stdin frame pump, progress parsing, timeout / cancel kills,
//! plus the small OS helpers (free disk space, orphan cleanup, diagnostics).

use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde::Serialize;

use super::ffmpeg::{self, DshowDevices, FfmpegVersion};
use super::locate::{self, FfmpegSource};
use super::{DiskSpace, EncodeProc, MediaEncoder, MediaError, ProcessKiller};

/// Frames queued between the capture thread and ffmpeg's stdin. Bounded so a stuck encoder cannot eat memory.
const FRAME_QUEUE: usize = 8;
/// How long the capture thread waits for room in that queue before declaring the encoder stuck.
const STALL_LIMIT: Duration = Duration::from_secs(5);
const STDERR_TAIL: usize = 2000;

#[cfg(windows)]
fn hide_window(cmd: &mut Command) {
    use std::os::windows::process::CommandExt;
    cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
}

#[cfg(not(windows))]
fn hide_window(_cmd: &mut Command) {}

/// Resolves the ffmpeg executable on every spawn so changing the setting needs no restart.
pub type FfmpegResolver = Arc<dyn Fn() -> Option<PathBuf> + Send + Sync>;

pub struct FfmpegEncoder {
    resolve: FfmpegResolver,
}

impl FfmpegEncoder {
    pub fn new(resolve: FfmpegResolver) -> Self {
        Self { resolve }
    }
}

impl MediaEncoder for FfmpegEncoder {
    fn spawn(&self, args: Vec<String>, stdin: bool) -> Result<Box<dyn EncodeProc>, MediaError> {
        let exe = (self.resolve)().ok_or(MediaError::FfmpegMissing)?;
        let mut cmd = Command::new(exe);
        cmd.args(&args).stdin(if stdin { Stdio::piped() } else { Stdio::null() }).stdout(Stdio::piped()).stderr(Stdio::piped());
        hide_window(&mut cmd);
        let mut child = cmd.spawn().map_err(|e| MediaError::Encoder(format!("cannot start ffmpeg: {e}")))?;

        let elapsed_ms = Arc::new(AtomicU64::new(0));
        let tail = Arc::new(Mutex::new(String::new()));
        let mut readers = Vec::new();
        if let Some(out) = child.stdout.take() {
            let elapsed = elapsed_ms.clone();
            readers.push(std::thread::spawn(move || {
                for line in BufReader::new(out).lines().map_while(Result::ok) {
                    if let Some(ms) = ffmpeg::parse_progress_line(&line) {
                        elapsed.store(ms, Ordering::SeqCst);
                    }
                }
            }));
        }
        if let Some(mut err) = child.stderr.take() {
            let tail = tail.clone();
            readers.push(std::thread::spawn(move || {
                let mut buf = [0u8; 1024];
                while let Ok(n) = err.read(&mut buf) {
                    if n == 0 {
                        break;
                    }
                    let mut t = tail.lock().unwrap_or_else(|p| p.into_inner());
                    t.push_str(&String::from_utf8_lossy(&buf[..n]));
                    if t.len() > STDERR_TAIL {
                        let cut = t.len() - STDERR_TAIL;
                        let cut = (cut..t.len()).find(|i| t.is_char_boundary(*i)).unwrap_or(t.len());
                        t.drain(..cut);
                    }
                }
            }));
        }
        let (tx, writer) = match child.stdin.take() {
            Some(mut sin) => {
                let (tx, rx) = mpsc::sync_channel::<Vec<u8>>(FRAME_QUEUE);
                let handle = std::thread::spawn(move || {
                    for frame in rx {
                        if sin.write_all(&frame).is_err() {
                            break; // ffmpeg exited early; its exit status explains why
                        }
                    }
                    // Dropping `sin` closes the pipe: that is how ffmpeg learns the input ended.
                });
                (Some(tx), Some(handle))
            }
            None => (None, None),
        };
        Ok(Box::new(FfmpegProc { child, tx, writer, readers, elapsed_ms, tail }))
    }
}

struct FfmpegProc {
    child: Child,
    tx: Option<SyncSender<Vec<u8>>>,
    writer: Option<JoinHandle<()>>,
    readers: Vec<JoinHandle<()>>,
    elapsed_ms: Arc<AtomicU64>,
    tail: Arc<Mutex<String>>,
}

impl FfmpegProc {
    fn stderr_tail(&self) -> String {
        self.tail.lock().unwrap_or_else(|p| p.into_inner()).trim().to_string()
    }

    fn reap(&mut self) {
        self.tx = None;
        if let Some(w) = self.writer.take() {
            let _ = w.join();
        }
        for r in self.readers.drain(..) {
            let _ = r.join();
        }
    }
}

impl EncodeProc for FfmpegProc {
    fn pid(&self) -> Option<u32> {
        Some(self.child.id())
    }

    fn write_frame(&mut self, rgb: &[u8]) -> Result<(), MediaError> {
        let Some(tx) = &self.tx else { return Err(MediaError::Encoder("ffmpeg input is closed".into())) };
        let mut item = rgb.to_vec();
        let start = Instant::now();
        loop {
            match tx.try_send(item) {
                Ok(()) => return Ok(()),
                Err(TrySendError::Disconnected(_)) => {
                    return Err(MediaError::Encoder(format!("ffmpeg stopped reading frames: {}", self.stderr_tail())));
                }
                Err(TrySendError::Full(back)) => {
                    if start.elapsed() > STALL_LIMIT {
                        self.kill();
                        return Err(MediaError::Encoder("ffmpeg stopped consuming frames".into()));
                    }
                    item = back;
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
        }
    }

    fn close_input(&mut self) {
        self.tx = None;
        if let Some(w) = self.writer.take() {
            let _ = w.join();
        }
    }

    fn wait(&mut self, timeout: Duration, cancel: &AtomicBool, progress: &mut dyn FnMut(u64)) -> Result<(), MediaError> {
        let deadline = Instant::now() + timeout;
        let status = loop {
            if let Some(status) = self.child.try_wait()? {
                break status;
            }
            if cancel.load(Ordering::SeqCst) {
                self.kill();
                return Err(MediaError::Cancelled);
            }
            if Instant::now() >= deadline {
                self.kill();
                return Err(MediaError::Timeout);
            }
            progress(self.elapsed_ms.load(Ordering::SeqCst));
            std::thread::sleep(Duration::from_millis(40));
        };
        self.reap();
        // The readers are done, so this is the final position, even of a run too short to have been polled.
        progress(self.elapsed_ms.load(Ordering::SeqCst));
        if status.success() {
            Ok(())
        } else {
            Err(MediaError::Encoder(format!("ffmpeg exited with {status}: {}", self.stderr_tail())))
        }
    }

    fn kill(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        self.reap();
    }
}

impl Drop for FfmpegProc {
    fn drop(&mut self) {
        // Never leave an orphan behind (a dropped job, an early return, a panic).
        if self.child.try_wait().ok().flatten().is_none() {
            self.kill();
        }
    }
}

// ---- OS helpers --------------------------------------------------------------------------------------

pub struct SystemDisk;

impl DiskSpace for SystemDisk {
    #[cfg(windows)]
    fn free_bytes(&self, dir: &Path) -> Option<u64> {
        use std::os::windows::ffi::OsStrExt;
        use windows::core::PCWSTR;
        use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
        let wide: Vec<u16> = dir.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
        let mut free = 0u64;
        // SAFETY: `wide` is NUL-terminated and outlives the call; `free` is a valid out pointer.
        unsafe { GetDiskFreeSpaceExW(PCWSTR(wide.as_ptr()), Some(&mut free), None, None).ok()? };
        Some(free)
    }

    #[cfg(not(windows))]
    fn free_bytes(&self, _dir: &Path) -> Option<u64> {
        None
    }
}

/// Kills an orphaned ffmpeg left by a crash. The process name is verified first because the PID may have been
/// reused by an unrelated program after a reboot.
pub struct SystemKiller;

impl ProcessKiller for SystemKiller {
    fn kill(&self, pid: u32) {
        #[cfg(windows)]
        {
            let mut list = Command::new("tasklist");
            list.args(["/FI", &format!("PID eq {pid}"), "/FO", "CSV", "/NH"]);
            hide_window(&mut list);
            let is_ffmpeg = list.output().map(|o| String::from_utf8_lossy(&o.stdout).to_ascii_lowercase().contains("ffmpeg")).unwrap_or(false);
            if is_ffmpeg {
                let mut kill = Command::new("taskkill");
                kill.args(["/PID", &pid.to_string(), "/F", "/T"]);
                hide_window(&mut kill);
                let _ = kill.output();
            }
        }
        #[cfg(not(windows))]
        {
            let comm = std::fs::read_to_string(format!("/proc/{pid}/comm")).unwrap_or_default();
            if comm.trim().starts_with("ffmpeg") {
                let _ = Command::new("kill").args(["-9", &pid.to_string()]).output();
            }
        }
    }
}

// ---- diagnostics -------------------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Diagnostics {
    pub found: bool,
    pub path: Option<String>,
    pub source: Option<FfmpegSource>,
    pub version: Option<FfmpegVersion>,
    pub has_libx264: bool,
    pub ok: bool,
    pub error: Option<String>,
    pub video_devices: Vec<String>,
    pub audio_devices: Vec<String>,
}

/// Oldest major version whose filters and options this module relies on.
pub const MIN_MAJOR: u32 = 5;

fn run_capture(exe: &Path, args: &[String], limit: Duration) -> Result<(String, String), String> {
    let mut cmd = Command::new(exe);
    cmd.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    hide_window(&mut cmd);
    let mut child = cmd.spawn().map_err(|e| e.to_string())?;
    let mut out = child.stdout.take();
    let mut err = child.stderr.take();
    let t_out = std::thread::spawn(move || {
        let mut v = Vec::new();
        if let Some(o) = out.as_mut() {
            let _ = o.read_to_end(&mut v);
        }
        v
    });
    let t_err = std::thread::spawn(move || {
        let mut v = Vec::new();
        if let Some(e) = err.as_mut() {
            let _ = e.read_to_end(&mut v);
        }
        v
    });
    let end = Instant::now() + limit;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break;
            }
        }
    }
    let o = t_out.join().unwrap_or_default();
    let e = t_err.join().unwrap_or_default();
    Ok((String::from_utf8_lossy(&o).into_owned(), String::from_utf8_lossy(&e).into_owned()))
}

/// Locates ffmpeg and checks it can do the job. Runs three short processes: call it off the UI thread.
pub fn diagnose(setting: Option<&str>) -> Diagnostics {
    let Some(found) = locate::locate_system(setting) else {
        return Diagnostics {
            found: false,
            path: None,
            source: None,
            version: None,
            has_libx264: false,
            ok: false,
            error: Some("ffmpeg was not found".into()),
            video_devices: vec![],
            audio_devices: vec![],
        };
    };
    let limit = Duration::from_secs(10);
    let version = run_capture(&found.path, &ffmpeg::build_version_args(), limit).ok().and_then(|(o, e)| ffmpeg::parse_version(&format!("{o}\n{e}")));
    let encoders = run_capture(&found.path, &ffmpeg::build_encoders_args(), limit).map(|(o, _)| o).unwrap_or_default();
    let has_libx264 = encoders.contains("libx264");
    let DshowDevices { video, audio } = if cfg!(windows) {
        run_capture(&found.path, &ffmpeg::build_list_devices_args(), limit).map(|(o, e)| ffmpeg::parse_dshow_devices(&format!("{o}\n{e}"))).unwrap_or_default()
    } else {
        DshowDevices::default()
    };
    let error = match &version {
        None => Some("could not read the ffmpeg version".to_string()),
        Some(v) if v.major < MIN_MAJOR => Some(format!("ffmpeg {} is too old (need {MIN_MAJOR}+)", v.raw)),
        _ if !has_libx264 => Some("this ffmpeg build has no libx264 encoder".to_string()),
        _ => None,
    };
    Diagnostics {
        found: true,
        path: Some(found.path.to_string_lossy().into_owned()),
        source: Some(found.source),
        version,
        has_libx264,
        ok: error.is_none(),
        error,
        video_devices: video,
        audio_devices: audio,
    }
}
