//! When a picture is drawn, compared to the ticks of the game.

use std::time::{Duration, Instant};

/// Ticks never arrive exactly on time. Pictures shall move evenly anyway, so this follows the ticks slowly instead of
/// jumping with each of them.
pub struct Clock {
    /// From one tick to the next.
    length: Duration,
    /// When the last tick should have arrived.
    tick: Instant,
}

impl Clock {
    pub fn new(ticks_per_second: u32, now: Instant) -> Clock {
        Clock { length: Duration::from_secs(1) / ticks_per_second.max(1), tick: now }
    }

    /// The next tick is there.
    pub fn tick(&mut self, now: Instant) {
        let expected = self.tick + self.length;
        let (late, early) = (now.saturating_duration_since(expected), expected.saturating_duration_since(now));
        self.tick = if late.max(early) > self.length / 2 {
            // The game stood still, or it was started again.
            now
        } else {
            expected + late / 8 - early / 8
        };
    }

    /// How far a picture at this moment is on the way from the tick before the last one to the last one. From 0 to 1.
    pub fn blend(&self, now: Instant) -> f32 {
        now.saturating_duration_since(self.tick).div_duration_f32(self.length).min(1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TICK: Duration = Duration::from_micros(16_666);

    #[test]
    fn pictures_move_evenly_between_uneven_ticks() {
        let start = Instant::now();
        let mut clock = Clock::new(60, start);
        // Two milliseconds too early and too late, in turns.
        for n in 1..200u32 {
            let early = if n % 2 == 0 { 2 } else { 0 };
            clock.tick(start + TICK * n + Duration::from_millis(2) - Duration::from_millis(early));
            let quarter = clock.blend(start + TICK * n + Duration::from_millis(1) + TICK / 4);
            assert!(n < 20 || (quarter - 0.25).abs() < 0.03, "tick {n}: {quarter}");
        }
    }

    #[test]
    fn a_pause_begins_again() {
        let start = Instant::now();
        let mut clock = Clock::new(30, start);
        assert_eq!(clock.blend(start), 0.0);
        assert_eq!(clock.blend(start + TICK * 60), 1.0);
        let later = start + Duration::from_secs(5);
        clock.tick(later);
        assert_eq!(clock.blend(later), 0.0);
        assert!((clock.blend(later + TICK) - 0.5).abs() < 0.01);
    }
}
