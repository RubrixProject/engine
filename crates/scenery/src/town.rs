//! The scene of the research prototype, for comparison with its numbers: ground, buildings, trees and small things.

use glam::{Vec3, vec3};

use crate::random::Random;
use crate::{Form, Solid, Wish};

/// One object of the town.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Thing {
    pub solid: Solid,
    /// Number of its colour.
    pub colour: u32,
}

pub fn things(wish: &Wish, mut put: impl FnMut(Thing)) {
    let mut done = 0;
    // Sizes are given as distance from the middle, and our forms are one metre wide.
    let mut add = |at: [f32; 3], size: [f32; 3], form: Form, colour: u32| {
        let tall = if form == Form::Capsule { 1.0 } else { 2.0 };
        let scale = vec3(size[0] * 2.0, size[1] * tall, size[2] * 2.0);
        if done < wish.count {
            put(Thing { solid: Solid::new(form, Vec3::from(at), scale), colour });
            done += 1;
        }
        done
    };
    // Larger towns are wider, not more crowded.
    let side = 1000.0 * (wish.count as f32 / 100_000.0).sqrt().max(1.0);
    let kinds = [Form::Block, Form::Ball, Form::Cylinder, Form::Capsule];
    let mut random = Random(wish.seed.wrapping_mul(12_345).max(1));
    let mut done = add([0.0, -1.0, 0.0], [side * 0.6, 1.0, side * 0.6], Form::Block, 5);
    while done < wish.count {
        let (x, z) = ((random.unit() - 0.5) * side, (random.unit() - 0.5) * side);
        let kind = random.unit();
        let colour = (random.unit() * 60.0) as u32 + 10;
        done = if kind < 0.04 && x.abs().max(z.abs()) > 150.0 {
            let half = 4.0 + random.unit() * 22.0;
            let (wide, deep) = (4.0 + random.unit() * 5.0, 4.0 + random.unit() * 5.0);
            add([x, half, z], [wide, half, deep], Form::Block, colour)
        } else if kind < 0.5 {
            let h = 1.0 + random.unit() * 1.5;
            add([x, h, z], [0.15, h, 0.15], Form::Cylinder, 3);
            add([x, h * 2.2, z], [h * 0.8, h * 0.9, h * 0.8], Form::Ball, 7 + (colour & 3))
        } else {
            let s = 0.1 + random.unit() * 0.4;
            add([x, s, z], [s; 3], kinds[(kind * 100.0) as usize % 4], colour)
        };
    }
}

pub(crate) fn solids(wish: &Wish) -> Vec<Solid> {
    let mut all = Vec::with_capacity(wish.count);
    things(wish, |thing| all.push(thing.solid));
    all
}
