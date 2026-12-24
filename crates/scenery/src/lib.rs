//! What stands around a game and does not belong to it: where, and how large. The same name, count and seed always give
//! the same things.
//!
//! The crate `scenes` makes them visible, and `physics` makes them solid. A server needs only the second, so nothing
//! here knows about graphics.

pub mod random;
pub mod town;
pub mod valley;

use glam::{Quat, Vec3, vec3};

/// What a scenery shall be like. Its name says which one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wish {
    /// Number of objects that can be seen.
    pub count: usize,
    pub seed: u32,
    /// The middle stays empty for a game, up to this distance in metres, if the scenery can do that.
    pub open: f32,
}

/// So many objects have those that can have any number of them, if nobody says anything else.
pub const USUAL_COUNT: usize = 100_000;

/// The simple forms of `contracts/docs/game-interface.md`, "Rows that can be seen", in their usual size: one metre wide
/// and high, and only the capsule is two metres high. The middle is the origin. Round ones stand upright, and the slope
/// of a wedge rises towards -z.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Form {
    Block,
    Wedge,
    Ball,
    Cylinder,
    Capsule,
    Cone,
}

/// Something that nobody can walk through.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Solid {
    pub form: Form,
    pub friction: f32,
    pub bounce: f32,
    pub at: Vec3,
    pub turn: Quat,
    /// The form becomes so many times wider, higher and deeper.
    pub scale: Vec3,
}

impl Solid {
    pub fn new(form: Form, at: Vec3, scale: Vec3) -> Solid {
        Solid { form, at, turn: Quat::IDENTITY, scale, friction: 0.6, bounce: 0. }
    }

    pub fn turned(self, turn: Quat) -> Solid {
        Solid { turn, ..self }
    }

    /// A part of something else that stands at a place, is turned, and has another size.
    pub fn within(self, at: Vec3, turn: Quat, scale: f32) -> Solid {
        Solid { at: at + turn * (self.at * scale), turn: turn * self.turn, scale: self.scale * scale, ..self }
    }

    /// Level ground around the middle with its surface at a height of 0. It is thick, so that nothing falls through.
    pub fn ground(side: f32) -> Solid {
        Solid::new(Form::Block, vec3(0.0, -20.0, 0.0), vec3(side, 40.0, side))
    }
}

/// Sides of the ground that a game gets if it asks for nothing else.
pub fn floor_side(open: f32) -> f32 {
    // A picture of it holds four tiles, and lines should lie on whole metres. More pictures than these are not possible.
    (((open * 4.0 + 6000.0) / 8.0).ceil() * 8.0).min(40_000.0)
}

/// Everything solid in the scenery with this name. Those that nobody knows here are pictures for tests, and all have
/// level ground.
pub fn solids(name: &str, wish: &Wish) -> Vec<Solid> {
    match name {
        "town" => town::solids(wish),
        "valley" | "valley-night" => valley::solids(wish),
        _ => vec![Solid::ground(floor_side(wish.open))],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_solid_has_a_size_and_a_place() {
        for name in ["floor", "town", "valley", "anything"] {
            let solids = solids(name, &Wish { count: 5000, seed: 1, open: 30.0 });
            assert!(!solids.is_empty());
            for s in &solids {
                assert!(s.at.is_finite() && s.turn.is_normalized() && s.scale.min_element() > 0.0, "{name}: {s:?}");
            }
            // One can stand in the middle, wherever it is.
            let under = |s: &&Solid| (s.at.y + s.scale.y / 2.0).abs() < 1e-3 && s.scale.x > 1000.0;
            assert_eq!(solids.iter().filter(under).count(), 1, "{name}");
        }
    }

    #[test]
    fn parts_follow_the_whole() {
        let part = Solid::new(Form::Block, Vec3::X, Vec3::ONE);
        let quarter = Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
        let part = part.within(Vec3::Y, quarter, 2.0);
        assert!((part.at - vec3(0.0, 1.0, -2.0)).length() < 1e-6, "{part:?}");
        assert_eq!(part.scale, Vec3::splat(2.0));
    }
}
