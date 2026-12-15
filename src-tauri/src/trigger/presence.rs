//! Software presence detection from the preview frames the Rust side already decodes.
//!
//! Pipeline per analysed frame (rate-limited, default 10 Hz): downscale to a 64x36 grayscale grid ->
//! difference against an exponential background model -> subtract the median difference (global
//! lighting changes shift every pixel equally, a person does not) -> score = fraction of region-of-interest
//! cells that still changed. A hysteresis state machine turns the score into one trigger per person:
//! the score must stay above `on` for `dwell`, the person must leave (score below `off` for `leave`)
//! before another trigger is possible, and a cooldown spaces triggers apart.
//!
//! Limits (by design, this is a cheap detector): a person covering most of the ROI with a uniform
//! brightness shift is partly absorbed by the median, and clothing the same brightness as the
//! background is invisible. Use a physical sensor when that matters.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

use super::{TriggerKind, TriggerMessage, TriggerSink};
use crate::capture::service::FrameTap;
use crate::capture::Frame;

pub const GRID_W: usize = 64;
pub const GRID_H: usize = 36;
const CELLS: usize = GRID_W * GRID_H;

/// Background learning rate per analysed frame while nobody is around and the scene is quiet.
const ALPHA_IDLE: f32 = 0.05;
/// Slow absorption of a static change (a moved chair) while no candidate is being tracked.
const ALPHA_DRIFT: f32 = 0.01;
/// A "person" standing this long is treated as part of the scene: the model re-baselines.
const MAX_HOLD_MS: u64 = 120_000;
const SCORE_EVERY_MS: u64 = 200;

/// Region of interest as fractions of the frame (0..1), in the orientation the operator sees.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Roi {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Roi {
    pub const FULL: Roi = Roi { x: 0.0, y: 0.0, w: 1.0, h: 1.0 };

    pub fn is_valid(&self) -> bool {
        let ok = |v: f32| v.is_finite();
        ok(self.x) && ok(self.y) && ok(self.w) && ok(self.h)
            && self.x >= 0.0
            && self.y >= 0.0
            && self.w >= 0.05
            && self.h >= 0.05
            && self.x + self.w <= 1.0001
            && self.y + self.h <= 1.0001
    }

    fn flipped(&self) -> Roi {
        Roi { x: 1.0 - self.x - self.w, ..*self }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PresenceConfig {
    /// 0 (needs a big change) ..= 100 (reacts to small ones).
    pub sensitivity: u32,
    pub roi: Roi,
    /// The operator sees a mirrored preview; frames arrive unmirrored, so the ROI is flipped.
    pub mirror: bool,
    pub dwell_ms: u64,
    pub leave_ms: u64,
    pub cooldown_ms: u64,
    pub min_interval_ms: u64,
}

impl Default for PresenceConfig {
    fn default() -> Self {
        Self { sensitivity: 50, roi: Roi::FULL, mirror: false, dwell_ms: 800, leave_ms: 3_000, cooldown_ms: 10_000, min_interval_ms: 100 }
    }
}

impl PresenceConfig {
    /// Fraction of ROI cells that must change to count as presence.
    pub fn on_fraction(&self) -> f32 {
        0.25 - 0.23 * (self.sensitivity.min(100) as f32 / 100.0)
    }

    pub fn off_fraction(&self) -> f32 {
        self.on_fraction() * 0.5
    }

    /// Per-cell brightness change (0..255) that counts as "changed". Above sensor noise at every sensitivity.
    pub fn pixel_threshold(&self) -> f32 {
        40.0 - 25.0 * (self.sensitivity.min(100) as f32 / 100.0)
    }
}

/// Area-samples an RGB frame into a `GRID_W x GRID_H` grayscale grid (at most 4x4 samples per cell).
/// Returns `false` when the frame is empty or shorter than its dimensions claim.
pub fn downscale_gray(width: u32, height: u32, rgb: &[u8], out: &mut [u8]) -> bool {
    let (w, h) = (width as usize, height as usize);
    if w == 0 || h == 0 || out.len() != CELLS || rgb.len() < w * h * 3 {
        return false;
    }
    for gy in 0..GRID_H {
        let y0 = gy * h / GRID_H;
        let y1 = ((gy + 1) * h / GRID_H).max(y0 + 1).min(h);
        let sy = ((y1 - y0) / 4).max(1);
        for gx in 0..GRID_W {
            let x0 = gx * w / GRID_W;
            let x1 = ((gx + 1) * w / GRID_W).max(x0 + 1).min(w);
            let sx = ((x1 - x0) / 4).max(1);
            let (mut sum, mut n) = (0u32, 0u32);
            let mut y = y0;
            while y < y1 {
                let mut x = x0;
                while x < x1 {
                    let i = (y * w + x) * 3;
                    sum += (77 * rgb[i] as u32 + 150 * rgb[i + 1] as u32 + 29 * rgb[i + 2] as u32) >> 8;
                    n += 1;
                    x += sx;
                }
                y += sy;
            }
            out[gy * GRID_W + gx] = (sum / n.max(1)) as u8;
        }
    }
    true
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PresenceUpdate {
    /// Fraction (0..1) of ROI cells that changed.
    pub score: f32,
    pub present: bool,
    pub triggered: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum State {
    Absent,
    /// Score crossed `on` at `since`; waiting out the dwell time.
    Candidate { since: u64 },
    /// A person is there. `quiet_since` is when the score last dropped below `off`.
    Present { since: u64, quiet_since: Option<u64> },
}

pub struct PresenceDetector {
    config: PresenceConfig,
    /// Inclusive-exclusive cell bounds of the ROI: (x0, x1, y0, y1).
    roi: (usize, usize, usize, usize),
    bg: Option<Vec<f32>>,
    state: State,
    last_trigger: Option<u64>,
    last_analyzed: Option<u64>,
    scratch: Vec<f32>,
    gray: Vec<u8>,
}

impl PresenceDetector {
    pub fn new(config: PresenceConfig) -> Self {
        let roi = Self::roi_cells(&config);
        Self { config, roi, bg: None, state: State::Absent, last_trigger: None, last_analyzed: None, scratch: Vec::with_capacity(CELLS), gray: vec![0; CELLS] }
    }

    fn roi_cells(config: &PresenceConfig) -> (usize, usize, usize, usize) {
        let roi = if config.mirror { config.roi.flipped() } else { config.roi };
        let clamp = |v: f32, max: usize| ((v.max(0.0) * max as f32).round() as usize).min(max);
        let x0 = clamp(roi.x, GRID_W).min(GRID_W - 1);
        let y0 = clamp(roi.y, GRID_H).min(GRID_H - 1);
        let x1 = clamp(roi.x + roi.w, GRID_W).max(x0 + 1);
        let y1 = clamp(roi.y + roi.h, GRID_H).max(y0 + 1);
        (x0, x1, y0, y1)
    }

    pub fn is_present(&self) -> bool {
        matches!(self.state, State::Present { .. })
    }

    /// Rate-limited entry point for decoded preview frames. `None` when the frame was skipped.
    pub fn process_frame(&mut self, width: u32, height: u32, rgb: &[u8], now_ms: u64) -> Option<PresenceUpdate> {
        if self.last_analyzed.is_some_and(|t| now_ms.saturating_sub(t) < self.config.min_interval_ms) {
            return None;
        }
        let mut gray = std::mem::take(&mut self.gray);
        let ok = downscale_gray(width, height, rgb, &mut gray);
        let update = ok.then(|| self.process_gray(&gray, now_ms));
        self.gray = gray;
        update
    }

    /// Analyses an already downscaled `GRID_W x GRID_H` grayscale grid.
    pub fn process_gray(&mut self, gray: &[u8], now_ms: u64) -> PresenceUpdate {
        self.last_analyzed = Some(now_ms);
        if gray.len() != CELLS {
            return PresenceUpdate { score: 0.0, present: self.is_present(), triggered: false };
        }
        if self.bg.is_none() {
            self.bg = Some(gray.iter().map(|&v| f32::from(v)).collect());
            return PresenceUpdate { score: 0.0, present: false, triggered: false };
        }
        let bg = self.bg.as_mut().expect("background was just initialised");

        let score = score_against(bg, gray, self.roi, self.config.pixel_threshold(), &mut self.scratch);
        let (on, off) = (self.config.on_fraction(), self.config.off_fraction());
        let mut triggered = false;

        self.state = match self.state {
            State::Absent if score >= on => State::Candidate { since: now_ms },
            State::Absent => State::Absent,
            State::Candidate { .. } if score < off => State::Absent,
            State::Candidate { since } if score >= on && now_ms.saturating_sub(since) >= self.config.dwell_ms => {
                let ready = self.last_trigger.is_none_or(|t| now_ms.saturating_sub(t) >= self.config.cooldown_ms);
                if ready {
                    self.last_trigger = Some(now_ms);
                    triggered = true;
                }
                // During the cooldown the person is still registered as present, silently:
                // they must leave before anyone can trigger again.
                State::Present { since: now_ms, quiet_since: None }
            }
            State::Candidate { since } => State::Candidate { since },
            State::Present { since, .. } if now_ms.saturating_sub(since) >= MAX_HOLD_MS => {
                // Something permanent changed: adopt the current scene as the new background.
                bg.iter_mut().zip(gray).for_each(|(b, &g)| *b = f32::from(g));
                State::Absent
            }
            State::Present { since, quiet_since } => {
                if score < off {
                    let q = quiet_since.unwrap_or(now_ms);
                    if now_ms.saturating_sub(q) >= self.config.leave_ms {
                        State::Absent
                    } else {
                        State::Present { since, quiet_since: Some(q) }
                    }
                } else {
                    State::Present { since, quiet_since: None }
                }
            }
        };

        // Learn the scene only while nobody is being tracked; a frozen model has no "ghost" of a person.
        let alpha = match self.state {
            State::Absent if score < off => ALPHA_IDLE,
            State::Absent => ALPHA_DRIFT,
            _ => 0.0,
        };
        if alpha > 0.0 {
            bg.iter_mut().zip(gray).for_each(|(b, &g)| *b += alpha * (f32::from(g) - *b));
        }
        PresenceUpdate { score, present: self.is_present(), triggered }
    }
}

fn score_against(bg: &[f32], gray: &[u8], roi: (usize, usize, usize, usize), threshold: f32, scratch: &mut Vec<f32>) -> f32 {
    let (x0, x1, y0, y1) = roi;
    scratch.clear();
    for y in y0..y1 {
        for x in x0..x1 {
            let i = y * GRID_W + x;
            scratch.push(f32::from(gray[i]) - bg[i]);
        }
    }
    let n = scratch.len();
    if n == 0 {
        return 0.0;
    }
    let mid = n / 2;
    let (_, median, _) = scratch.select_nth_unstable_by(mid, |a, b| a.total_cmp(b));
    let median = *median;
    let changed = scratch.iter().filter(|d| (**d - median).abs() > threshold).count();
    changed as f32 / n as f32
}

/// Feeds preview frames into a detector and pushes results to the UI.
pub struct PresenceTap {
    detector: Mutex<PresenceDetector>,
    sink: Arc<dyn TriggerSink>,
    clock: Arc<dyn Fn() -> u64 + Send + Sync>,
    scores: AtomicBool,
    last_score_at: AtomicU64,
}

impl PresenceTap {
    pub fn new(config: PresenceConfig, sink: Arc<dyn TriggerSink>, clock: Arc<dyn Fn() -> u64 + Send + Sync>) -> Self {
        Self { detector: Mutex::new(PresenceDetector::new(config)), sink, clock, scores: AtomicBool::new(false), last_score_at: AtomicU64::new(0) }
    }

    /// Scores are only streamed while the diagnostics view is open.
    pub fn set_scores(&self, on: bool) {
        self.scores.store(on, Ordering::SeqCst);
    }
}

impl FrameTap for PresenceTap {
    fn on_frame(&self, frame: &Frame) {
        let now = (self.clock)();
        let update = self.detector.lock().unwrap_or_else(|p| p.into_inner()).process_frame(frame.width, frame.height, &frame.rgb, now);
        let Some(u) = update else { return };
        if u.triggered {
            self.sink.emit(TriggerMessage::Trigger { source: TriggerKind::Presence, at: now, detail: None });
        }
        if self.scores.load(Ordering::SeqCst) && now.saturating_sub(self.last_score_at.load(Ordering::SeqCst)) >= SCORE_EVERY_MS {
            self.last_score_at.store(now, Ordering::SeqCst);
            self.sink.emit(TriggerMessage::Score { score: u.score, present: u.present });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::trigger::fake::CollectSink;

    const STEP: u64 = 100;

    struct Scene {
        seed: u32,
        noise: i32,
    }

    impl Scene {
        fn new(noise: i32) -> Self {
            Self { seed: 12345, noise }
        }

        fn rand(&mut self) -> i32 {
            self.seed = self.seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            ((self.seed >> 16) as i32 % (2 * self.noise + 1)) - self.noise
        }

        /// Textured empty room, optionally with a bright rectangle (a person) and a global brightness offset.
        fn frame(&mut self, person: Option<(usize, usize, usize, usize)>, offset: i32) -> Vec<u8> {
            let mut g = vec![0u8; CELLS];
            for y in 0..GRID_H {
                for x in 0..GRID_W {
                    let mut v = 90 + ((x * 2 + y * 3) % 30) as i32 + offset + self.rand();
                    if let Some((x0, x1, y0, y1)) = person {
                        if x >= x0 && x < x1 && y >= y0 && y < y1 {
                            v += 70;
                        }
                    }
                    g[y * GRID_W + x] = v.clamp(0, 255) as u8;
                }
            }
            g
        }
    }

    const BODY: (usize, usize, usize, usize) = (20, 40, 8, 28); // 20x20 cells = 17% of the grid

    /// Runs `seconds` of the same situation and returns the trigger times.
    fn run(det: &mut PresenceDetector, scene: &mut Scene, t: &mut u64, seconds: f32, person: Option<(usize, usize, usize, usize)>, offset: i32) -> Vec<u64> {
        let mut triggers = Vec::new();
        for _ in 0..(seconds * 1000.0) as u64 / STEP {
            let f = scene.frame(person, offset);
            if det.process_gray(&f, *t).triggered {
                triggers.push(*t);
            }
            *t += STEP;
        }
        triggers
    }

    fn detector(f: impl FnOnce(&mut PresenceConfig)) -> PresenceDetector {
        let mut c = PresenceConfig { dwell_ms: 800, leave_ms: 2_000, cooldown_ms: 8_000, ..Default::default() };
        f(&mut c);
        PresenceDetector::new(c)
    }

    #[test]
    fn an_empty_noisy_room_never_triggers() {
        let mut det = detector(|c| c.sensitivity = 100);
        let (mut scene, mut t) = (Scene::new(6), 0);
        assert!(run(&mut det, &mut scene, &mut t, 30.0, None, 0).is_empty());
        assert!(!det.is_present());
    }

    #[test]
    fn a_person_appearing_triggers_once_after_the_dwell_time() {
        let mut det = detector(|_| {});
        let (mut scene, mut t) = (Scene::new(4), 0);
        run(&mut det, &mut scene, &mut t, 1.0, None, 0);
        let appeared = t;
        let triggers = run(&mut det, &mut scene, &mut t, 5.0, Some(BODY), 0);
        assert_eq!(triggers.len(), 1);
        assert!(triggers[0] - appeared >= 800, "not before the dwell time");
        assert!(triggers[0] - appeared <= 1_200);
        assert!(det.is_present());
    }

    #[test]
    fn a_person_who_stays_a_long_time_does_not_retrigger() {
        let mut det = detector(|c| c.cooldown_ms = 1_000);
        let (mut scene, mut t) = (Scene::new(4), 0);
        run(&mut det, &mut scene, &mut t, 1.0, None, 0);
        let triggers = run(&mut det, &mut scene, &mut t, 100.0, Some(BODY), 0);
        assert_eq!(triggers.len(), 1);
    }

    #[test]
    fn leaving_then_returning_after_the_cooldown_triggers_again() {
        let mut det = detector(|_| {});
        let (mut scene, mut t) = (Scene::new(4), 0);
        run(&mut det, &mut scene, &mut t, 1.0, None, 0);
        assert_eq!(run(&mut det, &mut scene, &mut t, 3.0, Some(BODY), 0).len(), 1);
        run(&mut det, &mut scene, &mut t, 3.0, None, 0);
        assert!(!det.is_present(), "they left");
        // Back within the cooldown (8 s since the first trigger): registered silently, no trigger.
        assert!(run(&mut det, &mut scene, &mut t, 2.0, Some(BODY), 0).is_empty());
        assert!(det.is_present());
        run(&mut det, &mut scene, &mut t, 3.0, None, 0);
        // Cooldown over: a new guest triggers.
        assert_eq!(run(&mut det, &mut scene, &mut t, 3.0, Some(BODY), 0).len(), 1);
    }

    #[test]
    fn someone_walking_past_faster_than_the_dwell_time_is_ignored() {
        let mut det = detector(|_| {});
        let (mut scene, mut t) = (Scene::new(4), 0);
        run(&mut det, &mut scene, &mut t, 1.0, None, 0);
        assert!(run(&mut det, &mut scene, &mut t, 0.5, Some(BODY), 0).is_empty());
        assert!(run(&mut det, &mut scene, &mut t, 5.0, None, 0).is_empty());
        assert!(!det.is_present());
    }

    #[test]
    fn lighting_flicker_is_not_presence() {
        let mut det = detector(|c| c.sensitivity = 80);
        let (mut scene, mut t) = (Scene::new(4), 0);
        run(&mut det, &mut scene, &mut t, 1.0, None, 0);
        let mut triggers = 0;
        for i in 0..200 {
            let offset = if i % 2 == 0 { 45 } else { -30 };
            let f = scene.frame(None, offset);
            triggers += usize::from(det.process_gray(&f, t).triggered);
            t += STEP;
        }
        assert_eq!(triggers, 0);
    }

    #[test]
    fn a_slow_global_brightness_drift_is_ignored() {
        let mut det = detector(|c| c.sensitivity = 80);
        let (mut scene, mut t) = (Scene::new(4), 0);
        run(&mut det, &mut scene, &mut t, 1.0, None, 0);
        let mut triggers = 0;
        for i in 0..300 {
            let f = scene.frame(None, i / 5);
            triggers += usize::from(det.process_gray(&f, t).triggered);
            t += STEP;
        }
        assert_eq!(triggers, 0);
    }

    #[test]
    fn sensitivity_decides_whether_a_small_object_counts() {
        let small = (10, 18, 10, 18); // 64 cells = 2.8%
        let outcome = |sens: u32| {
            let mut det = detector(|c| c.sensitivity = sens);
            let (mut scene, mut t) = (Scene::new(3), 0);
            run(&mut det, &mut scene, &mut t, 1.0, None, 0);
            run(&mut det, &mut scene, &mut t, 4.0, Some(small), 0).len()
        };
        assert_eq!(outcome(100), 1);
        assert_eq!(outcome(50), 0);
        assert_eq!(outcome(0), 0);
    }

    #[test]
    fn only_motion_inside_the_roi_counts() {
        let left_half = Roi { x: 0.0, y: 0.0, w: 0.5, h: 1.0 };
        let outcome = |person: (usize, usize, usize, usize)| {
            let mut det = detector(|c| c.roi = left_half);
            let (mut scene, mut t) = (Scene::new(3), 0);
            run(&mut det, &mut scene, &mut t, 1.0, None, 0);
            run(&mut det, &mut scene, &mut t, 4.0, Some(person), 0).len()
        };
        assert_eq!(outcome((40, 60, 8, 28)), 0, "right side of the frame is outside the ROI");
        assert_eq!(outcome((2, 22, 4, 28)), 1);
    }

    #[test]
    fn the_roi_is_flipped_when_the_preview_is_mirrored() {
        let left_half = Roi { x: 0.0, y: 0.0, w: 0.5, h: 1.0 };
        let mut det = detector(|c| {
            c.roi = left_half;
            c.mirror = true;
        });
        let (mut scene, mut t) = (Scene::new(3), 0);
        run(&mut det, &mut scene, &mut t, 1.0, None, 0);
        // The operator's left is the camera's right.
        assert_eq!(run(&mut det, &mut scene, &mut t, 4.0, Some((44, 60, 6, 30)), 0).len(), 1);
    }

    #[test]
    fn a_permanent_scene_change_is_eventually_absorbed() {
        let mut det = detector(|c| c.cooldown_ms = 1_000);
        let (mut scene, mut t) = (Scene::new(3), 0);
        run(&mut det, &mut scene, &mut t, 1.0, None, 0);
        assert_eq!(run(&mut det, &mut scene, &mut t, 130.0, Some(BODY), 0).len(), 1);
        assert!(!det.is_present(), "after the hold limit the scene is the new normal");
    }

    #[test]
    fn downscale_averages_blocks_and_rejects_bad_frames() {
        let (w, h) = (1280usize, 720usize);
        let mut rgb = vec![255u8; w * h * 3];
        for y in 0..h {
            for x in 0..w / 2 {
                let i = (y * w + x) * 3;
                rgb[i..i + 3].copy_from_slice(&[0, 0, 0]);
            }
        }
        let mut out = vec![0u8; CELLS];
        assert!(downscale_gray(w as u32, h as u32, &rgb, &mut out));
        assert_eq!(out[5 * GRID_W + 3], 0);
        assert_eq!(out[5 * GRID_W + 60], 255);
        assert!(!downscale_gray(w as u32, h as u32, &rgb[..100], &mut out));
        assert!(!downscale_gray(0, 0, &[], &mut out));
    }

    #[test]
    fn process_frame_is_rate_limited() {
        let mut det = detector(|c| c.min_interval_ms = 100);
        let rgb = vec![128u8; 64 * 36 * 3];
        assert!(det.process_frame(64, 36, &rgb, 1_000).is_some());
        assert!(det.process_frame(64, 36, &rgb, 1_050).is_none());
        assert!(det.process_frame(64, 36, &rgb, 1_100).is_some());
        assert!(det.process_frame(64, 36, &rgb[..10], 2_000).is_none(), "a truncated frame is skipped, not a panic");
    }

    #[test]
    fn roi_validation() {
        assert!(Roi::FULL.is_valid());
        assert!(!Roi { x: 0.6, y: 0.0, w: 0.6, h: 1.0 }.is_valid());
        assert!(!Roi { x: 0.0, y: 0.0, w: 0.0, h: 1.0 }.is_valid());
        assert!(!Roi { x: f32::NAN, y: 0.0, w: 1.0, h: 1.0 }.is_valid());
    }

    #[test]
    fn the_tap_pushes_a_trigger_and_throttled_scores() {
        let sink = Arc::new(CollectSink::default());
        let now = Arc::new(AtomicU64::new(0));
        let n = now.clone();
        let tap = PresenceTap::new(PresenceConfig { dwell_ms: 300, ..Default::default() }, sink.clone(), Arc::new(move || n.load(Ordering::SeqCst)));
        tap.set_scores(true);
        let empty = Frame { width: 64, height: 36, rgb: vec![60; 64 * 36 * 3] };
        let mut full = empty.clone();
        for y in 6..30 {
            for x in 16..48 {
                let i = (y * 64 + x) * 3;
                full.rgb[i..i + 3].copy_from_slice(&[200, 200, 200]);
            }
        }
        for step in 0..30u64 {
            now.store(step * 100, Ordering::SeqCst);
            tap.on_frame(if step < 5 { &empty } else { &full });
        }
        let all = sink.all();
        assert_eq!(sink.triggers(), vec![(TriggerKind::Presence, 800)]);
        let scores = all.iter().filter(|m| matches!(m, TriggerMessage::Score { .. })).count();
        assert!((14..=16).contains(&scores), "about one score per 200 ms, got {scores}");
    }
}
