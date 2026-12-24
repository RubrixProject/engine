//! Surfaces of the village: painted by code, compressed like those of a real game.

use std::f32::consts::TAU;

use assets::{Image, Light, Material, Meaning, Srgb, Texture, Textures};
use glam::Vec3;
use renderer::{Error, MaterialId, Scene, TextureId};

use scenery::random::{chance, hills, smooth};
use scenery::valley::{HOUSE_SKINS, Skin, TREE_SKINS};

use crate::paint::{self, Spot, bricks, pebbles, rough};

/// Every kind of surface. Several numbers behind each other belong to meshes with several slots.
pub(super) struct Skins {
    meadow: MaterialId,
    street: MaterialId,
    /// Wall, roof, timber, glass, stone: one set for each kind of house.
    houses: [MaterialId; HOUSE_SKINS as usize],
    hall: MaterialId,
    barn: MaterialId,
    /// Bark, dense leaves, single leaves.
    trees: [MaterialId; TREE_SKINS as usize],
    /// Bark, needles.
    conifer: MaterialId,
    rock: MaterialId,
    wall: MaterialId,
    hedge: MaterialId,
    grass: MaterialId,
    flowers: MaterialId,
    /// Planks, iron, stone, straw.
    things: MaterialId,
    /// Iron, bulb.
    lamp: MaterialId,
    /// Timber, cloth.
    stall: MaterialId,
}

fn rgb(code: u32) -> Vec3 {
    Vec3::from(Srgb::hex(code).0.map(|c| f32::from(c) / 255.0))
}

fn meadow(x: f32, y: f32) -> Spot {
    let blades = rough(x, y, [70, 70], 12);
    let share = blades * 0.75 + hills(x, y, [5, 5], 11) * 0.25;
    let green = rgb(0x4C_66_2C).lerp(rgb(0x86_9A_4C), smooth(0.2, 0.8, share));
    let dry = smooth(0.5, 0.95, rough(x, y, [6, 6], 13)) * 0.5;
    Spot {
        colour: green.lerp(rgb(0xA2_98_62), dry),
        height: blades * 0.012,
        roughness: 0.95,
        open: 0.55 + 0.45 * blades,
    }
}

fn cobbles(x: f32, y: f32) -> Spot {
    let ([a, b], edge) = pebbles(x, y, 12, 21);
    let stone = smooth(0.03, 0.3, edge);
    let grain = rough(x, y, [30, 30], 23);
    let tone = rgb(0x74_6E_66).lerp(rgb(0xA6_9E_90), chance(a, b, 22)) * (0.8 + 0.35 * grain);
    let joint = rgb(0x4E_49_38).lerp(rgb(0x5C_62_38), hills(x, y, [6, 6], 24));
    Spot {
        colour: joint.lerp(tone, stone),
        height: stone * 0.012 + grain * 0.002,
        roughness: 0.95 - 0.3 * stone,
        open: 0.35 + 0.65 * stone,
    }
}

/// Nearly white, because every house gives it another colour.
fn plaster(x: f32, y: f32) -> Spot {
    let (stains, grain) = (rough(x, y, [3, 3], 31), rough(x, y, [40, 40], 32));
    Spot { colour: Vec3::splat(0.78 + 0.14 * stains + 0.08 * grain), height: grain * 0.004, roughness: 0.9, open: 1.0 }
}

fn masonry(x: f32, y: f32, [across, down]: [u32; 2], stretch: f32, colours: [u32; 3], seed: u32) -> Spot {
    // Crooked edges, or stones would look like tiles in a bathroom.
    let bend = |n: u32| (rough(x, y, [across * 2, across * 2], seed + n) - 0.5) * 0.012;
    let ([a, b], edge) = bricks(x + bend(5), y + bend(6), across, down, stretch);
    let stone = smooth(0.05, 0.2, edge);
    let grain = rough(x, y, [48, 48], seed + 2);
    let [joint, dark, light] = colours.map(rgb);
    Spot {
        colour: joint.lerp(dark.lerp(light, chance(a, b, seed)) * (0.8 + 0.35 * grain), stone),
        height: (stone * (0.7 + 0.3 * chance(a, b, seed + 1)) + grain * 0.15) * 0.1 / down as f32,
        roughness: 0.92 - 0.12 * stone,
        open: 0.5 + 0.5 * stone,
    }
}

/// Clay tiles. Each row lies on the one below it, and every tile has a round end.
fn shingles(x: f32, y: f32) -> Spot {
    const ROWS: u32 = 9;
    const ACROSS: u32 = 11;
    let mut row = (y * ROWS as f32) as u32;
    let mut down = (y * ROWS as f32).fract();
    let part = |row: u32| {
        let u = x * ACROSS as f32 + (row % 3) as f32 / 3.0;
        (u as u32 % ACROSS, u.fract() * 2.0 - 1.0)
    };
    let (mut which, mut across) = part(row);
    // Outside of the round end one sees the row below.
    if down > 0.7 && (across / 0.96).powi(2) + ((down - 0.7) / 0.3).powi(2) > 1.0 {
        row = (row + 1) % ROWS;
        down = 0.0;
        (which, across) = part(row);
    }
    let grain = rough(x, y, [40, 40], 52);
    let gap = smooth(0.0, 0.12, 1.0 - across.abs());
    let tone = rgb(0xB8_A8_A0).lerp(rgb(0xF4_E8_E0), chance(which, row, 51));
    Spot {
        colour: tone * (0.75 + 0.35 * grain) * (0.55 + 0.45 * gap),
        height: (0.5 + 0.5 * down - 0.35 * across * across) * gap * 0.016,
        roughness: 0.8,
        open: (0.35 + 0.65 * smooth(0.0, 0.3, down)) * (0.6 + 0.4 * gap),
    }
}

fn planks(x: f32, y: f32) -> Spot {
    let which = (x * 8.0) as u32;
    let part = (x * 8.0).fract();
    let gap = smooth(0.0, 0.07, part.min(1.0 - part));
    let grain = rough(x, y + chance(which, 1, 41), [90, 4], 42);
    let tone = rgb(0x8C_70_50).lerp(rgb(0xB8_98_6C), chance(which, 0, 43));
    Spot {
        colour: rgb(0x24_1A_12).lerp(tone * (0.6 + 0.6 * grain), gap),
        height: gap * 0.01 + grain * 0.004,
        roughness: 0.85,
        open: 0.4 + 0.6 * gap,
    }
}

fn bark(x: f32, y: f32) -> Spot {
    let bent = x + 0.04 * (hills(x, y, [4, 6], 61) - 0.5);
    let ridges = smooth(0.25, 0.75, rough(bent, y, [16, 4], 62));
    Spot {
        colour: rgb(0x34_28_1E).lerp(rgb(0x80_6A_54), ridges),
        height: ridges * 0.03,
        roughness: 0.95,
        open: 0.4 + 0.6 * ridges,
    }
}

fn rock(x: f32, y: f32) -> Spot {
    let (large, grain) = (rough(x, y, [4, 4], 71), rough(x, y, [22, 22], 72));
    let moss = smooth(0.55, 0.75, rough(x, y, [5, 5], 73));
    let stone = rgb(0x6C_68_62).lerp(rgb(0xA8_A2_96), 0.5 * large + 0.5 * grain);
    Spot {
        colour: stone.lerp(rgb(0x66_74_3C), moss * 0.7),
        height: large * 0.05 + grain * 0.012,
        roughness: 0.88,
        open: 0.6 + 0.4 * grain,
    }
}

/// The uppermost of many leaves that lie over each other: its order in the pile, its tone, and how far this place is
/// from its rib. `None` between them. `keep` says by its middle whether a leaf exists.
fn leaf_at(x: f32, y: f32, cells: u32, seed: u32, keep: impl Fn(f32, f32) -> bool) -> Option<[f32; 3]> {
    let (x, y) = (x * cells as f32, y * cells as f32);
    let mut top: Option<[f32; 3]> = None;
    // Two leaves in each cell, and none is longer than a cell.
    for (dx, dy, layer) in (0..18).map(|n| (n % 3, n / 3 % 3, n / 9)) {
        let cell = [x as u32 + cells + dx - 1, y as u32 + cells + dy - 1].map(|c| c % cells);
        let own = |n: u32| chance(cell[0] + layer * cells, cell[1], seed + n);
        let (u, v) = (x.floor() + dx as f32 - 1.0 + own(0), y.floor() + dy as f32 - 1.0 + own(1));
        if !keep(u / cells as f32, v / cells as f32) {
            continue;
        }
        let ((sin, cos), size) = ((own(2) * TAU).sin_cos(), 0.6 + 0.35 * own(3));
        let (u, v) = ((x - u) / size, (y - v) / size);
        let (along, across) = (u * cos + v * sin, (v * cos - u * sin).abs());
        let covers = along.abs() < 1.0 && across < 0.5 * (1.0 - along * along);
        if covers && top.is_none_or(|[order, ..]| own(4) > order) {
            top = Some([own(4), own(5), across]);
        }
    }
    top
}

fn leaf_colour([order, tone, rib]: [f32; 3]) -> Vec3 {
    let vein = if rib < 0.035 { 1.12 } else { 1.0 };
    rgb(0x68_90_34).lerp(rgb(0x9C_B8_50), tone) * (0.62 + 0.38 * order) * vein
}

/// So many leaves that nobody sees through.
fn thicket(x: f32, y: f32) -> Spot {
    match leaf_at(x, y, 9, 81, |_, _| true) {
        Some(leaf) => {
            let height = 0.02 + 0.02 * leaf[0] - 0.02 * leaf[2];
            Spot { colour: leaf_colour(leaf), height, roughness: 0.75, open: 0.45 + 0.55 * leaf[0] }
        }
        None => Spot { colour: rgb(0x2A_3C_18), height: 0.0, roughness: 0.9, open: 0.3 },
    }
}

fn needles(x: f32, y: f32) -> Spot {
    let twig = rough(x, y, [26, 9], 91);
    let share = smooth(0.25, 0.75, twig);
    Spot {
        colour: rgb(0x18_28_1C).lerp(rgb(0x55_78_4A), share),
        height: share * 0.02,
        roughness: 0.85,
        open: 0.3 + 0.7 * share,
    }
}

fn straw(x: f32, y: f32) -> Spot {
    let stalks = rough(x, y, [80, 6], 95);
    Spot {
        colour: rgb(0x8A_6E_34).lerp(rgb(0xE4_C8_78), stalks),
        height: stalks * 0.01,
        roughness: 0.9,
        open: 0.5 + 0.5 * stalks,
    }
}

/// White with coloured stripes, for the roof of a stall.
fn cloth(x: f32, y: f32) -> Spot {
    let weave = hills(x, y, [128, 128], 97);
    let colour = if ((x * 8.0) as u32).is_multiple_of(2) { rgb(0xB8_3A_30) } else { rgb(0xEE_E8_DC) };
    Spot { colour: colour * (0.92 + 0.08 * weave), height: weave * 0.001, roughness: 0.95, open: 1.0 }
}

/// A round bunch of leaves on nothing.
fn twig(side: u32) -> Result<Image, assets::Error> {
    Image::paint(side, side, |x, y| {
        let at = |n: u32| (n as f32 + 0.5) / side as f32;
        let leaf = leaf_at(at(x), at(y), 7, 101, |u, v| (u - 0.5).hypot(v - 0.5) < 0.37);
        match leaf {
            Some(leaf) => {
                let [r, g, b] = (leaf_colour(leaf) * 255.0).to_array().map(|c| c.min(255.0) as u8);
                [r, g, b, 255]
            }
            None => [84, 112, 44, 0],
        }
    })
}

/// Blades of grass that grow from the middle of the lower edge, some with a flower on top.
fn tuft(side: u32, flowers: bool) -> Result<Image, assets::Error> {
    let blades: Vec<[f32; 5]> = (0..26)
        .map(|n| {
            let own = |k: u32| chance(n, k, 111 + u32::from(flowers));
            // Foot, lean, height, width, tone.
            [0.5 + (own(0) - 0.5) * 0.5, (own(1) - 0.5) * 0.7, 0.45 + 0.5 * own(2), 0.02 + 0.014 * own(3), own(4)]
        })
        .collect();
    Image::paint(side, side, |x, y| {
        let (u, v) = ((x as f32 + 0.5) / side as f32, 1.0 - (y as f32 + 0.5) / side as f32);
        let mut pixel = [98, 118, 58, 0];
        for (n, [foot, lean, height, width, tone]) in blades.iter().enumerate() {
            let up = v / height;
            let middle = foot + lean * up * up * height;
            if up < 1.0 && (u - middle).abs() < width * (1.0 - up).sqrt() {
                let light = 0.55 + 0.35 * up + 0.2 * tone;
                let [r, g, b] = (rgb(0x9C_B4_58) * light * 255.0).to_array().map(|c| c.min(255.0) as u8);
                pixel = [r, g, b, 255];
            }
            if flowers && n % 3 == 0 {
                let far = (u - foot - lean * height).hypot(v - height + 0.04);
                let petals = 0.045 + 0.012 * ((v - height + 0.04).atan2(u - foot - lean * height) * 5.0).cos();
                if far < petals {
                    let colour = [0xE8_E4_DC, 0xE0_5A_44, 0xF0_C8_40][n / 3 % 3];
                    let Srgb([r, g, b]) = Srgb::hex(if far < 0.016 { 0xE8_B0_30 } else { colour });
                    pixel = [r, g, b, 255];
                }
            }
        }
        pixel
    })
}

type Painter = fn(f32, f32) -> Spot;

const SOLID: [(Painter, u32); 13] = [
    (meadow, 512),
    (cobbles, 512),
    (plaster, 256),
    (|x, y| masonry(x, y, [8, 24], 3.0, [0xA0_98_8A, 0x8C_44_30, 0xB8_6C_4E], 34), 512),
    (|x, y| masonry(x, y, [5, 9], 1.8, [0x82_7C_70, 0x8A_84_7A, 0xB4_AC_9E], 44), 512),
    (shingles, 512),
    (planks, 512),
    (bark, 256),
    (rock, 256),
    (thicket, 256),
    (needles, 256),
    (straw, 256),
    (cloth, 128),
];

/// Where leaves and blades of grass end.
const CUT_OFF: f32 = 0.5;

fn compressed(images: Vec<Image>, meanings: &[Meaning], cut_off: f32) -> Result<Vec<Texture>, Error> {
    let one = |(image, meaning): (Image, &Meaning)| compress::texture(image, *meaning, cut_off, 2048);
    Ok(images.into_iter().zip(meanings).map(one).collect::<Result<_, _>>()?)
}

impl Skins {
    pub fn get(&self, skin: Skin) -> MaterialId {
        match skin {
            Skin::Meadow => self.meadow,
            Skin::Street => self.street,
            Skin::House(n) => self.houses[usize::from(n)],
            Skin::Hall => self.hall,
            Skin::Barn => self.barn,
            Skin::Tree(n) => self.trees[usize::from(n)],
            Skin::Conifer => self.conifer,
            Skin::Rock => self.rock,
            Skin::Wall => self.wall,
            Skin::Hedge => self.hedge,
            Skin::Grass => self.grass,
            Skin::Flowers => self.flowers,
            Skin::Things => self.things,
            Skin::Lamp => self.lamp,
            Skin::Stall => self.stall,
        }
    }

    /// Every texture gets a `coarse`-th of its usual side. More than 1 is for tests that do not look at it.
    pub fn new(scene: &mut Scene, night: bool, coarse: u32) -> Result<Skins, Error> {
        // All at once, each on its own thread. Everything else here is quick.
        let mut ready = std::thread::scope(|scope| {
            let solid = SOLID.map(|(painter, side)| {
                scope.spawn(move || {
                    let images = paint::surface(side / coarse, painter)?;
                    compressed(images.into(), &[Meaning::Colour, Meaning::Normals, Meaning::Numbers], 0.0)
                })
            });
            let leafy = [
                scope.spawn(move || compressed(vec![twig(256 / coarse)?], &[Meaning::Colour], CUT_OFF)),
                scope.spawn(move || compressed(vec![tuft(128 / coarse, false)?], &[Meaning::Colour], CUT_OFF)),
                scope.spawn(move || compressed(vec![tuft(128 / coarse, true)?], &[Meaning::Colour], CUT_OFF)),
            ];
            let failed = |_| Err(Error::Refused("a painter failed".into()));
            let joined = solid.into_iter().chain(leafy).map(|t| t.join().unwrap_or_else(failed));
            joined.collect::<Result<Vec<_>, _>>()
        })?;
        let mut leafy = Vec::new();
        for texture in ready.split_off(SOLID.len()).into_iter().flatten() {
            leafy.push(Some(scene.add_texture(texture)?));
        }
        let mut solid = Vec::new();
        for three in ready {
            let mut names = [None; 3];
            for (name, texture) in names.iter_mut().zip(three) {
                *name = Some(scene.add_texture(texture)?);
            }
            let [base, normal, surface] = names;
            solid.push(Textures { base, normal, surface, glow: None });
        }

        let cover = |n: usize, tint: u32| -> Material<TextureId> {
            Material { base: Srgb::hex(tint).light(), roughness: 1.0, textures: solid[n], ..Material::default() }
        };
        let holes = |n: usize, tint: u32| -> Material<TextureId> {
            let textures = Textures { base: leafy[n], ..Textures::default() };
            Material {
                base: Srgb::hex(tint).light(),
                roughness: 0.75,
                cut_off: CUT_OFF,
                textures,
                ..Material::default()
            }
        };
        let iron = Material::metal(Srgb::hex(0x50_50_54), 0.55);
        let glow = |colour: u32, strength: f32| {
            let light = Srgb::hex(colour).light();
            Material::plain(Srgb::hex(0x4C_5A_68), 0.12).glowing(light.times(if night { strength } else { 0.0 }))
        };
        let glass = glow(0xFF_C0_6A, 0.9);
        let bulb = if night {
            glow(0xFF_D0_8A, 9.0)
        } else {
            Material::plain(Srgb::hex(0xF4_EC_D8), 0.3).glowing(Light::WHITE.times(0.15))
        };
        let (wood, dark_wood, stone) = (cover(6, 0xFF_FF_FF), cover(6, 0x8C_74_60), cover(4, 0xFF_FF_FF));
        // Walls: plaster in three colours, brick, planks, stone. Roofs: red, brown, slate.
        let kinds = [
            (cover(2, 0xF4_EC_DC), cover(5, 0xB8_5C_40)),
            (cover(2, 0xE8_C8_88), cover(5, 0x8C_5A_44)),
            (cover(3, 0xFF_FF_FF), cover(5, 0x6A_72_7C)),
            (cover(2, 0xD8_A0_84), cover(5, 0xA8_54_3A)),
            (cover(6, 0xE8_DC_CC), cover(5, 0x78_50_40)),
            (cover(4, 0xFF_FC_F4), cover(5, 0x5C_64_70)),
        ];
        let mut houses = [MaterialId::PLAIN; HOUSE_SKINS as usize];
        for (house, (wall, roof)) in houses.iter_mut().zip(kinds) {
            *house = scene.add_materials(&[wall, roof, dark_wood.clone(), glass.clone(), stone.clone()])?;
        }
        let hall = [stone.clone(), cover(5, 0x5C_64_70), dark_wood.clone(), glass.clone(), stone.clone()];
        let barn = [cover(6, 0xC8_70_5C), cover(5, 0x6A_72_7C), cover(6, 0xF0_E8_DC), glass, stone.clone()];
        let leaves = [(0xD4_DC_C0, 0xE8_F4_D0), (0xB4_D0_A0, 0xC4_E4_B0), (0xF0_E0_A0, 0xFF_F0_B0)];
        let mut trees = [MaterialId::PLAIN; TREE_SKINS as usize];
        for (tree, (dense, single)) in trees.iter_mut().zip(leaves) {
            *tree = scene.add_materials(&[cover(7, 0xFF_FF_FF), cover(9, dense), holes(0, single)])?;
        }
        Ok(Skins {
            meadow: scene.add_material(&cover(0, 0xFF_FF_FF))?,
            street: scene.add_material(&cover(1, 0xFF_FF_FF))?,
            houses,
            hall: scene.add_materials(&hall)?,
            barn: scene.add_materials(&barn)?,
            trees,
            conifer: scene.add_materials(&[cover(7, 0xD8_C8_C0), cover(10, 0xFF_FF_FF)])?,
            rock: scene.add_material(&cover(8, 0xFF_FF_FF))?,
            wall: scene.add_material(&stone)?,
            hedge: scene.add_materials(&[cover(9, 0xC0_D0_A8)])?,
            grass: scene.add_material(&holes(1, 0xFF_FF_FF))?,
            flowers: scene.add_material(&holes(2, 0xFF_FF_FF))?,
            things: scene.add_materials(&[wood, iron.clone(), stone, cover(11, 0xFF_FF_FF)])?,
            lamp: scene.add_materials(&[iron, bulb])?,
            stall: scene.add_materials(&[dark_wood, cover(12, 0xFF_FF_FF)])?,
        })
    }
}
