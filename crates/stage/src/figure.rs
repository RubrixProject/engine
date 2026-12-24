//! A rigid-piece character. Joint positions are in metres relative to the
//! hips, shoulders and knees. Nothing here participates in collisions.
use assets::{Faces, Material, Shape, Srgb, Vertex, shapes};
use glam::{Quat, Vec2, Vec3, vec3};
use renderer::{Error, MaterialId, MeshId, Move, Object, ObjectId, Placement, Scene};

const INK: u8 = 0;
const SHELL: u8 = 1;
const SOLE: u8 = 2;
const MINT: u8 = 3;
const CITRUS: u8 = 4;
const LINING: u8 = 5;
const GLASS: u8 = 6;
const GOLD: u8 = 7;
const COUNT: usize = 11;
pub(super) struct Model {
    meshes: [MeshId; COUNT],
    paint: MaterialId,
}

// Six flat faces, twelve narrow edge faces and eight triangular corners.
// A real bevel catches the sun at game-camera distance.
fn cut(size: Vec3, r: f32) -> Shape {
    if r == 0. {
        return shapes::block().scaled(size);
    }
    let mut shape = Shape { vertices: vec![], levels: vec![Faces::default()] };
    let mut face = |points: &[Vec3], normal: Vec3| {
        let n = normal.normalize();
        let base = shape.vertices.len() as u32;
        let u = (points[1] - points[0]).normalize();
        let v = u.cross(n);
        for &p in points {
            let uv = Vec2::new(p.dot(u), p.dot(v));
            shape.vertices.push(Vertex { tangent: u, ..Vertex::new(p, n, uv) });
        }
        let flip = (points[1] - points[0]).cross(points[2] - points[0]).dot(n) < 0.;
        for i in 1..points.len() as u32 - 1 {
            let (a, b) = if flip { (i + 1, i) } else { (i, i + 1) };
            shape.levels[0].solid.extend([base, base + a, base + b]);
        }
    };
    let inner = size * 0.5 - Vec3::splat(r);
    for i in 0..3 {
        let [a, b, c] = [i, (i + 1) % 3, (i + 2) % 3].map(|j| Vec3::AXES[j]);
        for s in [-1., 1.] {
            let n = a * s;
            let m = n * size * 0.5;
            let (u, v) = (b * inner, c * inner);
            face(&[m - u - v, m + u - v, m + u + v, m - u + v], n);
            for t in [-1., 1.] {
                let side = b * t;
                let mid = (n + side) * inner;
                face(&[mid - v + n * r, mid + v + n * r, mid + v + side * r, mid - v + side * r], n + side);
            }
        }
    }
    for k in 0..8 {
        let [x, y, z] = std::array::from_fn(|i| Vec3::AXES[i] * if k & (1 << i) == 0 { -1. } else { 1. });
        let n = x + y + z;
        let m = n * inner;
        face(&[m + x * r, m + y * r, m + z * r], n);
    }
    shape
}

fn block(colour: u8, at: [f32; 3], size: [f32; 3], edge: f32) -> Shape {
    cut(size.into(), edge).with_slot(colour).moved(at.into())
}

impl Model {
    pub fn new(scene: &mut Scene) -> Result<Self, Error> {
        let mut colours = [0x182338, 0xfff4d9, 0x354763, 0x55ffe0, 0xff5729, 0x137d86, 0x0b1c31, 0xffbf35]
            .map(|code| Material::plain(Srgb::hex(code), 0.62));
        colours[GLASS as usize].roughness = 0.25;
        colours[MINT as usize].glow = colours[MINT as usize].base.times(0.7);
        let paint = scene.add_materials(&colours)?;
        let mut mesh = |parts: &[Shape]| scene.add_mesh(Shape::joined(parts).pack()?);
        // The jacket alone takes the colour of the row. The face remains legible
        // even when a game assigns near-black team colours.
        let jacket = mesh(&[block(0, [0., 0.265, 0.], [0.476, 0.468, 0.302], 0.043)])?;
        let vest = mesh(&[
            block(INK, [0., 0.018, 0.], [0.426, 0.14, 0.258], 0.024),
            block(SOLE, [0., 0.081, 0.], [0.466, 0.065, 0.302], 0.014),
            block(GOLD, [0., 0.084, -0.157], [0.098, 0.062, 0.018], 0.006),
            block(INK, [0., 0.27, -0.151], [0.027, 0.31, 0.012], 0.004),
            block(SHELL, [0.113, 0.316, -0.16], [0.103, 0.092, 0.023], 0.009),
            block(LINING, [0.113, 0.316, -0.174], [0.05, 0.044, 0.01], 0.),
            block(CITRUS, [0., 0.51, 0.], [0.462, 0.118, 0.337], 0.032),
            block(GOLD, [0., 0.478, 0.], [0.47, 0.032, 0.344], 0.01),
            // Two offset tiles on a small travel pack. Readable from behind.
            block(INK, [0., 0.286, 0.179], [0.379, 0.364, 0.179], 0.044),
            block(LINING, [0., 0.298, 0.247], [0.327, 0.29, 0.094], 0.028),
            block(SHELL, [0.029, 0.337, 0.3], [0.125, 0.126, 0.022], 0.007),
            block(MINT, [-0.037, 0.265, 0.314], [0.119, 0.119, 0.02], 0.007),
            block(LINING, [-0.009, 0.30, 0.328], [0.048, 0.05, 0.012], 0.),
        ])?;
        let mut helmet = vec![
            block(SHELL, [0., 0.217, 0.], [0.555, 0.428, 0.449], 0.058),
            block(INK, [0., 0.214, -0.195], [0.504, 0.316, 0.124], 0.046),
            block(GLASS, [0., 0.218, -0.251], [0.454, 0.26, 0.058], 0.024),
            // A short broken-line smile under the two luminous eyes.
            block(MINT, [0., 0.155, -0.283], [0.067, 0.017, 0.012], 0.),
            block(LINING, [0., 0.2, 0.217], [0.252, 0.078, 0.025], 0.01),
            block(MINT, [0., 0.2, 0.232], [0.138, 0.026, 0.012], 0.),
            // A pair of swept tabs makes the silhouette asymmetric.
            block(CITRUS, [0., 0., 0.], [0.105, 0.139, 0.125], 0.017)
                .turned(Quat::from_rotation_z(-0.41))
                .moved(vec3(0.055, 0.465, 0.)),
            block(GOLD, [0., 0., 0.], [0.076, 0.092, 0.105], 0.013)
                .turned(Quat::from_rotation_z(-0.32))
                .moved(vec3(-0.04, 0.45, 0.)),
        ];
        for s in [-1., 1.] {
            helmet.extend([
                block(MINT, [s * 0.095, 0.236, -0.282], [0.05, 0.093, 0.018], 0.007),
                block(MINT, [s * 0.04, 0.166, -0.283], [0.015, 0.018, 0.012], 0.),
                block(INK, [s * 0.28, 0.205, 0.], [0.077, 0.232, 0.203], 0.033),
                block(GOLD, [s * 0.317, 0.21, 0.], [0.045, 0.162, 0.148], 0.018),
                block(CITRUS, [s * 0.34, 0.21, 0.], [0.016, 0.082, 0.077], 0.006),
            ]);
        }
        let head = mesh(&helmet)?;
        let upper = mesh(&[
            block(SOLE, [0., -0.123, 0.], [0.151, 0.291, 0.16], 0.025),
            block(SHELL, [0., -0.045, 0.], [0.189, 0.195, 0.21], 0.035),
            block(CITRUS, [0., -0.119, 0.], [0.19, 0.043, 0.209], 0.011),
        ])?;
        let forearm = mesh(&[
            block(INK, [0., -0.121, 0.], [0.15, 0.281, 0.16], 0.023),
            block(LINING, [0., -0.09, 0.], [0.175, 0.14, 0.192], 0.022),
            block(GOLD, [0., -0.155, 0.], [0.179, 0.045, 0.193], 0.012),
            block(SHELL, [0., -0.252, -0.008], [0.16, 0.157, 0.186], 0.031),
        ])?;
        let thigh = mesh(&[block(SOLE, [0., -0.137, 0.], [0.18, 0.35, 0.205], 0.028)])?;
        let lower = mesh(&[
            block(INK, [0., -0.126, 0.], [0.174, 0.311, 0.187], 0.024),
            block(SOLE, [0., -0.033, -0.085], [0.155, 0.131, 0.06], 0.022),
            block(CITRUS, [0., -0.205, 0.], [0.196, 0.098, 0.22], 0.018),
            block(SHELL, [0., -0.271, -0.047], [0.204, 0.144, 0.315], 0.031),
            block(LINING, [0., -0.33, -0.047], [0.21, 0.054, 0.32], 0.016),
        ])?;
        Ok(Self { meshes: [jacket, vest, head, upper, forearm, thigh, lower, upper, forearm, thigh, lower], paint })
    }
}

#[derive(Default)]
pub(super) struct Figure {
    parts: Vec<(ObjectId, Placement)>,
    last: Option<Vec3>,
    phase: f32,
    time: f32,
    stride: f32,
    run: f32,
    air: f32,
    rise: f32,
    land: f32,
    was_airborne: bool,
    tint: Srgb,
}
#[derive(Clone, Copy)]
struct Joint(Vec3, Quat);
impl Joint {
    fn child(self, delta: Vec3, turn: Quat) -> Self {
        Self(self.0 + self.1 * delta, self.1 * turn)
    }
}
pub(super) struct Motion {
    pub root: Placement,
    pub colour: Srgb,
    pub dt: f32,
    pub grounded: bool,
    pub vertical: f32,
    pub jump: bool,
}
impl Figure {
    fn pose(&mut self, m: &Motion) -> [Joint; COUNT] {
        let dt = m.dt;
        let at = m.root.position.metres().as_vec3();
        let delta = at - self.last.replace(at).unwrap_or(at);
        let local = m.root.rotation.inverse() * delta;
        let horizontal = vec3(local.x, 0., local.z);
        let distance = if m.jump { 0. } else { horizontal.length().min(10. * dt) };
        let speed = distance / dt;
        let ease = 1. - (-15. * dt).exp();
        self.time += dt;
        self.stride += ((speed / 3.5).clamp(0., 1.) - self.stride) * ease;
        self.run += (((speed - 4.) / 3.).clamp(0., 1.) - self.run) * ease;
        // Distance locks cadence to the ground. Reverse the gait when backing up.
        let sign = if local.z > local.x.abs() { -1. } else { 1. };
        self.phase =
            (self.phase + sign * distance * std::f32::consts::TAU / (2.35 + self.run * 0.61)) % std::f32::consts::TAU;
        self.air += (u8::from(!m.grounded) as f32 - self.air) * ease;
        self.rise += (((m.vertical + 2.) / 5.).clamp(0., 1.) - self.rise) * ease;
        if m.grounded && self.was_airborne {
            self.land = self.air;
        }
        self.was_airborne = !m.grounded;
        self.land *= (-10. * dt).exp();
        let active = self.stride * (1. - self.air);
        let beat = self.phase.sin() * active;
        let swing = beat * (0.62 + 0.29 * self.run);
        let breath = (self.time * 2.7).sin() * (1. - self.stride);
        let bob = 0.011 * breath + 0.043 * beat * beat - 0.088 * self.land;
        let hip = Joint(vec3(0., 0.653 + bob, 0.), Quat::IDENTITY);
        let torso = hip.child(
            Vec3::Y * breath * 0.008,
            Quat::from_rotation_y(0.14 * beat)
                * Quat::from_rotation_x(-0.09 * active - 0.13 * self.run - 0.19 * self.land),
        );
        let head = torso.child(
            vec3(0., 0.563, 0.),
            Quat::from_rotation_y(-0.12 * beat + 0.065 * breath)
                * Quat::from_rotation_x(0.08 * active + 0.09 * self.run + 0.038 * breath),
        );
        let mut joints = [torso; COUNT];
        joints[2] = head;
        for (i, s) in [-1., 1.].into_iter().enumerate() {
            let arm_angle = -s * swing * 1.12 - 0.16 + 0.055 * breath + self.air * (0.45 - s * 0.64 * self.rise);
            let arm = torso.child(
                vec3(s * 0.326, 0.405, 0.),
                Quat::from_rotation_z(s * (0.105 + self.air * (1.17 - 0.42 * self.rise)))
                    * Quat::from_rotation_x(arm_angle),
            );
            let wrist =
                arm.child(vec3(0., -0.256, 0.), Quat::from_rotation_x(0.22 + 0.49 * self.run + 0.33 * self.air));
            let bend = 0.09
                + active * (self.phase.cos() * s * sign).max(0.) * (0.69 + 0.5 * self.run)
                + self.air * (0.51 + 0.35 * self.rise)
                + self.land * 0.75;
            let leg = hip.child(
                vec3(s * 0.109, 0., 0.),
                Quat::from_rotation_x(s * swing + bend * 0.48 + self.air * (0.12 + s * (0.21 + 0.35 * self.rise))),
            );
            let knee = leg.child(vec3(0., -0.3, 0.), Quat::from_rotation_x(-bend));
            joints[3 + i * 4..7 + i * 4].copy_from_slice(&[arm, wrist, leg, knee]);
        }
        // The lowest point of the two rigid soles anchors a walk. A run
        // has a brief flight phase. This affects the picture alone.
        let mut sole = f32::INFINITY;
        for Joint(p, q) in [joints[6], joints[10]] {
            for z in [-0.19, 0.10] {
                sole = sole.min((p + q * vec3(0., -0.357, z)).y);
            }
        }
        let lift = (-sole + 0.065 * self.run * beat * beat) * (1. - self.air);
        for joint in &mut joints {
            joint.0.y += lift;
        }
        joints
    }

    pub fn update(&mut self, m: Motion, model: &Model, scene: &mut Scene, moves: &mut Vec<Move>) -> Result<(), Error> {
        let joints = self.pose(&m);
        for (i, Joint(offset, rotation)) in joints.into_iter().enumerate() {
            let pos = m.root.position.moved(m.root.rotation * (m.root.scale * offset)).unwrap_or(m.root.position);
            let placement = Placement { position: pos, rotation: m.root.rotation * rotation, scale: m.root.scale };
            let (material, colour) = if i == 0 { (MaterialId::PLAIN, m.colour) } else { (model.paint, Srgb::WHITE) };
            let object = Object { placement, material, colour, mesh: model.meshes[i], moving: true };
            if let Some((id, old)) = self.parts.get_mut(i) {
                if m.jump || (i == 0 && self.tint != m.colour) {
                    scene.change(*id, &object)?;
                } else if placement != *old {
                    moves.push(Move { object: *id, from: *old, to: placement });
                }
                *old = placement;
            } else {
                self.parts.push((scene.add(&object)?, placement));
            }
        }
        self.tint = m.colour;
        Ok(())
    }
    pub fn remove(&mut self, scene: &mut Scene) -> Result<(), Error> {
        for (id, _) in self.parts.drain(..) {
            scene.remove(id)?;
        }
        Ok(())
    }
}
