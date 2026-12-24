//! Small scenes that show one feature each. The picture tests use them, so each is chosen in a way that a mistake
//! changes many pixels.

use assets::{Image, Light, Material, Meaning, Shape, Srgb, Textures, shapes};
use glam::{Quat, Vec2, Vec3};
use renderer::{Effect, Error, Grid, Lamp, Marked, MaterialId, MeshId, Move, Object, Placement, Scene, TextureId};

use words::{Line, Words};

use super::{Set, Wish, resting};
use crate::paint;

type Made = Result<Set, Error>;

/// A scene with a large piece of ground, and short ways to add things.
struct Studio<'a> {
    scene: Scene,
    wish: &'a Wish,
}

impl Studio<'_> {
    fn new<'a>(wish: &'a Wish, ground: Srgb) -> Result<Studio<'a>, Error> {
        let mut studio = Studio { scene: Scene::new(), wish };
        let plane = studio.mesh(&shapes::plane())?;
        studio.put(plane, [0.0, 0.0, 0.0], Vec3::splat(400.0), MaterialId::PLAIN, ground)?;
        Ok(studio)
    }

    fn mesh(&mut self, shape: &Shape) -> Result<MeshId, Error> {
        self.scene.add_mesh(shape.pack()?)
    }

    fn texture(&mut self, image: Image, meaning: Meaning, cut_off: f32) -> Result<TextureId, Error> {
        self.scene.add_texture(image.into_texture(meaning, cut_off)?)
    }

    fn put(
        &mut self,
        mesh: MeshId,
        at: [f32; 3],
        scale: Vec3,
        material: MaterialId,
        colour: Srgb,
    ) -> Result<(), Error> {
        self.put_turned(mesh, at, scale, Quat::IDENTITY, material, colour)
    }

    fn put_turned(
        &mut self,
        mesh: MeshId,
        [x, y, z]: [f32; 3],
        scale: Vec3,
        rotation: Quat,
        material: MaterialId,
        colour: Srgb,
    ) -> Result<(), Error> {
        let mut object = Object { material, ..resting(self.wish.at(x, y, z), scale, mesh, colour) };
        object.placement.rotation = rotation;
        self.scene.add(&object).map(|_| ())
    }

    fn seen(self, eye: Vec3, target: Vec3, field_of_view: f32) -> Made {
        Ok(Set { camera: self.wish.still(eye, target, field_of_view), scene: self.scene })
    }
}

pub(super) fn cube(wish: &Wish) -> Made {
    let mut scene = Scene::new();
    let mesh = scene.add_mesh(shapes::block().pack()?)?;
    let mut cube = resting(wish.at(0.0, 0.0, 0.0), Vec3::ONE, mesh, Srgb::hex(0xE8_8A_2D));
    cube.placement.rotation = Quat::from_rotation_y(0.6);
    scene.add(&cube)?;
    Ok(Set { scene, camera: wish.still(Vec3::new(0.0, 1.2, 2.2), Vec3::ZERO, 0.7) })
}

pub(super) fn all_shapes(wish: &Wish) -> Made {
    let mut studio = Studio::new(wish, Srgb::hex(0x7C_8A_6A))?;
    let all = [shapes::ball(), shapes::capsule(), shapes::cone(), shapes::cylinder(), shapes::wedge(), shapes::block()];
    let colours = [0xD6_4B_3C, 0x4C_9F_70, 0xE6_B8_3A, 0x4A_7F_C1, 0x9A_62_B5, 0xD9_7A_3A].map(Srgb::hex);
    let mut meshes = Vec::new();
    for shape in all {
        meshes.push(studio.mesh(&shape)?);
    }
    // Rows that go back into the distance, so that every level of detail is used.
    let rows = wish.count.unwrap_or(240) / meshes.len();
    for row in 0..rows {
        for (n, mesh) in meshes.iter().enumerate() {
            let tall = if n == 1 { 1.0 } else { 0.5 };
            let at = [(n as f32 - 2.5) * 1.5, tall, -(row as f32) * 1.8];
            let turn = Quat::from_rotation_y((row * 7 + n) as f32);
            studio.put_turned(*mesh, at, Vec3::ONE, turn, MaterialId::PLAIN, colours[(n + row) % 6])?;
        }
    }
    studio.seen(Vec3::new(0.0, 3.2, 5.5), Vec3::new(0.0, 0.2, -4.0), 0.9)
}

pub(super) fn materials(wish: &Wish) -> Made {
    let mut studio = Studio::new(wish, Srgb::hex(0x8A_8A_86))?;
    let ball = studio.mesh(&shapes::ball())?;
    let rows: [fn(f32) -> Material<TextureId>; 3] = [
        |roughness| Material::plain(Srgb::hex(0xC8_3A_2E), roughness),
        |roughness| Material::metal(Srgb::hex(0xFF_C3_56), roughness),
        |roughness| Material::metal(Srgb::hex(0xF2_F2_F0), roughness),
    ];
    for (row, make) in rows.into_iter().enumerate() {
        for n in 0..6 {
            let material = studio.scene.add_material(&make(n as f32 / 5.0))?;
            let at = [(n as f32 - 2.5) * 1.15, 0.5, row as f32 * -1.3];
            studio.put(ball, at, Vec3::ONE, material, Srgb::WHITE)?;
        }
    }
    let glowing = Material::plain(Srgb::hex(0x20_20_20), 0.6).glowing(Light([0.3, 2.2, 4.0]));
    let material = studio.scene.add_material(&glowing)?;
    studio.put(ball, [0.0, 0.25, 0.95], Vec3::splat(0.5), material, Srgb::WHITE)?;
    studio.seen(Vec3::new(0.0, 2.6, 4.6), Vec3::new(0.0, 0.3, -1.0), 0.8)
}

pub(super) fn lamps(wish: &Wish) -> Made {
    let mut studio = Studio::new(wish, Srgb::hex(0x10_10_10))?;
    let ball = studio.mesh(&shapes::ball())?;
    let block = studio.mesh(&shapes::block())?;
    let plane = studio.mesh(&shapes::plane())?;
    let floor = studio.scene.add_material(&Material::plain(Light::WHITE, 0.35))?;
    studio.put(plane, [0.0, 0.01, 0.0], Vec3::splat(60.0), floor, Srgb::hex(0x70_70_70))?;
    let around = &mut studio.scene.surroundings;
    around.sun = Light::NONE;
    (around.zenith, around.horizon) = (Light([0.004, 0.006, 0.014]), Light([0.012, 0.016, 0.028]));
    around.ground = Light([0.004; 3]);
    let colours = [0xFF_8A_3C, 0x3C_A8_FF, 0xFF_4F_7A, 0x7C_FF_6A, 0xFF_E0_9A];
    for n in 0..wish.count.unwrap_or(10) {
        let (sin, cos) = (n as f32 * 2.4).sin_cos();
        let far = 1.2 + n as f32 * 0.55;
        let at = [cos * far, 0.8, sin * far];
        let light = Srgb::hex(colours[n % colours.len()]).light();
        let bulb = studio.scene.add_material(&Material::plain(Light::WHITE, 1.0).glowing(light.times(6.0)))?;
        studio.put(ball, at, Vec3::splat(0.12), bulb, Srgb::WHITE)?;
        let position = wish.at(at[0], at[1], at[2]);
        studio.scene.surroundings.lamps.push(Lamp { position, light: light.times(1.6), reach: 6.0 });
        let beside = [at[0] * 1.25, 0.36, at[2] * 1.25 - 0.4];
        let mesh = if n % 2 == 0 { block } else { ball };
        studio.put(mesh, beside, Vec3::splat(0.7), MaterialId::PLAIN, Srgb::hex(0xD0_D0_D0))?;
    }
    studio.seen(Vec3::new(0.0, 5.0, 8.5), Vec3::new(0.0, 0.0, 0.3), 0.8)
}

/// Near and far shadows, one from a tower behind the camera, and one below something that floats.
pub(super) fn shadows(wish: &Wish) -> Made {
    let mut studio = Studio::new(wish, Srgb::hex(0xB4_AE_9C))?;
    let block = studio.mesh(&shapes::block())?;
    let ball = studio.mesh(&shapes::ball())?;
    let cylinder = studio.mesh(&shapes::cylinder())?;
    studio.scene.surroundings.sun_direction = Vec3::new(0.62, 0.62, 0.48);
    let mut put = |mesh, at, scale, colour| studio.put(mesh, at, scale, MaterialId::PLAIN, Srgb::hex(colour));
    put(block, [6.4, 7.0, 9.6], Vec3::new(1.4, 14.0, 1.4), 0xFF_FF_FF)?;
    put(ball, [-0.6, 1.1, -0.9], Vec3::splat(1.2), 0xC8_4B_3A)?;
    put(cylinder, [1.3, 1.1, -0.6], Vec3::new(0.12, 2.2, 0.12), 0x40_40_48)?;
    put(cylinder, [2.0, 1.1, -0.9], Vec3::new(0.12, 2.2, 0.12), 0x40_40_48)?;
    put(block, [1.65, 2.2, -0.75], Vec3::new(1.4, 0.12, 0.5), 0x40_40_48)?;
    for n in 0..5 {
        let far = 13.0 * 1.7f32.powi(n);
        let side = if n % 2 == 0 { -0.2 } else { 0.5 } * far;
        let tall = far * 0.2;
        put(block, [side, tall / 2.0, -far], Vec3::new(tall * 0.6, tall, tall * 0.6), 0x5A_86_A8)?;
    }
    studio.seen(Vec3::new(0.0, 7.5, 8.0), Vec3::new(0.0, 0.0, -6.0), 0.9)
}

/// Squares up to the horizon. They need smaller versions of the texture, or the distance would flicker.
pub(super) fn tiles(wish: &Wish) -> Made {
    let mut studio = Studio::new(wish, Srgb::hex(0x60_60_60))?;
    let floor = studio.mesh(&shapes::plane().with_uv(Vec2::splat(100.0)))?;
    let squares = paint::chequers(64, 2, Srgb::hex(0xC4_C0_B8), Srgb::hex(0x5C_68_80))?;
    let base = Some(studio.texture(squares, Meaning::Colour, 0.0)?);
    let textures = Textures { base, ..Textures::default() };
    let material = studio.scene.add_material(&Material { textures, ..Material::default() })?;
    studio.put(floor, [0.0, 0.01, 0.0], Vec3::splat(300.0), material, Srgb::WHITE)?;
    studio.seen(Vec3::new(0.3, 2.4, 5.6), Vec3::new(0.1, 1.2, 0.0), 0.75)
}

/// Something to stand on, as calm as possible, so that a game is what one sees. Large enough for the game.
pub(super) fn floor(wish: &Wish) -> Made {
    let mut scene = Scene::new();
    // Tiles of a metre, and every fourth line a little stronger.
    let tiles = Image::paint(256, 256, |x, y| {
        let line = |v: u32| match (v % 64, v / 64) {
            (0, 0) => 26,
            (0, _) => 12,
            _ => 0,
        };
        let chequer = if (x / 64 + y / 64).is_multiple_of(2) { 5 } else { 0 };
        let [r, g, b] = [148, 152, 146].map(|c| c - chequer - line(x).max(line(y)));
        [r as u8, g as u8, b as u8, 255]
    })?;
    let base = Some(scene.add_texture(tiles.into_texture(Meaning::Colour, 0.0)?)?);
    let textures = Textures { base, ..Textures::default() };
    let material = scene.add_material(&Material { textures, roughness: 0.9, ..Material::default() })?;
    let side = scenery::floor_side(wish.open);
    let mesh = scene.add_mesh(shapes::plane().with_uv(Vec2::splat(side / 4.0)).pack()?)?;
    let object = resting(wish.at(0.0, 0.0, 0.0), Vec3::splat(side), mesh, Srgb::WHITE);
    scene.add(&Object { material, ..object })?;
    let camera = wish.still(Vec3::new(0.0, 1.7, 6.0), Vec3::new(0.0, 0.8, 0.0), 1.0);
    Ok(Set { scene, camera })
}

/// One thing is chosen and half hidden, another one has holes, and somebody points at a third one. The grid lies on the
/// ground, and things stand on it.
pub(super) fn guides(wish: &Wish) -> Made {
    let mut studio = Studio::new(wish, Srgb::hex(0x8A_93_86))?;
    let (block, ball) = (studio.mesh(&shapes::block())?, studio.mesh(&shapes::ball())?);
    let (cone, plane) = (studio.mesh(&shapes::cone())?, studio.mesh(&shapes::plane().as_thin())?);
    let holes = Image::paint(64, 64, |x, y| {
        let round = Vec2::new(x as f32 - 31.5, y as f32 - 31.5).length();
        [214, 196, 150, if (12.0..30.0).contains(&round) { 255 } else { 0 }]
    })?;
    let base = Some(studio.texture(holes, Meaning::Colour, 0.5)?);
    let ring = studio.scene.add_material(&Material {
        textures: Textures { base, ..Textures::default() },
        cut_off: 0.5,
        ..Material::default()
    })?;
    let mark = |studio: &mut Studio<'_>, mesh, at: [f32; 3], scale, rotation, material, colour, chosen| {
        let mut object = Object { material, ..resting(studio.wish.at(at[0], at[1], at[2]), scale, mesh, colour) };
        object.placement.rotation = rotation;
        let id = studio.scene.add(&object)?;
        if let Some(chosen) = chosen {
            studio.scene.guides.marked.push(Marked { object: id, placement: object.placement, chosen });
        }
        Ok::<_, Error>(())
    };
    let (plain, still) = (MaterialId::PLAIN, Quat::IDENTITY);
    mark(&mut studio, ball, [-0.6, 0.7, -0.6], Vec3::splat(1.4), still, plain, Srgb::hex(0xC9_55_3E), Some(true))?;
    mark(&mut studio, block, [-0.95, 0.45, 0.6], Vec3::new(0.7, 0.9, 0.5), still, plain, Srgb::hex(0x55_6B_7A), None)?;
    mark(&mut studio, cone, [1.0, 0.6, -0.4], Vec3::splat(1.2), still, plain, Srgb::hex(0xE6_C2_5A), Some(false))?;
    let upright = Quat::from_rotation_x(std::f32::consts::FRAC_PI_2);
    mark(&mut studio, plane, [2.3, 0.7, 0.4], Vec3::splat(1.3), upright, ring, Srgb::WHITE, Some(true))?;
    let guides = &mut studio.scene.guides;
    guides.chosen.line = Srgb::hex(0xE2_45_2B);
    guides.chosen.rim = Srgb::WHITE;
    guides.pointed.behind = 0.8;
    guides.grid = Some(Grid {
        // Not at the origin of the world, but at that of the scene.
        height: wish.origin.y,
        side: 0.5,
        reach: 40.0,
        colour: Srgb::hex(0x20_20_20),
        strength: 0.5,
        axes: [Srgb::hex(0xD0_3A_30), Srgb::hex(0x30_60_D0)],
    });
    studio.seen(Vec3::new(0.6, 2.0, 4.2), Vec3::new(0.5, 0.45, 0.0), 0.8)
}

/// Colours, roughness, metal, dark corners and glow from images.
pub(super) fn textures(wish: &Wish) -> Made {
    let mut studio = Studio::new(wish, Srgb::hex(0x7A_80_84))?;
    let block = studio.mesh(&shapes::block())?;
    let ball = studio.mesh(&shapes::ball())?;

    let letter = studio.texture(paint::letter(64)?, Meaning::Colour, 0.0)?;
    // Four squares: dark corner, rough, smooth, metal.
    let kinds = Image::paint(64, 64, |x, y| match (x / 32, y / 32) {
        (0, 0) => [40, 255, 0, 255],
        (1, 0) => [255, 255, 0, 255],
        (0, 1) => [255, 30, 0, 255],
        _ => [255, 60, 255, 255],
    })?;
    let kinds = studio.texture(kinds, Meaning::Numbers, 0.0)?;
    let rings = Image::paint(64, 64, |x, y| {
        let far = (x as f32 - 31.5).hypot(y as f32 - 31.5);
        if (12.0..18.0).contains(&far) { [255, 190, 60, 255] } else { [0, 0, 0, 255] }
    })?;
    let rings = studio.texture(rings, Meaning::Colour, 0.0)?;

    let mut material = |textures: Textures<TextureId>, glow: f32| {
        let metal = f32::from(textures.surface.is_some());
        studio.scene.add_material(&Material {
            textures,
            glow: Light::WHITE.times(glow),
            roughness: if metal > 0.0 { 1.0 } else { 0.8 },
            metal,
            ..Material::default()
        })
    };
    let lettered = material(Textures { base: Some(letter), ..Textures::default() }, 0.0)?;
    let mixed = material(Textures { surface: Some(kinds), ..Textures::default() }, 0.0)?;
    let ringed = material(Textures { base: Some(letter), glow: Some(rings), ..Textures::default() }, 2.0)?;

    let turned = Quat::from_rotation_y(0.5);
    studio.put_turned(block, [-1.9, 0.8, 0.0], Vec3::splat(1.6), turned, lettered, Srgb::WHITE)?;
    studio.put_turned(block, [0.35, 0.7, 0.3], Vec3::splat(1.4), turned, mixed, Srgb::hex(0xD8_A8_60))?;
    studio.put_turned(ball, [2.3, 0.8, 0.0], Vec3::splat(1.6), turned, ringed, Srgb::hex(0xC0_D0_FF))?;
    studio.seen(Vec3::new(0.3, 2.4, 5.6), Vec3::new(0.1, 0.5, 0.0), 0.75)
}

/// Normal maps: on a ball, on a block, and on a wall whose texture is mirrored.
pub(super) fn bumps(wish: &Wish) -> Made {
    let mut studio = Studio::new(wish, Srgb::hex(0x74_78_70))?;
    // Light from the side shows every bump.
    studio.scene.surroundings.sun_direction = Vec3::new(0.75, 0.45, 0.35);
    let ball = studio.mesh(&shapes::ball().with_uv(Vec2::new(4.0, 2.0)))?;
    let block = studio.mesh(&shapes::block())?;
    let mut mirrored = shapes::block().with_uv(Vec2::new(-1.0, 1.0));
    mirrored.find_tangents();
    let mirrored = studio.mesh(&mirrored)?;

    // Half balls next to an arrow that points up, so that turned light would be seen.
    let height = |x: f32, y: f32| {
        let (u, v) = ((x * 2.0).fract() - 0.5, (y * 2.0).fract() - 0.5);
        if x < 0.5 || y < 0.5 {
            (0.16 - u * u - v * v).max(0.0).sqrt() * 0.22
        } else {
            let arrow = (u.abs() < 0.1 && v > -0.1 && v < 0.38) || (u.abs() < 0.35 * (v + 0.42) && v < -0.05);
            if arrow { 0.05 } else { 0.0 }
        }
    };
    let normals = studio.texture(paint::bumps(128, height)?, Meaning::Normals, 0.0)?;
    let mut material = |normal_strength: f32| {
        let textures = Textures { normal: Some(normals), ..Textures::default() };
        studio.scene.add_material(&Material { textures, normal_strength, roughness: 0.45, ..Material::default() })
    };
    let (deep, flat) = (material(1.0)?, material(0.35)?);
    let colour = Srgb::hex(0xC8_BC_A8);
    studio.put(ball, [-1.7, 0.75, 0.0], Vec3::splat(1.5), deep, colour)?;
    studio.put_turned(block, [0.1, 0.7, 0.0], Vec3::splat(1.4), Quat::from_rotation_y(0.35), deep, colour)?;
    studio.put_turned(mirrored, [1.95, 0.7, 0.0], Vec3::splat(1.4), Quat::from_rotation_y(0.35), deep, colour)?;
    studio.put(block, [0.1, 0.15, 1.25], Vec3::new(3.0, 0.3, 0.8), flat, colour)?;
    studio.seen(Vec3::new(0.4, 2.0, 4.6), Vec3::new(0.1, 0.55, 0.0), 0.75)
}

/// Thin things with holes, from both sides, and their shadows.
pub(super) fn leaves(wish: &Wish) -> Made {
    let mut studio = Studio::new(wish, Srgb::hex(0x9C_90_74))?;
    studio.scene.surroundings.sun_direction = Vec3::new(0.35, 0.8, 0.45);
    let upright = Quat::from_rotation_x(std::f32::consts::FRAC_PI_2);
    let leaf = |turn: f32| {
        let mut card = shapes::plane().turned(upright).turned(Quat::from_rotation_y(turn)).as_thin();
        // Textures repeat, so without the upper rows. The stem at the lower edge would shine through there.
        card.vertices.iter_mut().for_each(|v| v.uv.y = v.uv.y * 0.95 + 0.05);
        card
    };
    let bush = Shape::joined(&[leaf(0.0), leaf(1.05), leaf(2.1)]);
    let bush = studio.mesh(&bush)?;
    let leaves = studio.texture(paint::leaves(128)?, Meaning::Colour, 0.5)?;
    let material = studio.scene.add_material(&Material {
        cut_off: 0.5,
        roughness: 0.6,
        textures: Textures { base: Some(leaves), ..Textures::default() },
        ..Material::default()
    })?;
    // From very near to so far away that only the smallest versions of the texture are left.
    for n in 0..26 {
        let far = 0.6 * 1.22f32.powi(n) - 0.6;
        let side = ((n as f32 * 2.4).sin() * 0.55 + if n % 2 == 0 { -0.3 } else { 0.3 }) * (1.6 + far * 0.45);
        let size = 1.5 + (n % 3) as f32 * 0.3;
        let turn = Quat::from_rotation_y(n as f32 * 0.9);
        studio.put_turned(bush, [side, size / 2.0, 0.9 - far], Vec3::splat(size), turn, material, Srgb::WHITE)?;
    }
    // Grass is lit like the ground it grows on. Every second one of these is seen from behind and looks the same.
    let mut blade = leaf(0.0);
    blade.vertices.iter_mut().for_each(|v| v.normal = Vec3::Y);
    let blade = studio.mesh(&blade)?;
    for n in 0..6 {
        let turn = Quat::from_rotation_y(n as f32 * std::f32::consts::PI + 0.25);
        studio.put_turned(blade, [n as f32 * 0.6 - 1.5, 0.35, 1.6], Vec3::splat(0.7), turn, material, Srgb::WHITE)?;
    }
    studio.seen(Vec3::new(0.0, 1.9, 4.4), Vec3::new(0.0, 0.7, -0.6), 0.85)
}

/// Towers that disappear in the fog, below a low sun.
pub(super) fn sky(wish: &Wish) -> Made {
    let mut studio = Studio::new(wish, Srgb::hex(0x6A_74_5C))?;
    let around = &mut studio.scene.surroundings;
    around.sun_direction = Vec3::new(0.015, 0.115, -1.0);
    around.sun = Light([1.0, 0.72, 0.42]);
    around.horizon = Light([0.50, 0.42, 0.38]);
    around.zenith = Light([0.08, 0.14, 0.34]);
    around.fog = 0.012;
    let block = studio.mesh(&shapes::block())?;
    for n in 0..9 {
        let far = 14.0 + n as f32 * 14.0;
        let side = (if n % 2 == 0 { -1.0 } else { 1.0 }) * (2.0 + far * 0.085);
        let size = Vec3::new(4.0, 9.0 + (n % 4) as f32 * 1.5, 4.0);
        studio.put(block, [side, size.y / 2.0, -far], size, MaterialId::PLAIN, Srgb::hex(0x9A_70_58))?;
    }
    studio.seen(Vec3::new(0.0, 3.0, 10.0), Vec3::new(0.0, 5.2, -20.0), 0.45)
}

/// Many bars that are thinner than they are far away: a picture made of edges.
pub(super) fn edges(wish: &Wish) -> Made {
    let mut studio = Studio::new(wish, Srgb::hex(0xC8_C4_BC))?;
    let block = studio.mesh(&shapes::block())?;
    for n in 0..36 {
        let share = n as f32 / 35.0;
        let turn = Quat::from_rotation_z((share - 0.5) * 0.9);
        let at = [(share - 0.5) * 5.0, 1.3, -(n % 3) as f32 * 0.4];
        studio.put_turned(block, at, Vec3::new(0.035, 2.6, 0.035), turn, MaterialId::PLAIN, Srgb::hex(0x22_24_2A))?;
    }
    studio.seen(Vec3::new(0.0, 1.5, 4.4), Vec3::new(0.0, 1.25, 0.0), 0.7)
}

/// Fields that are twice as bright from one to the next, in four colours, for the way from light to a screen.
pub(super) fn brightness(wish: &Wish) -> Made {
    let mut studio = Studio { scene: Scene::new(), wish };
    let around = &mut studio.scene.surroundings;
    (around.sun, around.zenith, around.horizon, around.ground) = (Light::NONE, Light::NONE, Light::NONE, Light::NONE);
    (around.fog, around.exposure) = (0.0, 0.7);
    let plane = studio.mesh(&shapes::plane().turned(Quat::from_rotation_x(std::f32::consts::FRAC_PI_2)))?;
    for (row, colour) in [[1.0, 1.0, 1.0], [1.0, 0.25, 0.05], [0.1, 0.9, 0.2], [0.05, 0.2, 1.0]].into_iter().enumerate()
    {
        for n in 0..12 {
            let glow = Light(colour).times(0.01 * 2f32.powi(n));
            let material = studio.scene.add_material(&Material::plain(Light::NONE, 1.0).glowing(glow))?;
            let at = [n as f32 - 5.5, 1.5 - row as f32, 0.0];
            studio.put(plane, at, Vec3::splat(0.92), material, Srgb::WHITE)?;
        }
    }
    studio.seen(Vec3::new(0.0, 0.0, 17.0), Vec3::ZERO, 0.4)
}

/// Things on their way from one tick of a game to the next.
pub(super) fn moving(wish: &Wish) -> Made {
    let mut studio = Studio::new(wish, Srgb::hex(0x86_8C_94))?;
    let capsule = studio.mesh(&shapes::capsule())?;
    let block = studio.mesh(&shapes::block())?;
    let mut moves = Vec::new();
    for n in 0..24 {
        let (column, row) = ((n % 8) as f32 - 3.5, (n / 8) as f32);
        let mesh = if n % 3 == 0 { capsule } else { block };
        let from = Placement {
            rotation: Quat::from_rotation_y(n as f32 * 0.3),
            scale: Vec3::splat(0.35 + 0.05 * (n % 4) as f32),
            ..Placement::at(wish.at(column * 1.1, 0.6, -row * 1.6))
        };
        let to = Placement {
            position: wish.at(column * 1.1 + 0.9, 0.6 + 0.8 * (n % 2) as f32, -row * 1.6),
            rotation: Quat::from_rotation_y(n as f32 * 0.3 + 1.4) * Quat::from_rotation_x(0.5),
            scale: from.scale * 1.6,
        };
        let colour = [0xD6_4B_3C, 0x4C_9F_70, 0xE6_B8_3A, 0x4A_7F_C1].map(Srgb::hex)[n % 4];
        let object = Object { placement: from, mesh, material: MaterialId::PLAIN, colour, moving: true };
        moves.push(Move { object: studio.scene.add(&object)?, from, to });
    }
    studio.scene.set_moves(&moves)?;
    studio.scene.blend = 0.4;
    studio.seen(Vec3::new(0.0, 2.8, 5.0), Vec3::new(0.2, 0.6, -1.2), 0.8)
}

/// Every effect twice: soon after its beginning, and shortly before its end. Something stands in front of some and behind
/// others.
pub(super) fn effects(wish: &Wish) -> Made {
    const KINDS: [Effect; 4] = [Effect::Sparks, Effect::Dust, Effect::Smoke, Effect::Glitter];
    let mut studio = Studio::new(wish, Srgb::hex(0x6E_7F_5C))?;
    let block = studio.mesh(&shapes::block())?;
    if let Some(count) = wish.count {
        // Spread over the picture in rows, so that all of them are seen at once.
        let side = (count as f32).sqrt().ceil().max(1.0);
        for n in 0..count {
            let (across, along) = (n as f32 % side, (n as f32 / side).floor());
            let place = wish.at((across / side - 0.5) * 24.0, 0.0, -along / side * 24.0);
            studio.scene.particles.begin(KINDS[n % 4], place, 1.0);
        }
        studio.scene.particles.advance(0.2);
        studio.scene.blend = 1.0;
        return studio.seen(Vec3::new(0.0, 9.0, 14.0), Vec3::new(0.0, 0.0, -8.0), 0.9);
    }
    // What begins in the first row is older by the length of the first step.
    for (z, step) in [(-1.6, 0.4), (1.2, 0.12)] {
        for (n, effect) in KINDS.into_iter().enumerate() {
            let x = (n as f32 - 1.5) * 2.4;
            studio.put(block, [x + 0.7, 0.4, z + 0.5], Vec3::splat(0.8), MaterialId::PLAIN, Srgb::hex(0x7A_88_B0))?;
            studio.scene.particles.begin(effect, wish.at(x, 0.0, z), 1.0);
        }
        studio.scene.particles.advance(step);
    }
    studio.scene.blend = 1.0;
    studio.seen(Vec3::new(0.0, 3.2, 7.5), Vec3::new(0.0, 0.7, 0.0), 0.85)
}

/// Lines in all corners, in several sizes, colours and alphabets, in front of light and dark.
pub(super) fn words(wish: &Wish) -> Made {
    let mut studio = Studio::new(wish, Srgb::hex(0x3A_4A_36))?;
    let block = studio.mesh(&shapes::block())?;
    studio.put(block, [0.0, 0.5, 0.0], Vec3::new(3.0, 1.0, 1.0), MaterialId::PLAIN, Srgb::hex(0xE8_E4_D8))?;
    let line = |text, at, size, colour| Line { text, at, size, colour: Srgb::hex(colour) };
    let lines = [
        line("Coins 7 of 14", [0.02, 0.03], 0.09, 0xFF_FF_FF),
        line("1:23.4", [0.98, 0.03], 0.09, 0xFF_D8_4A),
        line("You found them all!", [0.5, 0.42], 0.17, 0xFF_FF_FF),
        line("Ünïcödé: Ελλάδα, Привет", [0.5, 0.72], 0.07, 0x9A_E0_FF),
        line("small words, 0123456789, (gj)", [0.02, 0.98], 0.05, 0xFF_FF_FF),
        line("dark", [0.98, 0.98], 0.12, 0x10_10_18),
    ];
    let mut words = Words::new().map_err(Error::Refused)?;
    words.show(lines, &mut studio.scene.overlay);
    studio.seen(Vec3::new(0.0, 1.6, 4.0), Vec3::new(0.0, 0.7, 0.0), 0.85)
}
