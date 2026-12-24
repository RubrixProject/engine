//! What lies on the card, and how it is packed.

use assets::{Material, Srgb};
use glam::{Quat, Vec3};

use crate::scene::TextureId;
use crate::{Placement, Position};

/// One object: 48 bytes. The layout is described in `shaders/common.wgsl`, which unpacks it.
pub(crate) type Packed = [u32; 12];

/// The first numbers of an object say where it is.
pub(crate) const PLACEMENT: usize = 10;

pub(crate) fn pack_placement(placement: &Placement) -> [u32; PLACEMENT] {
    let Placement { position: Position { cell, offset }, rotation, scale } = placement;
    let [x, y, z] = cell.map(|c| u32::from(c as u16));
    let [low, high] = pack_rotation(*rotation);
    let [ox, oy, oz] = offset.to_array().map(f32::to_bits);
    let [sx, sy, sz] = scale.to_array().map(f32::to_bits);
    [x | y << 16, z, ox, oy, oz, low, high, sx, sy, sz]
}

pub(crate) fn pack(placement: &Placement, mesh: u16, material: u16, colour: Srgb) -> Packed {
    let mut all = [0; 12];
    all[..PLACEMENT].copy_from_slice(&pack_placement(placement));
    all[1] |= u32::from(mesh) << 16;
    let [r, g, b] = colour.0;
    all[10] = u32::from(material);
    all[11] = u32::from_le_bytes([r, g, b, 255]);
    all
}

/// Three of the four numbers with 20 bits each. The largest one is left out, because it follows from the others: its
/// number is in the two bits above them.
pub(crate) fn pack_rotation(rotation: Quat) -> [u32; 2] {
    let all = rotation.normalize().to_array();
    let largest = (1..4).fold(0, |best, n| if all[n].abs() > all[best].abs() { n } else { best });
    let sign = if all[largest] < 0.0 { -1.0 } else { 1.0 };
    let mut rest = (0..4).filter(|n| *n != largest).map(|n| {
        let whole = (all[n] * sign * std::f32::consts::SQRT_2 * 524_287.0).round().clamp(-524_287.0, 524_287.0);
        (whole as i32 as u32) & 0xF_FFFF
    });
    let mut next = || rest.next().unwrap_or(0);
    let (a, b, c) = (next(), next(), next());
    [a | (b << 20), (b >> 12) | (c << 8) | ((largest as u32) << 28)]
}

/// The way back, as shaders do it.
#[cfg(test)]
pub(crate) fn unpack_rotation([low, high]: [u32; 2]) -> Quat {
    let part = |bits: u32| ((bits << 12) as i32 >> 12) as f32 / 524_287.0 * std::f32::consts::FRAC_1_SQRT_2;
    let (a, b, c) = (part(low), part((low >> 20) | (high << 12)), part(high >> 8));
    let last = (1.0 - a * a - b * b - c * c).max(0.0).sqrt();
    match (high >> 28) & 3 {
        0 => Quat::from_xyzw(last, a, b, c),
        1 => Quat::from_xyzw(a, last, b, c),
        2 => Quat::from_xyzw(a, b, last, c),
        _ => Quat::from_xyzw(a, b, c, last),
    }
}

gpu::record! {
    /// Somebody who looks at the scene: a camera, or the sun with its shadows.
    pub struct View {
        /// From metres around the eye to the picture.
        pub clip: gpu::Mat4,
        /// Whatever lies behind one of these is not seen. Normal and distance, in metres around the eye.
        pub planes: [[f32; 4]; 6],
        pub eye_cell: [i32; 3],
        /// Pixels that one metre covers, at a distance of one metre.
        pub pixels: f32,
        /// Metres in the cell of the eye.
        pub eye: [f32; 3],
        /// 1 if things look smaller when they are further away, 0 for light that comes from very far.
        pub perspective: f32,
        /// Nothing counts as closer than this.
        pub near: f32,
        /// So many pixels may a coarser level of detail be wrong.
        pub detail: f32,
        /// Objects with a smaller radius are left out, in pixels.
        pub smallest: f32,
        /// Share of the picture that one pixel covers.
        pub pixel: f32,
    }

    /// Indices that are drawn together: one level of one mesh.
    pub struct DrawRow {
        pub count: u32,
        pub first: u32,
        pub base: i32,
        pub level: u32,
        /// First and last rank of the chunks with this mesh. The last one does not belong to it.
        pub ranks: [u32; 2],
        pub unused: [u32; 2],
    }

    /// A lamp, as seen from the eye.
    pub struct LampRow {
        /// Metres around the eye.
        pub place: [f32; 3],
        pub reach: f32,
        pub light: [f32; 3],
        pub unused: f32,
    }

    /// One picture: light, air and shadows around the eye.
    pub struct Shot {
        /// Direction towards the sun.
        pub sun: [f32; 3],
        pub exposure: f32,
        /// On a white surface that faces the sun.
        pub sun_light: [f32; 3],
        /// Share of the light that a metre of air swallows.
        pub fog: f32,
        pub zenith: [f32; 3],
        pub lamps: u32,
        pub horizon: [f32; 3],
        /// How many shadow maps there are.
        pub steps: u32,
        pub ground: [f32; 3],
        /// No shadows beyond this distance, in metres.
        pub reach: f32,
        /// From the middle of the picture to its right edge, to its upper edge, and from the eye to its middle. For a
        /// picture that hangs one metre in front of the eye.
        pub right: [f32; 3],
        /// How much of the way from the left edge (-1) to the right edge (1) a pixel is wide.
        pub pixel_width: f32,
        pub up: [f32; 3],
        /// And how high.
        pub pixel_height: f32,
        pub forward: [f32; 3],
        /// Distance in metres where depth is 1.
        pub near: f32,
        /// From metres around the eye to each shadow map.
        pub shadows: [gpu::Mat4; 4],
        /// Metres that a pixel of each shadow map covers.
        pub texels: [f32; 4],
        pub lights: [LampRow; 32],
    }

    /// How the particles of one kind of effect fly and look. Of two numbers, the first is the smallest one or the one at
    /// the beginning.
    pub struct Kind {
        /// Seconds.
        pub life: [f32; 2],
        /// Metres per second at the beginning.
        pub speed: [f32; 2],
        /// How much of their flight goes up and down, and how much more goes up.
        pub rise: [f32; 2],
        pub gravity: f32,
        /// Share of the speed that the air takes away in a second, for short times.
        pub drag: f32,
        /// Radius in metres.
        pub size: [f32; 2],
        /// So far from the middle they begin.
        pub start: f32,
        /// They are as long as their flight in so many seconds.
        pub streak: f32,
        /// Without opacity this is light that they send out, otherwise the colour of a surface.
        pub colour: [f32; 3],
        pub opacity: f32,
        pub late_colour: [f32; 3],
        /// 1 if their light comes and goes.
        pub twinkle: f32,
    }

    /// An effect that a camera sees.
    pub struct Burst {
        /// Metres around the eye.
        pub place: [f32; 3],
        /// In seconds.
        pub age: f32,
        pub scale: f32,
        pub kind: u32,
        pub seed: u32,
        pub unused: u32,
    }

    /// A rectangle on top of a finished picture. All lengths are parts of the height of the picture, with y down.
    pub struct Mark {
        /// It hangs on this place: 0, 0 is the upper left corner of the picture and 1, 1 the lower right one.
        pub anchor: [f32; 2],
        /// Its corners, seen from there.
        pub low: [f32; 2],
        pub high: [f32; 2],
        /// The same corners in the shared texture, from 0 to 1.
        pub ink_low: [f32; 2],
        pub ink_high: [f32; 2],
        /// sRGB codes: red in the lowest byte, then green and blue.
        pub colour: u32,
        /// So long is the way from 0 to 1 in the texture, straight through an edge.
        pub soft: f32,
    }

    /// How a surface looks. Assets depend on this layout: engine/docs/renderer.md.
    pub struct MaterialRow {
        /// Colour, as light.
        pub base: [f32; 3],
        pub roughness: f32,
        /// Light that the surface sends out.
        pub glow: [f32; 3],
        pub metal: f32,
        /// Depth of the normal map. 0 if there is none.
        pub normal_strength: f32,
        pub occlusion_strength: f32,
        /// Less opaque than this means a hole. 0 for no holes.
        pub cut_off: f32,
        pub unused: f32,
        /// Numbers of textures: colour, normals, surface (occlusion, roughness, metal), glow. 0 is plain white.
        pub textures: [u32; 4],
    }

    /// One mesh.
    pub struct MeshRow {
        /// The grid that vertices lie on.
        pub origin: [f32; 3],
        pub step: f32,
        /// Sphere and box around it.
        pub centre: [f32; 3],
        pub radius: f32,
        pub half: [f32; 3],
        pub levels: u32,
        pub uv_origin: [f32; 2],
        pub uv_step: f32,
        pub unused: f32,
        /// How wrong each level is, in metres.
        pub errors: [[f32; 4]; 2],
    }
}

impl MaterialRow {
    pub fn new(material: &Material<TextureId>) -> MaterialRow {
        let textures = &material.textures;
        let number = |t: Option<TextureId>| t.map_or(0, |t| u32::from(t.0));
        MaterialRow {
            base: material.base.0,
            roughness: material.roughness,
            glow: material.glow.0,
            metal: material.metal,
            normal_strength: if textures.normal.is_some() { material.normal_strength } else { 0.0 },
            occlusion_strength: material.occlusion_strength,
            cut_off: material.cut_off,
            unused: 0.0,
            textures: [textures.base, textures.normal, textures.surface, textures.glow].map(number),
        }
    }
}

impl MeshRow {
    pub fn new(mesh: &assets::Mesh) -> MeshRow {
        let (grid, uv, bounds) = (mesh.grid(), mesh.uv_grid(), mesh.bounds());
        let mut errors = [[0.0; 4]; 2];
        for (error, level) in errors.as_flattened_mut().iter_mut().zip(mesh.levels()) {
            *error = level.error;
        }
        MeshRow {
            origin: array(grid.origin),
            step: grid.step,
            centre: array(bounds.centre),
            radius: bounds.radius,
            half: array(bounds.half),
            levels: mesh.levels().len() as u32,
            uv_origin: uv.origin,
            uv_step: uv.step,
            unused: 0.0,
            errors,
        }
    }
}

pub(crate) fn array(v: Vec3) -> [f32; 3] {
    v.to_array()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotations_survive_packing() {
        let mut worst = 0.0f32;
        for n in 0..20_000 {
            let t = n as f32;
            let axis = Vec3::new((t * 0.37).sin(), (t * 0.71).cos(), (t * 1.13).sin()).normalize_or(Vec3::Y);
            let q = Quat::from_axis_angle(axis, t * 0.0123);
            let back = unpack_rotation(pack_rotation(q));
            // Compared by where a point one kilometre away ends up.
            for far in [Vec3::X, Vec3::Y, Vec3::Z] {
                worst = worst.max((q * far * 1000.0).distance(back * far * 1000.0));
            }
        }
        assert!(worst < 0.004, "{worst} m at a distance of a kilometre");
        assert_eq!(unpack_rotation(pack_rotation(Quat::IDENTITY)), Quat::IDENTITY);
        assert_eq!(unpack_rotation(pack_rotation(-Quat::IDENTITY)), Quat::IDENTITY);
    }
}
