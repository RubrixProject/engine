//! A village between meadows and woods: many objects from 50 models, as in a real game. It grows outwards, so that a
//! scene with more objects is larger and not more crowded.

mod models;

use std::f32::consts::{FRAC_PI_2, PI, TAU};
use std::ops::Range;

use glam::{Quat, Vec3, vec3};

pub use self::models::*;
use crate::random::{Random, chance, hills};
use crate::{Solid, Wish};

/// Houses reach this many pieces of land from the middle of the village.
const VILLAGE: i32 = 3;
/// Around everything.
pub const HILLS: usize = 28;

/// Sides of a piece of land, and of the street between two of them.
pub const PLOT: f32 = 48.0;
pub const STREET: f32 = 6.0;

const WHITE: [u8; 3] = [255; 3];

/// One object of the valley.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Thing {
    /// Number of the model, see [`HOUSES`] and those after it.
    pub model: u8,
    pub skin: Skin,
    pub at: Vec3,
    pub turn: Quat,
    pub scale: Vec3,
    /// Red, green and blue.
    pub colour: [u8; 3],
}

/// The surfaces of a model.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Skin {
    Meadow,
    Street,
    /// One of [`HOUSE_SKINS`].
    House(u8),
    Hall,
    Barn,
    /// One of [`TREE_SKINS`].
    Tree(u8),
    Conifer,
    Rock,
    Wall,
    Hedge,
    Grass,
    Flowers,
    Things,
    Lamp,
    Stall,
}
pub const HOUSE_SKINS: u8 = 6;
pub const TREE_SKINS: u8 = 3;

/// What there is besides the objects.
#[derive(Clone, Debug, PartialEq)]
pub struct Around {
    /// The light of every lamp.
    pub lamps: Vec<Vec3>,
    /// Where the middle of the village is.
    pub village: Vec3,
    /// How far the land reaches from the middle.
    pub far: f32,
}

/// What a piece of land is used for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Land {
    /// Left empty for a game.
    Open,
    Market,
    Houses,
    Field,
    Meadow,
    Wood,
}

struct Builder<F> {
    /// Gets everything that is built.
    put: F,
    done: usize,
    /// So many are enough.
    count: usize,
    /// For the piece of land that is being built.
    random: Random,
    /// The middle of that piece.
    middle: Vec3,
    /// Where light comes from.
    lamps: Vec<Vec3>,
}

/// One of several, by chance.
fn any<T: Copy>(random: &mut Random, all: &[T]) -> T {
    all[random.below(all.len())]
}

/// One of several numbers that follow each other.
fn one_of(random: &mut Random, all: Range<u8>) -> u8 {
    all.start + random.below(all.len()) as u8
}

impl<F: FnMut(Thing)> Builder<F> {
    /// Adds an object at a place on this piece of land. Nothing happens if there are enough.
    fn put(&mut self, model: u8, skin: Skin, at: Vec3, turn: f32, scale: f32, colour: [u8; 3]) {
        self.any_size(model, skin, self.middle + at, turn, Vec3::splat(scale), colour);
    }

    fn any_size(&mut self, model: u8, skin: Skin, at: Vec3, turn: f32, scale: Vec3, colour: [u8; 3]) {
        if self.done < self.count {
            self.done += 1;
            (self.put)(Thing { model, skin, at, turn: Quat::from_rotation_y(turn), scale, colour });
        }
    }

    /// Nearly white, a little different every time.
    fn tint(&mut self) -> [u8; 3] {
        let light = self.random.between(212.0, 255.0);
        [0; 3].map(|_| (light + self.random.between(-14.0, 14.0)).clamp(0.0, 255.0) as u8)
    }

    /// Somewhere close to a place: at most so many metres away in both directions.
    fn around(&mut self, centre: Vec3, x: f32, z: f32) -> Vec3 {
        let (x, z) = (self.random.between(-x, x), self.random.between(-z, z));
        centre + vec3(x, 0.0, z)
    }

    /// Somewhere on this piece of land, `free` metres away from its edges.
    fn somewhere(&mut self, free: f32) -> Vec3 {
        let half = PLOT / 2.0 - free;
        self.around(Vec3::ZERO, half, half)
    }

    /// Something that may be turned and may be a little larger or smaller.
    fn plant(&mut self, model: u8, skin: Skin, at: Vec3) {
        let (turn, scale, tint) = (self.random.between(0.0, TAU), self.random.between(0.8, 1.25), self.tint());
        self.put(model, skin, at, turn, scale, tint);
    }

    fn tree(&mut self, at: Vec3, conifer: bool) {
        let (model, skin) = if conifer {
            (one_of(&mut self.random, CONIFERS), Skin::Conifer)
        } else {
            (one_of(&mut self.random, TREES), Skin::Tree(one_of(&mut self.random, 0..TREE_SKINS)))
        };
        self.plant(model, skin, at);
    }

    fn bush(&mut self, at: Vec3) {
        let model = one_of(&mut self.random, BUSHES);
        let skin = Skin::Tree(one_of(&mut self.random, 0..TREE_SKINS));
        self.plant(model, skin, at);
    }

    fn rock(&mut self, at: Vec3) {
        let model = one_of(&mut self.random, ROCKS);
        self.plant(model, Skin::Rock, at);
    }

    /// Something made of wood.
    fn thing(&mut self, model: u8, at: Vec3, turn: f32) {
        let tint = self.tint();
        self.put(model, Skin::Things, at, turn, 1.0, tint);
    }

    fn lamp(&mut self, at: Vec3) {
        self.put(LAMP, Skin::Lamp, at, 0.0, 1.0, WHITE);
        self.lamps.push(self.middle + at + BULB);
    }

    /// Grass and flowers grow in groups. `free` metres stay empty at the edges.
    fn greens(&mut self, groups: usize, each: usize, flowers: f32, free: f32) {
        for _ in 0..groups {
            let centre = self.somewhere(free + 1.5);
            let flowery = self.random.unit() < flowers;
            for _ in 0..each {
                let (turn, far) = (self.random.between(0.0, TAU), self.random.unit() * 1.5 + self.random.unit() * 1.5);
                let at = centre + vec3(turn.cos(), 0.0, turn.sin()) * far;
                let (models, skin) =
                    if flowery && self.random.unit() < 0.6 { (FLOWERS, Skin::Flowers) } else { (GRASS, Skin::Grass) };
                let model = one_of(&mut self.random, models);
                self.plant(model, skin, at);
            }
        }
    }

    /// A row of fences, walls or hedges.
    fn row(&mut self, model: u8, skin: Skin, long: f32, from: Vec3, to: Vec3) {
        let way = to - from;
        let count = (way.length() / long) as usize;
        for n in 0..count {
            let tint = self.tint();
            let at = from + way * ((n as f32 + 0.5) / count as f32);
            self.put(model, skin, at, (-way.z).atan2(way.x), 1.0, tint);
        }
    }

    /// Two rows of three houses that look at the streets behind them, and their gardens.
    fn houses(&mut self) {
        for lot in 0..6 {
            let (side, x) = (if lot < 3 { -1.0 } else { 1.0 }, (lot % 3) as f32 * 14.0 - 14.0);
            let turn = if side < 0.0 { PI } else { 0.0 };
            let model = one_of(&mut self.random, HOUSES);
            let skin = Skin::House(one_of(&mut self.random, 0..HOUSE_SKINS));
            let (place, tint) = (self.around(vec3(x, 0.0, side * 14.3), 0.8, 0.7), self.tint());
            self.put(model, skin, place, turn, 1.0, tint);
            for _ in 0..2 {
                let at = self.around(vec3(x, 0.0, side * 4.8), 5.0, 2.2);
                if self.random.unit() < 0.75 {
                    self.tree(at, false);
                } else {
                    self.bush(at);
                }
            }
            // Something in front of the house, and something behind it.
            let clutter = any(&mut self.random, &[BARREL, CASE, BENCH, LOGS]);
            let turned = turn + if clutter == LOGS { FRAC_PI_2 } else { 0.0 };
            let at = self.around(vec3(x + 4.0, 0.0, side * 19.6), 0.8, 0.0);
            self.thing(clutter, at, turned);
            for _ in 0..3 {
                let clutter = any(&mut self.random, &[BARREL, CASE, CASE]);
                let at = self.around(vec3(x, 0.0, side * 8.8), 4.0, 0.6);
                let turn = self.random.between(0.0, TAU);
                self.thing(clutter, at, turn);
            }
            for edge in [-6.2, 6.2] {
                let at = self.around(vec3(x + edge, 0.0, side * 15.0), 0.4, 5.0);
                self.bush(at);
            }
        }
        let (model, skin, long) = match self.random.unit() {
            u if u < 0.5 => (FENCE, Skin::Things, 2.4),
            u if u < 0.75 => (HEDGE, Skin::Hedge, 2.9),
            _ => (WALL, Skin::Wall, 3.0),
        };
        self.row(model, skin, long, vec3(-20.6, 0.0, 0.0), vec3(20.6, 0.0, 0.0));
        for x in [-7.0, 7.0] {
            self.row(model, skin, long, vec3(x, 0.0, -9.0), vec3(x, 0.0, -0.6));
            self.row(model, skin, long, vec3(x, 0.0, 0.6), vec3(x, 0.0, 9.0));
        }
        for (x, z) in [(-7.0, -1.0), (7.0, 1.0), (-7.0, 1.0), (7.0, -1.0)] {
            self.lamp(vec3(x, 0.0, z * 20.4));
        }
        self.greens(9, 7, 0.5, 4.0)
    }

    fn market(&mut self) {
        for n in 0..49 {
            let at = vec3((n % 7) as f32 - 3.0, 0.0, (n / 7) as f32 - 3.0) * STREET;
            self.put(CROSSING, Skin::Street, at, (n * 7 % 4) as f32 * FRAC_PI_2, 1.0, WHITE);
        }
        self.put(HALL, Skin::Hall, vec3(0.0, 0.0, -9.5), 0.0, 1.0, WHITE);
        self.thing(WELL, vec3(0.0, 0.0, 12.0), 0.4);
        for n in 0..8 {
            let (side, z) = (if n < 4 { -1.0 } else { 1.0 }, (n % 4) as f32 * 4.6 + 2.0);
            let tint = [WHITE, [0xB8, 0xD8, 0xFF], [0xD0, 0xFF, 0xC0], [0xFF, 0xE0, 0x90]][n % 4];
            self.put(STALL, Skin::Stall, vec3(side * 11.0, 0.0, z), -side * FRAC_PI_2, 1.0, tint);
            for k in 0..3 {
                let at = vec3(side * (13.4 + 0.3 * k as f32), 0.0, z - 1.2 + 1.1 * k as f32);
                self.thing([CASE, BARREL][k % 2], at, 0.3 * n as f32);
            }
        }
        self.thing(CART, vec3(-4.6, 0.0, 15.5), 2.1);
        self.thing(CART, vec3(16.8, 0.0, -14.0), 0.7);
        self.thing(SIGNPOST, vec3(5.0, 0.0, 19.0), 0.0);
        for n in 0..6 {
            let (sin, cos) = (n as f32 / 6.0 * TAU).sin_cos();
            self.thing(BENCH, vec3(cos * 4.2, 0.0, 12.0 + sin * 4.2), FRAC_PI_2 - n as f32 / 6.0 * TAU);
        }
        for (x, z) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
            self.tree(vec3(x * 18.0, 0.0, z * 18.5), false);
            self.lamp(vec3(x * 6.5, 0.0, 9.0 + z * 9.5));
        }
    }

    fn field(&mut self) {
        let (half, long) = (PLOT / 2.0 - 4.0, 2.4);
        let corners = [vec3(-half, 0.0, -half), vec3(half, 0.0, -half), vec3(half, 0.0, half), vec3(-half, 0.0, half)];
        for n in 0..4 {
            let to = corners[(n + 1) % 4];
            // With a gate.
            self.row(FENCE, Skin::Things, long, corners[n], corners[n].lerp(to, 0.9));
        }
        for n in 0..14 {
            let at = vec3((n % 4) as f32 * 9.0 - 13.5, 0.0, (n / 4) as f32 * 9.0 - 13.5);
            let (at, turn) = (self.around(at, 2.0, 2.0), self.random.between(0.0, TAU));
            self.thing(BALE, at, turn);
        }
        if self.random.unit() < 0.3 {
            let tint = self.tint();
            self.put(BARN, Skin::Barn, vec3(8.0, 0.0, 11.0), -0.5, 1.0, tint);
        }
        self.greens(8, 6, 0.1, 2.0)
    }

    fn meadow(&mut self) {
        for _ in 0..4 {
            let at = self.somewhere(6.0);
            self.tree(at, false);
        }
        for _ in 0..5 {
            let at = self.somewhere(4.0);
            self.bush(at);
        }
        for _ in 0..4 {
            let at = self.somewhere(4.0);
            self.rock(at);
        }
        self.greens(16, 8, 0.4, 3.0)
    }

    fn wood(&mut self, conifers: f32) {
        for n in 0..36 {
            // One in each square of a grid, so that none stands in another.
            let square = vec3((n % 6) as f32 - 2.5, 0.0, (n / 6) as f32 - 2.5) * 7.2;
            let at = self.around(square, 2.6, 2.6);
            let conifer = self.random.unit() < conifers;
            self.tree(at, conifer);
        }
        for _ in 0..12 {
            let at = self.somewhere(3.0);
            self.bush(at);
        }
        for _ in 0..6 {
            let at = self.somewhere(3.0);
            self.rock(at);
        }
        if self.random.unit() < 0.3 {
            let (at, turn) = (self.somewhere(5.0), self.random.between(0.0, TAU));
            self.thing(LOGS, at, turn);
        }
        self.greens(12, 6, 0.15, 3.0)
    }
}

/// How the land around the village is used.
struct Plan {
    seed: u32,
    /// Where the village is, counted in pieces of land.
    village: i32,
    /// Everything up to this distance from the middle is open, in metres.
    open: f32,
}

impl Plan {
    fn land(&self, x: i32, z: i32) -> Land {
        let far = |n: i32| (n as f32 * PLOT).abs() - PLOT / 2.0;
        if self.open > 0.0 && far(x).max(far(z)) < self.open {
            return Land::Open;
        }
        let (dx, dz) = (x, z - self.village);
        if (dx, dz) == (0, 0) {
            return Land::Market;
        }
        if dx * dx + dz * dz <= VILLAGE * VILLAGE + 1 {
            return Land::Houses;
        }
        let place = |n: i32, more: f32| (n as f32 + 0.5) / 23.0 + more;
        let damp = hills(place(x, 0.0), place(z, 0.0), [6, 6], self.seed + 5);
        let near = dx * dx + dz * dz <= (VILLAGE + 3).pow(2);
        match damp {
            d if d > if near { 0.72 } else { 0.42 } => Land::Wood,
            d if d < 0.3 => Land::Field,
            _ => Land::Meadow,
        }
    }

    /// Is there a street along the edge towards smaller x (or z) of this piece?
    fn street(&self, x: i32, z: i32, along_x: bool) -> bool {
        let built = |x: i32, z: i32| matches!(self.land(x, z), Land::Houses | Land::Market);
        let (other, main) = if along_x { ((x, z - 1), z == self.village) } else { ((x - 1, z), x == 0) };
        let open = [(x, z), other].iter().any(|(x, z)| self.land(*x, *z) == Land::Open);
        !open && (main || built(x, z) || built(other.0, other.1))
    }
}

/// Builds the valley, one object after the other.
pub fn things(wish: &Wish, put: impl FnMut(Thing)) -> Around {
    // Next to a game, and all around it if there is none.
    let plan = Plan {
        seed: wish.seed,
        village: if wish.open > 0.0 { -((wish.open / PLOT) as i32) - 4 } else { 0 },
        open: wish.open,
    };
    let count = wish.count.saturating_sub(HILLS);
    let mut b = Builder { put, done: 0, count, random: Random(1), middle: Vec3::ZERO, lamps: Vec::new() };
    let mut ring = 0;
    while b.done < b.count {
        let edge = |x: i32, z: i32| x.abs().max(z.abs()) == ring;
        for (x, z) in (-ring..=ring).flat_map(|z| (-ring..=ring).map(move |x| (x, z))).filter(|(x, z)| edge(*x, *z)) {
            let seed = chance((x + 5000) as u32, (z + 5000) as u32, wish.seed);
            b.random = Random((seed * 16_777_216.0) as u32 | 1 << 30);
            b.middle = vec3(x as f32, 0.0, z as f32) * PLOT;
            let land = plan.land(x, z);
            let shade = 226.0 + 28.0 * b.random.unit();
            let ground = match land {
                Land::Field => [255, 226, 150].map(|c| (c as f32 * shade / 255.0) as u8),
                Land::Wood => [200, 190, 160].map(|c| (c as f32 * shade / 255.0) as u8),
                _ => [shade as u8; 3],
            };
            b.put(GROUND, Skin::Meadow, Vec3::ZERO, 0.0, 1.0, ground);
            let half = PLOT / 2.0;
            let (along_x, along_z) = (plan.street(x, z, true), plan.street(x, z, false));
            if along_x {
                b.put(STREETS, Skin::Street, vec3(0.0, 0.0, -half), 0.0, 1.0, WHITE);
            }
            if along_z {
                b.put(STREETS, Skin::Street, vec3(-half, 0.0, 0.0), FRAC_PI_2, 1.0, WHITE);
            }
            if along_x || along_z || plan.street(x - 1, z, true) || plan.street(x, z - 1, false) {
                b.put(CROSSING, Skin::Street, vec3(-half, 0.0, -half), 0.0, 1.0, WHITE);
            }
            match land {
                Land::Open => b.greens(2, 5, 0.3, 3.0),
                Land::Market => b.market(),
                Land::Houses => b.houses(),
                Land::Field => b.field(),
                Land::Meadow => b.meadow(),
                Land::Wood => {
                    let conifers = hills(x as f32 / 23.0, z as f32 / 23.0, [4, 4], wish.seed + 9);
                    b.wood(((conifers - 0.35) * 3.0).clamp(0.05, 0.95));
                }
            }
        }
        ring += 1;
    }

    // Hills around everything, or one would see where the world ends.
    let far = (ring as f32 + 0.5) * PLOT;
    b.count = wish.count;
    b.random = Random(wish.seed | 1 << 30);
    for n in 0..HILLS {
        let turn = n as f32 / HILLS as f32 * TAU;
        let size = far * b.random.between(0.32, 0.6);
        let at = vec3(turn.cos(), 0.0, turn.sin()) * (far * 1.42 + size * 0.7);
        let turned = b.random.between(0.0, TAU);
        let scale = vec3(size, size * b.random.between(0.12, 0.26), size * b.random.between(0.8, 1.2));
        b.any_size(HILL, Skin::Meadow, at, turned, scale, [0x90, 0xA8, 0x80]);
    }
    Around { lamps: b.lamps, village: vec3(0.0, 0.0, plan.village as f32 * PLOT), far }
}

pub(crate) fn solids(wish: &Wish) -> Vec<Solid> {
    let parts: Vec<Vec<Solid>> = (0..MODELS).map(models::solid).collect();
    let mut all = Vec::with_capacity(wish.count);
    let around = things(wish, |thing| {
        // Only hills are scaled in one direction more than in another, and nobody gets there.
        let parts = parts.get(usize::from(thing.model)).into_iter().flatten();
        all.extend(parts.map(|part| part.within(thing.at, thing.turn, thing.scale.x)));
    });
    // One piece for all land. Nobody could stumble over a joint.
    all.push(Solid::ground((around.far * 6.0).max(2000.0)));
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn there_are_as_many_objects_as_wanted() {
        // The smallest scenes are only hills, and none has one object too many.
        for count in [1, HILLS, 5000] {
            for open in [0.0, 5.0, 100.0, 10_005.0] {
                let mut done = 0;
                things(&Wish { count, seed: 1, open }, |thing| {
                    assert!(thing.model < MODELS);
                    done += 1;
                });
                assert_eq!(done, count, "{open} m");
            }
        }
    }

    #[test]
    fn a_game_finds_an_open_place_next_to_the_village() {
        let plan = Plan { seed: 1, village: -6, open: 100.0 };
        // Everything within 100 m, and the pieces that reach into it.
        let pieces =
            |range: std::ops::RangeInclusive<i32>| range.clone().flat_map(move |z| range.clone().map(move |x| (x, z)));
        for (x, z) in pieces(-20..=20) {
            let open = x.abs().max(z.abs()) <= 2;
            assert_eq!(plan.land(x, z) == Land::Open, open, "{x}, {z}");
            assert!(!open || !(plan.street(x, z, true) || plan.street(x, z, false)));
        }
        assert_eq!(plan.land(0, -6), Land::Market);
        let count = |land: Land| pieces(-20..=20).filter(|(x, z)| plan.land(*x, *z) == land).count();
        for land in [Land::Houses, Land::Field, Land::Meadow, Land::Wood] {
            assert!(count(land) > 20, "{land:?}: {}", count(land));
        }
    }

    #[test]
    fn nothing_solid_is_in_the_open_place() {
        let all = solids(&Wish { count: 20_000, seed: 1, open: 60.0 });
        assert!(all.len() > 4000, "{}", all.len());
        let near = all.iter().filter(|s| s.at.x.abs().max(s.at.z.abs()) < 60.0);
        assert_eq!(near.count(), 1, "only the ground");
    }
}
