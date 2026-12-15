//! GIF size-cap retry planning. Pure: the worker encodes, measures the file and asks what to try next.

/// Smallest width worth producing; below this a GIF stops being useful.
pub const MIN_WIDTH: u32 = 160;
pub const MIN_FPS: u32 = 6;
pub const MAX_ATTEMPTS: u32 = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Attempt {
    pub width: u32,
    pub fps: u32,
}

/// What to try after `attempt_no` (1-based) produced `size` bytes against `max_bytes`.
/// `None` means stop: either the file fits, or there is nothing left to shrink / no attempts left.
pub fn next_attempt(current: Attempt, size: u64, max_bytes: u64, attempt_no: u32) -> Option<Attempt> {
    if size <= max_bytes || attempt_no >= MAX_ATTEMPTS {
        return None;
    }
    // GIF size scales roughly with pixel count, i.e. with width^2; aim a bit under the target.
    let ratio = (max_bytes as f64 / size as f64).sqrt() * 0.92;
    let factor = ratio.clamp(0.5, 0.9);
    let width = (((f64::from(current.width) * factor) / 2.0).round() as u32 * 2).max(MIN_WIDTH);
    // From the second retry on, frames are dropped too (cheaper than shrinking further).
    let fps = if attempt_no >= 2 { (current.fps * 3 / 4).max(MIN_FPS) } else { current.fps };
    let next = Attempt { width: width.min(current.width), fps: fps.min(current.fps) };
    (next != current).then_some(next)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MB: u64 = 1024 * 1024;

    fn a(width: u32, fps: u32) -> Attempt {
        Attempt { width, fps }
    }

    #[test]
    fn stops_when_the_file_fits() {
        assert_eq!(next_attempt(a(480, 10), 8 * MB, 8 * MB, 1), None);
        assert_eq!(next_attempt(a(480, 10), MB, 8 * MB, 1), None);
    }

    #[test]
    fn shrinks_the_width_in_proportion_to_the_overshoot() {
        // 4x too big -> sqrt(1/4)*0.92 = 0.46, clamped to 0.5.
        assert_eq!(next_attempt(a(480, 10), 32 * MB, 8 * MB, 1), Some(a(240, 10)));
        // 1.2x too big -> ~0.84.
        let n = next_attempt(a(480, 10), 9 * MB + 600_000, 8 * MB, 1).unwrap();
        assert!(n.width < 480 && n.width > 380 && n.width % 2 == 0, "{n:?}");
        assert_eq!(n.fps, 10, "the first retry only shrinks");
    }

    #[test]
    fn later_retries_also_drop_frames_but_never_below_the_floor() {
        assert_eq!(next_attempt(a(480, 12), 20 * MB, 8 * MB, 2).unwrap().fps, 9);
        assert_eq!(next_attempt(a(480, 7), 20 * MB, 8 * MB, 3).unwrap().fps, MIN_FPS);
    }

    #[test]
    fn gives_up_at_the_floor_and_after_the_attempt_budget() {
        assert_eq!(next_attempt(a(MIN_WIDTH, MIN_FPS), 20 * MB, 8 * MB, 1), None);
        assert_eq!(next_attempt(a(480, 10), 20 * MB, 8 * MB, MAX_ATTEMPTS), None);
    }

    #[test]
    fn always_converges_within_the_budget() {
        let (mut cur, mut n) = (a(1280, 15), 1u32);
        let mut size = 40 * MB;
        while let Some(next) = next_attempt(cur, size, 8 * MB, n) {
            // Model: size proportional to width^2 * fps.
            size = (size as f64 * (f64::from(next.width) / f64::from(cur.width)).powi(2) * f64::from(next.fps) / f64::from(cur.fps)) as u64;
            cur = next;
            n += 1;
            assert!(n <= MAX_ATTEMPTS);
        }
        assert!(size <= 8 * MB || n >= MAX_ATTEMPTS || cur.width == MIN_WIDTH);
    }
}
