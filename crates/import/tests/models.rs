//! Models written by hand arrive as they were meant, and damaged ones are errors.

#![allow(clippy::unwrap_used)]

use assets::{Image, Mesh, Shape, shapes};
use glam::{Mat4, Quat, Vec3};
use import::testing::{self, Writer, pack};
use import::{Error, Model, Settings, image, model_from};
use serde_json::{Value, json};

fn read(bytes: &[u8]) -> Result<Model, Error> {
    model_from(bytes, &Settings::default(), &mut |name| Err(Error(format!("nobody expected {name:?}"))))
}

/// Corners of all triangles of one level, as the file has them. There, x and z point the other way.
fn corners(mesh: &Mesh, level: usize) -> Vec<Vec3> {
    let level = &mesh.levels()[level];
    let indices = level.solid.clone().chain(level.thin.clone());
    let place = |n: usize| mesh.grid().origin + Vec3::from(mesh.places()[n].at.map(f32::from)) * mesh.grid().step;
    indices.map(|i| place(usize::from(mesh.indices()[i as usize])) * Vec3::new(-1.0, 1.0, -1.0)).collect()
}

/// Cubic metres inside. Less than nothing if the triangles look inwards.
fn volume(mesh: &Mesh, level: usize) -> f32 {
    corners(mesh, level).as_chunks::<3>().0.iter().map(|[a, b, c]| a.dot(b.cross(*c)) / 6.0).sum()
}

fn only(model: &Model) -> &Mesh {
    assert_eq!(model.parts.len(), 1);
    &model.parts[0].mesh
}

fn png(width: u32, height: u32, pixel: impl Fn(u32, u32) -> [u8; 4]) -> Vec<u8> {
    testing::png(&Image::paint(width, height, pixel).unwrap())
}

const JPEG: &[u8] = include_bytes!("files/four.jpg");

#[test]
fn shapes_arrive_whatever_their_numbers_look_like() {
    for size in [1, 2, 4] {
        for shape in [shapes::block(), shapes::ball(), shapes::cone()] {
            let mut writer = Writer::default();
            if size == 1 && shape.vertices.len() > 255 {
                continue;
            }
            writer.shape(&shape, size, None);
            let model = read(&writer.glb()).unwrap();
            let (got, wanted) = (only(&model), shape.pack().unwrap());
            assert_eq!(got.triangles(0), wanted.triangles(0));
            assert!(got.bounds().centre.distance(wanted.bounds().centre) < 1e-3);
            assert!(got.bounds().half.distance(wanted.bounds().half) < 1e-3);
            let whole = volume(&wanted, 0);
            assert!((volume(got, 0) - whole).abs() < 1e-3);
            for level in 1..got.levels().len() {
                assert!((0.6..1.2).contains(&(volume(got, level) / whole)), "level {level}: {}", volume(got, level));
            }
            assert!(model.notes.is_empty());
        }
    }
}

#[test]
fn nodes_move_turn_and_mirror() {
    let mut writer = Writer::default();
    let mesh = writer.shape(&shapes::wedge(), 2, None);
    // Three wedges: one below two others, one with a matrix, one mirrored and stretched.
    let matrix = Mat4::from_translation(Vec3::new(0.0, 5.0, 0.0)) * Mat4::from_rotation_y(0.7);
    writer.nodes = vec![
        json!({ "translation": [10, 0, 0], "children": [1] }),
        json!({ "rotation": Quat::from_rotation_z(std::f32::consts::FRAC_PI_2).to_array(), "children": [2] }),
        json!({ "translation": [2, 0, 0], "mesh": mesh }),
        json!({ "matrix": matrix.to_cols_array(), "mesh": mesh }),
        json!({ "scale": [-3, 1, 1], "translation": [-10, 0, 0], "mesh": mesh }),
    ];
    let model = read(&writer.glb()).unwrap();
    let mesh = only(&model);
    assert_eq!(mesh.triangles(0), 3 * 8);
    // A mirrored wedge that looked inwards would take its volume away.
    let one = volume(&shapes::wedge().pack().unwrap(), 0);
    assert!((volume(mesh, 0) - 5.0 * one).abs() < 1e-3, "{}", volume(mesh, 0));
    let all = corners(mesh, 0);
    let near = |place: Vec3| all.iter().any(|c| c.distance(place) < 1e-3);
    for v in &shapes::wedge().vertices {
        let Vec3 { x, y, z } = v.place;
        // Two metres along x became two metres up, and the wedge turned with it.
        assert!(near(Vec3::new(10.0 - y, 2.0 + x, z)));
        assert!(near(matrix.transform_point3(v.place)));
        assert!(near(Vec3::new(-10.0 - 3.0 * x, y, z)));
    }
}

/// Files say that the front of a model points to +z. Everywhere else in this project it is -z.
#[test]
fn the_front_of_a_model_points_to_minus_z() {
    let mut writer = Writer::default();
    let mesh = writer.shape(&shapes::block(), 2, None);
    writer.nodes = vec![json!({ "translation": [0.25, 3, 10], "mesh": mesh })];
    let centre = only(&read(&writer.glb()).unwrap()).bounds().centre;
    assert!(centre.distance(Vec3::new(-0.25, 3.0, -10.0)) < 1e-3, "{centre}");
}

#[test]
fn every_way_to_write_triangles_is_read() {
    let square = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [1.0, 1.0, 0.0]];
    let fan = [square[0], square[1], square[3], square[2]];
    let list = [square[0], square[1], square[2], square[2], square[1], square[3]];
    let mut wanted: Option<Vec<Vec3>> = None;
    for (mode, places) in [(4, list.as_slice()), (5, &square), (6, &fan)] {
        let mut writer = Writer::default();
        let places = writer.floats(places);
        // Without normals: they follow from the triangles.
        writer.meshes.push(json!({ "primitives": [{ "attributes": { "POSITION": places }, "mode": mode }] }));
        let model = read(&writer.glb()).unwrap();
        let mesh = only(&model);
        assert_eq!((mesh.triangles(0), mesh.places().len()), (2, 4), "corners that are the same are one vertex");
        let normals: Vec<Vec3> =
            corners(mesh, 0).as_chunks::<3>().0.iter().map(|[a, b, c]| (b - a).cross(c - a).normalize()).collect();
        assert!(normals.iter().all(|n| n.distance(Vec3::Z) < 1e-3), "mode {mode}: {normals:?}");
        let mut all = corners(mesh, 0);
        all.sort_by(|a, b| a.to_array().partial_cmp(&b.to_array()).unwrap());
        if mode == 4 {
            wanted = Some(all);
        } else {
            all.dedup();
            wanted.as_mut().unwrap().dedup();
            assert_eq!(wanted.as_ref(), Some(&all));
        }
    }
    // Lines are something else, and a model of nothing else is empty.
    let mut writer = Writer::default();
    let places = writer.floats(&square);
    writer.meshes.push(json!({ "primitives": [{ "attributes": { "POSITION": places }, "mode": 1 }] }));
    assert!(read(&writer.glb()).unwrap_err().0.contains("no triangles"));
}

#[test]
fn small_numbers_and_exceptions_are_read() {
    let mut writer = Writer::default();
    // Places as whole numbers with a gap of two bytes between them, normals as shares of 127, uv as shares of 65535.
    let places: Vec<u8> =
        [[0i16, 0, 0, 9], [100, 0, 0, 9], [0, 100, 0, 9]].iter().flatten().flat_map(|v| v.to_le_bytes()).collect();
    let view = writer.raw(&places);
    let places = writer.accessor(json!({ "bufferView": view, "componentType": 5122, "type": "VEC3", "count": 3,
        "min": [0, 0, 0], "max": [100, 100, 0],
        // The second place is another one: 200 instead of 100.
        "sparse": { "count": 1, "indices": { "bufferView": 1, "componentType": 5121 }, "values": { "bufferView": 2 } } }));
    writer.raw(&[1]);
    writer.raw(&[200, 0, 0, 0, 0, 0]);
    let view = writer.raw(&[0, 0, 127, 0].repeat(3));
    let normals = writer
        .accessor(json!({ "bufferView": view, "componentType": 5120, "normalized": true, "type": "VEC3", "count": 3 }));
    let uvs: Vec<u8> = [[0u16, 0], [65535, 0], [0, 32768]].iter().flatten().flat_map(|v| v.to_le_bytes()).collect();
    let view = writer.raw(&uvs);
    let uvs = writer
        .accessor(json!({ "bufferView": view, "componentType": 5123, "normalized": true, "type": "VEC2", "count": 3 }));
    let attributes = json!({ "POSITION": places, "NORMAL": normals, "TEXCOORD_0": uvs });
    writer.meshes.push(json!({ "primitives": [{ "attributes": attributes }] }));
    writer.nodes.push(json!({ "mesh": 0, "scale": [0.01, 0.01, 0.01] }));
    let mut text = writer.text(None);
    // Groups of 6 and of 3 bytes that begin every 8 and every 4 bytes.
    text["bufferViews"][0]["byteStride"] = 8.into();
    text["bufferViews"][3]["byteStride"] = 4.into();
    let model = read(&pack(text.to_string().as_bytes(), &writer.buffer)).unwrap();
    let mesh = only(&model);
    let mut all = corners(mesh, 0);
    all.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    for (got, wanted) in all.iter().zip([Vec3::ZERO, Vec3::Y, Vec3::X * 2.0]) {
        assert!(got.distance(wanted) < 1e-3, "{all:?}");
    }
    let (grid, most) =
        (mesh.uv_grid(), mesh.surfaces().iter().map(|s| s.uv).fold([0, 0], |a, b| [a[0].max(b[0]), a[1].max(b[1])]));
    let uv = [0, 1].map(|n| grid.origin[n] + f32::from(most[n]) * grid.step);
    assert!((uv[0] - 1.0).abs() < 1e-3 && (uv[1] - 0.5).abs() < 1e-3, "{uv:?}");
}

#[test]
fn materials_and_textures_are_read() {
    let mut writer = Writer::default();
    let leaf = png(16, 8, |x, y| [10, 200, 30, if (x / 2 + y / 2) % 2 == 0 { 255 } else { 0 }]);
    let four = writer.texture(JPEG);
    let leaf = writer.texture(&leaf);
    let corners = writer.texture(&png(8, 8, |_, _| [64, 1, 2, 255]));
    writer.materials = vec![
        json!({ "name": "painted", "pbrMetallicRoughness": { "baseColorTexture": { "index": four },
            "metallicRoughnessTexture": { "index": four }, "metallicFactor": 0.25, "roughnessFactor": 0.5 },
            "occlusionTexture": { "index": corners, "strength": 0.75 },
            "emissiveFactor": [1, 0.5, 0], "extensions": { "KHR_materials_emissive_strength": { "emissiveStrength": 4 } } }),
        json!({ "name": "leaf", "pbrMetallicRoughness": { "baseColorTexture": { "index": leaf },
            "baseColorFactor": [0.5, 0.25, 1, 0.8] }, "alphaMode": "MASK", "alphaCutoff": 0.4 }),
        json!({ "name": "glass\u{1b}[31m", "alphaMode": "BLEND" }),
        json!({ "name": "nobody uses me", "normalTexture": { "index": 77 } }),
    ];
    for material in 0..3 {
        writer.shape(&shapes::block(), 2, Some(material));
    }
    let model = read(&writer.glb()).unwrap();
    assert_eq!(model.parts[0].materials, [0, 1, 2]);
    let [painted, leaf, glass] = [0, 1, 2].map(|n| &model.materials[n]);
    assert_eq!((painted.metal, painted.roughness, painted.occlusion_strength), (0.25, 0.5, 0.75));
    assert_eq!((painted.glow.0, painted.cut_off), ([4.0, 2.0, 0.0], 0.0));
    assert_eq!(leaf.base.0, [0.5, 0.25, 1.0]);
    assert!((leaf.cut_off - 0.5).abs() < 1e-6, "40 percent of 80 percent");
    assert_eq!(glass.cut_off, 0.5);
    // Colour, roughness with dark corners, leaf. The same image is another texture when it means something else.
    assert_eq!(model.textures.len(), 3);
    let sizes: Vec<_> = model.textures.iter().map(|t| (t.width(), t.height(), t.levels(), t.meaning())).collect();
    use assets::Meaning::{Colour, Numbers};
    assert_eq!(sizes, [(32, 24, 6, Colour), (32, 24, 6, Numbers), (16, 8, 5, Colour)]);
    // Leaves and glass are seen from both sides.
    let level = &model.parts[0].mesh.levels()[0];
    assert_eq!((level.solid.len(), level.thin.len()), (36, 72));
    assert_eq!(model.notes.len(), 1);
    assert!(model.notes[0].contains("glass") && !model.notes[0].contains('\u{1b}'), "{:?}", model.notes);
}

#[test]
fn images_have_the_right_colours() {
    let four = image(JPEG).unwrap();
    assert_eq!((four.width(), four.height()), (32, 24));
    for (x, y, wanted) in [(4, 3, [220, 40, 40]), (27, 3, [40, 180, 60]), (4, 20, [40, 70, 210]), (27, 20, [240; 3])] {
        let got = four.pixels()[y * 32 + x];
        assert!((0..3).all(|c| got[c].abs_diff(wanted[c]) < 6) && got[3] == 255, "{got:?} instead of {wanted:?}");
    }
    // All kinds of PNG: grey, grey with opacity, three colours, a palette, 16 bits.
    let kinds: [(png::ColorType, png::BitDepth, &[u8], [u8; 4]); 5] = [
        (png::ColorType::Grayscale, png::BitDepth::Eight, &[90], [90, 90, 90, 255]),
        (png::ColorType::GrayscaleAlpha, png::BitDepth::Eight, &[90, 7], [90, 90, 90, 7]),
        (png::ColorType::Rgb, png::BitDepth::Eight, &[1, 2, 3], [1, 2, 3, 255]),
        (png::ColorType::Indexed, png::BitDepth::Two, &[0b0100_0000], [40, 50, 60, 255]),
        (png::ColorType::Rgba, png::BitDepth::Sixteen, &[1, 0, 2, 0, 3, 0, 4, 0], [1, 2, 3, 4]),
    ];
    for (colour, depth, pixel, wanted) in kinds {
        let mut bytes = Vec::new();
        let mut encoder = png::Encoder::new(&mut bytes, 1, 1);
        encoder.set_color(colour);
        encoder.set_depth(depth);
        encoder.set_palette(vec![10, 20, 30, 40, 50, 60]);
        encoder.write_header().unwrap().write_image_data(pixel).unwrap();
        assert_eq!(image(&bytes).unwrap().pixels(), [wanted], "{colour:?}");
    }
    assert!(image(b"GIF89a").unwrap_err().0.contains("neither PNG nor JPEG"));
}

/// A wave with many triangles: a square with `side` steps on each side.
fn wave(side: u32) -> Shape {
    let vertex = |n: u32| {
        let (x, z) = ((n % (side + 1)) as f32 / side as f32, (n / (side + 1)) as f32 / side as f32);
        let place = Vec3::new(x * 10.0, (x * 9.0).sin() * (z * 7.0).cos(), z * 10.0);
        assets::Vertex::new(place, Vec3::Y, glam::Vec2::new(x, z))
    };
    let square = |n: u32| {
        let a = n / side * (side + 1) + n % side;
        [a, a + side + 1, a + 1, a + 1, a + side + 1, a + side + 2]
    };
    let faces = assets::Faces { solid: (0..side * side).flat_map(square).collect(), ..Default::default() };
    Shape { vertices: (0..(side + 1).pow(2)).map(vertex).collect(), levels: vec![faces] }
}

#[test]
fn large_models_become_several_meshes_without_gaps() {
    let side = 300;
    let mut writer = Writer::default();
    writer.shape(&wave(side), 4, None);
    let model = read(&writer.glb()).unwrap();
    assert!(model.parts.len() > 1);
    let all: u32 = model.parts.iter().map(|p| p.mesh.triangles(0)).sum();
    assert_eq!(all, side * side * 2);
    // Where two parts meet, both keep every vertex at every level. So an edge there never loses a corner.
    let places = |mesh: &Mesh, level: usize| -> std::collections::HashSet<[i32; 3]> {
        corners(mesh, level).iter().map(|c| c.to_array().map(|v| (v * 500.0).round() as i32)).collect()
    };
    let [one, two] = [0, 1].map(|n| &model.parts[n].mesh);
    let shared: Vec<_> = places(one, 0).intersection(&places(two, 0)).copied().collect();
    assert!(shared.len() > 50, "{}", shared.len());
    for mesh in [one, two] {
        let coarsest = mesh.levels().len() - 1;
        assert!(coarsest > 0 && mesh.triangles(coarsest) < mesh.triangles(0) / 8);
        let left = places(mesh, coarsest);
        assert!(shared.iter().all(|place| left.contains(place)), "a gap between two parts");
    }
}

#[test]
fn files_next_to_the_model_are_read() {
    let mut writer = Writer::default();
    writer.shape(&shapes::block(), 2, None);
    let folder = std::env::temp_dir().join(format!("import-{}", std::process::id()));
    std::fs::create_dir_all(folder.join("parts")).unwrap();
    std::fs::write(folder.join("parts/the block.bin"), &writer.buffer).unwrap();
    let path = folder.join("block.gltf");
    std::fs::write(&path, writer.text(Some("parts/the%20block.bin")).to_string()).unwrap();
    assert_eq!(only(&import::model(&path, &Settings::default()).unwrap()).triangles(0), 12);
    std::fs::write(&path, writer.text(Some("parts/another.bin")).to_string()).unwrap();
    let why = import::model(&path, &Settings::default()).unwrap_err().0;
    assert!(why.contains("another.bin") && why.contains("block.gltf"), "{why}");
    std::fs::remove_dir_all(folder).unwrap();
}

/// A small file that uses nearly everything: tree, textures of both kinds, a normal map, exceptions, a strip.
fn everything() -> (Value, Vec<u8>) {
    let mut writer = Writer::default();
    let four = writer.texture(JPEG);
    let normals = writer.texture(&png(8, 8, |x, _| [128 + x as u8 * 4, 128, 250, 255]));
    writer.materials = vec![
        json!({ "name": "painted", "pbrMetallicRoughness": { "baseColorTexture": { "index": four, "extensions":
            { "KHR_texture_transform": { "offset": [0.5, 0], "rotation": 0.3, "scale": [2, 2] } } } },
            "normalTexture": { "index": normals, "scale": 0.8 }, "emissiveFactor": [0.1, 0.2, 0.3] }),
        json!({ "alphaMode": "MASK", "doubleSided": true, "occlusionTexture": { "index": four } }),
    ];
    let ball = Shape { levels: shapes::ball().levels[2..3].to_vec(), ..shapes::ball() };
    let ball = writer.shape(&ball, 2, Some(0));
    let square = writer.floats(&[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [1.0, 1.0, 0.0]]);
    let index = writer.raw(&[2]);
    let value = writer.raw(&[0; 12]);
    let odd = writer.accessor(json!({ "bufferView": index + 2, "componentType": 5126, "type": "VEC3", "count": 4,
        "min": [0, 0, 0], "max": [1, 1, 0],
        "sparse": { "count": 1, "indices": { "bufferView": index, "componentType": 5121 }, "values": { "bufferView": value } } }));
    writer.raw(&[0x3F; 48]);
    writer.meshes.push(json!({ "primitives": [
        { "attributes": { "POSITION": square }, "mode": 5, "material": 1 }, { "attributes": { "POSITION": odd }, "mode": 5 } ] }));
    writer.nodes = vec![
        json!({ "children": [1, 2], "rotation": [0, 0.6, 0, 0.8] }),
        json!({ "mesh": ball, "scale": [1, 2, -1] }),
        json!({ "mesh": ball + 1, "translation": [1, 2, 3] }),
    ];
    (writer.text(None), writer.buffer)
}

/// Changes one thing in the text and returns why the file is refused.
fn why(change: impl Fn(&mut Value)) -> String {
    let (mut text, buffer) = everything();
    change(&mut text);
    match read(&pack(text.to_string().as_bytes(), &buffer)) {
        Ok(_) => panic!("nobody noticed: {text}"),
        Err(e) => e.0,
    }
}

#[test]
fn damaged_and_enormous_files_are_errors() {
    let (text, buffer) = everything();
    assert_eq!(read(&pack(text.to_string().as_bytes(), &buffer)).unwrap().parts.len(), 1);

    let places = text["meshes"][0]["primitives"][0]["attributes"]["POSITION"].as_u64().unwrap() as usize;
    /// What the error says, and what is damaged.
    type Damage<'a> = (&'a str, &'a dyn Fn(&mut Value));
    let wrong: [Damage<'_>; 31] = [
        ("uses numbers 999", &|t| t["meshes"][0]["primitives"][0]["attributes"]["POSITION"] = 999.into()),
        ("uses numbers 999", &|t| t["meshes"][0]["primitives"][0]["indices"] = 999.into()),
        ("uses material 999", &|t| t["meshes"][0]["primitives"][0]["material"] = 999.into()),
        ("uses mesh 999", &|t| t["nodes"][1]["mesh"] = 999.into()),
        ("uses node 999", &|t| t["nodes"][0]["children"][0] = 999.into()),
        ("no scene 999", &|t| t["scene"] = 999.into()),
        ("two places", &|t| t["nodes"][2]["children"] = json!([0])),
        ("two places", &|t| t["nodes"][1]["children"] = json!([2])),
        ("lie outside", &|t| t["accessors"][places]["count"] = 200_000.into()),
        ("lie outside", &|t| t["accessors"][places]["byteOffset"] = u64::MAX.into()),
        ("allowed is 1 to", &|t| t["accessors"][places]["count"] = u64::MAX.into()),
        ("allowed is 1 to", &|t| t["accessors"][places]["count"] = 0.into()),
        ("unknown type", &|t| t["accessors"][places]["componentType"] = 5124.into()),
        ("do not fit their purpose", &|t| t["accessors"][places]["type"] = "MAT4".into()),
        ("do not fit their purpose", &|t| t["accessors"][places]["type"] = "VEC2".into()),
        ("places, but", &|t| t["accessors"][places + 1]["count"] = 5.into()),
        ("wrong type", &|t| {
            let corners = t["meshes"][0]["primitives"][0]["indices"].as_u64().unwrap() as usize;
            t["accessors"][corners]["componentType"] = 5122.into();
        }),
        ("outside of them", &|t| t["bufferViews"][3]["byteOffset"] = u64::MAX.into()),
        ("outside of them", &|t| t["bufferViews"][3]["byteLength"] = u64::MAX.into()),
        ("bytes instead of", &|t| t["buffers"][0]["byteLength"] = u64::MAX.into()),
        ("impossible place", &|t| t["nodes"][1]["scale"] = json!([1e30, 1, 1])),
        ("bends space", &|t| t["nodes"][1]["matrix"] = json!(vec![1e38; 16])),
        ("bends space", &|t| t["nodes"][1]["matrix"] = json!(vec![1; 16])),
        ("further than", &|t| t["nodes"][1]["translation"] = json!([1e6, 0, 0])),
        ("roughness", &|t| t["materials"][0]["pbrMetallicRoughness"]["roughnessFactor"] = 1e20.into()),
        ("glow", &|t| t["materials"][0]["emissiveFactor"] = json!([-1, 0, 0])),
        ("unknown kind of transparency", &|t| t["materials"][0]["alphaMode"] = "SOMETIMES".into()),
        ("has no image", &|t| t["materials"][0]["normalTexture"]["index"] = 999.into()),
        ("neither PNG nor JPEG", &|t| t["images"][0]["bufferView"] = (places as u64 + 3).into()),
        ("impossible texture", &|t| {
            t["materials"][0]["pbrMetallicRoughness"]["baseColorTexture"]["extensions"]["KHR_texture_transform"]["scale"] =
                json!([1e30, 1]);
        }),
        ("exceptions", &|t| {
            let odd = t["accessors"].as_array().unwrap().len() - 1;
            t["accessors"][odd]["sparse"]["count"] = 1_000_000.into();
        }),
    ];
    for (n, (wanted, change)) in wrong.into_iter().enumerate() {
        let got = why(change);
        assert!(got.contains(wanted), "case {n} should say '{wanted}' and says: {got}");
    }

    // A quarter of a billion triangles out of nothing: numbers without a buffer are zeros.
    let got = why(|t| {
        let places = json!({ "componentType": 5126, "type": "VEC3", "count": 1 << 28 });
        t["accessors"].as_array_mut().unwrap().push(places);
        let last = t["accessors"].as_array().unwrap().len() - 1;
        t["meshes"][1]["primitives"][0] = json!({ "attributes": { "POSITION": last }, "mode": 5 });
    });
    assert!(got.contains("triangles"), "{got}");
    // An image that would need 16 GB.
    let mut bomb = png(1, 1, |_, _| [0; 4]);
    bomb[16..24].copy_from_slice(&[0, 0, 0xFF, 0xFF, 0, 0, 0xFF, 0xFF]);
    assert!(image(&bomb).is_err());
    let mut bomb = JPEG.to_vec();
    let start = bomb.windows(2).position(|w| w == [0xFF, 0xC0]).unwrap() + 5;
    bomb[start..start + 4].copy_from_slice(&[0xFF; 4]);
    assert!(image(&bomb).is_err());
    // Half of an image is no image.
    assert!(image(&JPEG[..JPEG.len() / 2]).is_err());
    let whole = png(64, 64, |x, y| [x as u8 * 3, y as u8 * 3, (x ^ y) as u8, 255]);
    assert!(image(&whole).is_ok() && image(&whole[..whole.len() / 2]).is_err() && image(&whole[..60]).is_err());
}

/// Random numbers that are the same on every computer.
struct Random(u64);

impl Random {
    fn below(&mut self, end: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % end.max(1) as u64) as usize
    }
}

/// Every number somewhere in the text.
fn all_numbers<'a>(value: &'a mut Value, found: &mut Vec<&'a mut Value>) {
    match value {
        Value::Number(_) => found.push(value),
        Value::Array(all) => all.iter_mut().for_each(|v| all_numbers(v, found)),
        Value::Object(all) => all.values_mut().for_each(|v| all_numbers(v, found)),
        _ => {}
    }
}

/// Damages the file in one of several ways.
fn damage(random: &mut Random, text: &Value, buffer: &[u8]) -> Vec<u8> {
    let (mut text, mut buffer) = (text.clone(), buffer.to_vec());
    match random.below(5) {
        // A number in the text becomes one that nobody expects.
        0 | 1 => {
            let mut numbers = Vec::new();
            all_numbers(&mut text, &mut numbers);
            let at = random.below(numbers.len());
            let odd = [
                json!(0),
                json!(1),
                json!(2),
                json!(7),
                json!(255),
                json!(65536),
                json!(-1),
                json!(0.5),
                json!(1e30),
                json!(-1e38),
                json!(u32::MAX),
                json!(u64::MAX),
                json!(i64::MIN),
                json!(5123),
                json!(5126),
            ];
            *numbers[at] = odd[random.below(odd.len())].clone();
        }
        // Bytes in the buffer change: places, triangles, and what is inside of the images.
        2 => {
            for _ in 0..=random.below(4) {
                let at = random.below(buffer.len());
                buffer[at] = random.below(256) as u8;
            }
        }
        // The same for the whole file, or its end is missing.
        kind => {
            let mut file = pack(text.to_string().as_bytes(), &buffer);
            if kind == 3 {
                let at = random.below(file.len());
                file[at] = random.below(256) as u8;
            } else {
                file.truncate(random.below(file.len()));
            }
            return file;
        }
    }
    pack(text.to_string().as_bytes(), &buffer)
}

/// How many damaged files the tests try. `ROUNDS=100000` for a long look.
fn rounds() -> usize {
    std::env::var("ROUNDS").ok().and_then(|n| n.parse().ok()).unwrap_or(4000)
}

/// Runs `one` that many times on several threads, and says which file it was if it panics. `one` returns the file, and
/// whether it was still good. Returns how many were.
fn hunt(name: &str, one: impl Fn(&mut Random, &mut Vec<u8>) -> bool + Sync) -> usize {
    let threads = 8;
    std::thread::scope(|scope| {
        let work = |thread: usize| {
            let one = &one;
            move || {
                let mut random = Random(0x9E37_79B9_7F4A_7C15 ^ (thread as u64 + 1));
                let mut good = 0;
                for round in 0..rounds() / threads {
                    let mut file = Vec::new();
                    let try_it = std::panic::AssertUnwindSafe(|| one(&mut random, &mut file));
                    match std::panic::catch_unwind(try_it) {
                        Ok(fine) => good += usize::from(fine),
                        Err(_) => {
                            let path = std::env::temp_dir().join(format!("{name}-{thread}-{round}"));
                            std::fs::write(&path, &file).unwrap();
                            panic!("a panic in round {round} of thread {thread}: {}", path.display());
                        }
                    }
                }
                good
            }
        };
        let running: Vec<_> = (0..threads).map(|t| scope.spawn(work(t))).collect();
        running.into_iter().map(|t| t.join().unwrap()).sum()
    })
}

/// Thousands of damaged files. Each is an error or a model whose numbers are all right, never a panic.
#[test]
fn nothing_in_a_model_can_make_us_panic() {
    let (text, buffer) = everything();
    let good = hunt("model", |random, file| {
        *file = damage(random, &text, &buffer);
        match read(file) {
            Ok(model) => {
                assert!(model.parts.iter().all(|p| p.materials.iter().all(|m| *m < model.materials.len())));
                true
            }
            Err(why) => {
                assert!(!why.0.is_empty() && why.0.len() < 1000, "{why}");
                false
            }
        }
    });
    // Both must happen often, or the test looks at nothing.
    assert!((rounds() / 20..rounds() * 3 / 4).contains(&good), "{good} of {} files are still good", rounds());
}

#[test]
fn nothing_in_an_image_can_make_us_panic() {
    let palette = {
        let mut bytes = Vec::new();
        let mut encoder = png::Encoder::new(&mut bytes, 20, 20);
        encoder.set_color(png::ColorType::Indexed);
        encoder.set_depth(png::BitDepth::Four);
        encoder.set_palette((0..48).collect::<Vec<u8>>());
        encoder.write_header().unwrap().write_image_data(&[0x5A; 200]).unwrap();
        bytes
    };
    let soft = png(24, 24, |x, y| [x as u8 * 9, y as u8 * 9, (x ^ y) as u8 * 7, 255]);
    let files = [JPEG.to_vec(), JPEG.to_vec(), palette, soft];
    let good = hunt("image", |random, file| {
        *file = files[random.below(files.len())].clone();
        if random.below(8) == 0 {
            file.truncate(random.below(file.len()));
        }
        for _ in 0..random.below(4) {
            let at = random.below(file.len());
            if let Some(byte) = file.get_mut(at) {
                *byte = random.below(256) as u8;
            }
        }
        image(file).is_ok()
    });
    assert!((rounds() / 20..rounds() * 3 / 4).contains(&good), "{good} of {} files are still good", rounds());
}
