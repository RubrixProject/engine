//! Solid forms, from the simple ones of the interface.

use game_interface::looks;
use glam::{Vec3, vec3};
use rapier3d::math::{Pose, Vector};
use rapier3d::parry::shape::SharedShape;
use scenery::Form;

/// A flat square gets this thickness, below its surface.
const PLATE: f32 = 0.2;
/// Round things count as round if one side is at most so many times longer than the other.
const ROUND: f32 = 1.25;

/// A solid form, and where its middle is, seen from the place of the row.
pub(crate) struct Shape {
    pub shape: SharedShape,
    pub middle: Vec3,
}

/// How a character stands: the height of its feet, seen from the place of its row, and its size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Stature {
    pub feet: f32,
    pub high: f32,
    pub wide: f32,
}

pub(crate) fn vector(v: Vec3) -> Vector {
    Vector::new(v.x, v.y, v.z)
}

fn form(look: u64) -> Option<Form> {
    Some(match look {
        looks::BLOCK => Form::Block,
        looks::WEDGE => Form::Wedge,
        looks::BALL => Form::Ball,
        looks::CYLINDER => Form::Cylinder,
        looks::CAPSULE => Form::Capsule,
        looks::CONE => Form::Cone,
        _ => return None,
    })
}

/// The form with this number, or `None` if there is no such number.
pub(crate) fn solid(look: u64, scale: Vec3) -> Option<Shape> {
    let (shape, middle) = match look {
        looks::PLANE => (block(vec3(scale.x, PLATE, scale.z)), Vec3::NEG_Y * PLATE / 2.0),
        // Characters get another form, see `walk.rs`. This is for one that lies around.
        looks::FIGURE => {
            let size = figure(scale);
            (capsule(size.wide / 2.0, size.high), Vec3::Y * size.high / 2.0)
        }
        _ => (simple(form(look)?, scale)?, Vec3::ZERO),
    };
    Some(Shape { shape, middle })
}

/// The size of a character that looks like this.
pub(crate) fn stature(look: u64, scale: Vec3) -> Option<Stature> {
    let wide = (scale.x + scale.z) / 2.0;
    match look {
        looks::FIGURE => Some(figure(scale)),
        looks::CAPSULE => Some(Stature { feet: -scale.y, high: scale.y * 2.0, wide }),
        looks::PLANE => None,
        _ => form(look).map(|_| Stature { feet: -scale.y / 2.0, high: scale.y, wide }),
    }
}

/// Shoulders are wider, but nobody wants to get stuck with them in a door.
fn figure(scale: Vec3) -> Stature {
    Stature { feet: 0.0, high: 1.8 * scale.y, wide: 0.3 * (scale.x + scale.z) }
}

fn block(size: Vec3) -> SharedShape {
    SharedShape::cuboid(size.x / 2.0, size.y / 2.0, size.z / 2.0)
}

/// With its axis along y. `high` is the whole height.
pub(crate) fn capsule(radius: f32, high: f32) -> SharedShape {
    let straight = high / 2.0 - radius;
    if straight > 0.0 { SharedShape::capsule_y(straight, radius) } else { SharedShape::ball(high / 2.0) }
}

/// `None` if the form is so thin that it has no inside.
pub(crate) fn simple(form: Form, scale: Vec3) -> Option<SharedShape> {
    let half = scale / 2.0;
    let radius = (half.x + half.z) / 2.0;
    let round = half.x.max(half.z) <= half.x.min(half.z) * ROUND;
    Some(match form {
        Form::Block => block(scale),
        Form::Wedge => hull(
            &[[-1., -1., 1.], [1., -1., 1.], [-1., -1., -1.], [1., -1., -1.], [-1., 1., -1.], [1., 1., -1.]],
            half,
        )?,
        Form::Ball if half.max_element() <= half.min_element() * ROUND => SharedShape::ball(half.element_sum() / 3.0),
        Form::Ball => {
            let ring = |y: f32| corners(y, (1.0 - y * y).sqrt());
            let poles = [[0.0, 1.0, 0.0], [0.0, -1.0, 0.0]];
            hull(&[&ring(-0.7)[..], &ring(0.0), &ring(0.7), &poles].concat(), half)?
        }
        Form::Cylinder if round => SharedShape::cylinder(half.y, radius),
        Form::Cylinder => hull(&[corners(-1.0, 1.0), corners(1.0, 1.0)].concat(), half)?,
        // Two metres high, so its height is not halved.
        Form::Capsule if round => capsule(radius, scale.y * 2.0),
        Form::Capsule => {
            let ring = |y: f32, wide: f32| corners(y, wide);
            hull(&[ring(-2.0, 0.4), ring(-1.4, 1.0), ring(1.4, 1.0), ring(2.0, 0.4)].concat(), half)?
        }
        Form::Cone if round => SharedShape::cone(half.y, radius),
        Form::Cone => hull(&[&corners(-1.0, 1.0)[..], &[[0.0, 1.0, 0.0]]].concat(), half)?,
    })
}

/// Points around the y axis.
fn corners(y: f32, wide: f32) -> [[f32; 3]; 10] {
    std::array::from_fn(|n| {
        let (sin, cos) = (n as f32 * std::f32::consts::TAU / 10.0).sin_cos();
        [cos * wide, y, sin * wide]
    })
}

fn hull(points: &[[f32; 3]], half: Vec3) -> Option<SharedShape> {
    let points: Vec<Vector> = points.iter().map(|p| vector(Vec3::from(*p) * half)).collect();
    let hull = SharedShape::convex_hull(&points)?;
    let high = points.iter().map(|p| p.y).fold(0.0, f32::max);
    let size = hull.compute_local_aabb().half_extents();
    // Of something that is much wider than high, whole sides get lost. Nobody sees the difference to a plate.
    if size.y > high * 0.9 { Some(hull) } else { Some(SharedShape::cuboid(size.x, high, size.z)) }
}

pub(crate) fn pose(at: Vec3, turn: glam::Quat) -> Pose {
    Pose::from_parts(vector(at), rapier3d::math::Rotation::from_xyzw(turn.x, turn.y, turn.z, turn.w))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_look_is_solid_and_as_large_as_it_looks() {
        for scale in [Vec3::ONE, vec3(0.05, 0.2, 0.05), vec3(1.0, 3.0, 5.0), vec3(200.0, 0.01, 200.0)] {
            for (look, name) in looks::ALL {
                let Shape { shape, middle } = solid(look, scale).unwrap_or_else(|| panic!("{name} {scale}"));
                let size = shape.compute_local_aabb();
                let (low, high) = (size.mins + vector(middle), size.maxs + vector(middle));
                let tall = match look {
                    looks::FIGURE => (0.0, 1.8),
                    looks::CAPSULE => (-1.0, 1.0),
                    looks::PLANE => continue,
                    _ => (-0.5, 0.5),
                };
                let (tall, off) = ((tall.0 * scale.y, tall.1 * scale.y), scale.y * 0.13 + 1e-4);
                assert!((low.y - tall.0).abs() < off && (high.y - tall.1).abs() < off, "{name} {scale}: {low} {high}");
            }
        }
        assert!(solid(0, Vec3::ONE).is_none() && solid(1 << 40, Vec3::ONE).is_none());
    }

    /// The slope of a wedge has to be where one sees it.
    #[test]
    fn a_wedge_rises_towards_the_front() {
        let wedge = simple(Form::Wedge, Vec3::splat(2.0)).unwrap_or_else(|| panic!("no wedge"));
        let inside = |x: f32, y: f32, z: f32| wedge.contains_local_point(Vector::new(x, y, z));
        assert!(inside(0.0, 0.8, -0.9) && !inside(0.0, 0.8, 0.9) && inside(0.0, -0.9, 0.8));
    }
}
