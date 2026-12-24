//! Characters: they stand, walk, climb stairs and slopes, jump, and ride on moving floors.
//!
//! A character is a capsule that collides like everything else and never tips over. It ends a little above the ground,
//! so that stairs and the edges between two floors do not stop it. What carries it are rays: before every step, one
//! ray down from its middle and one a little ahead look for the ground, and the speed of the capsule is set so that its
//! feet come to that height. Rays cost a tenth of moving balls.

use glam::{Quat, Vec2, Vec3, vec2, vec3};
use rapier3d::prelude as r;

use crate::forms::{self, Shape, Stature, vector};
use crate::world::{Owner, SOLID, STEP, Touching, World, from, only};

/// The highest stair that a character climbs, in metres. Small ones climb less.
const STAIR: f32 = 0.35;
/// Steeper ground than this does not carry: the cosine of 50 degrees.
const STEEP: f32 = 0.643;
/// This part of a wrong height is corrected in every step.
const LIFT: f32 = 0.25;
/// Nobody is lifted faster than this, in metres per second.
const LIFT_SPEED: f32 = 8.0;
/// How quickly a character reaches its speed, in metres per second and second.
const ON_GROUND: f32 = 50.0;
const IN_AIR: f32 = 15.0;
/// Whoever does not want to go anywhere keeps most of the speed in the air.
const IDLE_IN_AIR: f32 = 2.0;
/// Fastest walk in metres per second.
const FASTEST: f32 = 50.0;
const GRAVITY: f32 = 9.81;

/// What a character stands on.
#[derive(Clone, Copy, Debug)]
struct Ground {
    collider: r::ColliderHandle,
    /// Height below the middle of the character.
    height: f32,
    point: Vec3,
    normal: Vec3,
}

pub(crate) struct Walker {
    pub body: r::RigidBodyHandle,
    size: Stature,
    /// Where the game wants it to go. Only x and z.
    pub walk: Vec3,
    /// It has left the ground because the game wanted it.
    pub jumps: bool,
    ground: Option<Ground>,
    /// Did it stand after the last step? Then it follows the ground down, too.
    stood: bool,
    /// Speed of the ground.
    carried: Vec3,
    /// What it touches with its feet.
    touches: Option<(r::ColliderHandle, Option<Owner>)>,
    /// Decided for the next step.
    velocity: Vec3,
}

impl Stature {
    fn radius(&self) -> f32 {
        (self.wide / 2.0).min(self.high * 0.4)
    }
    /// How far the capsule ends above the feet.
    fn gap(&self) -> f32 {
        STAIR.min(self.high * 0.25)
    }
}

impl Walker {
    /// The capsule that collides, and one for the whole body.
    pub fn shapes(size: Stature) -> (Shape, Shape) {
        let shape = |from: f32| {
            let high = size.high - from;
            let middle = Vec3::Y * (size.feet + from + high / 2.0);
            Shape { shape: forms::capsule(size.radius().min(high / 2.0), high), middle }
        };
        (shape(size.gap()), shape(0.0))
    }

    pub fn new(body: r::RigidBodyHandle, size: Stature) -> Walker {
        Walker {
            body,
            size,
            walk: Vec3::ZERO,
            jumps: false,
            ground: None,
            // It may have been standing before a restart. If there is no ground close to its feet, it falls.
            stood: true,
            carried: Vec3::ZERO,
            touches: None,
            velocity: Vec3::ZERO,
        }
    }

    /// A positive vertical velocity on a rising floor is not a jump.
    pub fn rewind(&mut self, stood: bool, velocity: Vec3) {
        self.stood = stood;
        self.jumps = !stood && velocity.y > 0.;
        self.ground = None;
        self.touches = None;
        if stood {
            self.carried = Vec3::ZERO;
        }
    }

    pub fn stands(&self) -> bool {
        self.stood
    }

    /// Looks at the world and decides how to go on.
    pub fn decide(&mut self, world: &World) {
        let Some(body) = world.rapier.bodies.get(self.body) else { return };
        let (place, now) = (from(body.translation()), from(body.linvel()));
        let feet = place.y + self.size.feet;
        let walk = vec2(self.walk.x, self.walk.z).clamp_length_max(FASTEST);

        // A jump is over when it no longer rises.
        self.jumps &= now.y > self.carried.y + 0.05;
        // Down a stair, the feet are a little behind the ground. Whoever falls has to find the ground within this step.
        let below = if self.stood { 1.5 * self.size.gap() } else { (-now.y * STEP).max(0.0) + 0.02 };
        self.ground = if self.jumps { None } else { self.look_down(world, place, feet, below, walk) };
        let carried = self.ground.and_then(|ground| {
            let body = world.rapier.bodies.get(world.rapier.colliders.get(ground.collider)?.parent()?)?;
            Some(from(body.velocity_at_point(vector(ground.point))))
        });
        if self.ground.is_some() {
            self.carried = carried.unwrap_or_default();
        }

        let flat = |v: Vec3| vec2(v.x, v.z);
        let grip = match &self.ground {
            Some(_) => ON_GROUND,
            None if walk == Vec2::ZERO => IDLE_IN_AIR,
            None => IN_AIR,
        };
        // In the air it still has the speed of what it jumped from.
        let missing = flat(self.carried) + walk - flat(now);
        let next = self.along_walls(world, place, flat(now) + missing.clamp_length_max(grip * STEP));
        let up = match &self.ground {
            Some(ground) => {
                let along = next - flat(self.carried);
                let slope = -(ground.normal.x * along.x + ground.normal.z * along.y) / ground.normal.y;
                let lift = ((ground.height - feet) * LIFT / STEP).clamp(-LIFT_SPEED, LIFT_SPEED);
                self.carried.y + slope + lift
            }
            None => now.y,
        };
        self.velocity = vec3(next.x, up, next.y);
    }

    /// Without the part of a speed that goes into a wall. The round end of a capsule would climb every edge if it were
    /// pushed against it.
    fn along_walls(&self, world: &World, place: Vec3, mut speed: Vec2) -> Vec2 {
        let Some(me) = world.rapier.bodies.get(self.body).and_then(|b| b.colliders().first()) else { return speed };
        for pair in world.rapier.narrow_phase.contact_pairs_with(*me) {
            let (other, side) = if pair.collider1 == *me { (pair.collider2, -1.0) } else { (pair.collider1, 1.0) };
            let other = world.rapier.colliders.get(other).and_then(|c| c.parent());
            let other = other.and_then(|b| world.rapier.bodies.get(b));
            // What is free can be pushed away.
            if other.is_some_and(|b| b.is_dynamic()) {
                continue;
            }
            for wall in pair.manifolds() {
                let normal = from(wall.data.normal) * side;
                if normal.y.abs() >= STEEP || wall.data.solver_contacts.is_empty() {
                    continue;
                }
                let away = vec2(normal.x, normal.z).normalize_or_zero();
                let moves = other.map_or(Vec3::ZERO, |b| from(b.velocity_at_point(vector(place))));
                let into = (speed - vec2(moves.x, moves.z)).dot(away);
                speed -= away * into.min(0.0);
            }
        }
        speed
    }

    /// The highest ground that can carry it, not higher than a stair above the feet and not deeper than `below`.
    fn look_down(&self, world: &World, place: Vec3, feet: f32, below: f32, walk: Vec2) -> Option<Ground> {
        let (gap, radius) = (self.size.gap(), self.size.radius());
        let filter = r::QueryFilter { exclude_rigid_body: Some(self.body), ..only(SOLID) };
        let pipeline = world.rapier.query_pipeline_with_filter(filter);
        // From inside of the capsule, or a floor could be above the start.
        let high = gap + radius;
        let ray = |off: Vec2| {
            let start = vec3(place.x + off.x, feet + high, place.z + off.y);
            let ray = r::Ray::new(vector(start), vector(Vec3::NEG_Y));
            let (collider, hit) = pipeline.cast_ray_and_get_normal(&ray, high + below, true)?;
            let normal = from(hit.normal);
            if hit.time_of_impact <= 0.0 || normal.y < STEEP {
                return None;
            }
            let point = start + Vec3::NEG_Y * hit.time_of_impact;
            // Slopes are measured where the character is, not where the ray is.
            let height = point.y + (normal.x * off.x + normal.z * off.y) / normal.y;
            Some(Ground { collider, height, point, normal })
        };
        let higher = |a: Option<Ground>, b: Option<Ground>| match (a, b) {
            (Some(a), Some(b)) => Some(if b.height > a.height + 1e-3 { b } else { a }),
            (a, b) => a.or(b),
        };
        let ahead = if walk == Vec2::ZERO { None } else { ray(walk.normalize() * radius * 0.6) };
        higher(ray(Vec2::ZERO), ahead).or_else(|| {
            // It stands on an edge, or over a gap.
            let around = [Vec2::X, Vec2::Y, Vec2::NEG_X, Vec2::NEG_Y].map(|side| ray(side * radius * 0.7));
            around.into_iter().fold(None, higher)
        })
    }

    /// Does what was decided.
    pub fn act(&mut self, world: &mut r::PhysicsWorld, heard: &mut Vec<Touching>) {
        let Some(body) = world.bodies.get_mut(self.body) else { return };
        let me = Owner::from_data(body.user_data);
        let falls = from(body.linvel());
        // On the ground, the speed is exactly what was decided.
        let gravity = if self.ground.is_some() { 0.0 } else { 1.0 };
        if body.gravity_scale() != gravity {
            body.set_gravity_scale(gravity, false);
        }
        body.set_linvel(vector(self.velocity), true);
        let weight = body.mass() * GRAVITY * STEP;

        let touches = self.ground.map(|ground| {
            let owner = world.colliders.get(ground.collider).and_then(|c| Owner::from_data(c.user_data));
            (ground.collider, owner)
        });
        if touches.map(|t| t.0) != self.touches.map(|t| t.0) {
            let mut tell = |other: Option<Owner>, begins: bool, ground: Option<&Ground>| {
                heard.push(Touching {
                    sides: [me, other],
                    begins,
                    speed: if begins { (self.carried.y - falls.y).max(0.0) } else { 0.0 },
                    point: ground.map_or(Vec3::ZERO, |g| g.point),
                    normal: ground.map_or(Vec3::ZERO, |g| g.normal),
                });
            };
            if let Some((_, old)) = self.touches {
                tell(old, false, None);
            }
            if let Some((_, new)) = touches {
                tell(new, true, self.ground.as_ref());
            }
            self.touches = touches;
        }

        // Its weight lies on what it stands on, but light things are not thrown away by it.
        if let Some(ground) = &self.ground
            && let Some(below) = world.colliders.get(ground.collider).and_then(|c| c.parent())
            && let Some(below) = world.bodies.get_mut(below)
            && below.is_dynamic()
        {
            let push = weight.min(below.mass() * GRAVITY * STEP * 4.0);
            below.apply_impulse_at_point(vector(Vec3::NEG_Y * push), vector(ground.point), true);
        }
        self.stood = self.ground.is_some();
    }

    /// What a game sees. On the ground, climbing a stair is not a jump.
    pub fn shown(&self, mut motion: crate::world::Motion) -> crate::world::Motion {
        motion.turn = Quat::IDENTITY;
        if self.stood {
            motion.velocity.y = self.carried.y;
        }
        motion
    }
}
