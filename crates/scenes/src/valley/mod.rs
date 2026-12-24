//! The village of the crate `scenery`, with models and surfaces.

mod models;
mod skins;

use assets::{Light, Mesh, Srgb};
use glam::{Vec3, vec3};
use renderer::{Camera, Error, Lamp, Object, Placement, Scene};
use scenery::valley::things;

use self::skins::Skins;
use super::{Set, Wish};

/// All models, by their numbers.
fn meshes() -> Result<Vec<Mesh>, Error> {
    Ok(models::all().into_iter().map(|shape| shape.pack()).collect::<Result<_, _>>()?)
}

fn valley(wish: &Wish, night: bool, coarse: u32) -> Result<Set, Error> {
    let mut scene = Scene::new();
    // Both take a while.
    let (meshes, skins) = std::thread::scope(|scope| {
        let meshes = scope.spawn(meshes);
        let skins = Skins::new(&mut scene, night, coarse);
        (meshes.join().unwrap_or_else(|_| Err(Error::Refused("a model failed".into()))), skins)
    });
    let meshes = meshes?.into_iter().map(|mesh| scene.add_mesh(mesh)).collect::<Result<Vec<_>, _>>()?;
    let skins = skins?;
    let mut result = Ok(());
    let around = things(&wish.scenery(), |thing| {
        let object = Object {
            placement: Placement { position: wish.place(thing.at), rotation: thing.turn, scale: thing.scale },
            mesh: meshes[usize::from(thing.model)],
            material: skins.get(thing.skin),
            colour: Srgb(thing.colour),
            moving: false,
        };
        if result.is_ok() {
            result = scene.add(&object).map(|_| ());
        }
    });
    result?;
    let light = Srgb::hex(0xFF_C8_80).light().times(5.0);
    let lamps = around.lamps.iter().map(|at| Lamp { position: wish.place(*at), light, reach: 14.0 }).collect();
    let village = around.village;

    let around = &mut scene.surroundings;
    if night {
        // The moon.
        around.sun_direction = vec3(-0.5, 0.6, 0.35);
        around.sun = Light([0.030, 0.040, 0.062]);
        (around.zenith, around.horizon) = (Light([0.0025, 0.0045, 0.011]), Light([0.010, 0.014, 0.026]));
        around.ground = Light([0.003, 0.0035, 0.004]);
        around.exposure = 2.2;
        around.fog = 0.0012;
        around.lamps = lamps;
    } else {
        around.sun_direction = vec3(0.62, 0.55, 0.42);
        around.sun = Light([1.0, 0.88, 0.70]);
        around.exposure = 1.2;
        around.fog = 0.0006;
    }
    let wish = *wish;
    let camera = move |seconds: f32| {
        // By day from above, at night from the market.
        let (turn, far, high) = if night { (0.96, 24.0, 5.5) } else { (0.55, 74.0, 27.0) };
        let (sin, cos) = (turn + seconds * 0.12f32).sin_cos();
        let eye = wish.place(village + vec3(-sin * far, high, cos * far));
        Camera { field_of_view: 0.85, ..Camera::new(eye).looking_at(wish.place(village + Vec3::Y * 5.0)) }
    };
    Ok(Set { scene, camera: Box::new(camera) })
}

pub(super) fn day(wish: &Wish) -> Result<Set, Error> {
    valley(wish, false, 1)
}

pub(super) fn night(wish: &Wish) -> Result<Set, Error> {
    valley(wish, true, 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use scenery::valley::MODELS;

    #[test]
    fn every_number_has_a_model_and_every_thing_a_surface() {
        assert_eq!(meshes().unwrap().len(), usize::from(MODELS));
        let wish = Wish { count: Some(5000), ..Wish::default() };
        assert_eq!(valley(&wish, false, 16).unwrap().scene.len(), 5000);
    }
}
