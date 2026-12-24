//! What the player wants, from whatever they hold in their hands. No operating system here, so tests can press keys
//! that do not exist.

use std::f64::consts::{PI, TAU};
use std::time::Instant;

pub use game_interface::buttons;

/// Directions of walking, in the same number as the [`buttons`], which use the lower half.
pub mod walk {
    pub const RIGHT: u32 = 1 << 16;
    pub const LEFT: u32 = 1 << 17;
    pub const FORWARD: u32 = 1 << 18;
    pub const BACK: u32 = 1 << 19;
}
const BUTTONS: u32 = 0xFFFF;

/// What each key means, by its place on the keyboard and not by the letter on it. The names are those of an American
/// keyboard, like in [`tool::Event::Key`](crate::tool::Event::Key). The place in this list is the source for
/// [`Controls::press`].
pub const KEYS: [(&str, u32); 17] = [
    ("KeyW", walk::FORWARD),
    ("KeyS", walk::BACK),
    ("KeyA", walk::LEFT),
    ("KeyD", walk::RIGHT),
    ("ArrowUp", walk::FORWARD),
    ("ArrowDown", walk::BACK),
    ("ArrowLeft", walk::LEFT),
    ("ArrowRight", walk::RIGHT),
    ("Space", buttons::JUMP),
    ("ShiftLeft", buttons::RUN),
    ("ShiftRight", buttons::RUN),
    ("KeyE", buttons::USE),
    ("KeyF", buttons::USE),
    ("Digit1", buttons::ONE),
    ("Digit2", buttons::TWO),
    ("Digit3", buttons::THREE),
    ("Digit4", buttons::FOUR),
];
/// The left and the right button of a mouse. As sources, they come after the keys.
pub const MICE: [u32; 2] = [buttons::FIRST, buttons::SECOND];
/// Radians for one step of the mouse. At 800 steps per inch, a hand's width turns the player around once.
pub const MOUSE: f64 = 0.0022;

/// So many keys and buttons can be held at once, counted over all devices.
pub const SOURCES: usize = 64;
/// One of them belongs to no device. Tools that measure press it.
pub const TOOL: usize = SOURCES - 1;
/// How far somebody can look up and down, in radians. Straight up has no direction.
pub const MOST_UP: f64 = 1.55;
/// Sticks never rest exactly in the middle.
const DEAD: f32 = 0.15;
/// Radians per second of a stick that is held to the side, and up or down.
const STICK_SPEED: [f64; 2] = [3.2, 2.0];

/// One of the two sticks of a gamepad.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stick {
    Walk,
    Look,
}

/// What a game hears about its player in one tick. The meaning of the axes is written in
/// `contracts/docs/game-interface.md`, "Input".
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Actions {
    pub buttons: u32,
    pub axes: [f32; 4],
    /// When the first of the keys went down that the last tick did not know. For measurements.
    pub pressed: Option<Instant>,
}

/// The state of all keys, buttons and sticks, and where the player looks.
#[derive(Clone, Debug)]
pub struct Controls {
    /// What each held key means. Zero if it is up.
    held: [u32; SOURCES],
    /// Pressed since the last tick, even if it is up again.
    fresh: u32,
    /// When the first of these went down.
    pressed: Option<Instant>,
    sticks: [[f32; 2]; 2],
    angle: f64,
    up: f64,
    /// Until here the turning of the stick is counted.
    turned: Instant,
}

impl Controls {
    pub fn new(now: Instant) -> Controls {
        let (held, sticks) = ([0; SOURCES], [[0.0; 2]; 2]);
        Controls { held, fresh: 0, pressed: None, sticks, angle: 0.0, up: 0.0, turned: now }
    }

    /// A key goes down. `source` says which one, so that two keys with one meaning do not disturb each other.
    pub fn press(&mut self, source: usize, means: u32, now: Instant) {
        if let Some(held) = self.held.get_mut(source) {
            // A held key is reported again and again. That is no new press.
            if *held != means {
                self.fresh |= means;
                self.pressed.get_or_insert(now);
            }
            *held = means;
        }
    }

    pub fn release(&mut self, source: usize) {
        if let Some(held) = self.held.get_mut(source) {
            *held = 0;
        }
    }

    /// Nobody holds anything any more. Where the player looks stays.
    pub fn release_all(&mut self, now: Instant) {
        self.turn_with_stick(now);
        (self.held, self.fresh, self.sticks) = ([0; SOURCES], 0, [[0.0; 2]; 2]);
        self.pressed = None;
    }

    /// The player looks further to the right and down, in radians.
    pub fn turn(&mut self, right: f64, down: f64) {
        if !(right.is_finite() && down.is_finite()) {
            return;
        }
        // Counter-clockwise seen from above is to the left.
        self.angle = (self.angle - right + PI).rem_euclid(TAU) - PI;
        self.up = (self.up - down).clamp(-MOST_UP, MOST_UP);
    }

    /// A stick has another position. Right and up are positive, and 1 is as far as it goes.
    pub fn stick(&mut self, which: Stick, x: f32, y: f32, now: Instant) {
        self.turn_with_stick(now);
        let length = x.hypot(y);
        let by = if length > DEAD { ((length - DEAD) / (1.0 - DEAD)).min(1.0) / length } else { 0.0 };
        let place = [x * by, y * by];
        self.sticks[which as usize] = if place.iter().all(|v| v.is_finite()) { place } else { [0.0; 2] };
    }

    fn turn_with_stick(&mut self, now: Instant) {
        let seconds = now.saturating_duration_since(self.turned).as_secs_f64();
        self.turned = self.turned.max(now);
        // Slow near the middle, for aiming.
        let [x, y] = self.sticks[Stick::Look as usize].map(|v| f64::from(v * v.abs()));
        if (x, y) != (0.0, 0.0) {
            self.turn(x * STICK_SPEED[0] * seconds, -y * STICK_SPEED[1] * seconds);
        }
    }

    /// Where the player looks right now: the angle around the vertical axis, and the angle up from the horizon.
    pub fn look(&mut self, now: Instant) -> [f32; 2] {
        self.turn_with_stick(now);
        [self.angle as f32, self.up as f32]
    }

    /// Lets the player look somewhere else, for example where they looked before their game was started again.
    pub fn look_to(&mut self, [angle, up]: [f32; 2]) {
        (self.angle, self.up) = (0.0, 0.0);
        self.turn(-f64::from(angle), -f64::from(up));
    }

    /// What the next tick hears. A key that was only pressed for a moment counts exactly once.
    pub fn take(&mut self, now: Instant) -> Actions {
        let held = self.held.iter().fold(0, |all, means| all | means);
        let wanted = held | std::mem::take(&mut self.fresh);
        let is = |direction: u32| f32::from(u8::from(wanted & direction != 0));
        let [x, y] = self.sticks[Stick::Walk as usize];
        let (x, y) = (x + is(walk::RIGHT) - is(walk::LEFT), y + is(walk::FORWARD) - is(walk::BACK));
        let shorter = 1.0 / x.hypot(y).max(1.0);
        let [angle, up] = self.look(now);
        let axes = [x * shorter, y * shorter, angle, up];
        Actions { buttons: wanted & BUTTONS, axes, pressed: self.pressed.take() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-5
    }

    #[test]
    fn a_short_press_counts_once() {
        let now = Instant::now();
        let mut c = Controls::new(now);
        c.press(1, buttons::JUMP, now);
        c.release(1);
        let first = c.take(now);
        assert_eq!((first.buttons, first.pressed), (buttons::JUMP, Some(now)));
        assert_eq!(c.take(now), Actions::default());
        // Held keys count in every tick, and their repetition is nothing new.
        c.press(1, buttons::JUMP, now);
        assert_eq!(c.take(now).buttons, buttons::JUMP);
        c.press(1, buttons::JUMP, now);
        c.release(1);
        assert_eq!(c.take(now).buttons, 0);
    }

    #[test]
    fn two_keys_with_one_meaning_do_not_disturb_each_other() {
        let now = Instant::now();
        let mut c = Controls::new(now);
        c.press(1, buttons::FIRST, now);
        c.press(2, buttons::FIRST, now);
        c.take(now);
        c.release(1);
        assert_eq!(c.take(now).buttons, buttons::FIRST);
        c.release(2);
        assert_eq!(c.take(now).buttons, 0);
        // Whatever a device invents is no reason to stop.
        c.press(SOURCES, 1, now);
        c.release(SOURCES);
        assert_eq!(c.take(now), Actions::default());
    }

    #[test]
    fn nobody_walks_faster_across() {
        let now = Instant::now();
        let mut c = Controls::new(now);
        c.press(1, walk::FORWARD, now);
        assert_eq!(c.take(now).axes, [0.0, 1.0, 0.0, 0.0]);
        c.press(2, walk::RIGHT, now);
        let [x, y, ..] = c.take(now).axes;
        assert!(near(x.hypot(y), 1.0) && near(x, y));
        c.press(3, walk::LEFT, now);
        assert_eq!(c.take(now).axes[..2], [0.0, 1.0]);
        c.stick(Stick::Walk, 0.0, 1.0, now);
        assert_eq!(c.take(now).axes[..2], [0.0, 1.0]);
    }

    #[test]
    fn a_window_without_focus_holds_nothing() {
        let now = Instant::now();
        let mut c = Controls::new(now);
        c.press(1, walk::FORWARD | buttons::RUN, now);
        c.stick(Stick::Walk, 1.0, 0.0, now);
        c.turn(0.5, 0.25);
        c.release_all(now);
        assert_eq!(c.take(now), Actions { axes: [0.0, 0.0, -0.5, -0.25], ..Actions::default() });
    }

    #[test]
    fn looking_has_limits_and_goes_round() {
        let now = Instant::now();
        let mut c = Controls::new(now);
        c.turn(-4.0, -9.0);
        let [angle, up] = c.look(now);
        assert!(near(angle, (4.0 - TAU) as f32) && near(up, MOST_UP as f32), "{angle} {up}");
        c.turn(f64::NAN, 0.0);
        c.turn(0.0, f64::INFINITY);
        assert_eq!(c.look(now), [angle, up]);
        c.look_to([-2.0, 0.5]);
        assert_eq!(c.look(now), [-2.0, 0.5]);
        c.look_to([f32::NAN, 0.5]);
        assert_eq!(c.look(now), [0.0, 0.0]);
    }

    #[test]
    fn sticks_have_a_middle_and_turn_with_time() {
        let now = Instant::now();
        let mut c = Controls::new(now);
        c.stick(Stick::Walk, 0.1, -0.1, now);
        c.stick(Stick::Look, 1.0, 0.0, now);
        assert_eq!(c.take(now), Actions::default());
        let later = now + Duration::from_millis(100);
        assert!(near(c.look(later)[0], -0.32));
        // Whoever asks twice does not turn twice.
        assert!(near(c.look(later)[0], -0.32));
        c.stick(Stick::Look, 0.0, 0.0, later);
        assert!(near(c.look(later + Duration::from_secs(9))[0], -0.32));
        c.stick(Stick::Walk, f32::NAN, 1.0, later);
        assert_eq!(c.take(later).axes[..2], [0.0, 0.0]);
    }
}
