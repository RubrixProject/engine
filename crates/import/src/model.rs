//! From the tree of a glTF file to few meshes that belong together.

use std::collections::HashMap;

use assets::{Faces, MAX_SLOTS, MAX_VERTICES, Shape, Vertex};
use glam::{DAffine3, DMat3, DMat4, DQuat, DVec3, Vec2, Vec3};
use gltf::json;
use gltf::json::mesh::{Mode, Semantic};
use gltf::json::validation::Checked;
use meshopt::TangentOptions;

use crate::file::File;
use crate::materials::Materials;
use crate::{Error, Model, Part, Settings, detail, error, shown};

/// All triangles of a model, after every copy is in its place.
const MAX_TRIANGLES: usize = 8_000_000;

/// Triangles that share a material.
#[derive(Default)]
struct Pile {
    vertices: Vec<Vertex>,
    corners: Vec<u32>,
}

pub(crate) fn build(file: &File<'_>, settings: &Settings) -> Result<Model, Error> {
    let mut collector = Collector {
        file,
        materials: Materials::new(file, settings),
        piles: Vec::new(),
        triangles: 0,
        skeletons: 0,
        lines: 0,
        colours: 0,
        edges: 0,
    };
    collector.walk()?;
    let Collector { materials, piles, skeletons, lines, colours, edges, .. } = collector;
    let mut notes = materials.notes;
    let mut count = |number: usize, what: &str| {
        if number > 0 {
            notes.push(format!("{number} {what}"));
        }
    };
    count(skeletons, "meshes follow a skeleton. They stay in the form in which they were modelled.");
    count(lines, "parts consist of points or lines. They are left out.");
    count(colours, "parts have a colour for every vertex. These colours are left out.");
    count(edges, "parts want a texture that stops at its edge or turns around there. It repeats instead.");
    count(file.root.animations.len(), "animations are left out.");

    let mut parts = Vec::new();
    for Piece { mut shape, materials: used, whole } in split(piles)? {
        let thin: Vec<bool> = used.iter().map(|m| materials.uses[*m].thin).collect();
        if let Some(level) = shape.levels.first_mut() {
            // They were collected as one list. The material decides.
            for t in std::mem::take(&mut level.solid).as_chunks::<3>().0 {
                let slot = usize::from(shape.vertices[t[0] as usize].slot);
                (if thin[slot] { &mut level.thin } else { &mut level.solid }).extend_from_slice(t);
            }
        }
        detail::add_levels(&mut shape, &thin, !whole)?;
        detail::order(&mut shape)?;
        parts.push(Part { mesh: shape.pack()?, materials: used });
    }
    if parts.is_empty() {
        return error("the model has no triangles");
    }
    Ok(Model { parts, materials: materials.all, textures: materials.textures, notes })
}

struct Collector<'a> {
    file: &'a File<'a>,
    materials: Materials<'a>,
    /// One for each of our materials.
    piles: Vec<Pile>,
    triangles: usize,
    skeletons: usize,
    lines: usize,
    colours: usize,
    edges: usize,
}

/// Half a turn. In glTF the front of a model points to +z. Ours point to -z, where cameras look and figures walk.
const FRONT: DAffine3 =
    DAffine3 { matrix3: DMat3::from_diagonal(DVec3::new(-1.0, 1.0, -1.0)), translation: DVec3::ZERO };

/// How a node lies in the one above it.
fn placement(node: &json::Node) -> Result<DAffine3, Error> {
    let at = match &node.matrix {
        Some(m) => {
            let m = DMat4::from_cols_array(&m.map(f64::from));
            if (m.row(3) - glam::DVec4::W).abs().max_element() > 1e-4 {
                return error("a node bends space");
            }
            DAffine3::from_mat4(m)
        }
        None => {
            let turn = DQuat::from_array(node.rotation.unwrap_or_default().0.map(f64::from));
            DAffine3::from_scale_rotation_translation(
                DVec3::from(node.scale.unwrap_or([1.0; 3]).map(f64::from)),
                if turn.length_squared() > 1e-12 { turn.normalize() } else { DQuat::IDENTITY },
                DVec3::from(node.translation.unwrap_or_default().map(f64::from)),
            )
        }
    };
    if !at.is_finite() || at.to_cols_array().iter().any(|v| v.abs() > 1e9) {
        return error("a node is at an impossible place");
    }
    Ok(at)
}

impl Collector<'_> {
    /// Visits everything in the scene of the file.
    fn walk(&mut self) -> Result<(), Error> {
        let root = &self.file.root;
        let nodes = &root.nodes;
        let scene = root.scene.map_or(0, |s| s.value());
        let first: Vec<usize> = match root.scenes.get(scene) {
            Some(scene) => scene.nodes.iter().map(|n| n.value()).collect(),
            None if root.scene.is_some() => return error(format!("the model has no scene {scene}")),
            // Only a collection of things: all of them that are not part of another one.
            None => {
                let mut top = vec![true; nodes.len()];
                for child in nodes.iter().flat_map(|n| n.children.iter().flatten()) {
                    if let Some(top) = top.get_mut(child.value()) {
                        *top = false;
                    }
                }
                (0..nodes.len()).filter(|n| top[*n]).collect()
            }
        };
        if nodes.is_empty() {
            for mesh in 0..root.meshes.len() {
                self.mesh(mesh, &FRONT)?;
            }
        }
        let mut waiting: Vec<(usize, DAffine3)> = first.into_iter().rev().map(|n| (n, FRONT)).collect();
        let mut seen = vec![false; nodes.len()];
        while let Some((n, above)) = waiting.pop() {
            let Some(node) = nodes.get(n) else {
                return error(format!("the model uses node {n} and has only {}", nodes.len()));
            };
            // glTF allows only trees. Anything else could be endless.
            if std::mem::replace(&mut seen[n], true) {
                return error(format!("node {n} is in two places"));
            }
            let at = above * placement(node)?;
            if !at.is_finite() {
                return error("a node is at an impossible place");
            }
            if let Some(mesh) = node.mesh {
                self.skeletons += usize::from(node.skin.is_some());
                self.mesh(mesh.value(), &at)?;
            }
            waiting.extend(node.children.iter().flatten().rev().map(|child| (child.value(), at)));
        }
        Ok(())
    }

    fn mesh(&mut self, n: usize, at: &DAffine3) -> Result<(), Error> {
        let Some(mesh) = self.file.root.meshes.get(n) else {
            return error(format!("the model uses mesh {n} and has only {}", self.file.root.meshes.len()));
        };
        // Nobody can see something without a size.
        if at.matrix3.determinant().abs() < 1e-30 {
            return Ok(());
        }
        for primitive in &mesh.primitives {
            let named = |e: Error| {
                let name = mesh.name.as_deref().map_or_else(|| n.to_string(), shown);
                Error(format!("mesh {name}: {e}"))
            };
            self.primitive(primitive, at).map_err(named)?;
        }
        Ok(())
    }

    fn primitive(&mut self, primitive: &json::mesh::Primitive, at: &DAffine3) -> Result<(), Error> {
        let Checked::Valid(mode) = primitive.mode else { return error("unknown kind of triangles") };
        if !matches!(mode, Mode::Triangles | Mode::TriangleStrip | Mode::TriangleFan) {
            self.lines += 1;
            return Ok(());
        }
        let attribute = |what: Semantic| primitive.attributes.get(&Checked::Valid(what)).map(|index| index.value());
        let Some(places) = attribute(Semantic::Positions) else { return error("it has no places") };
        let places = self.file.numbers(places, &[3])?;
        let own = self.materials.get(primitive.material.map(|m| m.value()))?;
        let how = self.materials.uses[own];
        // All others must be there for the same vertices.
        let optional = |what: Semantic, widths: &[usize]| match attribute(what) {
            Some(n) => {
                let numbers = self.file.numbers(n, widths)?;
                if numbers.len() != places.len() {
                    return error(format!("it has {} places, but {} of something else", places.len(), numbers.len()));
                }
                Ok(Some(numbers))
            }
            None => Ok(None),
        };
        let normals = optional(Semantic::Normals, &[3])?;
        let uvs = optional(Semantic::TexCoords(how.coordinates.set), &[2])?;
        // Directions along the texture mean nothing without normals.
        let tangents = if how.bumpy && normals.is_some() { optional(Semantic::Tangents, &[4])? } else { None };
        self.colours += usize::from(attribute(Semantic::Colors(0)).is_some());

        let listed = primitive.indices.map(|n| self.file.numbers(n.value(), &[1])).transpose()?;
        if listed.as_ref().is_some_and(|l| !l.is_whole()) {
            return error("the corners of its triangles are numbers of the wrong type");
        }
        let count = listed.as_ref().map_or(places.len(), |l| l.len());
        let corner = |n: usize| listed.as_ref().map_or(n, |l| l.get(n)[0] as usize);
        let triangles = match mode {
            Mode::Triangles if !count.is_multiple_of(3) => return error("its last triangle is incomplete"),
            Mode::Triangles => count / 3,
            _ => count.saturating_sub(2),
        };
        self.triangles += triangles;
        if self.triangles > MAX_TRIANGLES {
            return error(format!("more than {MAX_TRIANGLES} triangles"));
        }

        // A mirrored copy sees its triangles from behind.
        let mirrored = at.matrix3.determinant() < 0.0;
        let for_normals = at.matrix3.inverse().transpose();
        let turned = |v: [f32; 3], m: &glam::DMat3| (*m * DVec3::from(v.map(f64::from))).normalize_or_zero().as_vec3();
        let vertex = |n: usize| {
            let normal = normals.as_ref().map_or(Vec3::ZERO, |all| turned(all.three(n), &for_normals));
            let uv = uvs.as_ref().map_or([0.0; 2], |all| {
                let [u, v, ..] = all.get(n);
                how.coordinates.apply([u as f32, v as f32])
            });
            let place = at.transform_point3(DVec3::from(places.three(n).map(f64::from))).as_vec3();
            let mut vertex = Vertex::new(place, normal, Vec2::from(uv));
            if let Some(all) = &tangents {
                vertex.tangent = turned(all.three(n), &at.matrix3);
                vertex.mirrored = (all.get(n)[3] < 0.0) != mirrored;
            }
            vertex
        };

        while self.piles.len() <= own {
            self.piles.push(Pile::default());
        }
        let pile = &mut self.piles[own];
        let (first, start) = (pile.vertices.len(), pile.corners.len());
        // Vertices that several triangles share stay shared.
        let mut known: HashMap<usize, u32> = HashMap::new();
        for t in 0..triangles {
            let [a, b, c] = match mode {
                Mode::Triangles => [t * 3, t * 3 + 1, t * 3 + 2],
                Mode::TriangleStrip if t % 2 == 1 => [t + 1, t, t + 2],
                Mode::TriangleStrip => [t, t + 1, t + 2],
                _ => [t + 1, t + 2, 0],
            }
            .map(corner);
            if let Some(wrong) = [a, b, c].into_iter().find(|n| *n >= places.len()) {
                return error(format!("a triangle uses vertex {wrong} of {}", places.len()));
            }
            // Strips contain triangles without a size on purpose.
            if a == b || b == c || a == c {
                continue;
            }
            let corners = if mirrored { [a, c, b] } else { [a, b, c] };
            if normals.is_some() {
                pile.corners.extend(corners.map(|n| {
                    *known.entry(n).or_insert_with(|| {
                        pile.vertices.push(vertex(n));
                        pile.vertices.len() as u32 - 1
                    })
                }));
            } else {
                // Without normals every triangle is flat, so it says itself where it looks.
                let mut three = corners.map(vertex);
                let [a, b, c] = three.map(|v| v.place);
                let normal = (b - a).cross(c - a).normalize_or_zero();
                three.iter_mut().for_each(|v| v.normal = normal);
                pile.corners.extend((0..3).map(|n| pile.vertices.len() as u32 + n));
                pile.vertices.extend(three);
            }
        }
        let new = &pile.vertices[first..];
        if new.iter().any(|v| !(v.place.is_finite() && v.uv.is_finite())) {
            return error("a vertex is at an impossible place");
        }
        let outside = |uv: Vec2| uv.min_element() < -0.01 || uv.max_element() > 1.01;
        self.edges += usize::from(!how.repeats && new.iter().any(|v| outside(v.uv)));
        if how.bumpy && tangents.is_none() {
            find_tangents(pile, first, start);
        }
        Ok(())
    }
}

/// Finds out how the texture runs, in the way that programs for normal maps have agreed on (MikkTSpace). For all
/// vertices from `first` and all corners from `start`. Vertices are doubled where triangles disagree.
fn find_tangents(pile: &mut Pile, first: usize, start: usize) {
    let new = &pile.vertices[first..];
    let corners: Vec<u32> = pile.corners[start..].iter().map(|c| c - first as u32).collect();
    let places: Vec<[f32; 3]> = new.iter().map(|v| v.place.to_array()).collect();
    let normals: Vec<[f32; 3]> = new.iter().map(|v| v.normal.to_array()).collect();
    let uvs: Vec<[f32; 2]> = new.iter().map(|v| v.uv.to_array()).collect();
    let found = meshopt::generate_tangents(Some(&corners), &places, &normals, &uvs, TangentOptions::Compatible);
    // Which vertex has which tangent already. The first one keeps its place.
    let mut known: HashMap<(u32, [i32; 4]), u32> = HashMap::new();
    let mut taken = vec![false; new.len()];
    for ((corner, own), [x, y, z, w]) in pile.corners[start..].iter_mut().zip(corners).zip(found) {
        let key = (own, [x, y, z, w].map(|v| (v * 1024.0).round() as i32));
        *corner = *known.entry(key).or_insert_with(|| {
            // It takes for granted that v runs up. With us it runs down, so its sign is the other way round.
            let told = |v: Vertex| Vertex { tangent: Vec3::new(x, y, z), mirrored: w > 0.0, ..v };
            let old = first + own as usize;
            if std::mem::replace(&mut taken[own as usize], true) {
                pile.vertices.push(told(pile.vertices[old]));
                pile.vertices.len() as u32 - 1
            } else {
                pile.vertices[old] = told(pile.vertices[old]);
                old as u32
            }
        });
    }
}

/// Part of a model that fits into one mesh.
struct Piece {
    shape: Shape,
    /// Our materials, one for each slot.
    materials: Vec<usize>,
    /// Not cut out of something larger.
    whole: bool,
}

impl Pile {
    /// Vertices that are the same become one, triangles that lose their size by that disappear.
    fn weld(&mut self) {
        // Adding 0 turns -0 into 0. They are the same place, but not the same bytes.
        let key = |v: &Vertex| {
            let ([x, y, z], [i, j, k], [u, w], [p, q, r]) =
                (v.place.into(), v.normal.into(), v.uv.into(), v.tangent.into());
            [x, y, z, i, j, k, u, w, p, q, r, f32::from(v.mirrored)].map(|number: f32| number + 0.0)
        };
        let keys: Vec<[f32; 12]> = self.vertices.iter().map(key).collect();
        let (count, new) = meshopt::generate_vertex_remap(&keys, Some(&self.corners));
        let mut vertices = vec![None; count];
        for (vertex, to) in self.vertices.iter().zip(&new) {
            if let Some(place) = vertices.get_mut(*to as usize) {
                *place = Some(*vertex);
            }
        }
        self.vertices = vertices.into_iter().flatten().collect();
        let corners = self.corners.as_chunks::<3>().0.iter().map(|t| t.map(|i| new[i as usize]));
        self.corners = corners.filter(|[a, b, c]| a != b && b != c && a != c).flatten().collect();
    }
}

/// Distributes all triangles to as few meshes as possible.
fn split(mut piles: Vec<Pile>) -> Result<Vec<Piece>, Error> {
    piles.iter_mut().for_each(Pile::weld);
    let mut pieces: Vec<Piece> = Vec::new();
    let begin = |pieces: &mut Vec<Piece>| {
        let shape = Shape { vertices: Vec::new(), levels: vec![Faces::default()] };
        pieces.push(Piece { shape, materials: Vec::new(), whole: false });
    };
    for (material, mut pile) in piles.into_iter().enumerate().filter(|(_, pile)| !pile.corners.is_empty()) {
        if pile.vertices.len() > MAX_VERTICES {
            // Neighbours next to each other, so that each piece is a compact part of the model.
            pile.corners = detail::neighbours(&pile.vertices, &pile.corners)?;
        }
        let mut new = vec![u32::MAX; pile.vertices.len()];
        let mut slot = None;
        for triangle in pile.corners.as_chunks::<3>().0 {
            let missing = triangle.iter().filter(|i| new[**i as usize] == u32::MAX).count();
            let fits = |piece: &Piece| {
                piece.shape.vertices.len() + missing <= MAX_VERTICES
                    && (slot.is_some() || piece.materials.len() < MAX_SLOTS)
            };
            if !pieces.last().is_some_and(fits) {
                begin(&mut pieces);
                new.fill(u32::MAX);
                slot = None;
            }
            let Some(Piece { shape, materials, .. }) = pieces.last_mut() else { continue };
            let slot = *slot.get_or_insert_with(|| {
                materials.push(material);
                materials.len() as u8 - 1
            });
            for old in triangle {
                let to = &mut new[*old as usize];
                if *to == u32::MAX {
                    *to = shape.vertices.len() as u32;
                    shape.vertices.push(Vertex { slot, ..pile.vertices[*old as usize] });
                }
                shape.levels[0].solid.push(*to);
            }
        }
    }
    let whole = pieces.len() == 1;
    pieces.iter_mut().for_each(|p| p.whole = whole);
    Ok(pieces)
}

#[cfg(test)]
mod tests {
    use assets::shapes;

    use super::*;

    /// Two ways to find out how a texture runs: this one, and the one for shapes that code has made.
    #[test]
    fn textures_run_the_way_our_own_shapes_say() {
        for shape in [shapes::block(), shapes::wedge(), shapes::ball(), shapes::cylinder(), shapes::plane()] {
            for uv in [Vec2::ONE, Vec2::new(-1.0, 1.0), Vec2::new(3.0, -1.0)] {
                let mut shape = shape.clone().with_uv(uv);
                shape.find_tangents();
                let corners = shape.levels[0].solid.clone();
                let unknown = |v: &Vertex| Vertex { tangent: Vec3::ZERO, mirrored: !v.mirrored, ..*v };
                let mut pile =
                    Pile { vertices: shape.vertices.iter().map(unknown).collect(), corners: corners.clone() };
                find_tangents(&mut pile, 0, 0);
                for (got, wanted) in pile.corners.iter().zip(&corners) {
                    let (got, wanted) = (pile.vertices[*got as usize], shape.vertices[*wanted as usize]);
                    assert_eq!((got.place, got.uv, got.mirrored), (wanted.place, wanted.uv, wanted.mirrored));
                    // They weigh the triangles around a vertex differently, so they may be a little apart.
                    let same = got.tangent.dot(wanted.tangent);
                    assert!(wanted.tangent == Vec3::ZERO || same > 0.98, "{got:?} instead of {wanted:?}");
                }
            }
        }
    }
}
