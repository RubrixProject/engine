//! Coarser levels of detail, and the order in which a card likes its triangles.

use std::collections::HashMap;

use assets::{Faces, MAX_LEVELS, Shape, Vertex};
use meshopt::{SimplifyOptions, SimplifyVertex, VertexDataAdapter};

use crate::{Error, error};

/// Something with so few triangles needs no coarser level.
const FEW: usize = 64;
/// A level that is wrong by more than this part of the radius is another thing.
const WORST: f32 = 0.25;
/// How much a normal counts next to a place. A turn by 90 degrees counts like half the size of the mesh.
const NORMALS: f32 = 0.5;

fn adapter(places: &[[f32; 3]]) -> Result<VertexDataAdapter<'_>, Error> {
    match VertexDataAdapter::new(bytemuck::cast_slice(places), 12, 0) {
        Ok(adapter) => Ok(adapter),
        Err(e) => error(format!("cannot read the places of a mesh: {e}")),
    }
}

/// Adds coarser levels to a shape that has one. Each has about half the triangles of the one before.
///
/// `thin` says for every slot whether it is seen from both sides. `border` leaves open edges where they are. It is for
/// parts of something larger: there would be gaps between them.
pub(crate) fn add_levels(shape: &mut Shape, thin: &[bool], border: bool) -> Result<(), Error> {
    let Some(finest) = shape.levels.first() else { return Ok(()) };
    let all: Vec<u32> = finest.solid.iter().chain(&finest.thin).copied().collect();
    if all.iter().any(|i| *i as usize >= shape.vertices.len()) {
        // meshopt does not look.
        return error("a mesh uses vertices that it does not have");
    }
    let places: Vec<[f32; 3]> = shape.vertices.iter().map(|v| v.place.to_array()).collect();
    let places = adapter(&places)?;

    // Materials meet here. Everything else may be crossed in the distance: sharp edges, seams of a texture.
    let mut slots: HashMap<[u32; 3], Option<u8>> = HashMap::new();
    for v in &shape.vertices {
        let here = slots.entry(v.place.to_array().map(f32::to_bits)).or_insert(Some(v.slot));
        if *here != Some(v.slot) {
            *here = None;
        }
    }
    let kept: Vec<SimplifyVertex> = shape
        .vertices
        .iter()
        .map(|v| match slots.get(&v.place.to_array().map(f32::to_bits)) {
            Some(Some(_)) => SimplifyVertex::None,
            _ => SimplifyVertex::Protect,
        })
        .collect();

    // A texture that slips by a centimetre counts as much as a place that is a centimetre off.
    let (mut area, mut image) = (0.0f64, 0.0f64);
    for [a, b, c] in all.as_chunks().0.iter().map(|t| t.map(|i| shape.vertices[i as usize])) {
        area += f64::from((b.place - a.place).cross(c.place - a.place).length());
        image += f64::from((b.uv - a.uv).perp_dot(c.uv - a.uv).abs());
    }
    let metres = if image > 0.0 { (area / image).sqrt() as f32 } else { 0.0 };
    let low = shape.vertices.iter().map(|v| v.place).fold(glam::Vec3::INFINITY, glam::Vec3::min);
    let high = shape.vertices.iter().map(|v| v.place).fold(glam::Vec3::NEG_INFINITY, glam::Vec3::max);
    let size = (high - low).max_element();
    if size <= 0.0 || !size.is_finite() {
        return Ok(());
    }
    let texture = metres / size;
    let texture = if texture.is_finite() { texture } else { 0.0 };
    let attributes: Vec<[f32; 5]> =
        shape.vertices.iter().map(|v| [v.normal.x, v.normal.y, v.normal.z, v.uv.x, v.uv.y]).collect();
    let weights = [NORMALS, NORMALS, NORMALS, texture, texture];

    let mut options = SimplifyOptions::ErrorAbsolute | SimplifyOptions::Prune | SimplifyOptions::Permissive;
    if border {
        options |= SimplifyOptions::LockBorder;
    }
    let mut before = all.len();
    while shape.levels.len() < MAX_LEVELS && before / 3 > FEW {
        let mut wrong = 0.0;
        let fewer = meshopt::simplify_with_attributes_and_locks(
            &all,
            &places,
            attributes.as_flattened(),
            &weights,
            size_of::<[f32; 5]>(),
            &kept,
            (before / 6) * 3,
            size * WORST / 2.0,
            options,
            Some(&mut wrong),
        );
        // Not worth its memory.
        if fewer.is_empty() || fewer.len() * 5 > before * 4 || !wrong.is_finite() {
            break;
        }
        before = fewer.len();
        let mut level = Faces { error: wrong.max(shape.levels.last().map_or(0.0, |l| l.error)), ..Faces::default() };
        for t in fewer.as_chunks::<3>().0 {
            // The first corner decides, as on the card.
            let slot = usize::from(shape.vertices[t[0] as usize].slot);
            let list = if thin.get(slot).copied().unwrap_or(false) { &mut level.thin } else { &mut level.solid };
            list.extend_from_slice(t);
        }
        shape.levels.push(level);
    }
    Ok(())
}

/// The same triangles, those that are close to each other one after the other.
pub(crate) fn neighbours(vertices: &[Vertex], corners: &[u32]) -> Result<Vec<u32>, Error> {
    if corners.iter().any(|i| *i as usize >= vertices.len()) {
        return error("a mesh uses vertices that it does not have");
    }
    let places: Vec<[f32; 3]> = vertices.iter().map(|v| v.place.to_array()).collect();
    Ok(meshopt::spatial_sort_triangles(corners, &adapter(&places)?))
}

/// Puts triangles into an order that needs few calculated vertices and hides few pixels twice.
pub(crate) fn order(shape: &mut Shape) -> Result<(), Error> {
    let count = shape.vertices.len();
    let places: Vec<[f32; 3]> = shape.vertices.iter().map(|v| v.place.to_array()).collect();
    let places = adapter(&places)?;
    for level in &mut shape.levels {
        for (list, solid) in [(&mut level.solid, true), (&mut level.thin, false)] {
            if list.iter().any(|i| *i as usize >= count) {
                return error("a mesh uses vertices that it does not have");
            }
            meshopt::optimize_vertex_cache_in_place(list, count);
            if solid {
                meshopt::optimize_overdraw_in_place(list, &places, 1.05);
            }
        }
    }
    Ok(())
}
