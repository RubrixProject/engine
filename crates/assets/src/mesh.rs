//! Meshes as they lie on the card: 16 bytes for each vertex, 2 for each index, up to seven levels of detail.

use std::ops::Range;

use glam::Vec3;

use crate::{Error, error};

/// Levels of detail of one mesh, the finest first.
pub const MAX_LEVELS: usize = 7;
/// Different materials on one mesh.
pub const MAX_SLOTS: usize = 16;
/// Indices have 16 bits. Larger models are split by whoever imports them.
pub const MAX_VERTICES: usize = 65_535;
/// Larger meshes than this, in metres, are a mistake.
pub const MAX_SIZE: f32 = 100_000.0;

/// Where a vertex is, in steps of the [`Grid`]. Shadows need nothing else.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Place {
    pub at: [u16; 3],
    /// Bits 0 to 3: which of the mesh's materials. Bit 4: the texture is mirrored here. Bits 5 to 15: direction of the
    /// texture's u axis, as an angle around the normal.
    pub more: u16,
}

/// What light needs to know about a vertex.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Surface {
    /// The normal, folded into a square (octahedron), -1 to 1.
    pub normal: [i16; 2],
    /// Place in the texture, in steps of the [`UvGrid`].
    pub uv: [u16; 2],
}

/// Vertices lie on a grid whose step is a power of two. So parts that touch each other keep touching, as long as they
/// are of similar size: both round to the same places.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grid {
    pub origin: Vec3,
    pub step: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UvGrid {
    pub origin: [f32; 2],
    pub step: f32,
}

/// Indices of one level of detail.
#[derive(Clone, Debug, PartialEq)]
pub struct Level {
    /// Triangles that are seen from one side and have no holes.
    pub solid: Range<u32>,
    /// Triangles that are seen from both sides and may have holes: leaves, fences.
    pub thin: Range<u32>,
    /// How far this level is from the real shape at most, in metres. Decides when it may be used.
    pub error: f32,
}

/// Box and sphere around a mesh, both with the same centre.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bounds {
    pub centre: Vec3,
    pub half: Vec3,
    pub radius: f32,
}

/// Everything about a mesh, before anybody has looked at it.
#[derive(Clone, Debug, PartialEq)]
pub struct MeshParts {
    pub grid: Grid,
    pub uv_grid: UvGrid,
    pub places: Vec<Place>,
    pub surfaces: Vec<Surface>,
    pub indices: Vec<u16>,
    pub levels: Vec<Level>,
}

/// A checked mesh: every index and every level points to something that exists.
#[derive(Clone, Debug, PartialEq)]
pub struct Mesh {
    parts: MeshParts,
    bounds: Bounds,
    slots: u32,
}

impl Mesh {
    pub fn new(mut parts: MeshParts) -> Result<Mesh, Error> {
        if !parts.indices.len().is_multiple_of(2) {
            // The card copies in steps of four bytes. No level uses this one.
            parts.indices.push(0);
        }
        let MeshParts { grid, uv_grid, places, surfaces, indices, levels } = &parts;
        if places.is_empty() || places.len() > MAX_VERTICES || places.len() != surfaces.len() {
            return error(format!(
                "a mesh has {} places and {} surfaces, allowed is 1 to {MAX_VERTICES} of both",
                places.len(),
                surfaces.len()
            ));
        }
        let good_step = |step: f32| step.is_finite() && step > 0.0;
        if !grid.origin.is_finite()
            || !good_step(grid.step)
            || !uv_grid.origin.iter().all(|v| v.is_finite())
            || !good_step(uv_grid.step)
        {
            return error("a mesh has a grid with impossible numbers");
        }
        if let Some(wrong) = indices.iter().find(|i| usize::from(**i) >= places.len()) {
            return error(format!("a mesh uses vertex {wrong} and has only {}", places.len()));
        }
        if levels.is_empty() || levels.len() > MAX_LEVELS {
            return error(format!("a mesh has {} levels of detail, allowed is 1 to {MAX_LEVELS}", levels.len()));
        }
        let mut before = 0.0;
        for level in levels {
            for range in [&level.solid, &level.thin] {
                let good = range.start <= range.end
                    && range.end as usize <= indices.len()
                    && (range.end - range.start).is_multiple_of(3);
                if !good {
                    return error(format!("a level of detail uses the indices {range:?} of {}", indices.len()));
                }
            }
            if !level.error.is_finite() || level.error < before {
                return error("levels of detail must become coarser one after the other");
            }
            before = level.error;
        }

        let place = |p: &Place| grid.origin + Vec3::from(p.at.map(f32::from)) * grid.step;
        let (mut low, mut high) = (Vec3::INFINITY, Vec3::NEG_INFINITY);
        for p in places {
            low = low.min(place(p));
            high = high.max(place(p));
        }
        let (centre, half) = ((low + high) / 2.0, (high - low) / 2.0);
        if centre.abs().max_element() + half.max_element() > MAX_SIZE {
            return error(format!("a mesh reaches further than {MAX_SIZE} m"));
        }
        let radius = places.iter().map(|p| place(p).distance_squared(centre)).fold(0.0, f32::max).sqrt();
        let slots = 1 + places.iter().map(|p| u32::from(p.more & 15)).max().unwrap_or(0);
        Ok(Mesh { bounds: Bounds { centre, half, radius }, slots, parts })
    }

    pub fn grid(&self) -> Grid {
        self.parts.grid
    }
    pub fn uv_grid(&self) -> UvGrid {
        self.parts.uv_grid
    }
    pub fn places(&self) -> &[Place] {
        &self.parts.places
    }
    pub fn surfaces(&self) -> &[Surface] {
        &self.parts.surfaces
    }
    /// Always an even number.
    pub fn indices(&self) -> &[u16] {
        &self.parts.indices
    }
    pub fn levels(&self) -> &[Level] {
        &self.parts.levels
    }
    pub fn bounds(&self) -> Bounds {
        self.bounds
    }
    /// How many materials it expects behind each other.
    pub fn slots(&self) -> u32 {
        self.slots
    }

    /// Triangles of one level.
    pub fn triangles(&self, level: usize) -> u32 {
        self.parts.levels.get(level).map_or(0, |l| (l.solid.end - l.solid.start + l.thin.end - l.thin.start) / 3)
    }

    /// Bytes on the card.
    pub fn size(&self) -> usize {
        self.parts.places.len() * 16 + self.parts.indices.len() * 2
    }
}

/// Folds a direction into a square.
pub(crate) fn fold(normal: Vec3) -> [i16; 2] {
    let n = normal / normal.abs().element_sum();
    let away = |v: f32| if v >= 0.0 { 1.0 } else { -1.0 };
    let (x, y) = if n.z >= 0.0 { (n.x, n.y) } else { ((1.0 - n.y.abs()) * away(n.x), (1.0 - n.x.abs()) * away(n.y)) };
    [x, y].map(|v| (v * 32767.0).round() as i16)
}

/// The way back. Shaders do the same.
pub(crate) fn unfold(folded: [i16; 2]) -> Vec3 {
    let [x, y] = folded.map(|v| (f32::from(v) / 32767.0).max(-1.0));
    let mut n = Vec3::new(x, y, 1.0 - x.abs() - y.abs());
    let below = (-n.z).max(0.0);
    n.x += if n.x >= 0.0 { -below } else { below };
    n.y += if n.y >= 0.0 { -below } else { below };
    n.normalize()
}

/// Two directions at right angles to a normal, chosen the same way here and in shaders (Duff and others, 2017).
pub(crate) fn around(n: Vec3) -> (Vec3, Vec3) {
    let sign = if n.z >= 0.0 { 1.0 } else { -1.0 };
    let a = -1.0 / (sign + n.z);
    let b = n.x * n.y * a;
    (Vec3::new(1.0 + sign * n.x * n.x * a, sign * b, -sign * n.x), Vec3::new(b, sign + n.y * n.y * a, -n.y))
}

/// The number behind [`Place::more`].
pub(crate) fn more(slot: u8, normal: Vec3, tangent: Vec3, mirrored: bool) -> u16 {
    let (one, two) = around(normal);
    let turn = tangent.dot(two).atan2(tangent.dot(one)) / std::f32::consts::TAU;
    let angle = (turn * 2048.0).round().rem_euclid(2048.0) as u16;
    u16::from(slot & 15) | (u16::from(mirrored) << 4) | (angle << 5)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shapes;

    #[test]
    fn directions_survive_folding() {
        for n in 0..5000 {
            let (a, b) = (n as f32 * 0.7297, n as f32 / 2500.0 - 1.0);
            let flat = (1.0 - b * b).max(0.0).sqrt();
            let normal = Vec3::new(a.cos() * flat, a.sin() * flat, b);
            let back = unfold(fold(normal));
            assert!(normal.distance(back) < 1e-4, "{normal} became {back}");
            let (one, two) = around(back);
            assert!(one.dot(back).abs() < 1e-5 && two.dot(back).abs() < 1e-5 && one.dot(two).abs() < 1e-5);
            assert!((one.cross(two) - back).length() < 1e-5);
        }
    }

    #[test]
    fn wrong_meshes_are_refused() {
        let good = shapes::block().pack().unwrap();
        let broken = |change: &dyn Fn(&mut MeshParts)| {
            let mut parts = good.parts.clone();
            change(&mut parts);
            Mesh::new(parts).unwrap_err().0
        };
        assert!(Mesh::new(good.parts.clone()).is_ok());
        assert!(broken(&|p| p.indices[7] = 24).contains("vertex 24"));
        assert!(broken(&|p| p.levels[0].solid.end += 3).contains("indices"));
        assert!(broken(&|p| p.levels[0].solid.end -= 1).contains("indices"));
        assert!(broken(&|p| p.levels[0].thin = Range { start: 6, end: 3 }).contains("indices"));
        assert!(broken(&|p| p.levels[0].error = f32::NAN).contains("coarser"));
        assert!(broken(&|p| p.levels.clear()).contains("0 levels"));
        assert!(broken(&|p| p.surfaces.truncate(5)).contains("5 surfaces"));
        assert!(broken(&|p| p.grid.step = 0.0).contains("impossible"));
        assert!(broken(&|p| p.grid.origin.x = f32::INFINITY).contains("impossible"));
        assert!(broken(&|p| p.grid.origin.x = 2e5).contains("further"));
        assert!(broken(&|p| (p.places, p.surfaces) = (Vec::new(), Vec::new())).contains("0 places"));
    }
}
