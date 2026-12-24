//! Models from files.

use std::path::Path;

use assets::{Image, Srgb, shapes};
use glam::{Quat, Vec3};
use import::Model;
use import::testing::{self, Writer};
use renderer::{Error, MaterialId, MeshId, Scene};
use serde_json::json;

use scenes::{Set, Wish, paint, resting};

/// Turns the front of a model towards us.
const TOWARDS_US: Quat = Quat::from_xyzw(0.0, 1.0, 0.0, 0.0);

/// The meshes of a model in a scene, each with its first material.
fn add(scene: &mut Scene, model: &Model) -> Result<Vec<(MeshId, MaterialId)>, Error> {
    let mut textures = Vec::new();
    for texture in &model.textures {
        textures.push(scene.add_texture(texture.clone())?);
    }
    let mut parts = Vec::new();
    for part in &model.parts {
        let mut materials = Vec::new();
        for n in &part.materials {
            materials.push(model.materials[*n].with_textures(|t| Ok::<_, Error>(textures[*t]))?);
        }
        parts.push((scene.add_mesh(part.mesh.clone())?, scene.add_materials(&materials)?));
    }
    Ok(parts)
}

/// A model that code writes as a glTF file. It shows what can go wrong on the way: which side is up in a texture and in a
/// normal map, copies that are mirrored, holes, faces without normals, textures that are moved.
pub fn written(wish: &Wish) -> Result<Set, Error> {
    let mut file = Writer::default();
    let letter = file.texture(&testing::png(&paint::letter(64)?));
    let leaves = file.texture(&testing::png(&paint::leaves(64)?));
    // A dent in the upper left corner of each side, and a knob in the lower right one.
    let dents = paint::bumps(64, |x, y| {
        let ball = |u: f32, v: f32| (0.03 - (x - u).powi(2) - (y - v).powi(2)).max(0.0).sqrt() * 0.35;
        ball(0.75, 0.75) - ball(0.25, 0.25)
    })?;
    let dents = file.texture(&testing::png(&dents));
    let kinds =
        Image::paint(32, 32, |x, y| if (x / 8 + y / 8) % 2 == 0 { [255, 60, 255, 255] } else { [90, 255, 0, 255] })?;
    let kinds = file.texture(&testing::png(&kinds));
    file.materials = vec![
        json!({ "pbrMetallicRoughness": { "baseColorTexture": { "index": letter }, "metallicFactor": 0 } }),
        json!({ "pbrMetallicRoughness": { "baseColorFactor": [0.6, 0.45, 0.2, 1], "metallicRoughnessTexture": { "index": kinds } },
            "occlusionTexture": { "index": kinds } }),
        json!({ "pbrMetallicRoughness": { "baseColorFactor": [0.55, 0.5, 0.45, 1], "metallicFactor": 0, "roughnessFactor": 0.5 },
            "normalTexture": { "index": dents } }),
        json!({ "pbrMetallicRoughness": { "baseColorTexture": { "index": leaves }, "metallicFactor": 0 }, "alphaMode": "MASK", "doubleSided": true }),
        json!({ "pbrMetallicRoughness": { "metallicFactor": 0, "baseColorTexture": { "index": letter,
            "extensions": { "KHR_texture_transform": { "scale": [2, 2], "offset": [0.25, 0], "rotation": 0.4 } } } } }),
        json!({ "emissiveFactor": [1, 0.35, 0.1], "pbrMetallicRoughness": { "baseColorFactor": [0.1, 0.1, 0.1, 1] },
            "extensions": { "KHR_materials_emissive_strength": { "emissiveStrength": 3 } } }),
    ];
    let lettered = file.shape(&shapes::block(), 2, Some(0));
    let mixed = file.shape(&shapes::ball(), 2, Some(1));
    let dented = file.shape(&shapes::block(), 1, Some(2));
    let upright = shapes::plane().turned(Quat::from_rotation_x(std::f32::consts::FRAC_PI_2));
    let leafy = file.shape(&upright, 4, Some(3));
    let moved = file.shape(&upright, 2, Some(4));
    // A roof without normals, as a strip.
    let roof = file.floats(&[
        [-0.8, 0.0, 0.5],
        [0.8, 0.0, 0.5],
        [-0.8, 0.5, 0.0],
        [0.8, 0.5, 0.0],
        [-0.8, 0.0, -0.5],
        [0.8, 0.0, -0.5],
    ]);
    file.meshes.push(json!({ "primitives": [{ "attributes": { "POSITION": roof }, "mode": 5, "material": 5 }] }));
    let roof = file.meshes.len() - 1;
    let turn = Quat::from_rotation_y(0.5).to_array();
    file.nodes = vec![
        json!({ "translation": [0, 0.5, 0], "children": [1, 2, 3, 4, 5, 6, 7, 8] }),
        json!({ "mesh": lettered, "translation": [-1.9, 0, 0], "rotation": turn }),
        // The same through a mirror.
        json!({ "mesh": lettered, "translation": [-0.5, 0, 0], "rotation": turn, "scale": [-1, 1, 1] }),
        json!({ "mesh": dented, "translation": [0.9, 0, 0], "rotation": turn }),
        json!({ "mesh": dented, "translation": [2.3, 0, 0], "rotation": turn, "scale": [-1, 1, 1] }),
        json!({ "mesh": mixed, "translation": [-1.1, 1.3, -1.2], "scale": [1.3, 1.3, 1.3] }),
        json!({ "mesh": leafy, "translation": [0.5, 1.3, -1.2], "scale": [1.3, 1.3, 1] }),
        json!({ "mesh": moved, "translation": [2.1, 1.3, -1.2], "scale": [1.3, 1.3, 1] }),
        json!({ "mesh": roof, "translation": [-1.9, 0.5, 0], "scale": [0.6, 0.6, 0.6], "rotation": turn }),
    ];
    let model =
        import::model_from(&file.glb(), &import::Settings::default(), &mut |_| Err(import::Error("alone".into())));
    let model = model.map_err(|e| Error::Refused(e.0))?;

    let mut scene = Scene::new();
    let floor = scene.add_mesh(shapes::plane().pack()?)?;
    scene.add(&resting(wish.at(0.0, 0.0, 0.0), Vec3::splat(400.0), floor, Srgb::hex(0x7A_80_84)))?;
    for (mesh, material) in add(&mut scene, &model)? {
        let mut object = resting(wish.at(0.0, 0.0, 0.0), Vec3::ONE, mesh, Srgb::WHITE);
        (object.material, object.placement.rotation) = (material, TOWARDS_US);
        scene.add(&object)?;
    }
    Ok(Set { scene, camera: wish.still(Vec3::new(0.2, 2.2, 4.8), Vec3::new(0.1, 1.0, -0.3), 0.8) })
}

/// The model of a file on a floor, seen from the front, or turned by so many degrees.
pub fn model(path: &Path, turn: f32, wish: &Wish) -> Result<(Set, Model), Error> {
    let model = import::model(path, &import::Settings::default()).map_err(|e| Error::Refused(e.0))?;
    let (mut low, mut high) = (Vec3::INFINITY, Vec3::NEG_INFINITY);
    for bounds in model.parts.iter().map(|p| p.mesh.bounds()) {
        low = low.min(bounds.centre - bounds.half);
        high = high.max(bounds.centre + bounds.half);
    }
    let (centre, size) = ((low + high) / 2.0, (high - low).length().max(1e-3));

    let mut scene = Scene::new();
    // Everything as large as a person, or small things would be nearer than a camera can see.
    let scale = 2.0 / size;
    let floor = scene.add_mesh(shapes::plane().pack()?)?;
    let ground =
        resting(wish.at(0.0, (low.y - centre.y) * scale, 0.0), Vec3::splat(60.0), floor, Srgb::hex(0x8A_8E_90));
    scene.add(&ground)?;
    for (mesh, material) in add(&mut scene, &model)? {
        for n in 0..wish.count.unwrap_or(1) {
            let at = TOWARDS_US * -centre * scale + Vec3::new(1.0, 0.0, -0.3) * (n as f32 * 1.6);
            let mut object = resting(wish.at(at.x, at.y, at.z), Vec3::splat(scale), mesh, Srgb::WHITE);
            (object.material, object.placement.rotation) = (material, TOWARDS_US);
            scene.add(&object)?;
        }
    }
    let eye = Quat::from_rotation_y(turn.to_radians()) * Vec3::new(0.0, 0.55, 3.0);
    Ok((Set { scene, camera: wish.still(eye, Vec3::ZERO, 0.75) }, model))
}
