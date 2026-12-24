//! Light and air around a scene, and what the sun sees.

use assets::Light;
use glam::{DVec3, Mat3, Mat4, Quat, Vec3, Vec4};

use crate::camera::planes;
use crate::record::{LampRow, Shot, View, array};
use crate::{Camera, Position};

/// Lamps that light one picture at most. If a scene has more, those that matter most for this picture are used.
pub const MAX_LAMPS: usize = 32;
/// Shadow maps for one picture.
pub(crate) const MAX_STEPS: u32 = 4;
/// How much further each shadow map reaches than the one before.
const NEXT_STEP: f32 = 3.2;

/// Light and air around everything. A light of 1 is as bright as white paper in the midday sun.
#[derive(Clone, Debug, PartialEq)]
pub struct Surroundings {
    /// Direction towards the sun, of any length.
    pub sun_direction: Vec3,
    /// Light of the sun on a white surface that faces it. None at night.
    pub sun: Light,
    /// The sky straight above.
    pub zenith: Light,
    /// The sky at the horizon. Also the colour of fog.
    pub horizon: Light,
    /// Light that comes back from the ground.
    pub ground: Light,
    /// Share of the light that a metre of air swallows. 0 is perfectly clear, 0.002 hides everything beyond 2 km.
    pub fog: f32,
    /// How sensitive the camera is.
    pub exposure: f32,
    pub lamps: Vec<Lamp>,
}

/// A small light that shines in all directions. It casts no shadows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lamp {
    pub position: Position,
    /// Light on a white surface at a distance of one metre.
    pub light: Light,
    /// It ends at this distance, in metres.
    pub reach: f32,
}

impl Default for Surroundings {
    /// A clear day in the afternoon.
    fn default() -> Surroundings {
        Surroundings {
            sun_direction: Vec3::new(0.45, 0.75, 0.3),
            sun: Light([0.95, 0.86, 0.72]),
            zenith: Light([0.10, 0.20, 0.42]),
            horizon: Light([0.42, 0.53, 0.66]),
            ground: Light([0.10, 0.09, 0.07]),
            fog: 0.0005,
            exposure: 1.0,
            lamps: Vec::new(),
        }
    }
}

impl Surroundings {
    pub(crate) fn is_possible(&self) -> bool {
        let good = |light: Light| light.0.iter().all(|c| (0.0..=1e5).contains(c));
        self.sun_direction.is_finite()
            && [self.sun, self.zenith, self.horizon, self.ground].into_iter().all(good)
            && (0.0..=10.0).contains(&self.fog)
            && (0.0..=1e5).contains(&self.exposure)
            && self.lamps.iter().all(|l| good(l.light) && (0.0..=1e5).contains(&l.reach))
    }

    pub(crate) fn towards_sun(&self) -> Vec3 {
        self.sun_direction.normalize_or(Vec3::Y)
    }

    /// Writes down everything that is the same for a whole picture. `order` is only there to be used again.
    pub(crate) fn shot(
        &self,
        camera: &Camera,
        (width, height): (f32, f32),
        view: &View,
        order: &mut Vec<(f32, usize)>,
    ) -> Shot {
        // Lamps that can light something in this picture, those first that reach closest to the eye.
        order.clear();
        let from_eye = |lamp: &Lamp| lamp.position.from(camera.position);
        order.extend(self.lamps.iter().enumerate().filter_map(|(n, lamp)| {
            let place = from_eye(lamp);
            let seen = view.planes.iter().all(|p| Vec4::from(*p).dot(place.extend(1.0)) > -lamp.reach);
            (seen && lamp.reach > 0.0).then(|| (place.length() - lamp.reach, n))
        }));
        order.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let mut lights = [LampRow { place: [0.0; 3], reach: 0.0, light: [0.0; 3], unused: 0.0 }; MAX_LAMPS];
        for (row, (_, n)) in lights.iter_mut().zip(order.iter()) {
            let lamp = &self.lamps[*n];
            *row = LampRow { place: array(from_eye(lamp)), reach: lamp.reach, light: lamp.light.0, unused: 0.0 };
        }
        let [right, up, forward] = camera.frame(width / height);
        Shot {
            sun: array(self.towards_sun()),
            exposure: self.exposure,
            sun_light: self.sun.0,
            fog: self.fog,
            zenith: self.zenith.0,
            lamps: order.len().min(MAX_LAMPS) as u32,
            horizon: self.horizon.0,
            steps: 0,
            ground: self.ground.0,
            reach: 0.0,
            right: array(right),
            pixel_width: 2.0 / width,
            up: array(up),
            pixel_height: 2.0 / height,
            forward: array(forward),
            near: view.near,
            shadows: [gpu::Mat4::default(); 4],
            texels: [0.0; 4],
            lights,
        }
    }
}

/// How exact the shadow of the sun is. The sun takes pictures of the surroundings of each camera, to know what lies in
/// shadow: a small one of what is near, and larger ones of what is further away.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shadow {
    /// Pixels on each side of these pictures.
    pub size: u32,
    /// How many there are, up to 4. None means no shadows at all.
    pub steps: u32,
    /// Shadows end at this distance from the camera, in metres.
    pub reach: f32,
}

impl Default for Shadow {
    fn default() -> Shadow {
        Shadow { size: 2048, steps: 3, reach: 200.0 }
    }
}

/// One picture that the sun takes.
pub(crate) struct SunView {
    pub view: View,
    /// From metres around the eye of the camera to this picture.
    pub from_eye: Mat4,
    /// Metres that a pixel covers.
    pub texel: f32,
}

impl Shadow {
    pub(crate) fn is_possible(&self) -> bool {
        self.steps <= MAX_STEPS && (16..=8192).contains(&self.size) && (0.1..=1e5).contains(&self.reach)
    }

    /// The distance from the camera at which a step ends.
    fn end(&self, step: u32) -> f32 {
        self.reach * NEXT_STEP.powi(step as i32 + 1 - self.steps as i32)
    }

    /// What the sun sees of the space in front of the camera, between the end of the step before and the end of this
    /// one. `None` at the edge of the world.
    pub(crate) fn view(&self, step: u32, camera: &Camera, aspect: f32, towards_sun: Vec3) -> Option<SunView> {
        let begin = if step == 0 { 0.0 } else { self.end(step - 1) };
        let [right, up, forward] = camera.frame(aspect);
        let (middle, radius) = sphere(begin, self.end(step), (right.length_squared() + up.length_squared()).sqrt());
        let texel = 2.0 * radius / self.size as f32;

        let across = Vec3::Y.cross(towards_sun).normalize_or(Vec3::X);
        let axes = Mat3::from_cols(across, towards_sun.cross(across), towards_sun);
        let turn = Quat::from_mat3(&axes).normalize();
        // Moves in whole pixels only. Otherwise the edges of all shadows would tremble while the camera moves.
        let centre = camera.position.metres() + (forward * middle).as_dvec3();
        let (turn_64, side) = (turn.as_dquat().normalize(), f64::from(texel));
        let whole = (turn_64.conjugate() * centre / side).round() * side;
        let eye = Position::new(turn_64 * DVec3::new(whole.x, whole.y, whole.z))?;

        // Depth is 1 towards the sun and 0 at the far end. Whatever lies even closer to the sun is pressed onto 1.
        let lens = Mat4::from_cols(
            Vec4::X / radius,
            Vec4::Y / radius,
            Vec4::Z / (2.0 * radius),
            Vec4::new(0.0, 0.0, 0.5, 1.0),
        );
        let clip = lens * Mat4::from_quat(turn.conjugate());
        let mut planes = planes(clip);
        planes[4] = [0.0, 0.0, 0.0, 1.0];
        let view = View {
            clip: gpu::Mat4(clip.to_cols_array_2d()),
            planes,
            eye_cell: eye.cell.map(i32::from),
            pixels: 1.0 / texel,
            eye: array(eye.offset),
            perspective: 0.0,
            near: 0.0,
            detail: 1.0,
            smallest: 0.7,
            pixel: 1.0 / (self.size as f32).powi(2),
        };
        Some(SunView { view, from_eye: clip * Mat4::from_translation(camera.position.from(eye)), texel })
    }
}

/// The smallest sphere around a part of what a camera sees, from one distance to another: how far its middle is from
/// the eye, and its radius. `slope` is the distance of a corner of the picture from its middle, one metre away.
fn sphere(begin: f32, end: f32, slope: f32) -> (f32, f32) {
    let middle = ((begin + end) / 2.0 * (1.0 + slope * slope)).min(end);
    let corner = |distance: f32| ((distance - middle).powi(2) + (distance * slope).powi(2)).sqrt();
    (middle, corner(begin).max(corner(end)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Everything that a camera sees within the reach lies in one of the pictures of the sun.
    #[test]
    fn shadows_cover_what_the_camera_sees() {
        let shadow = Shadow::default();
        for (n, place) in [DVec3::ZERO, DVec3::new(99_999.0, 50.0, -7000.0)].into_iter().enumerate() {
            let turn = Quat::from_euler(glam::EulerRot::YXZ, 0.7 + n as f32, -0.3, 0.1);
            let camera = Camera { rotation: turn, ..Camera::new(Position::new(place).unwrap()) };
            let sun = Vec3::new(0.3, 0.8, -0.4).normalize();
            let [right, up, forward] = camera.frame(1.7);
            for step in 0..shadow.steps {
                let sun_view = shadow.view(step, &camera, 1.7, sun).unwrap();
                let begin = if step == 0 { 0.1 } else { shadow.end(step - 1) };
                for (x, y, share) in
                    [(1.0, 1.0, 0.0), (-1.0, 1.0, 1.0), (0.3, -1.0, 0.5), (1.0, -1.0, 1.0), (0.0, 0.0, 0.7)]
                {
                    let distance = begin + (shadow.end(step) - begin) * share;
                    let point = (forward + right * x + up * y) * distance;
                    let at = sun_view.from_eye.project_point3(point);
                    assert!(
                        at.x.abs() < 1.001 && at.y.abs() < 1.001 && (-0.001..1.001).contains(&at.z),
                        "step {step}: {at}"
                    );
                    // Towards the sun means a greater depth, and nothing else changes.
                    let nearer = sun_view.from_eye.project_point3(point + sun);
                    assert!(nearer.z > at.z && nearer.truncate().distance(at.truncate()) < 1e-3);
                }
            }
            assert_eq!(shadow.end(shadow.steps - 1), shadow.reach);
        }
    }

    #[test]
    fn shadow_maps_move_in_whole_pixels() {
        let shadow = Shadow::default();
        let sun = Vec3::new(0.3, 0.8, -0.4).normalize();
        let at = |x: f64| {
            let camera = Camera::new(Position::new(DVec3::new(x, 2.0, 5.0)).unwrap());
            let sun_view = shadow.view(0, &camera, 1.0, sun).unwrap();
            // Where a fixed point of the world lies in the map, in pixels.
            let point = Position::ORIGIN.from(camera.position);
            (sun_view.from_eye.project_point3(point).truncate() + 1.0) / 2.0 * shadow.size as f32
        };
        for n in 0..50 {
            let moved = at(f64::from(n) * 0.0137) - at(0.0);
            assert!((moved - moved.round()).abs().max_element() < 0.01, "moved by {moved} pixels");
        }
    }

    #[test]
    fn the_nearest_lamps_are_used() {
        let mut around = Surroundings::default();
        for n in 0..100 {
            let position = Position::new(DVec3::new(0.0, 0.0, -f64::from((n * 37) % 100) - 1.0)).unwrap();
            around.lamps.push(Lamp { position, light: Light::WHITE.times(n as f32), reach: 2.0 });
        }
        // Behind the camera.
        around.lamps.push(Lamp { position: Position::new(DVec3::Z * 5.0).unwrap(), light: Light::WHITE, reach: 2.0 });
        let camera = Camera::new(Position::ORIGIN);
        let view = camera.view(100, 100, crate::Detail::default());
        let shot = around.shot(&camera, (100.0, 100.0), &view, &mut Vec::new());
        assert_eq!(shot.lamps, 32);
        for (n, lamp) in shot.lights.iter().enumerate() {
            assert!((lamp.place[2] + n as f32 + 1.0).abs() < 1e-4, "{n}: {lamp:?}");
        }
        assert!(around.is_possible());
        around.lamps[3].reach = f32::NAN;
        assert!(!around.is_possible());
    }
}
