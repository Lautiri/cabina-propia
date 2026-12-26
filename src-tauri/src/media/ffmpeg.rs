//! Pure ffmpeg command-line builders and output parsers. Nothing here spawns a process, so every
//! command line is unit-tested as an argument vector.

use std::path::Path;

pub const FRAME_PATTERN: &str = "frame_%04d.jpg";

#[derive(Debug, Clone, PartialEq)]
pub struct VideoParams {
    /// Size of the raw RGB frames written to stdin.
    pub in_width: u32,
    pub in_height: u32,
    pub fps: u32,
    pub crf: u32,
    pub preset: String,
    /// Resolution cap (fit inside the box, never upscale).
    pub max_width: u32,
    pub max_height: u32,
    pub mirror: bool,
    /// Slow-motion factor (> 1.0 stretches time); `None` = real time.
    pub slow_motion: Option<f32>,
    pub overlay: Option<String>,
    /// dshow audio device; ignored when slow motion is on (the audio would drift).
    pub audio_device: Option<String>,
    /// Length of the recording, bounds the live audio input.
    pub seconds: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GifParams {
    /// Rate the frames were recorded at (input) and the rate of the GIF (output; lower when shrinking).
    pub in_fps: u32,
    pub fps: u32,
    pub width: u32,
    /// 0 = loop forever, -1 = play once, n = repeat n times.
    pub loop_count: i32,
    pub mirror: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BoomerangParams {
    /// Frames in the forward burst.
    pub frames: u32,
    pub fps: u32,
    pub width: u32,
    pub crf: u32,
    pub preset: String,
    pub mirror: bool,
}

/// Largest even-sized box-fit of `w x h` inside `max_w x max_h`; never upscales (yuv420p needs even sides).
pub fn capped_size(w: u32, h: u32, max_w: u32, max_h: u32) -> (u32, u32) {
    let (w, h) = (w.max(1), h.max(1));
    let (tw, th) = if w <= max_w && h <= max_h {
        (w, h)
    } else {
        let scale = f64::min(f64::from(max_w) / f64::from(w), f64::from(max_h) / f64::from(h));
        ((f64::from(w) * scale).floor() as u32, (f64::from(h) * scale).floor() as u32)
    };
    ((tw & !1).max(2), (th & !1).max(2))
}

const QUIET: [&str; 4] = ["-hide_banner", "-loglevel", "error", "-y"];
const PROGRESS: [&str; 3] = ["-progress", "pipe:1", "-nostats"];

fn push_all(args: &mut Vec<String>, items: &[&str]) {
    args.extend(items.iter().map(|s| (*s).to_string()));
}

fn x264(args: &mut Vec<String>, preset: &str, crf: u32) {
    push_all(args, &["-c:v", "libx264", "-preset", preset, "-crf", &crf.to_string(), "-pix_fmt", "yuv420p", "-movflags", "+faststart"]);
}

/// ffmpeg accepts `/` on Windows too, which keeps every argument (and its golden test) platform independent.
fn path_str(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

fn frames_input(dir: &Path, fps: u32) -> [String; 4] {
    ["-framerate".into(), fps.to_string(), "-i".into(), path_str(&dir.join(FRAME_PATTERN))]
}

/// Raw RGB frames on stdin -> H.264 MP4 (`+faststart`), with optional mirror, slow motion, overlay and audio.
pub fn build_video_args(p: &VideoParams, output: &Path) -> Vec<String> {
    let mut a = Vec::new();
    push_all(&mut a, &QUIET);
    push_all(
        &mut a,
        &["-f", "rawvideo", "-pix_fmt", "rgb24", "-video_size", &format!("{}x{}", p.in_width, p.in_height), "-framerate", &p.fps.to_string(), "-i", "pipe:0"],
    );
    let (ow, oh) = capped_size(p.in_width, p.in_height, p.max_width, p.max_height);
    let mut chain: Vec<String> = Vec::new();
    if p.mirror {
        chain.push("hflip".into());
    }
    if let Some(f) = p.slow_motion.filter(|f| *f > 1.0) {
        chain.push(format!("setpts={f}*PTS"));
    }
    if (ow, oh) != (p.in_width, p.in_height) {
        chain.push(format!("scale={ow}:{oh}:flags=lanczos"));
    }
    // Slow motion stretches the picture but not a live microphone, so the audio would drift: drop it.
    let audio = p.audio_device.as_deref().filter(|d| !d.is_empty() && p.slow_motion.is_none_or(|f| f <= 1.0));
    let mut next_input = 1;
    if let Some(overlay) = &p.overlay {
        push_all(&mut a, &["-loop", "1", "-i", overlay]);
        let base = if chain.is_empty() { "[0:v]null[base]".to_string() } else { format!("[0:v]{}[base]", chain.join(",")) };
        let graph = format!("{base};[1:v]scale={ow}:{oh},format=rgba[ov];[base][ov]overlay=0:0:shortest=1,format=yuv420p[v]");
        next_input = 2;
        let audio_idx = audio.map(|_| next_input);
        if let Some(dev) = audio {
            push_audio_input(&mut a, dev, p.seconds);
        }
        push_all(&mut a, &["-filter_complex", &graph, "-map", "[v]"]);
        if let Some(i) = audio_idx {
            push_all(&mut a, &["-map", &format!("{i}:a")]);
        }
    } else {
        chain.push("format=yuv420p".into());
        if let Some(dev) = audio {
            push_audio_input(&mut a, dev, p.seconds);
            push_all(&mut a, &["-vf", &chain.join(","), "-map", "0:v", "-map", &format!("{next_input}:a")]);
        } else {
            push_all(&mut a, &["-vf", &chain.join(",")]);
        }
    }
    x264(&mut a, &p.preset, p.crf);
    if audio.is_some() {
        push_all(&mut a, &["-c:a", "aac", "-b:a", "128k"]);
    }
    push_all(&mut a, &PROGRESS);
    a.push(path_str(output));
    a
}

/// The session video encodes while photos are being taken, so ffmpeg is held to two threads. It writes a
/// fragmented MP4, flushed once a second: a plain one is unreadable unless ffmpeg gets to close it.
pub fn build_session_args(p: &VideoParams, output: &Path) -> Vec<String> {
    let mut a = build_video_args(p, output);
    if let Some(i) = a.iter().position(|x| x == "+faststart") {
        a[i] = "+frag_keyframe+empty_moov+default_base_moof".into();
        let gop = p.fps.to_string();
        a.splice(i + 1..i + 1, ["-g".to_string(), gop, "-flush_packets".to_string(), "1".to_string()]);
    }
    let at = a.iter().position(|x| x == "-c:v").unwrap_or(a.len());
    a.splice(at..at, ["-threads".to_string(), "2".to_string()]);
    a
}

/// Copies the streams of a (possibly cut off) recording into a regular MP4; nothing is encoded again.
pub fn build_remux_args(input: &Path, output: &Path) -> Vec<String> {
    let mut a = Vec::new();
    push_all(&mut a, &QUIET);
    push_all(&mut a, &["-i", &path_str(input), "-c", "copy", "-movflags", "+faststart"]);
    push_all(&mut a, &PROGRESS);
    a.push(path_str(output));
    a
}

fn push_audio_input(a: &mut Vec<String>, device: &str, seconds: u32) {
    push_all(a, &["-f", "dshow", "-thread_queue_size", "512", "-t", &seconds.to_string(), "-i", &format!("audio={device}")]);
}

const PALETTE: &str = "split[a][b];[a]palettegen=stats_mode=diff[p];[b][p]paletteuse=dither=bayer:bayer_scale=5:diff_mode=rectangle";

/// JPEG sequence -> palette-optimised GIF. `in_fps` is how fast the frames were recorded, `fps` the output rate.
pub fn build_gif_args(frames_dir: &Path, p: &GifParams, output: &Path) -> Vec<String> {
    let mut a = Vec::new();
    push_all(&mut a, &QUIET);
    a.extend(frames_input(frames_dir, p.in_fps));
    let flip = if p.mirror { "hflip," } else { "" };
    let graph = format!("[0:v]{flip}fps={},scale={}:-1:flags=lanczos,{PALETTE}[v]", p.fps, p.width);
    push_all(&mut a, &["-filter_complex", &graph, "-map", "[v]", "-loop", &p.loop_count.to_string()]);
    push_all(&mut a, &PROGRESS);
    a.push(path_str(output));
    a
}

/// `[forward][reversed]` without repeating the two turning-point frames, so the loop has no hiccup.
fn pingpong(p: &BoomerangParams, scale_h: &str) -> String {
    let flip = if p.mirror { "hflip," } else { "" };
    format!(
        "[0:v]{flip}scale={}:{scale_h}:flags=lanczos,split[f][t];[t]reverse,trim=start_frame=1:end_frame={},setpts=PTS-STARTPTS[r];[f][r]concat=n=2:v=1:a=0",
        p.width,
        p.frames.saturating_sub(1)
    )
}

pub fn build_boomerang_mp4_args(frames_dir: &Path, p: &BoomerangParams, output: &Path) -> Vec<String> {
    let mut a = Vec::new();
    push_all(&mut a, &QUIET);
    a.extend(frames_input(frames_dir, p.fps));
    let graph = format!("{},format=yuv420p[v]", pingpong(p, "-2"));
    push_all(&mut a, &["-filter_complex", &graph, "-map", "[v]"]);
    x264(&mut a, &p.preset, p.crf);
    push_all(&mut a, &PROGRESS);
    a.push(path_str(output));
    a
}

/// The same ping-pong as a GIF; `gif` carries the output width / rate / loop (the size-cap loop varies them).
pub fn build_boomerang_gif_args(frames_dir: &Path, p: &BoomerangParams, gif: &GifParams, output: &Path) -> Vec<String> {
    let mut a = Vec::new();
    push_all(&mut a, &QUIET);
    a.extend(frames_input(frames_dir, p.fps));
    let sized = BoomerangParams { width: gif.width, ..p.clone() };
    let graph = format!("{},fps={},{PALETTE}[v]", pingpong(&sized, "-1"), gif.fps);
    push_all(&mut a, &["-filter_complex", &graph, "-map", "[v]", "-loop", &gif.loop_count.to_string()]);
    push_all(&mut a, &PROGRESS);
    a.push(path_str(output));
    a
}

pub fn build_list_devices_args() -> Vec<String> {
    ["-hide_banner", "-list_devices", "true", "-f", "dshow", "-i", "dummy"].iter().map(|s| (*s).to_string()).collect()
}

pub fn build_version_args() -> Vec<String> {
    ["-hide_banner", "-version"].iter().map(|s| (*s).to_string()).collect()
}

pub fn build_encoders_args() -> Vec<String> {
    ["-hide_banner", "-encoders"].iter().map(|s| (*s).to_string()).collect()
}

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct DshowDevices {
    pub video: Vec<String>,
    pub audio: Vec<String>,
}

/// Parses `-list_devices true -f dshow` output (stderr). Handles both the typed lines of recent builds
/// (`"Name" (audio)`) and the older sectioned layout (`DirectShow audio devices` headers).
pub fn parse_dshow_devices(output: &str) -> DshowDevices {
    #[derive(Clone, Copy, PartialEq)]
    enum Section {
        None,
        Video,
        Audio,
    }
    let mut out = DshowDevices::default();
    let mut section = Section::None;
    for line in output.lines() {
        let lower = line.to_ascii_lowercase();
        if lower.contains("directshow video devices") {
            section = Section::Video;
            continue;
        }
        if lower.contains("directshow audio devices") {
            section = Section::Audio;
            continue;
        }
        if lower.contains("alternative name") {
            continue;
        }
        let Some(open) = line.find('"') else { continue };
        let rest = &line[open + 1..];
        let Some(close) = rest.find('"') else { continue };
        let name = rest[..close].to_string();
        let tail = rest[close + 1..].trim();
        let kind = match tail {
            "(video)" => Section::Video,
            "(audio)" => Section::Audio,
            "(none)" => continue,
            "" => section,
            _ => continue,
        };
        // Sectioned entries must sit under a header the line itself does not carry.
        let list = match kind {
            Section::Video => &mut out.video,
            Section::Audio => &mut out.audio,
            Section::None => continue,
        };
        // Only the device lines carry the `[dshow @ ...]`/`[in#0 @ ...]` prefix; quoted noise elsewhere does not.
        if line.trim_start().starts_with('[') && !list.contains(&name) {
            list.push(name);
        }
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct FfmpegVersion {
    pub major: u32,
    pub minor: u32,
    pub raw: String,
}

/// `ffmpeg version 8.1-full_build...` -> 8.1. Git builds without a release number yield `None`.
pub fn parse_version(output: &str) -> Option<FfmpegVersion> {
    let line = output.lines().find(|l| l.trim_start().starts_with("ffmpeg version"))?;
    let token = line.trim_start().strip_prefix("ffmpeg version")?.split_whitespace().next()?;
    let digits = token.trim_start_matches(['n', 'N']);
    if !digits.starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    let mut parts = digits.split(|c: char| !c.is_ascii_digit());
    let major: u32 = parts.next()?.parse().ok()?;
    let minor: u32 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    Some(FfmpegVersion { major, minor, raw: token.to_string() })
}

/// `out_time_us=1234` / `out_time_ms=1234` lines of `-progress` (both in microseconds) -> elapsed milliseconds.
pub fn parse_progress_line(line: &str) -> Option<u64> {
    let (key, value) = line.trim().split_once('=')?;
    if key != "out_time_us" && key != "out_time_ms" {
        return None;
    }
    value.trim().parse::<u64>().ok().map(|us| us / 1000)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn the_session_recording_is_a_fragmented_mp4_and_the_remux_copies_it() {
        let p = VideoParams {
            in_width: 64,
            in_height: 36,
            fps: 15,
            crf: 23,
            preset: "veryfast".into(),
            max_width: 1280,
            max_height: 720,
            mirror: false,
            slow_motion: None,
            overlay: None,
            audio_device: None,
            seconds: 10,
        };
        let line = build_session_args(&p, Path::new("a.part.mp4")).join(" ");
        assert!(line.contains("-movflags +frag_keyframe+empty_moov+default_base_moof -g 15 -flush_packets 1"), "{line}");
        assert!(!line.contains("faststart"), "{line}");
        let line = build_remux_args(Path::new("a.part.mp4"), Path::new("a.mp4")).join(" ");
        assert!(line.contains("-i a.part.mp4 -c copy -movflags +faststart") && line.ends_with(" a.mp4"), "{line}");
    }

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    fn video() -> VideoParams {
        VideoParams {
            in_width: 960,
            in_height: 540,
            fps: 30,
            crf: 23,
            preset: "veryfast".into(),
            max_width: 1920,
            max_height: 1080,
            mirror: false,
            slow_motion: None,
            overlay: None,
            audio_device: None,
            seconds: 5,
        }
    }

    fn out(name: &str) -> PathBuf {
        PathBuf::from(format!("out/{name}"))
    }

    #[test]
    fn capped_size_fits_in_the_box_keeps_even_dimensions_and_never_upscales() {
        assert_eq!(capped_size(960, 540, 1920, 1080), (960, 540));
        assert_eq!(capped_size(3840, 2160, 1920, 1080), (1920, 1080));
        assert_eq!(capped_size(1920, 1440, 1920, 1080), (1440, 1080));
        assert_eq!(capped_size(961, 541, 1920, 1080), (960, 540), "odd sizes round down to even for yuv420p");
        assert_eq!(capped_size(1080, 1920, 1920, 1080), (606, 1080));
        assert_eq!(capped_size(1, 1, 1920, 1080), (2, 2));
    }

    #[test]
    fn video_golden_vector_plain() {
        assert_eq!(
            build_video_args(&video(), &out("v.mp4")),
            s(&[
                "-hide_banner", "-loglevel", "error", "-y",
                "-f", "rawvideo", "-pix_fmt", "rgb24", "-video_size", "960x540", "-framerate", "30", "-i", "pipe:0",
                "-vf", "format=yuv420p",
                "-c:v", "libx264", "-preset", "veryfast", "-crf", "23", "-pix_fmt", "yuv420p", "-movflags", "+faststart",
                "-progress", "pipe:1", "-nostats",
                "out/v.mp4",
            ])
        );
    }

    #[test]
    fn video_downscales_to_the_cap_mirrors_and_slows_down() {
        let p = VideoParams { in_width: 3840, in_height: 2160, mirror: true, slow_motion: Some(2.0), ..video() };
        let a = build_video_args(&p, &out("v.mp4"));
        let vf = a.iter().position(|x| x == "-vf").map(|i| a[i + 1].clone()).unwrap();
        assert_eq!(vf, "hflip,setpts=2*PTS,scale=1920:1080:flags=lanczos,format=yuv420p");
        assert!(a.windows(2).any(|w| w == ["-video_size", "3840x2160"]));
    }

    #[test]
    fn video_with_overlay_composites_after_the_mirror_so_the_art_is_not_flipped() {
        let p = VideoParams { mirror: true, overlay: Some("art/frame.png".into()), ..video() };
        let a = build_video_args(&p, &out("v.mp4"));
        assert_eq!(
            a,
            s(&[
                "-hide_banner", "-loglevel", "error", "-y",
                "-f", "rawvideo", "-pix_fmt", "rgb24", "-video_size", "960x540", "-framerate", "30", "-i", "pipe:0",
                "-loop", "1", "-i", "art/frame.png",
                "-filter_complex",
                "[0:v]hflip[base];[1:v]scale=960:540,format=rgba[ov];[base][ov]overlay=0:0:shortest=1,format=yuv420p[v]",
                "-map", "[v]",
                "-c:v", "libx264", "-preset", "veryfast", "-crf", "23", "-pix_fmt", "yuv420p", "-movflags", "+faststart",
                "-progress", "pipe:1", "-nostats",
                "out/v.mp4",
            ])
        );
    }

    #[test]
    fn video_audio_is_opt_in_and_dropped_for_slow_motion() {
        let p = VideoParams { audio_device: Some("Micrófono (USB)".into()), ..video() };
        let a = build_video_args(&p, &out("v.mp4"));
        let i = a.iter().position(|x| x == "audio=Micrófono (USB)").expect("audio input");
        assert_eq!(&a[i - 7..=i], &s(&["-f", "dshow", "-thread_queue_size", "512", "-t", "5", "-i", "audio=Micrófono (USB)"])[..]);
        assert!(a.windows(2).any(|w| w == ["-map", "0:v"]) && a.windows(2).any(|w| w == ["-map", "1:a"]));
        assert!(a.windows(2).any(|w| w == ["-c:a", "aac"]));
        let slow = VideoParams { slow_motion: Some(2.0), ..p };
        let a = build_video_args(&slow, &out("v.mp4"));
        assert!(!a.iter().any(|x| x.starts_with("audio=")), "audio is dropped for slow motion");
        let none = build_video_args(&video(), &out("v.mp4"));
        assert!(!none.iter().any(|x| x == "dshow"), "no audio by default");
    }

    #[test]
    fn video_with_overlay_and_audio_numbers_the_inputs_in_order() {
        let p = VideoParams { overlay: Some("o.png".into()), audio_device: Some("Mic".into()), ..video() };
        let a = build_video_args(&p, &out("v.mp4"));
        assert!(a.windows(2).any(|w| w == ["-map", "[v]"]));
        assert!(a.windows(2).any(|w| w == ["-map", "2:a"]));
    }

    #[test]
    fn gif_golden_vector() {
        let p = GifParams { in_fps: 10, fps: 10, width: 480, loop_count: 0, mirror: false };
        assert_eq!(
            build_gif_args(Path::new("tmp/job1"), &p, &out("g.gif")),
            s(&[
                "-hide_banner", "-loglevel", "error", "-y",
                "-framerate", "10", "-i", "tmp/job1/frame_%04d.jpg",
                "-filter_complex",
                "[0:v]fps=10,scale=480:-1:flags=lanczos,split[a][b];[a]palettegen=stats_mode=diff[p];[b][p]paletteuse=dither=bayer:bayer_scale=5:diff_mode=rectangle[v]",
                "-map", "[v]", "-loop", "0",
                "-progress", "pipe:1", "-nostats",
                "out/g.gif",
            ])
        );
    }

    #[test]
    fn gif_mirror_and_loop_options() {
        let p = GifParams { in_fps: 8, fps: 8, width: 320, loop_count: -1, mirror: true };
        let a = build_gif_args(Path::new("t"), &p, &out("g.gif"));
        assert!(a.iter().any(|x| x.starts_with("[0:v]hflip,fps=8,scale=320:-1")));
        assert!(a.windows(2).any(|w| w == ["-loop", "-1"]));
    }

    fn boom() -> BoomerangParams {
        BoomerangParams { frames: 16, fps: 12, width: 720, crf: 23, preset: "veryfast".into(), mirror: false }
    }

    #[test]
    fn boomerang_mp4_golden_vector_plays_forward_then_reversed_without_repeating_the_turn_frames() {
        assert_eq!(
            build_boomerang_mp4_args(Path::new("tmp/j"), &boom(), &out("b.mp4")),
            s(&[
                "-hide_banner", "-loglevel", "error", "-y",
                "-framerate", "12", "-i", "tmp/j/frame_%04d.jpg",
                "-filter_complex",
                "[0:v]scale=720:-2:flags=lanczos,split[f][t];[t]reverse,trim=start_frame=1:end_frame=15,setpts=PTS-STARTPTS[r];[f][r]concat=n=2:v=1:a=0,format=yuv420p[v]",
                "-map", "[v]",
                "-c:v", "libx264", "-preset", "veryfast", "-crf", "23", "-pix_fmt", "yuv420p", "-movflags", "+faststart",
                "-progress", "pipe:1", "-nostats",
                "out/b.mp4",
            ])
        );
    }

    #[test]
    fn boomerang_gif_reuses_the_ping_pong_graph_with_a_palette() {
        let p = BoomerangParams { mirror: true, ..boom() };
        let gif = GifParams { in_fps: 12, fps: 10, width: 720, loop_count: 0, mirror: true };
        let a = build_boomerang_gif_args(Path::new("t"), &p, &gif, &out("b.gif"));
        let g = a.iter().find(|x| x.starts_with("[0:v]")).unwrap();
        assert!(g.starts_with("[0:v]hflip,scale=720:-1:flags=lanczos,split[f][t];"));
        assert!(g.contains("concat=n=2:v=1:a=0,fps=10,split[a][b];[a]palettegen=stats_mode=diff[p];[b][p]paletteuse="));
        assert!(g.ends_with("[v]"));
        assert!(a.windows(2).any(|w| w == ["-loop", "0"]));
        assert!(!a.iter().any(|x| x == "libx264"));
    }

    #[test]
    fn helper_commands() {
        assert_eq!(build_list_devices_args(), s(&["-hide_banner", "-list_devices", "true", "-f", "dshow", "-i", "dummy"]));
        assert_eq!(build_version_args(), s(&["-hide_banner", "-version"]));
    }

    const DSHOW_REAL: &str = r#"[in#0 @ 000001ad163b8cc0] Could not enumerate video devices (or none found).
[in#0 @ 000001ad163b8cc0] "Conector AUX interno (Steam Streaming Speakers)" (audio)
[in#0 @ 000001ad163b8cc0]   Alternative name "@device_cm_{33D9A762-90C8-11D0-BD43-00A0C911CE86}\wave_{AD4A7333}"
[in#0 @ 000001ad163b8cc0] "Micrófono (Steam Streaming Microphone)" (audio)
[in#0 @ 000001ad163b8cc0]   Alternative name "@device_cm_{33D9A762-90C8-11D0-BD43-00A0C911CE86}\wave_{D14AA2DA}"
Error opening input file dummy.
"#;

    const DSHOW_OLD: &str = r#"[dshow @ 0000020b8e7d2b40] DirectShow video devices (some may be both video and audio devices)
[dshow @ 0000020b8e7d2b40]  "Integrated Camera"
[dshow @ 0000020b8e7d2b40]     Alternative name "@device_pnp_\\?\usb#vid_04f2"
[dshow @ 0000020b8e7d2b40] DirectShow audio devices
[dshow @ 0000020b8e7d2b40]  "Microphone Array (Realtek)"
[dshow @ 0000020b8e7d2b40]     Alternative name "@device_cm_{33D9A762}\wave_{1}"
dummy: Immediate exit requested
"#;

    #[test]
    fn dshow_parser_reads_the_typed_format_of_ffmpeg_8_and_skips_alternative_names() {
        let d = parse_dshow_devices(DSHOW_REAL);
        assert!(d.video.is_empty());
        assert_eq!(d.audio, vec!["Conector AUX interno (Steam Streaming Speakers)", "Micrófono (Steam Streaming Microphone)"]);
    }

    #[test]
    fn dshow_parser_reads_the_sectioned_format_of_older_builds() {
        let d = parse_dshow_devices(DSHOW_OLD);
        assert_eq!(d.video, vec!["Integrated Camera"]);
        assert_eq!(d.audio, vec!["Microphone Array (Realtek)"]);
    }

    #[test]
    fn dshow_parser_mixes_typed_lines_and_ignores_noise() {
        let text = "[dshow @ 0x1] \"Cam A\" (video)\n[dshow @ 0x1] \"Cam A mic\" (audio)\n[dshow @ 0x1] \"Capture\" (none)\nrandom line \"not a device\"\n";
        let d = parse_dshow_devices(text);
        assert_eq!((d.video, d.audio), (vec!["Cam A".to_string()], vec!["Cam A mic".to_string()]));
        assert_eq!(parse_dshow_devices(""), DshowDevices::default());
    }

    #[test]
    fn version_parser_handles_release_and_build_strings() {
        let v = parse_version("ffmpeg version 8.1-full_build-www.gyan.dev Copyright (c) 2000-2026").unwrap();
        assert_eq!((v.major, v.minor), (8, 1));
        let v = parse_version("ffmpeg version 6.0.1-static https://johnvansickle.com\nbuilt with gcc").unwrap();
        assert_eq!((v.major, v.minor), (6, 0));
        let v = parse_version("ffmpeg version n7.1.2 Copyright").unwrap();
        assert_eq!((v.major, v.minor), (7, 1));
        assert!(parse_version("ffmpeg version N-117000-gabcdef Copyright").is_none(), "git builds have no number");
        assert!(parse_version("not ffmpeg").is_none());
    }

    #[test]
    fn progress_lines_become_elapsed_milliseconds() {
        assert_eq!(parse_progress_line("out_time_us=1500000"), Some(1500));
        assert_eq!(parse_progress_line("out_time_ms=2500000"), Some(2500), "ffmpeg's out_time_ms is in microseconds");
        assert_eq!(parse_progress_line("out_time_us=N/A"), None);
        assert_eq!(parse_progress_line("frame=12"), None);
        assert_eq!(parse_progress_line("out_time_us=-9"), None);
    }
}
