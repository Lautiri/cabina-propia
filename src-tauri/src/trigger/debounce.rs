//! Quiet-period debouncer: an event is accepted only when nothing happened in the previous
//! `window_ms`. Rejected events still extend the quiet period, so contact chatter and a held key
//! (OS auto-repeat) collapse into a single trigger.

#[derive(Debug, Clone)]
pub struct Debouncer {
    window_ms: u64,
    last: Option<u64>,
}

impl Debouncer {
    pub fn new(window_ms: u64) -> Self {
        Self { window_ms, last: None }
    }

    pub fn accept(&mut self, now_ms: u64) -> bool {
        let ok = match self.last {
            // A clock that moves backwards is treated as "just now": never accept.
            Some(last) => now_ms.saturating_sub(last) >= self.window_ms && now_ms >= last,
            None => true,
        };
        self.last = Some(self.last.map_or(now_ms, |l| l.max(now_ms)));
        ok
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_event_is_accepted() {
        assert!(Debouncer::new(300).accept(1_000));
    }

    #[test]
    fn bounce_burst_collapses_to_one() {
        let mut d = Debouncer::new(300);
        let accepted: Vec<bool> = [0, 5, 12, 40, 90, 150].iter().map(|&t| d.accept(t)).collect();
        assert_eq!(accepted, vec![true, false, false, false, false, false]);
    }

    #[test]
    fn held_key_repeating_faster_than_the_window_never_retriggers() {
        let mut d = Debouncer::new(300);
        let accepted = (0..100).map(|i| d.accept(i * 30)).filter(|&a| a).count();
        assert_eq!(accepted, 1);
    }

    #[test]
    fn presses_far_apart_are_both_accepted() {
        let mut d = Debouncer::new(300);
        assert!(d.accept(0));
        assert!(d.accept(300));
        assert!(!d.accept(500));
        assert!(d.accept(900));
    }

    #[test]
    fn backwards_clock_never_accepts_and_never_panics() {
        let mut d = Debouncer::new(100);
        assert!(d.accept(5_000));
        assert!(!d.accept(4_000));
        assert!(!d.accept(5_050));
        assert!(d.accept(5_200));
    }
}
