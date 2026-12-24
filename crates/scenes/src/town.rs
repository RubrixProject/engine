//! The scene of the research prototype, for comparison with its numbers.

use assets::Srgb;
use renderer::{Camera, Error, Scene};
use scenery::{Form, town::things};

use super::{Set, Wish, resting, shape};

/// The colour that the prototype gave to a number.
fn numbered(number: u32) -> Srgb {
    let hash = number.wrapping_mul(2_654_435_761);
    Srgb([0, 8, 16].map(|shift| (38 + (hash >> shift & 255) * 191 / 255) as u8))
}

pub(super) fn town(wish: &Wish) -> Result<Set, Error> {
    let mut scene = Scene::new();
    let mut meshes = Vec::new();
    for form in [Form::Block, Form::Ball, Form::Cylinder, Form::Capsule] {
        meshes.push((form, scene.add_mesh(shape(form).pack()?)?));
    }
    let mut result = Ok(());
    things(&wish.scenery(), |thing| {
        let solid = thing.solid;
        if let Some((_, mesh)) = meshes.iter().find(|(form, _)| *form == solid.form)
            && result.is_ok()
        {
            let object = resting(wish.place(solid.at), solid.scale, *mesh, numbered(thing.colour));
            result = scene.add(&object).map(|_| ());
        }
    });
    result?;
    let wish = *wish;
    let camera = move |seconds: f32| {
        let (sin, cos) = (seconds * 0.6).sin_cos();
        Camera::new(wish.at(cos * 95.0, 42.0, sin * 95.0)).looking_at(wish.at(0.0, 2.0, 0.0))
    };
    Ok(Set { scene, camera: Box::new(camera) })
}
