//! Which object lies where in the table on the card.
//!
//! The table is divided into chunks of 64 places. All objects of a chunk have the same mesh and lie close to each
//! other, so the card can skip whole chunks that nobody sees. The processor remembers chunks, never single objects.

use glam::Vec3;

use crate::Position;

/// Places in a chunk. One bit of a `u64` for each.
pub(crate) const CHUNK: usize = 64;
/// So many new objects of one mesh get chunks of their own. Fewer fill gaps, wherever these are.
const OWN_CHUNKS: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Sphere {
    pub centre: Position,
    pub radius: f32,
}

impl Sphere {
    /// Grows until the other one is inside too.
    fn include(&mut self, other: Sphere) {
        let way = other.centre.from(self.centre);
        let distance = way.length();
        if distance + other.radius <= self.radius {
            return;
        }
        if distance + self.radius <= other.radius {
            *self = other;
            return;
        }
        let radius = (distance + self.radius + other.radius) / 2.0;
        match self.centre.moved(way * ((radius - self.radius) / distance)) {
            Some(centre) => *self = Sphere { centre, radius: roomy(radius) },
            // At the edge of the world. The old centre is as good, with more room.
            None => self.radius = roomy(distance + other.radius),
        }
    }

    fn around(all: impl Iterator<Item = Sphere> + Clone) -> Option<Sphere> {
        let first = all.clone().next()?;
        let (mut low, mut high) = (Vec3::INFINITY, Vec3::NEG_INFINITY);
        for s in all.clone() {
            let at = s.centre.from(first.centre);
            low = low.min(at - s.radius);
            high = high.max(at + s.radius);
        }
        let centre = first.centre.moved((low + high) / 2.0).unwrap_or(first.centre);
        let radius = all.map(|s| s.centre.from(centre).length() + s.radius).fold(0.0, f32::max);
        Some(Sphere { centre, radius: roomy(radius) })
    }
}

/// A little more, so that rounding never makes a sphere too small.
fn roomy(radius: f32) -> f32 {
    radius * 1.000_01 + 1e-4
}

#[derive(Clone, Debug)]
pub(crate) struct Chunk {
    pub mesh: u16,
    /// Its objects move all the time. Nobody follows where they are, so the card always looks at each of them.
    pub moving: bool,
    /// Places that belong to an object.
    pub used: u64,
    /// Places whose object is completely on the card. Only these are drawn.
    pub alive: u64,
    pub bounds: Sphere,
    /// Radius of the largest object.
    pub largest: f32,
    changed: bool,
}

/// An object that has no place yet.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Newcomer {
    pub mesh: u16,
    pub moving: bool,
    pub sphere: Sphere,
}

#[derive(Default)]
pub(crate) struct Chunks {
    all: Vec<Chunk>,
    free: Vec<u32>,
    /// For each mesh, first for resting and then for moving objects: chunks with a gap.
    gaps: Vec<[Vec<u32>; 2]>,
    changed: Vec<u32>,
    /// Chunks came or went.
    regrouped: bool,
}

impl Chunks {
    pub fn all(&self) -> &[Chunk] {
        &self.all
    }

    /// Finds a place for each newcomer. Neighbours end up in the same chunk.
    pub fn place(&mut self, new: &[Newcomer], mut put: impl FnMut(usize, u32)) {
        let mut order = order(new);
        let same = |a: &(u64, u32), b: &(u64, u32)| {
            let [a, b] = [a, b].map(|k| &new[k.1 as usize]);
            (a.mesh, a.moving) == (b.mesh, b.moving)
        };
        for group in order.chunk_by_mut(same) {
            let first = new[group[0].1 as usize];
            let fill = if first.moving || group.len() < OWN_CHUNKS { group.len() } else { 0 };
            let mut filled = 0;
            while filled < fill {
                let Some(chunk) = self.gap(first.mesh, first.moving) else { break };
                let n = group[filled].1 as usize;
                put(n, self.take(chunk, new[n].sphere));
                filled += 1;
            }
            for some in group[filled..].chunks(CHUNK) {
                let spheres = some.iter().map(|k| new[k.1 as usize].sphere);
                let largest = spheres.clone().map(|s| s.radius).fold(0.0, f32::max);
                let Some(bounds) = Sphere::around(spheres) else { continue };
                let used = u64::MAX >> (CHUNK - some.len());
                let (mesh, moving) = (first.mesh, first.moving);
                let chunk = self.open(Chunk { mesh, moving, used, alive: 0, bounds, largest, changed: false });
                for (bit, key) in some.iter().enumerate() {
                    put(key.1 as usize, chunk * CHUNK as u32 + bit as u32);
                }
            }
        }
    }

    fn open(&mut self, chunk: Chunk) -> u32 {
        let full = chunk.used == u64::MAX;
        let (mesh, moving) = (usize::from(chunk.mesh), usize::from(chunk.moving));
        let number = match self.free.pop() {
            Some(number) => {
                self.all[number as usize] = chunk;
                number
            }
            None => {
                self.all.push(chunk);
                self.all.len() as u32 - 1
            }
        };
        if self.gaps.len() <= mesh {
            self.gaps.resize_with(mesh + 1, Default::default);
        }
        if !full {
            self.gaps[mesh][moving].push(number);
        }
        self.regrouped = true;
        number
    }

    /// A chunk of this kind that has room.
    fn gap(&self, mesh: u16, moving: bool) -> Option<u32> {
        self.gaps.get(usize::from(mesh))?[usize::from(moving)].last().copied()
    }

    /// Takes a place in a chunk that has room.
    fn take(&mut self, number: u32, sphere: Sphere) -> u32 {
        let chunk = &mut self.all[number as usize];
        let bit = chunk.used.trailing_ones();
        chunk.used |= 1 << bit;
        if chunk.used == u64::MAX {
            self.gaps[usize::from(chunk.mesh)][usize::from(chunk.moving)].pop();
        }
        let slot = number * CHUNK as u32 + bit;
        self.cover(slot, sphere);
        slot
    }

    /// The object at this place is, or will be, inside of this sphere.
    pub fn cover(&mut self, slot: u32, sphere: Sphere) {
        let number = slot / CHUNK as u32;
        let chunk = &mut self.all[number as usize];
        let before = (chunk.bounds, chunk.largest);
        chunk.largest = chunk.largest.max(sphere.radius);
        if !chunk.moving {
            chunk.bounds.include(sphere);
        }
        // Without living objects the card has nothing to look for, and learns about the chunk with the first one.
        if chunk.alive != 0 && before != (chunk.bounds, chunk.largest) {
            self.touch(number);
        }
    }

    /// The object at this place is on the card now.
    pub fn show(&mut self, slot: u32) {
        let (number, bit) = (slot / CHUNK as u32, slot % CHUNK as u32);
        let chunk = &mut self.all[number as usize];
        if chunk.alive & (1 << bit) == 0 {
            chunk.alive |= 1 << bit;
            self.touch(number);
        }
    }

    /// Nobody uses this place any more.
    pub fn release(&mut self, slot: u32) {
        let (number, bit) = (slot / CHUNK as u32, slot % CHUNK as u32);
        let chunk = &mut self.all[number as usize];
        let was_full = chunk.used == u64::MAX;
        let was_alive = chunk.alive & (1 << bit) != 0;
        chunk.used &= !(1 << bit);
        chunk.alive &= !(1 << bit);
        let empty = chunk.used == 0;
        let gaps = &mut self.gaps[usize::from(chunk.mesh)][usize::from(chunk.moving)];
        if empty {
            if !was_full && let Some(at) = gaps.iter().rposition(|c| *c == number) {
                gaps.swap_remove(at);
            }
            self.free.push(number);
            self.regrouped = true;
        } else if was_full {
            gaps.push(number);
        }
        if was_alive {
            self.touch(number);
        }
    }

    fn touch(&mut self, number: u32) {
        let chunk = &mut self.all[number as usize];
        if !chunk.changed {
            chunk.changed = true;
            self.changed.push(number);
        }
    }

    /// Numbers of the chunks that differ from what the card knows, each once.
    pub fn take_changed(&mut self, mut each: impl FnMut(u32, &Chunk)) {
        for number in self.changed.drain(..) {
            let chunk = &mut self.all[number as usize];
            chunk.changed = false;
            each(number, chunk);
        }
    }

    /// If chunks came or went: all chunks in the order of their meshes, and where each mesh begins. The last entry is
    /// the end. This walks over all chunks, one step for 64 objects, and only when something was added or removed.
    pub fn take_ranks(&mut self, meshes: usize, ranks: &mut Vec<u32>, starts: &mut Vec<u32>) -> bool {
        if !std::mem::take(&mut self.regrouped) {
            return false;
        }
        starts.clear();
        starts.resize(meshes + 2, 0);
        for chunk in self.all.iter().filter(|c| c.used != 0) {
            starts[usize::from(chunk.mesh) + 2] += 1;
        }
        for n in 2..starts.len() {
            starts[n] += starts[n - 1];
        }
        ranks.clear();
        ranks.resize(starts[meshes + 1] as usize, 0);
        // While filling, the entry behind a mesh counts up from its beginning to its end, which is the beginning of
        // the next mesh.
        for (number, chunk) in self.all.iter().enumerate().filter(|(_, c)| c.used != 0) {
            let at = &mut starts[usize::from(chunk.mesh) + 1];
            ranks[*at as usize] = number as u32;
            *at += 1;
        }
        starts.truncate(meshes + 1);
        true
    }
}

/// Sorts by mesh and kind, then along a curve that keeps neighbours together (Morton).
fn order(new: &[Newcomer]) -> Vec<(u64, u32)> {
    let Some(first) = new.first() else { return Vec::new() };
    let at = |n: &Newcomer| n.sphere.centre.from(first.sphere.centre);
    let low = new.iter().map(at).fold(Vec3::INFINITY, Vec3::min);
    let high = new.iter().map(at).fold(Vec3::NEG_INFINITY, Vec3::max);
    let step = (high - low).max_element().max(1e-3) / 32767.0;
    let key = |n: &Newcomer| {
        let [x, y, z] = ((at(n) - low) / step).to_array().map(|v| spread(v as u64 & 0x7FFF));
        u64::from(n.mesh) << 46 | u64::from(n.moving) << 45 | x | y << 1 | z << 2
    };
    let mut order: Vec<(u64, u32)> = new.iter().zip(0..).map(|(n, index)| (key(n), index)).collect();
    order.sort_unstable();
    order
}

/// Puts two zeros behind each of 15 bits.
#[allow(clippy::unreadable_literal)] // They are patterns of bits, not numbers.
fn spread(v: u64) -> u64 {
    let v = (v | v << 16) & 0x001f0000ff0000ff;
    let v = (v | v << 8) & 0x100f00f00f00f00f;
    let v = (v | v << 4) & 0x10c30c30c30c30c3;
    (v | v << 2) & 0x1249249249249249
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(x: f32, y: f32, z: f32, radius: f32) -> Sphere {
        Sphere { centre: Position::near(Vec3::new(x, y, z)).unwrap(), radius }
    }

    #[test]
    fn bits_are_spread() {
        for v in [0u64, 1, 0b101, 0x7FFF, 0x5A5A] {
            let wanted = (0..15).filter(|b| v >> b & 1 == 1).map(|b| 1 << (3 * b)).sum::<u64>();
            assert_eq!(spread(v), wanted, "{v:b}");
        }
    }

    /// Adds, changes and removes many objects and compares with a simple list of what should be there.
    #[test]
    fn every_object_keeps_its_own_place() {
        let mut chunks = Chunks::default();
        let mut here: Vec<(u32, Newcomer)> = Vec::new();
        let (mut ranks, mut starts) = (Vec::new(), Vec::new());
        let mut seed = 7u32;
        let mut random = |below: u32| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) % below
        };
        for round in 0..200 {
            let count = [3, 40, 700][round % 3];
            let new: Vec<Newcomer> = (0..count)
                .map(|_| Newcomer {
                    mesh: random(5) as u16,
                    moving: random(4) == 0,
                    sphere: at(random(3000) as f32, 0.0, random(3000) as f32 - 1500.0, 1.0 + random(3) as f32),
                })
                .collect();
            chunks.place(&new, |n, slot| here.push((slot, new[n])));
            for (slot, _) in here.iter().filter(|(slot, _)| slot % 3 != 0) {
                chunks.show(*slot);
            }
            while here.len() > 900 {
                let (slot, _) = here.swap_remove(random(here.len() as u32) as usize);
                chunks.release(slot);
            }

            let mut slots: Vec<u32> = here.iter().map(|(slot, _)| *slot).collect();
            slots.sort_unstable();
            assert!(slots.windows(2).all(|w| w[0] < w[1]), "two objects share a place");
            let used: u32 = chunks.all().iter().map(|c| c.used.count_ones()).sum();
            assert_eq!(used as usize, here.len());
            for (slot, object) in &here {
                let chunk = &chunks.all()[(slot / 64) as usize];
                assert_eq!((chunk.mesh, chunk.moving), (object.mesh, object.moving));
                assert!(chunk.used >> (slot % 64) & 1 == 1 && chunk.alive & !chunk.used == 0);
                let distance = object.sphere.centre.from(chunk.bounds.centre).length();
                assert!(chunk.moving || distance + object.sphere.radius <= chunk.bounds.radius, "outside of the chunk");
                assert!(object.sphere.radius <= chunk.largest);
            }
            if chunks.take_ranks(5, &mut ranks, &mut starts) {
                assert_eq!(ranks.len(), chunks.all().iter().filter(|c| c.used != 0).count());
                for mesh in 0..5 {
                    let own = &ranks[starts[mesh] as usize..starts[mesh + 1] as usize];
                    assert!(own.iter().all(|c| usize::from(chunks.all()[*c as usize].mesh) == mesh));
                }
            }
        }
        // Many places were given back, so the table did not grow with every round.
        assert!(chunks.all().len() < 200, "{} chunks for {} objects", chunks.all().len(), here.len());
        while let Some((slot, _)) = here.pop() {
            chunks.release(slot);
        }
        assert!(chunks.take_ranks(5, &mut ranks, &mut starts));
        assert_eq!((ranks, starts), (vec![], vec![0; 6]));
    }

    #[test]
    fn neighbours_share_a_chunk() {
        let all: Vec<Newcomer> = (0..64 * 64)
            .map(|n| Newcomer {
                mesh: 0,
                moving: false,
                sphere: at((n * 37 % 4096 % 64) as f32, 0.0, (n * 37 % 4096 / 64) as f32, 0.5),
            })
            .collect();
        let mut chunks = Chunks::default();
        chunks.place(&all, |_, _| {});
        assert_eq!(chunks.all().len(), 64);
        let worst = chunks.all().iter().map(|c| c.bounds.radius).fold(0.0, f32::max);
        assert!(worst < 7.0, "a chunk of 8x8 m has a radius of {worst} m");
    }

    #[test]
    fn changes_are_reported_once() {
        let mut chunks = Chunks::default();
        let one = Newcomer { mesh: 0, moving: false, sphere: at(0.0, 0.0, 0.0, 1.0) };
        chunks.place(&[one], |_, _| {});
        let count = |chunks: &mut Chunks| {
            let mut n = 0;
            chunks.take_changed(|_, _| n += 1);
            n
        };
        assert_eq!(count(&mut chunks), 0, "there is nothing to see yet");
        chunks.show(0);
        chunks.show(0);
        chunks.cover(0, at(0.1, 0.0, 0.0, 0.5));
        assert_eq!(count(&mut chunks), 1);
        chunks.cover(0, at(0.1, 0.0, 0.0, 0.5));
        chunks.show(0);
        assert_eq!(count(&mut chunks), 0, "nothing changed");
        chunks.cover(0, at(9.0, 0.0, 0.0, 0.5));
        assert_eq!(count(&mut chunks), 1);
        chunks.release(0);
        assert_eq!(count(&mut chunks), 1);
    }
}
