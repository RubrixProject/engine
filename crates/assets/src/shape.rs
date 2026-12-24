//! Meshes in full precision, while somebody still works on them. [`Shape::pack`] turns them into a [`Mesh`].

use glam::{Quat, Vec2, Vec3};

use crate::mesh::{
    Grid, Level, MAX_LEVELS, MAX_SLOTS, MAX_VERTICES, Mesh, MeshParts, Place, Surface, UvGrid, fold, more, unfold,
};
use crate::{Error, error};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Vertex {
    pub place: Vec3,
    pub normal: Vec3,
    pub uv: Vec2,
    /// Direction in which u grows. Zero if nobody knows, see [`Shape::find_tangents`].
    pub tangent: Vec3,
    /// The texture is mirrored: v grows the other way round.
    pub mirrored: bool,
    /// Which of the materials.
    pub slot: u8,
}

impl Vertex {
    pub fn new(place: Vec3, normal: Vec3, uv: Vec2) -> Vertex {
        Vertex { place, normal, uv, tangent: Vec3::ZERO, mirrored: false, slot: 0 }
    }
}

/// Triangles of one level of detail.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Faces {
    /// Seen from one side, without holes. Corners run against the clock when seen from outside.
    pub solid: Vec<u32>,
    /// Seen from both sides, may have holes.
    pub thin: Vec<u32>,
    /// Largest distance from the real shape, in metres.
    pub error: f32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shape {
    pub vertices: Vec<Vertex>,
    /// The finest level first.
    pub levels: Vec<Faces>,
}

impl Shape {
    pub fn moved(mut self, by: Vec3) -> Shape {
        for v in &mut self.vertices {
            v.place += by;
        }
        self
    }

    pub fn turned(mut self, by: Quat) -> Shape {
        for v in &mut self.vertices {
            v.place = by * v.place;
            v.normal = by * v.normal;
            v.tangent = by * v.tangent;
        }
        self
    }

    /// All three factors must be greater than zero.
    pub fn scaled(mut self, by: Vec3) -> Shape {
        for v in &mut self.vertices {
            v.place *= by;
            v.normal = (v.normal / by).normalize_or(v.normal);
            v.tangent = (v.tangent * by).normalize_or_zero();
        }
        for level in &mut self.levels {
            level.error *= by.max_element();
        }
        self
    }

    /// Uses another of the materials for everything.
    pub fn with_slot(mut self, slot: u8) -> Shape {
        for v in &mut self.vertices {
            v.slot = slot;
        }
        self
    }

    /// Repeats the texture more often.
    pub fn with_uv(mut self, times: Vec2) -> Shape {
        for v in &mut self.vertices {
            v.uv *= times;
        }
        self
    }

    /// Seen from both sides from now on, with holes where the texture says so.
    pub fn as_thin(mut self) -> Shape {
        for level in &mut self.levels {
            level.thin.append(&mut level.solid);
        }
        self
    }

    /// Adds a coarser level that is a shape of its own, for very far away.
    pub fn then(mut self, coarser: Shape, error: f32) -> Shape {
        let base = self.vertices.len() as u32;
        let up = |list: Vec<u32>| list.into_iter().map(|n| n + base).collect();
        let faces = coarser.levels.into_iter().next().unwrap_or_default();
        self.vertices.extend(coarser.vertices);
        self.levels.push(Faces { solid: up(faces.solid), thin: up(faces.thin), error });
        self
    }

    /// Without its finest levels, for something so small that nobody would see them.
    pub fn without_finest(mut self, levels: usize) -> Shape {
        self.levels.drain(..levels.min(self.levels.len().saturating_sub(1)));
        self
    }

    /// One shape out of several. Each part changes to a coarser level when its own error allows it.
    pub fn joined(parts: &[Shape]) -> Shape {
        let finest = parts.iter().filter_map(|p| p.levels.first()).map(|l| l.error).fold(0.0, f32::max);
        let mut errors: Vec<f32> =
            parts.iter().flat_map(|p| &p.levels).map(|l| l.error).filter(|e| *e > finest).collect();
        errors.sort_by(f32::total_cmp);
        errors.dedup();
        // Too many steps: leave out the one that is closest to its neighbour, again and again.
        while errors.len() > MAX_LEVELS - 1 {
            let closest =
                (1..errors.len()).min_by(|a, b| (errors[*a] / errors[a - 1]).total_cmp(&(errors[*b] / errors[b - 1])));
            errors.remove(closest.unwrap_or(1) - 1);
        }
        errors.insert(0, finest);

        let levels = errors.iter().map(|&error| Faces { error, ..Faces::default() }).collect();
        let mut whole = Shape { vertices: Vec::new(), levels };
        for part in parts {
            let base = whole.vertices.len() as u32;
            whole.vertices.extend_from_slice(&part.vertices);
            for (n, level) in whole.levels.iter_mut().enumerate() {
                // The first level is as fine as it gets, also for parts that are small next to the others.
                let coarser = part.levels.iter().rev().find(|l| n > 0 && l.error <= level.error);
                let Some(own) = coarser.or(part.levels.first()) else { continue };
                level.solid.extend(own.solid.iter().map(|i| i + base));
                level.thin.extend(own.thin.iter().map(|i| i + base));
            }
        }
        whole
    }

    /// Calculates in which direction textures run, for normal maps. Vertices that belong to mirrored and to ordinary
    /// triangles are doubled.
    pub fn find_tangents(&mut self) {
        let count = self.vertices.len();
        // Two sums for each vertex: ordinary and mirrored.
        let mut sums = vec![[Vec3::ZERO; 2]; count];
        let corner_weight = |a: Vec3, b: Vec3, c: Vec3| (b - a).angle_between(c - a);
        let Some(finest) = self.levels.first() else { return };
        for t in finest.solid.as_chunks::<3>().0.iter().chain(finest.thin.as_chunks::<3>().0) {
            let [a, b, c] = [t[0], t[1], t[2]].map(|i| self.vertices[i as usize]);
            let (e1, e2, d1, d2) = (b.place - a.place, c.place - a.place, b.uv - a.uv, c.uv - a.uv);
            // Greater than 0 for an ordinary texture, because v runs down.
            let area = d1.y * d2.x - d1.x * d2.y;
            let Some(along) = ((e2 * d1.y - e1 * d2.y) * area.signum()).try_normalize() else { continue };
            if area == 0.0 {
                continue;
            }
            let weights = [
                corner_weight(a.place, b.place, c.place),
                corner_weight(b.place, c.place, a.place),
                corner_weight(c.place, a.place, b.place),
            ];
            for (index, weight) in t.iter().zip(weights) {
                if weight.is_finite() {
                    sums[*index as usize][usize::from(area < 0.0)] += along * weight;
                }
            }
        }
        let mut twin = vec![u32::MAX; count];
        for n in 0..count {
            let [ordinary, mirrored] = sums[n];
            let pick = |v: &mut Vertex, sum: Vec3, flag: bool| {
                v.tangent = (sum - v.normal * v.normal.dot(sum)).normalize_or_zero();
                v.mirrored = flag;
            };
            if mirrored != Vec3::ZERO && ordinary != Vec3::ZERO {
                let mut other = self.vertices[n];
                pick(&mut other, mirrored, true);
                twin[n] = self.vertices.len() as u32;
                self.vertices.push(other);
            }
            let only_mirrored = ordinary == Vec3::ZERO && mirrored != Vec3::ZERO;
            pick(&mut self.vertices[n], if only_mirrored { mirrored } else { ordinary }, only_mirrored);
        }
        for level in &mut self.levels {
            for t in level.solid.as_chunks_mut::<3>().0.iter_mut().chain(level.thin.as_chunks_mut::<3>().0) {
                let [a, b, c] = [t[0], t[1], t[2]].map(|i| self.vertices[i as usize].uv);
                let (d1, d2) = (b - a, c - a);
                if d1.y * d2.x - d1.x * d2.y < 0.0 {
                    for i in t.iter_mut().filter(|i| (**i as usize) < count && twin[**i as usize] != u32::MAX) {
                        *i = twin[*i as usize];
                    }
                }
            }
        }
    }

    /// Rounds everything to the form of the card. Vertices that no triangle uses are left out, the others are stored in
    /// the order in which triangles need them.
    pub fn pack(&self) -> Result<Mesh, Error> {
        if self.levels.is_empty() || self.levels.len() > MAX_LEVELS {
            return error(format!("a mesh has {} levels of detail, allowed is 1 to {MAX_LEVELS}", self.levels.len()));
        }
        let mut new = vec![u32::MAX; self.vertices.len()];
        let mut order: Vec<&Vertex> = Vec::new();
        let mut indices: Vec<u32> = Vec::new();
        let mut levels = Vec::new();
        for faces in &self.levels {
            let mut add = |list: &[u32]| -> Result<_, Error> {
                let start = indices.len() as u32;
                for &old in list {
                    let Some(to) = new.get_mut(old as usize) else {
                        return error(format!("a mesh uses vertex {old} and has only {}", self.vertices.len()));
                    };
                    if *to == u32::MAX {
                        *to = order.len() as u32;
                        order.push(&self.vertices[old as usize]);
                    }
                    indices.push(*to);
                }
                Ok(start..indices.len() as u32)
            };
            levels.push(Level { solid: add(&faces.solid)?, thin: add(&faces.thin)?, error: faces.error });
        }
        if order.is_empty() || order.len() > MAX_VERTICES {
            return error(format!("a mesh uses {} vertices, allowed is 1 to {MAX_VERTICES}", order.len()));
        }
        for v in &order {
            if !(v.place.is_finite() && v.normal.is_finite() && v.uv.is_finite() && v.tangent.is_finite()) {
                return error("a mesh has a vertex with an impossible number");
            }
            if usize::from(v.slot) >= MAX_SLOTS {
                return error(format!("a mesh uses material {}, allowed are {MAX_SLOTS}", v.slot));
            }
        }
        let places: Vec<Vec3> = order.iter().map(|v| v.place).collect();
        let (origin, step) = grid(&places, 2f32.powi(-24));
        let uvs: Vec<Vec3> = order.iter().map(|v| v.uv.extend(0.0)).collect();
        if uvs.iter().any(|uv| uv.abs().max_element() > 10_000.0) {
            return error("a mesh repeats its texture more than 10,000 times");
        }
        let (uv_origin, uv_step) = grid(&uvs, 2f32.powi(-20));
        let whole = |v: f32| v.round().clamp(0.0, 65535.0) as u16;
        let mut packed = (Vec::with_capacity(order.len()), Vec::with_capacity(order.len()));
        for (v, uv) in order.iter().zip(&uvs) {
            let normal = fold(v.normal.normalize_or(Vec3::Y));
            let more = more(v.slot, unfold(normal), v.tangent, v.mirrored);
            packed.0.push(Place { at: ((v.place - origin) / step).to_array().map(whole), more });
            let uv = (*uv - uv_origin) / uv_step;
            packed.1.push(Surface { normal, uv: [whole(uv.x), whole(uv.y)] });
        }
        Mesh::new(MeshParts {
            grid: Grid { origin, step },
            uv_grid: UvGrid { origin: [uv_origin.x, uv_origin.y], step: uv_step },
            places: packed.0,
            surfaces: packed.1,
            // Fits, there are at most 65,535 vertices.
            indices: indices.iter().map(|i| *i as u16).collect(),
            levels,
        })
    }
}

/// The finest grid with 16 bits for these places: its corner and its step, a power of two.
fn grid(places: &[Vec3], finest: f32) -> (Vec3, f32) {
    let low = places.iter().copied().fold(Vec3::INFINITY, Vec3::min);
    let high = places.iter().copied().fold(Vec3::NEG_INFINITY, Vec3::max);
    let mut step = finest;
    loop {
        // The corner is a multiple of the step too. Then every mesh with this step has its vertices in the same places.
        let origin = (low / step).floor() * step;
        if ((high - origin) / step).round().max_element() <= 65535.0 || !step.is_finite() {
            return (origin, step);
        }
        step *= 2.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shapes;

    fn place(mesh: &Mesh, n: usize) -> Vec3 {
        mesh.grid().origin + Vec3::from(mesh.places()[n].at.map(f32::from)) * mesh.grid().step
    }

    #[test]
    fn packing_keeps_shapes() {
        for shape in
            [shapes::block(), shapes::ball(), shapes::cylinder(), shapes::capsule(), shapes::cone(), shapes::wedge()]
        {
            let shape = shape.scaled(Vec3::new(3.0, 5.0, 7.0)).moved(Vec3::new(100.0, -20.0, 3.3));
            let mesh = shape.pack().unwrap();
            assert_eq!(mesh.levels().len(), shape.levels.len());
            // Compare the corners of all triangles, because the order of vertices changes.
            for (level, faces) in mesh.levels().iter().zip(&shape.levels) {
                assert_eq!((level.solid.end - level.solid.start) as usize, faces.solid.len());
                for (at, old) in level.solid.clone().zip(&faces.solid) {
                    let new = usize::from(mesh.indices()[at as usize]);
                    let old = &shape.vertices[*old as usize];
                    assert!(place(&mesh, new).distance(old.place) < 2e-4);
                    assert!(unfold(mesh.surfaces()[new].normal).distance(old.normal) < 1e-3);
                }
            }
            let bounds = mesh.bounds();
            let far = shape.vertices.iter().map(|v| v.place.distance(bounds.centre)).fold(0.0, f32::max);
            assert!(
                (bounds.radius - far).abs() < 1e-3 && bounds.half.abs_diff_eq(Vec3::new(1.5, 2.5, 3.5), 1e-3)
                    || shape.vertices.len() > 24
            );
        }
    }

    #[test]
    fn neighbours_round_to_the_same_places() {
        // Two walls with odd sizes that share an edge at x = 7.1.
        let wall = |from: f32, to: f32| {
            let block =
                shapes::block().scaled(Vec3::new(to - from, 3.0, 0.3)).moved(Vec3::new((from + to) / 2.0, 1.5, 0.0));
            block.pack().unwrap()
        };
        let edge = |mesh: &Mesh, x: f32| {
            (0..mesh.places().len()).map(|n| place(mesh, n).x).find(|p| (p - x).abs() < 0.01).unwrap()
        };
        let (left, right) = (wall(0.33, 7.1), wall(7.1, 13.9));
        assert_eq!(left.grid().step, right.grid().step);
        assert_eq!(edge(&left, 7.1), edge(&right, 7.1), "there is a gap between the walls");
    }

    #[test]
    fn mirrored_textures_get_their_own_vertices() {
        // Two triangles that share an edge. The texture runs outwards on both, so one of them is mirrored.
        let v = |x: f32, y: f32| Vertex::new(Vec3::new(x, y, 0.0), Vec3::Z, Vec2::new(x.abs(), -y));
        let mut shape = Shape {
            vertices: vec![v(0.0, 0.0), v(1.0, 0.0), v(0.0, 1.0), v(-1.0, 0.0)],
            levels: vec![Faces { solid: vec![0, 1, 2, 0, 2, 3], ..Faces::default() }],
        };
        shape.find_tangents();
        assert_eq!(shape.vertices.len(), 6, "the two shared vertices are doubled");
        for (n, i) in shape.levels[0].solid.iter().enumerate() {
            let vertex = shape.vertices[*i as usize];
            let (tangent, mirrored) = if n < 3 { (Vec3::X, false) } else { (Vec3::NEG_X, true) };
            assert!(vertex.tangent.distance(tangent) < 1e-5 && vertex.mirrored == mirrored, "corner {n}: {vertex:?}");
        }
    }

    /// The calculated shapes know their directions. Finding them again has to give the same.
    #[test]
    fn tangents_agree_with_known_ones() {
        for shape in [shapes::block(), shapes::wedge(), shapes::plane(), shapes::cylinder(), shapes::ball()] {
            let mut found = shape.clone();
            found.vertices.iter_mut().for_each(|v| v.tangent = Vec3::ZERO);
            found.find_tangents();
            assert_eq!(found.vertices.len(), shape.vertices.len());
            let used: std::collections::BTreeSet<_> = shape.levels[0].solid.iter().map(|i| *i as usize).collect();
            for n in used {
                let (old, new) = (shape.vertices[n], found.vertices[n]);
                assert!(!new.mirrored);
                // The corners of a round lid and the tips of a ball see only one side, so they are less exact.
                assert!(old.tangent.dot(new.tangent) > 0.98, "{old:?} became {new:?}");
            }
        }
    }

    #[test]
    fn impossible_shapes_are_refused() {
        let mut shape = shapes::block();
        shape.vertices[3].place.y = f32::NAN;
        assert!(shape.pack().unwrap_err().0.contains("impossible"));
        let mut shape = shapes::block();
        shape.levels[0].solid[0] = 999;
        assert!(shape.pack().unwrap_err().0.contains("vertex 999"));
        assert!(shapes::block().with_slot(16).pack().unwrap_err().0.contains("material 16"));
        assert!(shapes::block().scaled(Vec3::splat(1e6)).pack().unwrap_err().0.contains("further"));
        assert!(Shape::default().pack().is_err());
    }

    #[test]
    fn joined_parts_become_coarser_one_by_one() {
        let small = shapes::ball().scaled(Vec3::splat(0.1));
        let large = shapes::ball().scaled(Vec3::splat(10.0)).moved(Vec3::X * 20.0);
        let both = Shape::joined(&[small.clone(), large.clone(), shapes::block()]);
        assert!(both.levels.len() <= MAX_LEVELS);
        let count = |s: &Shape, l: usize| s.levels[l].solid.len();
        assert_eq!(count(&both, 0), count(&small, 0) + count(&large, 0) + 36);
        assert!(both.levels.windows(2).all(|w| w[0].error < w[1].error && w[0].solid.len() >= w[1].solid.len()));
        assert!(both.pack().is_ok());
    }
}
