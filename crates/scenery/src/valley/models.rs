//! The 50 models of the valley: their numbers, the sizes that the crate `scenes` also needs, and what is solid of them.
//! All stand on the ground at y = 0, and what has a front looks along +z.

use std::f32::consts::{FRAC_PI_2, PI};
use std::ops::Range;

use glam::{Quat, Vec3, vec3};

use crate::{Form, Solid};

// Numbers of the models.
pub const HOUSES: Range<u8> = 0..8;
pub const TREES: Range<u8> = 8..14;
pub const CONIFERS: Range<u8> = 14..19;
pub const BUSHES: Range<u8> = 19..22;
pub const ROCKS: Range<u8> = 22..26;
pub const GRASS: Range<u8> = 26..29;
pub const FLOWERS: Range<u8> = 29..31;
pub const CASE: u8 = 31;
pub const BARREL: u8 = 32;
pub const LOGS: u8 = 33;
pub const CART: u8 = 34;
pub const BENCH: u8 = 35;
pub const SIGNPOST: u8 = 36;
pub const WELL: u8 = 37;
pub const BALE: u8 = 38;
pub const HALL: u8 = 39;
pub const BARN: u8 = 40;
pub const FENCE: u8 = 41;
pub const WALL: u8 = 42;
pub const HEDGE: u8 = 43;
pub const LAMP: u8 = 44;
pub const STALL: u8 = 45;
pub const GROUND: u8 = 46;
pub const STREETS: u8 = 47;
pub const CROSSING: u8 = 48;
pub const HILL: u8 = 49;
pub const MODELS: u8 = 50;

/// Where the light of a lamp comes from.
pub const BULB: Vec3 = vec3(0.0, 3.35, 0.0);

/// Four walls and a roof.
#[derive(Clone, Copy, Debug)]
pub struct House {
    pub wide: f32,
    pub deep: f32,
    pub storeys: u32,
    /// Height of the roof alone.
    pub roof: f32,
    /// The gable looks to the street.
    pub gable: bool,
    pub beams: bool,
}

/// Height of a storey.
pub const STOREY: f32 = 2.6;

impl House {
    const fn new(wide: f32, deep: f32, storeys: u32, roof: f32, gable: bool, beams: bool) -> House {
        House { wide, deep, storeys, roof, gable, beams }
    }

    /// Without the roof.
    pub fn high(&self) -> f32 {
        0.3 + self.storeys as f32 * STOREY
    }
}

/// The sizes of [`HOUSES`].
pub const HOUSE_SIZES: [House; 8] = [
    House::new(9.0, 7.0, 1, 3.6, false, false),
    House::new(8.0, 7.5, 2, 3.4, true, true),
    House::new(10.5, 7.0, 2, 3.8, false, true),
    House::new(7.0, 8.0, 1, 3.8, true, false),
    House::new(11.0, 7.5, 1, 4.2, false, true),
    House::new(8.5, 8.0, 2, 4.0, true, false),
    House::new(7.5, 7.0, 3, 3.6, true, true),
    House::new(10.0, 7.0, 2, 3.4, false, false),
];
/// Height and width of [`TREES`].
pub const TREE_SIZES: [[f32; 2]; 6] = [[7.0, 5.6], [9.0, 7.0], [6.0, 4.6], [11.0, 8.4], [8.5, 5.4], [5.0, 4.0]];
/// Height of [`CONIFERS`].
pub const CONIFER_SIZES: [f32; 5] = [6.0, 8.0, 10.0, 12.5, 7.0];
/// Width, height and depth of [`ROCKS`].
pub const ROCK_SIZES: [Vec3; 4] = [vec3(1.4, 1.0, 1.1), vec3(0.7, 0.6, 0.8), vec3(2.4, 1.9, 2.0), vec3(0.4, 0.3, 0.35)];

/// Half as wide as the trunk of a tree of this height is at its foot.
pub fn trunk(high: f32) -> f32 {
    0.035 * high + 0.08
}

fn block(at: Vec3, size: Vec3) -> Solid {
    Solid::new(Form::Block, at, size)
}

/// Something round that stands on the ground.
fn round(wide: f32, high: f32) -> Solid {
    Solid::new(Form::Cylinder, Vec3::Y * high / 2.0, vec3(wide, high, wide))
}

/// Walls and roof, with the ridge along x if it is not turned.
fn building(long: f32, deep: f32, high: f32, roof: f32, turned: bool) -> Vec<Solid> {
    let half = Solid::new(Form::Wedge, vec3(0.0, high + roof / 2.0, deep / 4.0), vec3(long, roof, deep / 2.0));
    let parts = [
        block(vec3(0.0, high / 2.0, 0.0), vec3(long, high, deep)),
        half,
        half.within(Vec3::ZERO, Quat::from_rotation_y(PI), 1.0),
    ];
    let turn = Quat::from_rotation_y(if turned { FRAC_PI_2 } else { 0.0 });
    parts.map(|part| part.within(Vec3::ZERO, turn, 1.0)).to_vec()
}

/// What is solid of a model. Nobody is stopped by grass or by the leaves of a bush.
pub(super) fn solid(model: u8) -> Vec<Solid> {
    let place = |range: Range<u8>| usize::from(model - range.start);
    match model {
        n if HOUSES.contains(&n) => {
            let house = HOUSE_SIZES[place(HOUSES)];
            let (long, deep) = if house.gable { (house.deep, house.wide) } else { (house.wide, house.deep) };
            building(long, deep, house.high(), house.roof, house.gable)
        }
        n if TREES.contains(&n) => {
            let high = TREE_SIZES[place(TREES)][0];
            vec![round(trunk(high) * 2.0, high * 0.6)]
        }
        n if CONIFERS.contains(&n) => {
            let high = CONIFER_SIZES[place(CONIFERS)];
            vec![round(high * 0.1, high * 0.8)]
        }
        n if ROCKS.contains(&n) => {
            let size = ROCK_SIZES[place(ROCKS)];
            vec![round((size.x + size.z) * 0.45, size.y * 0.65)]
        }
        CASE => vec![block(vec3(0.0, 0.45, 0.0), Vec3::splat(0.9))],
        BARREL => vec![round(0.62, 0.92)],
        LOGS => vec![block(vec3(0.0, 0.4, 0.0), vec3(0.8, 0.8, 2.4))],
        CART => vec![block(vec3(0.0, 0.95, 0.0), vec3(1.5, 1.4, 2.3))],
        BENCH => vec![
            block(vec3(0.0, 0.245, 0.0), vec3(1.7, 0.49, 0.44)),
            block(vec3(0.0, 0.7, -0.26), vec3(1.7, 0.42, 0.08)),
        ],
        SIGNPOST => vec![round(0.12, 2.4)],
        WELL => vec![
            round(2.0, 0.95),
            block(vec3(-0.92, 1.5, 0.0), vec3(0.14, 2.2, 0.14)),
            block(vec3(0.92, 1.5, 0.0), vec3(0.14, 2.2, 0.14)),
            block(vec3(0.0, 2.95, 0.0), vec3(2.5, 0.7, 1.8)),
        ],
        BALE => {
            let bale = Solid::new(Form::Cylinder, vec3(0.0, 0.68, 0.0), vec3(1.4, 1.2, 1.4));
            vec![bale.turned(Quat::from_rotation_x(FRAC_PI_2))]
        }
        HALL => {
            let mut parts = building(16.0, 9.5, 6.4, 4.6, true);
            parts.push(block(vec3(0.0, 8.0, 9.6), vec3(5.0, 16.0, 5.0)));
            parts.push(Solid::new(Form::Cone, vec3(0.0, 20.6, 9.6), vec3(7.4, 9.5, 7.4)));
            parts
        }
        BARN => building(13.0, 9.0, 4.2, 4.4, false),
        FENCE => vec![block(vec3(0.0, 0.55, 0.03), vec3(2.4, 1.1, 0.12))],
        WALL => vec![block(vec3(0.0, 0.5, 0.0), vec3(3.0, 1.0, 0.5))],
        HEDGE => vec![block(vec3(0.0, 0.55, 0.0), vec3(3.0, 1.25, 0.85))],
        LAMP => vec![round(0.12, 3.8)],
        STALL => {
            let post = |x: f32, z: f32, high: f32| block(vec3(x, high / 2.0, z), vec3(0.09, high, 0.09));
            let roof = block(vec3(0.0, 2.35, 0.1), vec3(2.9, 0.06, 2.2)).turned(Quat::from_rotation_x(0.28));
            let table = block(vec3(0.0, 0.47, 0.5), vec3(2.6, 0.94, 1.0));
            vec![table, roof, post(-1.3, 0.9, 2.1), post(1.3, 0.9, 2.1), post(-1.3, -0.8, 2.6), post(1.3, -0.8, 2.6)]
        }
        STREETS => vec![block(vec3(0.0, 0.0, 0.0), vec3(super::PLOT - super::STREET, 0.1, super::STREET))],
        CROSSING => vec![block(vec3(0.0, 0.0, 0.0), vec3(super::STREET, 0.1, super::STREET))],
        // Grass, flowers and bushes. All ground is one piece, and nobody gets to the hills.
        _ => Vec::new(),
    }
}
