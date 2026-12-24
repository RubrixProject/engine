//! Who looks at a scene, and what that means for the card.

use glam::{Mat4, Quat, Vec3, Vec4, Vec4Swizzles};

use crate::Position;
use crate::record::{View, array};

/// Somebody who looks at a scene. Without a turn it looks along -z, with y up and x to the right.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    pub position: Position,
    pub rotation: Quat,
    /// Angle between the upper and the lower edge of the picture, in radians.
    pub field_of_view: f32,
    /// Nothing closer than this is seen, in metres. There is no limit in the distance.
    pub near: f32,
}

/// How exact pictures are.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Detail {
    /// So many pixels may the outline of an object be wrong in the middle of the picture. A larger number means fewer
    /// triangles. Towards the edges things look larger, and so do mistakes: only the distance counts, so that nothing
    /// changes its level when the camera turns.
    pub error: f32,
    /// Objects with a smaller radius than this are left out, in pixels.
    pub smallest: f32,
}

impl Default for Detail {
    fn default() -> Detail {
        Detail { error: 1.0, smallest: 0.5 }
    }
}

impl Camera {
    pub fn new(position: Position) -> Camera {
        Camera { position, rotation: Quat::IDENTITY, field_of_view: 1.0, near: 0.1 }
    }

    /// Turns towards a place, with y as up as possible.
    pub fn looking_at(self, target: Position) -> Camera {
        let forward = target.from(self.position).normalize_or(Vec3::NEG_Z);
        let right = forward.cross(Vec3::Y).normalize_or(Vec3::X);
        let up = right.cross(forward);
        let axes = glam::Mat3::from_cols(right, up, -forward);
        Camera { rotation: Quat::from_mat3(&axes).normalize(), ..self }
    }

    /// How many metres of height fit into the picture, for each metre of distance, divided by two.
    fn slope(&self) -> f32 {
        (self.field_of_view.clamp(0.01, 3.1) / 2.0).tan()
    }

    /// A picture one metre in front of the eye: from its middle to the right edge, to the upper edge, and from the eye
    /// to its middle.
    pub(crate) fn frame(&self, aspect: f32) -> [Vec3; 3] {
        let slope = self.slope();
        [Vec3::X * slope * aspect, Vec3::Y * slope, Vec3::NEG_Z].map(|v| self.rotation * v)
    }

    /// From metres around the eye to the picture. Depth is 1 at the near end and 0 infinitely far away.
    fn clip(&self, aspect: f32) -> Mat4 {
        let height = 1.0 / self.slope();
        let near = self.near.max(1e-4);
        let lens = Mat4::from_cols(Vec4::X * (height / aspect), Vec4::Y * height, Vec4::NEG_W, Vec4::Z * near);
        lens * Mat4::from_quat(self.rotation.conjugate())
    }

    pub(crate) fn view(&self, width: u32, height: u32, detail: Detail) -> View {
        let clip = self.clip(width as f32 / height as f32);
        View {
            clip: gpu::Mat4(clip.to_cols_array_2d()),
            planes: planes(clip),
            eye_cell: self.position.cell.map(i32::from),
            pixels: height as f32 / 2.0 / self.slope(),
            eye: array(self.position.offset),
            perspective: 1.0,
            near: self.near.max(1e-4),
            detail: detail.error,
            smallest: detail.smallest,
            pixel: 1.0 / (width as f32 * height as f32),
        }
    }
}

/// The planes around everything that `clip` puts into the picture. What lies behind one of them is not seen.
pub(crate) fn planes(clip: Mat4) -> [[f32; 4]; 6] {
    let row = |n| clip.row(n);
    let all = [row(3) + row(0), row(3) - row(0), row(3) + row(1), row(3) - row(1), row(3) - row(2), row(2)];
    all.map(|plane: Vec4| {
        let length = plane.xyz().length();
        // Infinitely far away there is no plane, only a number. This one lets everything pass.
        if length < 1e-6 { [0.0, 0.0, 0.0, 1.0] } else { (plane / length).to_array() }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn planes_hold_what_the_picture_shows() {
        let turned = Quat::from_euler(glam::EulerRot::YXZ, 0.7, -0.3, 0.1);
        let camera = Camera { rotation: turned, near: 0.5, ..Camera::new(Position::ORIGIN) };
        let clip = camera.clip(1.5);
        let planes = planes(clip);
        let mut inside = 0;
        for n in 0..20_000u32 {
            let part = |k: u32| (n.wrapping_mul(k) % 2001) as f32 / 50.0 - 20.0;
            let place = Vec3::new(part(2_654_435_761), part(1_597_334_677), part(3_812_015_801));
            let at = clip * place.extend(1.0);
            let shown = at.x.abs() <= at.w && at.y.abs() <= at.w && at.z <= at.w && at.w > 0.0;
            let held = planes.iter().all(|p| Vec4::from(*p).dot(place.extend(1.0)) >= 0.0);
            assert_eq!(shown, held, "{place}");
            inside += u32::from(shown);
        }
        assert!(inside > 1000, "{inside}");
        // 1 at the near end, 0 far away, and forward is -z.
        let depth = |distance: f32| {
            let at = clip * (turned * Vec3::NEG_Z * distance).extend(1.0);
            at.z / at.w
        };
        assert!((depth(0.5) - 1.0).abs() < 1e-5 && depth(5.0) < 0.11 && depth(1e9) > 0.0);
    }
}
