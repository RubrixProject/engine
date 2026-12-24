//! Scenes made by code, drawing and measuring them, and pictures of the result. The same name, count and seed always
//! give the same scene. Nothing here opens a window, reads a file of somebody else, or knows about games.

pub mod authored;
mod features;
pub mod paint;
mod picture;
mod session;
mod town;
mod valley;

use assets::{Shape, Srgb, shapes};
use glam::{DVec3, Vec3};
use renderer::{Camera, Error, MaterialId, MeshId, Object, Placement, Position, Scene};
use scenery::{Form, USUAL_COUNT};

pub use authored::{Authored, authored};
pub use picture::{Comparison, Picture};
pub use scenery::random::Random;
pub use session::{Session, Times, mb, ms};

/// Width and height of a picture.
pub type Pixels = (u32, u32);

/// A scene, and somebody who looks at it.
pub struct Set {
    pub scene: Scene,
    /// Where the camera is after so many seconds.
    pub camera: Box<dyn Fn(f32) -> Camera>,
}

/// What a scene shall be like.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wish {
    /// Number of objects. Each scene has a good number of its own.
    pub count: Option<usize>,
    pub seed: u32,
    /// Everything is moved by this, in metres. Nobody should see it.
    pub origin: DVec3,
    /// Large scenes leave the middle empty for a game, up to this distance in metres.
    pub open: f32,
}

impl Default for Wish {
    fn default() -> Wish {
        Wish { count: None, seed: 1, origin: DVec3::ZERO, open: 0.0 }
    }
}

type Build = fn(&Wish) -> Result<Set, Error>;

/// Name, purpose and builder of every scene.
const ALL: [(&str, &str, Build); 20] = [
    ("cube", "one lit cube: the smallest possible picture", features::cube),
    ("shapes", "every calculated shape, near and far away", features::all_shapes),
    ("materials", "balls from rough to smooth, of plastic and of metal, and one that glows", features::materials),
    ("lamps", "night with coloured lamps", features::lamps),
    ("shadows", "the shadow of the sun, near, far, and of something behind the camera", features::shadows),
    ("textures", "colour, roughness, metal, dark corners and glow from images", features::textures),
    ("tiles", "a floor with a texture up to the horizon", features::tiles),
    ("bumps", "normal maps", features::bumps),
    ("leaves", "thin things with holes, and their shadows", features::leaves),
    ("sky", "a low sun, and towers in the fog", features::sky),
    ("edges", "thin bars, for smooth edges", features::edges),
    ("brightness", "light from very weak to very strong", features::brightness),
    ("moving", "things on their way between two ticks of a game", features::moving),
    (
        "effects",
        "sparks, dust, smoke and glitter, each young and old. With a count: so many of them",
        features::effects,
    ),
    ("words", "lines of text on top of a picture, small and large", features::words),
    ("guides", "what a tool shows: outlines around things, hidden or not, and a grid", features::guides),
    ("town", "ground, buildings, trees and small things. Built like the scene of the research prototype", town::town),
    ("valley", "a village with 100,000 objects from 50 models with textures, as in a real game", valley::day),
    ("valley-night", "the same with the light of lamps and windows", valley::night),
    ("floor", "an empty floor with tiles of one metre, for games that bring nothing else", features::floor),
];

/// Name and purpose of every scene.
pub fn names() -> impl Iterator<Item = (&'static str, &'static str)> {
    ALL.iter().map(|(name, what, _)| (*name, *what))
}

pub fn build(name: &str, wish: &Wish) -> Result<Set, Error> {
    match ALL.iter().find(|(n, ..)| *n == name) {
        Some((.., build)) => build(wish),
        None => {
            let names: Vec<_> = names().map(|(name, _)| name).collect();
            Err(Error::Refused(format!("no scene is called '{name}'. There are: {}", names.join(", "))))
        }
    }
}

/// What a simple form looks like.
pub fn shape(form: Form) -> Shape {
    match form {
        Form::Block => shapes::block(),
        Form::Wedge => shapes::wedge(),
        Form::Ball => shapes::ball(),
        Form::Cylinder => shapes::cylinder(),
        Form::Capsule => shapes::capsule(),
        Form::Cone => shapes::cone(),
    }
}

impl Wish {
    /// The same for the crate that says where things are.
    fn scenery(&self) -> scenery::Wish {
        scenery::Wish { count: self.count.unwrap_or(USUAL_COUNT), seed: self.seed, open: self.open }
    }

    /// A place in the scene. The ones we use are never outside of the world.
    pub fn place(&self, at: Vec3) -> Position {
        Position::new(self.origin + at.as_dvec3()).unwrap_or_default()
    }

    pub fn at(&self, x: f32, y: f32, z: f32) -> Position {
        self.place(Vec3::new(x, y, z))
    }

    /// A camera that stands still.
    pub fn still(&self, eye: Vec3, target: Vec3, field_of_view: f32) -> Box<dyn Fn(f32) -> Camera> {
        let [eye, target] = [eye, target].map(|p| self.at(p.x, p.y, p.z));
        let camera = Camera { field_of_view, ..Camera::new(eye).looking_at(target) };
        Box::new(move |_| camera)
    }
}

/// A plain object that stands where it is.
pub fn resting(at: Position, scale: Vec3, mesh: MeshId, colour: Srgb) -> Object {
    let placement = Placement { scale, ..Placement::at(at) };
    Object { placement, mesh, material: MaterialId::PLAIN, colour, moving: false }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How far a game reaches decides how much room a scene leaves, and a game can write any number there.
    #[test]
    fn every_scene_has_room_for_any_game() {
        // The valley paints textures for a second. Its own test does the same without them.
        for (name, _) in names().filter(|(name, _)| !name.starts_with("valley")) {
            for open in [5.0, 10_005.0] {
                if let Err(why) = build(name, &Wish { count: Some(200), open, ..Wish::default() }) {
                    panic!("{name} with {open} m of room: {why}");
                }
            }
        }
    }
}
