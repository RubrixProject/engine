//! What a tool shows while somebody builds a scene: outlines around things, and a grid on the ground.

use std::ops::Range;

use assets::Srgb;
use gpu::{Buffer, Frame, Gpu, Uses};

use crate::camera::Camera;
use crate::record::View;
use crate::scene::Scene;
use crate::{Error, ObjectId, Placement};

/// Guides of a scene. They only appear in pictures that want [`Shot::overlay`](crate::Shot::overlay), and only if
/// [`Settings::guides`](crate::Settings::guides) prepared for them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Guides {
    /// Things with an outline around them. Those that touch each other get one together.
    pub marked: Vec<Marked>,
    /// Around things that somebody has chosen, and around the one that is only pointed at.
    pub chosen: Outline,
    pub pointed: Outline,
    pub grid: Option<Grid>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Marked {
    pub object: ObjectId,
    /// Where the object is. Only says in which detail it is drawn.
    pub placement: Placement,
    /// Chosen, or only pointed at?
    pub chosen: bool,
}

/// A line around a thing, and a rim around the line, so that it can be seen in front of everything.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Outline {
    pub line: Srgb,
    pub rim: Srgb,
    /// Of the line, in pixels, at most [`Outline::WIDEST`].
    pub width: f32,
    /// How strong it is where something hides the thing, from 0 to 1. What is only pointed at is this strong everywhere.
    pub behind: f32,
}

impl Outline {
    pub const WIDEST: f32 = 6.0;
}

impl Default for Outline {
    fn default() -> Outline {
        Outline { line: Srgb::WHITE, rim: Srgb([0; 3]), width: 2.0, behind: 0.4 }
    }
}

/// Squares on a level plane, each ten of them with a stronger line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grid {
    /// In metres above the middle of the world.
    pub height: f64,
    /// Side of the smallest squares, in metres.
    pub side: f32,
    /// How far from the eye it reaches, in metres.
    pub reach: f32,
    pub colour: Srgb,
    /// From 0 to 1.
    pub strength: f32,
    /// The lines through the middle of the world, along x and along z.
    pub axes: [Srgb; 2],
}

/// So many outlines are drawn at most. The others are left out.
const MOST: usize = 1 << 13;

/// The numbers of the mask: chosen, seen, pointed at.
const CHOSEN: u32 = 0xFF;
const SEEN: u32 = 0xFF00;
const POINTED: u32 = 0xFF_0000;

/// Things that are drawn into the mask together.
pub(crate) struct Draw {
    /// With holes?
    pub thin: bool,
    pub chosen: bool,
    pub indices: Range<u32>,
    pub base: i32,
    /// Where their numbers are in the buffer.
    pub objects: Range<u32>,
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct Marking {
    view: u32,
    channels: u32,
}

impl Draw {
    /// What the pass has to fill in: everything at first, then again what nothing hides.
    pub fn marking(&self, view: u32, all: bool) -> Option<Marking> {
        let channels = match (self.chosen, all) {
            (true, true) => CHOSEN,
            (true, false) => SEEN,
            (false, true) => POINTED,
            (false, false) => return None,
        };
        Some(Marking { view, channels })
    }
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct Lines([[f32; 4]; 4]);

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct GridNow {
    eye: [f32; 2],
    above: f32,
    side: f32,
    middle: [f32; 2],
    reach: f32,
    strength: f32,
    colour: u32,
    along_x: u32,
    along_z: u32,
    exposure: f32,
}

fn code(Srgb([r, g, b]): Srgb) -> u32 {
    u32::from_le_bytes([r, g, b, 255])
}

impl Guides {
    pub(crate) fn lines(&self) -> Lines {
        let one = |outline: &Outline| {
            let (assets::Light([r, g, b]), assets::Light([x, y, z])) = (outline.line.light(), outline.rim.light());
            let width = outline.width.clamp(0.0, Outline::WIDEST);
            [[r, g, b, width], [x, y, z, outline.behind.clamp(0.0, 1.0)]]
        };
        let ([a, b], [c, d]) = (one(&self.chosen), one(&self.pointed));
        Lines([a, b, c, d])
    }

    /// The grid as this camera sees it, if there is one.
    pub(crate) fn grid(&self, camera: &Camera, exposure: f32) -> Option<GridNow> {
        let Grid { height, side, reach, colour, strength, axes: [along_x, along_z] } = self.grid?;
        let eye = camera.position.metres();
        let possible = side.is_finite() && side > 1e-4 && reach.is_finite() && height.is_finite() && exposure > 0.0;
        let coarse = f64::from(side) * 10.0;
        possible.then(|| GridNow {
            eye: [eye.x.rem_euclid(coarse) as f32, eye.z.rem_euclid(coarse) as f32],
            above: (eye.y - height) as f32,
            side,
            middle: [-eye.x as f32, -eye.z as f32],
            reach,
            strength: strength.clamp(0.0, 1.0),
            colour: code(colour),
            along_x: code(along_x),
            along_z: code(along_z),
            exposure,
        })
    }
}

/// What one picture shows of all marked things.
#[derive(Default)]
pub(crate) struct Shown {
    pub draws: Range<usize>,
    /// The part of the picture around them: x, y, width, height.
    pub area: [u32; 4],
}

/// The outlines of all pictures of a frame.
pub(crate) struct Marks {
    pub objects: Buffer,
    pub draws: Vec<Draw>,
    pub shown: Vec<Shown>,
    // Used again in every frame, so that nothing is allocated.
    numbers: Vec<u32>,
    /// Chosen, number of the mesh, level, place on the card.
    list: Vec<(bool, u32, u32, u32)>,
}

impl Marks {
    pub fn new(gpu: &Gpu) -> Result<Marks, Error> {
        let objects = gpu.buffer("marked", (MOST * size_of::<u32>()) as u64, Uses::VERTEX)?;
        Ok(Marks { objects, draws: Vec::new(), shown: Vec::new(), numbers: Vec::new(), list: Vec::new() })
    }

    pub fn begin_frame(&mut self) {
        self.draws.clear();
        self.shown.clear();
        self.numbers.clear();
    }

    /// Finds out what the next picture shows of them. In the same detail as the card does, so that lines lie exactly
    /// around what is there.
    pub fn collect(&mut self, scene: &Scene, camera: &Camera, view: &View, size: (u32, u32)) {
        self.list.clear();
        let mut area = Area::new(camera, view, size);
        let room = MOST - self.numbers.len();
        for marked in scene.guides.marked.iter().take(room) {
            let Some((slot, mesh)) = scene.on_card(marked.object) else { continue };
            let info = scene.mesh(mesh);
            let Placement { position, rotation, scale } = marked.placement;
            let larger = scale.max_element();
            let centre = position.from(camera.position) + rotation * (info.bounds.centre * scale);
            let radius = info.bounds.radius * larger;
            let behind = |p: &[f32; 4]| glam::Vec3::new(p[0], p[1], p[2]).dot(centre) + p[3] < -radius;
            if view.planes.iter().any(behind) {
                continue;
            }
            let metre = view.pixels / (centre.length() - radius).max(view.near);
            let mut level = info.levels.len() - 1;
            while level > 0 && info.levels[level].error * larger * metre > view.detail {
                level -= 1;
            }
            self.list.push((marked.chosen, mesh, level as u32, slot));
            area.add(centre, radius);
        }
        self.list.sort_unstable();
        let first = self.draws.len();
        let mut rest = self.list.as_slice();
        while let Some(&(chosen, mesh, level, _)) = rest.first() {
            let same = rest.partition_point(|(c, m, l, _)| (*c, *m, *l) == (chosen, mesh, level));
            let begin = self.numbers.len() as u32;
            self.numbers.extend(rest[..same].iter().map(|(.., slot)| *slot));
            let info = scene.mesh(mesh);
            let ranges = &info.levels[level as usize];
            for (thin, range) in [(false, &ranges.solid), (true, &ranges.thin)] {
                if !range.is_empty() {
                    self.draws.push(Draw {
                        thin,
                        chosen,
                        indices: info.first_index + range.start..info.first_index + range.end,
                        base: info.first_vertex as i32,
                        objects: begin..begin + same as u32,
                    });
                }
            }
            rest = &rest[same..];
        }
        let margin = scene.guides.chosen.width.max(scene.guides.pointed.width).clamp(0.0, Outline::WIDEST) + 3.0;
        self.shown.push(Shown { draws: first..self.draws.len(), area: area.pixels(margin) });
    }

    pub fn upload(&self, frame: &mut Frame<'_>) -> Result<(), Error> {
        if !self.numbers.is_empty() {
            frame.upload(&self.objects, 0, bytemuck::cast_slice(&self.numbers))?;
        }
        Ok(())
    }
}

/// The part of a picture that holds some spheres.
struct Area {
    /// Right, up and forward, each divided so that the edge of the picture is at 1.
    axes: [glam::Vec3; 3],
    near: f32,
    size: glam::Vec2,
    low: glam::Vec2,
    high: glam::Vec2,
}

impl Area {
    fn new(camera: &Camera, view: &View, (width, height): (u32, u32)) -> Area {
        let [right, up, forward] = camera.frame(width as f32 / height as f32);
        let axes = [right / right.length_squared(), up / up.length_squared(), forward];
        let far = glam::Vec2::splat(f32::INFINITY);
        Area { axes, near: view.near, size: glam::Vec2::new(width as f32, height as f32), low: far, high: -far }
    }

    fn add(&mut self, centre: glam::Vec3, radius: f32) {
        let [x, y, z] = self.axes.map(|axis| (axis.dot(centre), axis.length() * radius));
        let (near, far) = (z.0 - z.1, z.0 + z.1);
        if near <= self.near {
            // It reaches behind the eye, so it may be anywhere.
            (self.low, self.high) = (glam::Vec2::NEG_ONE, glam::Vec2::ONE);
            return;
        }
        let least = |(middle, half): (f32, f32)| ((middle - half) / near).min((middle - half) / far);
        let most = |(middle, half): (f32, f32)| ((middle + half) / near).max((middle + half) / far);
        self.low = self.low.min(glam::Vec2::new(least(x), least(y)));
        self.high = self.high.max(glam::Vec2::new(most(x), most(y)));
    }

    /// With y down, and never outside of the picture.
    fn pixels(&self, margin: f32) -> [u32; 4] {
        if self.low.x >= self.high.x {
            return [0; 4];
        }
        let place = |x: f32, y: f32| (glam::Vec2::new(x, y) * 0.5 + 0.5) * self.size;
        let low = (place(self.low.x, -self.high.y) - margin).floor().clamp(glam::Vec2::ZERO, self.size);
        let high = (place(self.high.x, -self.low.y) + margin).ceil().clamp(low, self.size);
        let [x, y] = [low.x as u32, low.y as u32];
        [x, y, high.x as u32 - x, high.y as u32 - y]
    }
}

#[cfg(test)]
mod tests {
    use glam::Vec3;

    use super::*;
    use crate::{Detail, Position};

    #[test]
    fn an_area_holds_every_point_of_its_spheres() {
        let eye = Position::near(Vec3::new(3.0, 2.0, 8.0)).unwrap();
        let camera = Camera::new(eye).looking_at(Position::ORIGIN);
        let size = (320, 200);
        let view = camera.view(size.0, size.1, Detail::default());
        let clip = glam::Mat4::from_cols_array_2d(&view.clip.0);
        for n in 0..400u32 {
            let part = |k: u32| (n.wrapping_mul(k) % 1001) as f32 / 100.0 - 5.0;
            let centre = Vec3::new(part(2_654_435_761), part(1_597_334_677) * 0.4, part(3_812_015_801)) - Vec3::Z * 6.0;
            let centre = camera.rotation * centre;
            let radius = 0.2 + (n % 7) as f32 * 0.15;
            let mut area = Area::new(&camera, &view, size);
            area.add(centre, radius);
            let [x, y, width, height] = area.pixels(0.0).map(|v| v as f32);
            for m in 0..60 {
                let (up, turn) = (m as f32 / 30.0 - 1.0, m as f32 * 2.4);
                let flat = (1.0 - up * up).max(0.0).sqrt();
                let point = centre + Vec3::new(flat * turn.cos(), up, flat * turn.sin()) * radius;
                let at = clip * point.extend(1.0);
                if at.w <= view.near || (at.x / at.w).abs() > 1.0 || (at.y / at.w).abs() > 1.0 {
                    continue;
                }
                let pixel = [(at.x / at.w * 0.5 + 0.5) * 320.0, (0.5 - at.y / at.w * 0.5) * 200.0];
                let inside = pixel[0] >= x && pixel[0] <= x + width && pixel[1] >= y && pixel[1] <= y + height;
                assert!(inside, "{pixel:?} is outside of {:?}", (x, y, width, height));
            }
        }
        let nothing = Area::new(&camera, &view, size);
        assert_eq!(nothing.pixels(4.0), [0; 4]);
    }
}
