//! Plays `playground` by looking at the tables, as a person would by looking at the picture.

use crate::Seen;
use runtime::{Input, buttons};
use sdk::prelude::*;

#[derive(Clone, Copy, Debug)]
pub enum Plan {
    /// To this place, seen from above.
    Go(f32, f32),
    /// The same, and jumps at once.
    Leap(f32, f32),
    /// Until a floor or a door is here.
    Wait(usize, Vec3),
    /// Turns to this angle, and looks so far up.
    Turn(f32, f32),
    /// For one tick.
    Press(u32),
    /// Does nothing for so many ticks.
    Rest(u32),
}
use Plan::*;

const FLOOR: usize = 1;
const LIFT: usize = 2;
const LEFT: f32 = core::f32::consts::FRAC_PI_2;

#[rustfmt::skip]
const PLANS: [Plan; 51] = [
    Rest(30),
    // Stairs, two gaps, the slope.
    Go(0.0, -13.5), Leap(0.0, -18.4), Leap(0.0, -23.5), Go(0.0, -34.0),
    // The room, and the door.
    Go(-1.5, -37.5), Go(1.5, -36.0), Go(5.2, -36.0),
    Wait(FLOOR, vec3(7.7, 3.8, -36.0)), Go(7.7, -36.0), Wait(FLOOR, vec3(17.3, 3.8, -36.0)),
    Go(20.0, -36.0), Go(21.0, -34.5), Go(22.4, -36.0),
    Wait(LIFT, vec3(24.7, 3.8, -36.0)), Go(24.7, -36.0), Wait(LIFT, vec3(24.7, 9.8, -36.0)),
    Go(29.5, -37.5), Go(28.7, -34.0), Go(28.7, -24.0),
    // The yard: a box to climb, and balls in the way.
    Go(10.5, 7.0), Leap(10.5, 4.0), Go(10.5, 1.0), Go(8.0, -4.0), Go(6.0, -9.0),
    // Throws two balls at the pyramid.
    Go(2.0, 0.0), Go(-10.0, 2.0), Turn(0.0, 0.0), Press(buttons::FIRST), Rest(30), Press(buttons::FIRST), Rest(60),
    // Knocks over the pins, takes one, looks around, and throws it away.
    Go(-7.0, 3.3), Go(-3.0, 3.3), Go(-1.0, 3.3), Rest(60), Turn(LEFT, -0.6), Go(-2.5, 3.3), Turn(LEFT, -0.7),
    Press(buttons::USE), Rest(30), Turn(LEFT, 0.3), Rest(40), Press(buttons::FIRST), Rest(30),
    // Through its own eyes, and back.
    Press(buttons::SECOND), Rest(30), Press(buttons::SECOND),
    // The last two coins.
    Go(-9.0, 8.0), Go(-14.0, 2.0), Go(-13.0, -12.0),
];

pub struct Walker {
    next: usize,
    /// Ticks since the current plan began.
    since: u32,
    look: [f32; 2],
}

impl Walker {
    pub fn new() -> Walker {
        Walker { next: 0, since: 0, look: [0.0; 2] }
    }

    pub fn plan(&self) -> Option<&'static Plan> {
        PLANS.get(self.next)
    }

    /// `None` when everything is done.
    pub fn decide(&mut self, seen: Option<Seen>, transports: &[Vec3]) -> Option<Input> {
        let mut input = Input { player: 1, buttons: 0, axes: [0.0; 4] };
        let Some(Seen { pos, stands, .. }) = seen else { return Some(input) };
        loop {
            let plan = *self.plan()?;
            let done = match plan {
                Go(x, z) => vec2(x - pos.x, z - pos.z).length() < 0.25,
                Leap(x, z) => stands && self.since > 20 && vec2(x - pos.x, z - pos.z).length() < 1.5,
                Wait(which, place) => transports[which].distance(place) < 0.02,
                Turn(..) | Press(_) => self.since > 0,
                Rest(ticks) => self.since >= ticks,
            };
            if !done {
                match plan {
                    Go(x, z) | Leap(x, z) => {
                        // People turn now and then, and not in every tick.
                        let angle = angle_towards(vec3(x - pos.x, 0.0, z - pos.z));
                        if self.since == 0 || self.since.is_multiple_of(20) {
                            self.look = [(angle * 100.0).round() / 100.0, 0.0];
                        }
                        input.axes[1] = 1.0;
                        input.buttons = buttons::JUMP * u32::from(matches!(plan, Leap(..)) && self.since < 5);
                    }
                    Turn(angle, up) => self.look = [angle, up],
                    Press(button) => input.buttons = button,
                    Wait(..) | Rest(_) => {}
                }
                self.since += 1;
                [input.axes[2], input.axes[3]] = self.look;
                return Some(input);
            }
            self.next += 1;
            self.since = 0;
        }
    }
}
