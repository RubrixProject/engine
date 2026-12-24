//! Shapes that are calculated instead of drawn by somebody. All fit into a cube of one metre around the origin, except
//! the capsule, which is two metres tall, and the figure. Round ones have levels of detail whose error is known exactly.

use std::f32::consts::{PI, TAU};

use glam::{Vec2, Vec3, vec3};

use crate::{Faces, Shape, Vertex};

/// How round things are, in corners of a full circle. One entry for each level of detail.
const ROUND: [u32; 6] = [48, 32, 20, 12, 8, 6];

/// A cube.
pub fn block() -> Shape {
    let mut shape = Shape { vertices: Vec::new(), levels: vec![Faces::default()] };
    for axis in 0..3 {
        for side in [-0.5f32, 0.5] {
            let mut normal = Vec3::ZERO;
            normal[axis] = side * 2.0;
            // Sides stand upright: v runs down, u to the right as seen from outside. Top and bottom use x and z.
            let (right, down) = match axis {
                0 => (Vec3::new(0.0, 0.0, -side * 2.0), Vec3::NEG_Y),
                1 => (Vec3::X, Vec3::new(0.0, 0.0, side * 2.0)),
                _ => (Vec3::new(side * 2.0, 0.0, 0.0), Vec3::NEG_Y),
            };
            face(&mut shape, normal * 0.5, normal, right, down);
        }
    }
    shape
}

/// Adds a square with sides of one metre.
fn face(shape: &mut Shape, centre: Vec3, normal: Vec3, right: Vec3, down: Vec3) {
    let base = shape.vertices.len() as u32;
    for (u, v) in [(0.0, 1.0), (1.0, 1.0), (1.0, 0.0), (0.0, 0.0f32)] {
        let place = centre + right * (u - 0.5) + down * (v - 0.5);
        shape.vertices.push(Vertex { tangent: right, ..Vertex::new(place, normal, Vec2::new(u, v)) });
    }
    if let Some(level) = shape.levels.first_mut() {
        level.solid.extend([0, 1, 2, 0, 2, 3].map(|n| base + n));
    }
}

/// A ramp: a block without the half above the diagonal. The slope rises towards -z.
pub fn wedge() -> Shape {
    let mut shape = Shape { vertices: Vec::new(), levels: vec![Faces::default()] };
    face(&mut shape, Vec3::NEG_Y * 0.5, Vec3::NEG_Y, Vec3::X, Vec3::NEG_Z);
    face(&mut shape, Vec3::NEG_Z * 0.5, Vec3::NEG_Z, Vec3::NEG_X, Vec3::NEG_Y);
    face(&mut shape, Vec3::ZERO, Vec3::new(0.0, 1.0, 1.0).normalize(), Vec3::X, Vec3::new(0.0, -1.0, 1.0));
    for side in [-0.5f32, 0.5] {
        let base = shape.vertices.len() as u32;
        for (z, y) in [(0.5, -0.5), (-0.5, -0.5), (-0.5, 0.5f32)] {
            let place = Vec3::new(side, y, z);
            let uv = Vec2::new(0.5 - z * side * 2.0, 0.5 - y);
            shape
                .vertices
                .push(Vertex { tangent: Vec3::NEG_Z * side * 2.0, ..Vertex::new(place, Vec3::X * side * 2.0, uv) });
        }
        shape.levels[0].solid.extend(if side > 0.0 { [0, 1, 2] } else { [0, 2, 1] }.map(|n| base + n));
    }
    shape
}

/// One point of a profile that is turned around the y axis: distance from it, height, normal, and v of the texture.
#[derive(Clone, Copy)]
struct Turn {
    radius: f32,
    height: f32,
    normal: Vec2,
    v: f32,
}

/// Turns profiles around the y axis. Each profile is a smooth surface that runs from the top to the bottom.
fn turned(faces: &mut Faces, vertices: &mut Vec<Vertex>, profile: &[Turn], corners: u32) {
    let base = vertices.len() as u32;
    for p in profile {
        for n in 0..=corners {
            let u = n as f32 / corners as f32;
            let (sin, cos) = if n == corners { (0.0, 1.0) } else { (u * TAU).sin_cos() };
            let normal = Vec3::new(cos * p.normal.x, p.normal.y, -sin * p.normal.x);
            let place = Vec3::new(cos * p.radius, p.height, -sin * p.radius);
            vertices
                .push(Vertex { tangent: Vec3::new(-sin, 0.0, -cos), ..Vertex::new(place, normal, Vec2::new(u, p.v)) });
        }
    }
    let row = corners + 1;
    for (k, pair) in profile.windows(2).enumerate() {
        for n in 0..corners {
            let above = base + k as u32 * row + n;
            let below = above + row;
            // At a tip, one of the two triangles would have no area.
            if pair[1].radius > 0.0 {
                faces.solid.extend([above, below, below + 1]);
            }
            if pair[0].radius > 0.0 {
                faces.solid.extend([above, below + 1, above + 1]);
            }
        }
    }
}

/// A flat round lid with its texture laid on it from above.
fn lid(faces: &mut Faces, vertices: &mut Vec<Vertex>, height: f32, up: f32, corners: u32) {
    let base = vertices.len() as u32;
    for n in 0..corners {
        let (sin, cos) = (n as f32 / corners as f32 * TAU).sin_cos();
        let place = Vec3::new(cos * 0.5, height, -sin * 0.5);
        let uv = Vec2::new(0.5 + place.x, 0.5 + place.z * up);
        vertices.push(Vertex { tangent: Vec3::X, ..Vertex::new(place, Vec3::Y * up, uv) });
    }
    for n in 1..corners - 1 {
        faces.solid.extend(if up > 0.0 { [base, base + n, base + n + 1] } else { [base, base + n + 1, base + n] });
    }
}

/// How far a polygon with this many corners stays inside of its circle.
fn sagitta(radius: f32, corners: u32) -> f32 {
    radius * (1.0 - (PI / corners as f32).cos())
}

fn round(make: impl Fn(&mut Faces, &mut Vec<Vertex>, u32)) -> Shape {
    let mut shape = Shape::default();
    for corners in ROUND {
        let mut faces = Faces::default();
        make(&mut faces, &mut shape.vertices, corners);
        shape.levels.push(faces);
    }
    shape
}

/// A quarter or half of a circle, as the profile of a ball.
fn arc(from: f32, to: f32, steps: u32, lift: f32, v: (f32, f32)) -> impl Iterator<Item = Turn> {
    (0..=steps).map(move |n| {
        let share = n as f32 / steps as f32;
        let (sin, cos) = (from + (to - from) * share).sin_cos();
        let radius = if (from + (to - from) * share).abs() > PI / 2.0 - 1e-4 { 0.0 } else { cos * 0.5 };
        Turn { radius, height: sin * 0.5 + lift, normal: Vec2::new(cos, sin), v: v.0 + (v.1 - v.0) * share }
    })
}

pub fn ball() -> Shape {
    round(|faces, vertices, corners| {
        let profile: Vec<Turn> = arc(PI / 2.0, -PI / 2.0, corners / 2, 0.0, (0.0, 1.0)).collect();
        turned(faces, vertices, &profile, corners);
        // Both directions are polygons, and their errors come together in the middle of a face.
        faces.error = 0.5 * (1.0 - (PI / corners as f32).cos().powi(2));
    })
}

pub fn cylinder() -> Shape {
    round(|faces, vertices, corners| {
        let side = |height: f32| Turn { radius: 0.5, height, normal: Vec2::X, v: 0.5 - height };
        turned(faces, vertices, &[side(0.5), side(-0.5)], corners);
        lid(faces, vertices, 0.5, 1.0, corners);
        lid(faces, vertices, -0.5, -1.0, corners);
        faces.error = sagitta(0.5, corners);
    })
}

/// A cylinder with half a ball at each end, two metres tall: about as large as a person.
pub fn capsule() -> Shape {
    round(|faces, vertices, corners| {
        let steps = (corners / 4).max(2);
        let top = arc(PI / 2.0, 0.0, steps, 0.5, (0.0, 0.25));
        let profile: Vec<Turn> = top.chain(arc(0.0, -PI / 2.0, steps, -0.5, (0.75, 1.0))).collect();
        turned(faces, vertices, &profile, corners);
        faces.error = 0.5 * (1.0 - (PI / corners as f32).cos() * (PI / (4 * steps) as f32).cos());
    })
}

pub fn cone() -> Shape {
    round(|faces, vertices, corners| {
        let normal = Vec2::new(1.0, 0.5).normalize();
        // Several rings, because the normals of a cone with a single tip would be wrong near it.
        let profile: Vec<Turn> =
            (0..=4).map(|n| n as f32 / 4.0).map(|s| Turn { radius: s * 0.5, height: 0.5 - s, normal, v: s }).collect();
        turned(faces, vertices, &profile, corners);
        lid(faces, vertices, -0.5, -1.0, corners);
        faces.error = sagitta(0.5, corners);
    })
}

/// A person who stands on the origin and looks along -z, 1.8 metres tall. Slot 0 is the upper body, slot 1 is for dark
/// parts: legs, shoes, and a visor that shows where it looks.
pub fn figure() -> Shape {
    // A compact model for uncontrolled crowds. The articulated version in
    // stage uses the same silhouette and pivots, with separate materials.
    let piece = |size: Vec3, at: Vec3| block().scaled(size).moved(at);
    let helmet = piece(vec3(0.55, 0.45, 0.45), vec3(0., 1.49, 0.));
    let chest = piece(vec3(0.48, 0.59, 0.32), vec3(0., 0.95, 0.));
    let mut limbs = vec![helmet.clone(), chest.clone()];
    for side in [-1., 1.] {
        limbs.push(piece(vec3(0.175, 0.62, 0.19), vec3(side * 0.33, 0.87, 0.)));
        limbs.push(piece(vec3(0.19, 0.66, 0.26), vec3(side * 0.11, 0.33, -0.025)).with_slot(1));
    }
    let mut fine = limbs.clone();
    fine.extend([
        piece(vec3(0.48, 0.29, 0.08), vec3(0., 1.48, -0.244)).with_slot(1),
        piece(vec3(0.14, 0.12, 0.1), vec3(0.034, 1.74, 0.)),
        piece(vec3(0.36, 0.33, 0.13), vec3(0., 0.95, 0.2)).with_slot(1),
    ]);
    for s in [-1., 1.] {
        fine.push(piece(vec3(0.053, 0.09, 0.016), vec3(s * 0.095, 1.49, -0.29)));
        fine.push(piece(vec3(0.2, 0.145, 0.33), vec3(s * 0.11, 0.0725, -0.06)));
    }
    let three = [
        helmet,
        piece(vec3(0.73, 0.605, 0.32), vec3(0., 0.93, 0.)),
        piece(vec3(0.413, 0.66, 0.27), vec3(0., 0.33, -0.025)).with_slot(1),
    ];
    Shape::joined(&fine).then(Shape::joined(&limbs), 0.12).then(Shape::joined(&three), 0.18)
}

/// A flat square of one metre, seen from above.
pub fn plane() -> Shape {
    let mut shape = Shape { vertices: Vec::new(), levels: vec![Faces::default()] };
    face(&mut shape, Vec3::ZERO, Vec3::Y, Vec3::X, Vec3::Z);
    shape
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use glam::Quat;

    type Named = (&'static str, fn() -> Shape);
    const ALL: [Named; 6] = [
        ("block", block),
        ("wedge", wedge),
        ("ball", ball),
        ("cylinder", cylinder),
        ("capsule", capsule),
        ("cone", cone),
    ];

    /// Volume by the divergence theorem. It is right only if every face looks outwards and nothing is missing.
    fn volume(shape: &Shape, level: usize) -> f32 {
        let place = |i: u32| shape.vertices[i as usize].place;
        shape.levels[level]
            .solid
            .as_chunks::<3>()
            .0
            .iter()
            .map(|t| place(t[0]).dot(place(t[1]).cross(place(t[2]))) / 6.0)
            .sum()
    }

    #[test]
    fn faces_look_outwards_and_leave_no_hole() {
        let ball_volume = PI / 6.0;
        let wanted = [1.0, 0.5, ball_volume, PI / 4.0, ball_volume + PI / 4.0, PI / 12.0];
        for ((name, make), wanted) in ALL.iter().zip(wanted) {
            let shape = make();
            let got = volume(&shape, 0);
            assert!((got / wanted - 1.0).abs() < 0.015, "{name}: volume {got}, wanted {wanted}");
            for level in 1..shape.levels.len() {
                assert!(volume(&shape, level) < volume(&shape, level - 1), "{name}: level {level} is not coarser");
            }
        }
    }

    #[test]
    fn a_figure_stands_on_the_origin_and_looks_to_the_front() {
        let mesh = figure().pack().unwrap();
        let (low, high) = (mesh.bounds().centre - mesh.bounds().half, mesh.bounds().centre + mesh.bounds().half);
        assert!(low.y.abs() < 0.001 && (high.y - 1.8).abs() < 0.001, "from {low} to {high}");
        assert!(-low.z > high.z + 0.02, "nose and shoes do not point to -z: from {low} to {high}");
        let triangles: Vec<u32> = (0..mesh.levels().len()).map(|n| mesh.triangles(n)).collect();
        assert!(triangles.is_sorted_by(|a, b| a > b) && triangles[0] < 10_000, "{triangles:?}");
        assert_eq!(triangles.last(), Some(&36));
        assert!(mesh.levels().is_sorted_by(|a, b| a.error < b.error));
        assert_eq!(mesh.slots(), 2);
    }

    /// Which squares of one centimetre a level covers, seen from a side and from above.
    fn outline(shape: &Shape, level: usize, (side, above): (f32, f32)) -> Vec<bool> {
        let look = Quat::from_rotation_x(above) * Quat::from_rotation_y(side);
        let mut covered = vec![false; SQUARES * SQUARES];
        for t in shape.levels[level].solid.as_chunks::<3>().0 {
            let [a, b, c] = t.map(|i| (look * shape.vertices[i as usize].place).truncate() * 100.0 + 150.0);
            let (low, high) = (a.min(b).min(c).floor(), a.max(b).max(c));
            for y in low.y as usize..=high.y as usize {
                for x in low.x as usize..=high.x as usize {
                    let at = Vec2::new(x as f32, y as f32) + 0.5;
                    let sides = [(a, b), (b, c), (c, a)].map(|(p, q)| (q - p).perp_dot(at - p));
                    covered[y * SQUARES + x] |= sides.iter().all(|s| *s >= 0.0) || sides.iter().all(|s| *s <= 0.0);
                }
            }
        }
        covered
    }
    const SQUARES: usize = 400;

    /// The largest distance from a square that only one of them covers to one that the other covers too, in metres.
    fn apart(one: &[bool], other: &[bool]) -> f32 {
        let place = |n: usize| Vec2::new((n % SQUARES) as f32, (n / SQUARES) as f32);
        let places = |all: &[bool]| (0..all.len()).filter(|n| all[*n]).map(place).collect::<Vec<_>>();
        let furthest = |from: &[bool], to: &[bool]| {
            let all = places(to);
            let only: Vec<bool> = from.iter().zip(to).map(|(f, t)| *f && !t).collect();
            let nearest = |p: &Vec2| all.iter().map(|q| p.distance_squared(*q)).fold(f32::MAX, f32::min);
            places(&only).iter().map(nearest).fold(0.0, f32::max).sqrt()
        };
        furthest(one, other).max(furthest(other, one)) / 100.0
    }

    /// The two coarsest levels are made by hand, and so are the numbers that say how wrong they are.
    #[test]
    fn a_figure_far_away_has_the_right_outline() {
        let shape = figure();
        for from in [(0.0, 0.0), (0.8, 0.0), (1.6, 0.0), (0.0, 0.6), (0.8, 0.6), (1.6, 0.6)] {
            let real = outline(&shape, 0, from);
            for level in shape.levels.len() - 2..shape.levels.len() {
                let (wrong, allowed) = (apart(&real, &outline(&shape, level, from)), shape.levels[level].error);
                assert!(wrong <= allowed, "level {level} from {from:?}: {wrong} m instead of {allowed} m");
            }
        }
    }

    #[test]
    fn normals_and_textures_fit_the_faces() {
        for (name, make) in ALL {
            let shape = make();
            for (l, level) in shape.levels.iter().enumerate() {
                for t in level.solid.as_chunks::<3>().0.iter() {
                    let [a, b, c] = [t[0], t[1], t[2]].map(|i| shape.vertices[i as usize]);
                    let face = (b.place - a.place).cross(c.place - a.place).normalize();
                    for v in [a, b, c] {
                        assert!((v.normal.length() - 1.0).abs() < 1e-4, "{name}");
                        assert!(face.dot(v.normal) > 0.4, "{name}, level {l}: {face} and {}", v.normal);
                    }
                    // Seen from outside, textures are never mirrored.
                    let (d1, d2) = (b.uv - a.uv, c.uv - a.uv);
                    let area = d1.y * d2.x - d1.x * d2.y;
                    assert!(area > 0.0, "{name}, level {l}: mirrored texture at {:?}", a.place);
                }
            }
        }
    }

    #[test]
    fn errors_of_levels_are_true() {
        // The distance of the middle of each face from the real surface is never larger than promised, and close to it.
        for (name, make, inside) in [
            ("ball", ball as fn() -> Shape, (|p: Vec3| 0.5 - p.length()) as fn(Vec3) -> f32),
            ("cylinder", cylinder, |p| (0.5 - Vec2::new(p.x, p.z).length()).min(0.5 - p.y.abs())),
            ("capsule", capsule, |p| 0.5 - p.distance(Vec3::Y * p.y.clamp(-0.5, 0.5))),
        ] {
            let shape = make();
            for level in &shape.levels {
                let place = |i: u32| shape.vertices[i as usize].place;
                let mut worst = 0.0f32;
                for t in level.solid.as_chunks::<3>().0.iter() {
                    let [a, b, c] = [t[0], t[1], t[2]].map(place);
                    for p in [(a + b + c) / 3.0, (a + b) / 2.0, (b + c) / 2.0, (c + a) / 2.0] {
                        worst = worst.max(inside(p));
                    }
                }
                assert!(
                    worst <= level.error * 1.001 && worst > level.error * 0.6,
                    "{name}: {worst} instead of {}",
                    level.error
                );
            }
        }
    }
}
