//! Gamepads. They have a thread of their own, because looking for them takes a while.

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use game_interface::buttons;
use gilrs::{Axis, Button, EventType, Gilrs};

use crate::controls::{Stick, walk};
use crate::{Share, open};

/// Places in [`Controls`](crate::Controls) that belong to gamepads. All of them act for the one player.
const FIRST_SOURCE: usize = 40;

const BUTTONS: [(Button, u32); 15] = [
    (Button::South, buttons::JUMP),
    (Button::East, buttons::TWO),
    (Button::West, buttons::USE),
    (Button::North, buttons::ONE),
    (Button::RightTrigger2, buttons::FIRST),
    (Button::LeftTrigger2, buttons::SECOND),
    (Button::RightTrigger, buttons::THREE),
    (Button::LeftTrigger, buttons::FOUR),
    (Button::LeftThumb, buttons::RUN),
    (Button::RightThumb, buttons::RUN),
    (Button::DPadUp, walk::FORWARD),
    (Button::DPadDown, walk::BACK),
    (Button::DPadLeft, walk::LEFT),
    (Button::DPadRight, walk::RIGHT),
    (Button::Start, 0),
];

/// Listens as long as somebody holds the first of the two.
pub fn listen(life: Weak<AtomicBool>, share: Share) {
    let mut pads = match Gilrs::new() {
        Ok(pads) => pads,
        Err(gilrs::Error::NotImplemented(pads)) => pads,
        Err(e) => return open(&share).notes.push(format!("gamepads do not work: {e}")),
    };
    let alive = |life: &Weak<AtomicBool>| life.upgrade().map(|focus: Arc<AtomicBool>| focus.load(Relaxed));
    // `None` when the window is gone, otherwise whether it has the focus.
    while let Some(focus) = alive(&life) {
        let Some(event) = pads.next_event_blocking(Some(Duration::from_millis(200))) else { continue };
        let now = Instant::now();
        let mut shared = open(&share);
        let controls = &mut shared.controls;
        let source = |button| BUTTONS.iter().position(|(b, _)| *b == button);
        match event.event {
            EventType::ButtonPressed(button, _) if focus => {
                if let Some(n) = source(button) {
                    controls.press(FIRST_SOURCE + n, BUTTONS[n].1, now);
                }
            }
            EventType::ButtonReleased(button, _) => {
                if let Some(n) = source(button) {
                    controls.release(FIRST_SOURCE + n);
                }
            }
            EventType::AxisChanged(axis, ..) if focus => {
                let pad = pads.gamepad(event.id);
                let (stick, x, y) = match axis {
                    Axis::LeftStickX | Axis::LeftStickY => (Stick::Walk, Axis::LeftStickX, Axis::LeftStickY),
                    Axis::RightStickX | Axis::RightStickY => (Stick::Look, Axis::RightStickX, Axis::RightStickY),
                    _ => continue,
                };
                controls.stick(stick, pad.value(x), pad.value(y), now);
            }
            EventType::Disconnected => controls.release_all(now),
            _ => {}
        }
    }
}
