//! Everything solid, in the hands of Rapier. No type of Rapier leaves this crate, and only this file, `forms.rs` and
//! `walk.rs` use any.

use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};

use glam::{IVec3, Quat, Vec3};
use rapier3d::math::{Pose, Vector};
use rapier3d::parry::query::ShapeCastOptions;
use rapier3d::parry::shape::{Ball, SharedShape};
use rapier3d::prelude as r;
use runtime::RowId;
use scenery::Solid;

use crate::forms::{self, Shape, Stature, vector};
use crate::pool;
use crate::walk::Walker;

/// Length of a step in seconds.
pub(crate) const STEP: f32 = 1.0 / crate::STEPS as f32;
/// Of things without a mass of their own, in kilograms for a cubic metre. They would float.
const DENSITY: f32 = 500.0;
/// Rolling things come to rest some time, although nothing here is soft.
const ROLLING: f32 = 0.4;
/// Neighbouring things of the scenery become one, in cubes with this side in metres. Larger things stay alone.
const CELL: f32 = 32.0;

/// Whose body it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Owner {
    /// Place of the table in the description.
    pub table: u32,
    pub row: RowId,
}

impl Owner {
    fn to_data(self) -> u128 {
        u128::from(self.table + 1) << 64 | u128::from(self.row.0)
    }
    /// `None` for scenery.
    pub fn from_data(data: u128) -> Option<Owner> {
        let table = ((data >> 64) as u32).checked_sub(1)?;
        Some(Owner { table, row: RowId(data as u64) })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Rests,
    Moved,
    Free,
    Character,
    Zone,
}

/// Around which axes a body can turn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Turns {
    Never,
    Upright,
    Freely,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Motion {
    pub place: Vec3,
    pub turn: Quat,
    pub velocity: Vec3,
    pub spin: Vec3,
}

/// What a body is like besides its form and motion.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Stuff {
    /// `None` leaves it to the size.
    pub mass: Option<f32>,
    pub friction: f32,
    pub bounce: f32,
    /// Does somebody want to know what it touches?
    pub touch: bool,
}

/// How a body can be found again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Body {
    handle: r::RigidBodyHandle,
    walker: Option<u32>,
}

/// Something began or stopped touching something else. `None` is scenery.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Touching {
    pub sides: [Option<Owner>; 2],
    pub begins: bool,
    pub speed: f32,
    pub point: Vec3,
    /// From the second to the first.
    pub normal: Vec3,
}

/// The first thing on a way.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Struck {
    pub owner: Option<Owner>,
    pub distance: f32,
    pub point: Vec3,
    /// Zero if the way begins inside of it.
    pub normal: Vec3,
}

// Which things notice each other.
pub(crate) const SCENERY: r::Group = r::Group::GROUP_1;
const RESTS: r::Group = r::Group::GROUP_2;
const MOVED: r::Group = r::Group::GROUP_3;
const FREE: r::Group = r::Group::GROUP_4;
/// The part of a character that collides. It ends above the ground, see `walk.rs`.
const CHARACTER: r::Group = r::Group::GROUP_5;
/// All of a character, for zones and questions.
const WHOLE: r::Group = r::Group::GROUP_6;
const ZONE: r::Group = r::Group::GROUP_7;
/// Everything that stops a ray.
pub(crate) const SOLID: r::Group = WALLS.union(FREE).union(WHOLE);
/// What does not move by itself.
pub(crate) const WALLS: r::Group = SCENERY.union(RESTS).union(MOVED);

fn groups(member: r::Group, notices: r::Group) -> r::InteractionGroups {
    r::InteractionGroups::new(member, notices, r::InteractionTestMode::And)
}

/// For questions about things of these groups.
pub(crate) fn only(which: r::Group) -> r::QueryFilter<'static> {
    r::QueryFilter::from(groups(r::Group::ALL, which))
}

pub(crate) struct World {
    pub(crate) rapier: r::PhysicsWorld,
    /// The same numbers point to the same characters as long as they exist.
    walkers: Vec<Option<Walker>>,
    free_walkers: Vec<u32>,
    heard: Mutex<Vec<Touching>>,
    /// Owners of what was removed since the last step, because the end of a touch comes later.
    gone: HashMap<r::ColliderHandle, Option<Owner>>,
    /// What was awake after the last steps, and is now.
    awake: Vec<r::RigidBodyHandle>,
    awake_before: Vec<r::RigidBodyHandle>,
    pub(crate) scenery: usize,
}

struct Listener<'a> {
    heard: &'a Mutex<Vec<Touching>>,
    gone: &'a HashMap<r::ColliderHandle, Option<Owner>>,
}

impl r::EventHandler for Listener<'_> {
    fn handle_collision_event(
        &self,
        bodies: &r::RigidBodySet,
        colliders: &r::ColliderSet,
        event: r::CollisionEvent,
        pair: Option<&r::ContactPair>,
    ) {
        let owner = |handle: r::ColliderHandle| match colliders.get(handle) {
            Some(collider) => Owner::from_data(collider.user_data),
            None => self.gone.get(&handle).copied().flatten(),
        };
        let mut touching = Touching {
            sides: [event.collider1(), event.collider2()].map(owner),
            begins: event.started(),
            speed: 0.0,
            point: Vec3::ZERO,
            normal: Vec3::ZERO,
        };
        if touching.begins
            && let Some(pair) = pair
            && let Some((manifold, contact)) = pair.find_deepest_contact()
            && let Some(first) = colliders.get(pair.collider1)
        {
            let place = manifold.subshape_pos1().map_or(*first.position(), |part| first.position() * *part);
            let point = place * contact.local_p1;
            let speed = |collider: r::ColliderHandle| {
                let body = colliders.get(collider).and_then(|c| c.parent()).and_then(|b| bodies.get(b));
                body.map_or(Vector::ZERO, |b| b.velocity_at_point(point))
            };
            // Points from the first to the second.
            let normal = manifold.data.normal;
            touching.speed = (speed(pair.collider1) - speed(pair.collider2)).dot(normal).max(0.0);
            touching.point = from(point);
            touching.normal = if pair.collider1 == event.collider1() { -from(normal) } else { from(normal) };
        }
        self.heard.lock().unwrap_or_else(PoisonError::into_inner).push(touching);
    }

    fn handle_contact_force_event(
        &self,
        _: r::Real,
        _: &r::RigidBodySet,
        _: &r::ColliderSet,
        _: &r::ContactPair,
        _: r::Real,
    ) {
    }

    fn handle_soft_body_tear_event(&self, _: &r::SoftBodySet, _: &r::SoftBodyTearEvent) {}
}

pub(crate) fn from(v: Vector) -> Vec3 {
    Vec3::new(v.x, v.y, v.z)
}

fn motion(body: &r::RigidBody) -> Motion {
    let turn = body.rotation();
    Motion {
        place: from(body.translation()),
        turn: Quat::from_xyzw(turn.x, turn.y, turn.z, turn.w),
        velocity: from(body.linvel()),
        spin: from(body.angvel()),
    }
}

impl World {
    /// `threads` is how many of them work on a step. The results do not depend on it.
    pub fn new(scenery: &[Solid], threads: usize) -> World {
        let mut rapier = r::PhysicsWorld::new();
        rapier.integration_parameters.dt = STEP;
        // Without a pool of its own, Rapier would take one with a thread for every processor. If the system has no
        // threads left, the game goes on with that one.
        let _ = rapier.physics_pipeline.configure_thread_pool(threads.max(1));
        let mut world = World {
            rapier,
            walkers: Vec::new(),
            free_walkers: Vec::new(),
            heard: Mutex::default(),
            gone: HashMap::new(),
            awake: Vec::new(),
            awake_before: Vec::new(),
            scenery: 0,
        };
        world.add_scenery(scenery);
        world
    }

    /// Each collider of its own would need several times the memory.
    fn add_scenery(&mut self, solids: &[Solid]) {
        let mut cells: HashMap<(IVec3, u32, u32), usize> = HashMap::new();
        let mut parts: Vec<(Vec3, Vec<(Pose, SharedShape)>)> = Vec::new();
        let mut materials = Vec::new();
        for solid in solids {
            let Some(shape) = forms::simple(solid.form, solid.scale) else { continue };
            let cell = (solid.at / CELL).round().as_ivec3();
            let friction = solid.friction.clamp(0., 1.);
            let bounce = solid.bounce.clamp(0., 1.);
            let cell = (cell, friction.to_bits(), bounce.to_bits());
            let alone = solid.scale.max_element() > CELL;
            let place = if alone { parts.len() } else { *cells.entry(cell).or_insert(parts.len()) };
            if place == parts.len() {
                parts.push((if alone { solid.at } else { cell.0.as_vec3() * CELL }, Vec::new()));
                materials.push((friction, bounce));
            }
            let (middle, part) = &mut parts[place];
            part.push((forms::pose(solid.at - *middle, solid.turn), shape));
            self.scenery += 1;
        }
        for ((middle, mut part), (friction, bounce)) in parts.into_iter().zip(materials) {
            let (mut at, mut shape) = (Pose::IDENTITY, None);
            if part.len() == 1 {
                (at, shape) = part.pop().map(|(at, shape)| (at, Some(shape))).unwrap_or_default();
            }
            let shape = shape.unwrap_or_else(|| SharedShape::compound(part));
            let collider = r::ColliderBuilder::new(shape)
                .position(forms::pose(middle, Quat::IDENTITY) * at)
                .collision_groups(groups(SCENERY, FREE | CHARACTER));
            self.rapier.insert_collider(rules(collider).friction(friction).restitution(bounce), None);
        }
    }

    pub fn add(&mut self, owner: Owner, kind: Kind, form: Form, turns: Turns, motion: Motion, stuff: Stuff) -> Body {
        let builder = match kind {
            Kind::Rests | Kind::Zone => r::RigidBodyBuilder::fixed(),
            Kind::Moved => r::RigidBodyBuilder::kinematic_position_based(),
            Kind::Free => r::RigidBodyBuilder::dynamic().angular_damping(ROLLING),
            Kind::Character => r::RigidBodyBuilder::dynamic().can_sleep(false),
        };
        // Characters are always upright, also if the game turns their picture.
        let is_person = kind == Kind::Character;
        let (turns, turn) = if is_person { (Turns::Never, Quat::IDENTITY) } else { (turns, motion.turn) };
        let locked = match turns {
            Turns::Freely => r::LockedAxes::empty(),
            Turns::Upright => r::LockedAxes::ROTATION_LOCKED_X | r::LockedAxes::ROTATION_LOCKED_Z,
            Turns::Never => r::LockedAxes::ROTATION_LOCKED,
        };
        let mut body = builder.locked_axes(locked).pose(forms::pose(motion.place, turn));
        if matches!(kind, Kind::Free | Kind::Character) {
            body = body.linvel(vector(motion.velocity)).angvel(vector(motion.spin));
        }
        let handle = self.rapier.insert_body(body.user_data(owner.to_data()));

        let mut walker = None;
        let mut collider = |shape: Shape, member: r::Group, notices: r::Group, sensor: bool| {
            let mut c = rules(r::ColliderBuilder::new(shape.shape))
                .position(forms::pose(shape.middle, Quat::IDENTITY))
                .collision_groups(groups(member, notices))
                .sensor(sensor)
                .user_data(owner.to_data());
            if sensor {
                c = c.active_collision_types(r::ActiveCollisionTypes::all()).density(0.0);
            }
            self.rapier.insert_collider(c, Some(handle));
        };
        match form {
            Form::Solid(shape) => match kind {
                Kind::Rests => collider(shape, RESTS, FREE | CHARACTER, false),
                Kind::Moved => collider(shape, MOVED, FREE | CHARACTER | ZONE, false),
                Kind::Zone => collider(shape, ZONE, MOVED | FREE | WHOLE, true),
                Kind::Free | Kind::Character => {
                    collider(shape, FREE, SCENERY | RESTS | MOVED | FREE | CHARACTER | ZONE, false);
                }
            },
            Form::Person(size) => {
                let (body, whole) = Walker::shapes(size);
                collider(body, CHARACTER, SCENERY | RESTS | MOVED | FREE | CHARACTER, false);
                collider(whole, WHOLE, ZONE, true);
                let new = Some(Walker::new(handle, size));
                walker = Some(match self.free_walkers.pop() {
                    Some(place) => {
                        self.walkers[place as usize] = new;
                        place
                    }
                    None => {
                        self.walkers.push(new);
                        self.walkers.len() as u32 - 1
                    }
                });
            }
        }
        let body = Body { handle, walker };
        self.set_stuff(body, stuff);
        body
    }

    pub fn remove(&mut self, body: Body) {
        if let Some(rigid) = self.rapier.bodies.get(body.handle) {
            for collider in rigid.colliders() {
                let owner = self.rapier.colliders.get(*collider).and_then(|c| Owner::from_data(c.user_data));
                self.gone.insert(*collider, owner);
            }
        }
        self.rapier.remove_body(body.handle);
        if let Some(place) = body.walker {
            self.walkers[place as usize] = None;
            self.free_walkers.push(place);
        }
    }

    pub fn set_stuff(&mut self, body: Body, stuff: Stuff) {
        let Some(rigid) = self.rapier.bodies.get(body.handle) else { return };
        let events = if stuff.touch { r::ActiveEvents::COLLISION_EVENTS } else { r::ActiveEvents::empty() };
        for handle in rigid.colliders() {
            let Some(collider) = self.rapier.colliders.get_mut(*handle) else { continue };
            collider.set_active_events(events);
            if collider.is_sensor() {
                continue;
            }
            // A character that rubs against walls would hang there.
            collider.set_friction(if body.walker.is_some() { 0.0 } else { stuff.friction });
            collider.set_restitution(if body.walker.is_some() { 0.0 } else { stuff.bounce });
            match stuff.mass {
                Some(mass) => collider.set_mass(mass),
                None => collider.set_density(DENSITY),
            }
        }
    }

    pub fn motion(&self, body: Body) -> Option<Motion> {
        self.rapier.bodies.get(body.handle).map(motion)
    }

    /// Puts a body somewhere else at once.
    pub fn put(&mut self, body: Body, place: Vec3, turn: Quat) {
        let turn = if body.walker.is_some() { Quat::IDENTITY } else { turn };
        if let Some(rigid) = self.rapier.bodies.get_mut(body.handle) {
            rigid.set_position(forms::pose(place, turn), true);
        }
    }

    /// Moves a body of the kind `Moved` there within the next step.
    pub fn carry(&mut self, body: Body, place: Vec3, turn: Quat) {
        if let Some(rigid) = self.rapier.bodies.get_mut(body.handle) {
            rigid.wake_up(true);
            rigid.set_next_kinematic_position(forms::pose(place, turn));
        }
    }

    pub fn set_velocity(&mut self, body: Body, velocity: Vec3) {
        if let Some(rigid) = self.rapier.bodies.get_mut(body.handle) {
            rigid.set_linvel(vector(velocity), true);
        }
    }

    pub fn set_spin(&mut self, body: Body, spin: Vec3) {
        if let Some(rigid) = self.rapier.bodies.get_mut(body.handle) {
            rigid.set_angvel(vector(spin), true);
        }
    }

    /// The character that belongs to a body.
    pub fn walker(&mut self, body: Body) -> Option<&mut Walker> {
        self.walkers.get_mut(body.walker? as usize)?.as_mut()
    }

    /// Takes over what was added and removed, without letting time pass.
    pub fn settle(&mut self) {
        self.rapier.integration_parameters.dt = 0.0;
        self.turn_wheels();
        self.rapier.integration_parameters.dt = STEP;
    }

    pub fn step(&mut self) {
        self.lead_walkers();
        self.turn_wheels();
    }

    fn turn_wheels(&mut self) {
        let listener = Listener { heard: &self.heard, gone: &self.gone };
        let rapier = &mut self.rapier;
        match rapier.physics_pipeline.thread_pool() {
            Some(pool) if pool.current_num_threads() > 1 => {
                pool::run(&pool, || rapier.step_with_events(&(), &listener))
            }
            _ => rapier.step_with_events(&(), &listener),
        }
        self.gone.clear();
    }

    /// Lets every character stand, walk or fall. Everybody decides before anybody moves.
    fn lead_walkers(&mut self) {
        if self.walkers.len() == self.free_walkers.len() {
            return;
        }
        let mut walkers = std::mem::take(&mut self.walkers);
        for walker in walkers.iter_mut().flatten() {
            walker.decide(self);
        }
        let heard = self.heard.get_mut().unwrap_or_else(PoisonError::into_inner);
        for walker in walkers.iter_mut().flatten() {
            walker.act(&mut self.rapier, heard);
        }
        self.walkers = walkers;
    }

    /// Shows every body that may have moved since the last call.
    pub fn moved(&mut self, mut each: impl FnMut(Owner, &Motion, Option<bool>)) {
        std::mem::swap(&mut self.awake, &mut self.awake_before);
        self.awake.clear();
        self.awake.extend(self.rapier.islands.active_bodies());
        let bodies = &self.rapier.bodies;
        let slept = self.awake_before.iter().filter(|h| bodies.get(**h).is_some_and(r::RigidBody::is_sleeping));
        for body in slept.chain(&self.awake).filter_map(|h| bodies.get(*h)) {
            let Some(owner) = Owner::from_data(body.user_data) else { continue };
            each(owner, &motion(body), None);
        }
        for walker in self.walkers.iter().flatten() {
            let Some(body) = bodies.get(walker.body) else { continue };
            let Some(owner) = Owner::from_data(body.user_data) else { continue };
            each(owner, &walker.shown(motion(body)), Some(walker.stands()));
        }
    }

    pub fn awake(&self) -> usize {
        self.awake.len()
    }

    /// Everything that happened since the last call, in its order.
    pub fn take_touches(&mut self, each: impl FnMut(Touching)) {
        self.heard.get_mut().unwrap_or_else(PoisonError::into_inner).drain(..).for_each(each);
    }

    /// The broken ones among all bodies. Rapier has stopped them.
    pub fn broken(&self) -> impl Iterator<Item = Owner> + '_ {
        let all = self.rapier.quarantine().bodies().iter();
        all.filter_map(|h| self.rapier.bodies.get(*h)).filter_map(|b| Owner::from_data(b.user_data))
    }

    /// The first of these things on a way. `radius` 0 is a ray.
    pub fn cast(&self, start: Vec3, way: Vec3, radius: f32, which: r::Group, except: Option<Body>) -> Option<Struck> {
        let filter = r::QueryFilter { exclude_rigid_body: except.map(|b| b.handle), ..only(which) };
        let world = self.rapier.query_pipeline_with_filter(filter);
        // Without a way, it is a question about the start.
        let length = way.length().max(1e-5);
        let ahead = way.try_normalize().unwrap_or(Vec3::NEG_Y);
        let (handle, distance, point, normal) = if radius > 0.0 {
            let options = ShapeCastOptions::with_max_time_of_impact(length);
            let at = forms::pose(start, Quat::IDENTITY);
            let (handle, hit) = world.cast_shape(&at, vector(ahead), &Ball::new(radius), options)?;
            (handle, hit.time_of_impact, from(hit.witness1), from(hit.normal1))
        } else {
            let ray = r::Ray::new(vector(start), vector(ahead));
            let (handle, hit) = world.cast_ray_and_get_normal(&ray, length, true)?;
            (handle, hit.time_of_impact, start + ahead * hit.time_of_impact, from(hit.normal))
        };
        let owner = self.rapier.colliders.get(handle).and_then(|c| Owner::from_data(c.user_data));
        let inside = distance <= 0.0 || !normal.is_finite();
        let (point, normal) = if inside { (start, Vec3::ZERO) } else { (point, normal.normalize_or_zero()) };
        Some(Struck { owner, distance, point, normal })
    }

    /// Calls `each` with every row that touches a ball, and its distance from the centre. Looks at no more than
    /// `budget` things, and returns whether that was enough.
    pub fn near(&self, centre: Vec3, radius: f32, budget: &mut usize, mut each: impl FnMut(f32, Owner)) -> bool {
        let world = self.rapier.query_pipeline_with_filter(only(RESTS | MOVED | FREE | WHOLE));
        let ball = Ball::new(radius);
        for (_, collider) in world.intersect_shape(forms::pose(centre, Quat::IDENTITY), &ball) {
            let Some(left) = budget.checked_sub(1) else { return false };
            *budget = left;
            if let Some(owner) = Owner::from_data(collider.user_data) {
                each(collider.shape().distance_to_point(collider.position(), vector(centre), true), owner);
            }
        }
        true
    }
}

/// The form of a body: what the look says, or a character of this size.
pub(crate) enum Form {
    Solid(Shape),
    Person(Stature),
}

/// What happens where two different things meet. Ice is slippery for everybody, and a rubber ball jumps on every
/// ground.
fn rules(collider: r::ColliderBuilder) -> r::ColliderBuilder {
    let (friction, bounce) = (r::CoefficientCombineRule::Min, r::CoefficientCombineRule::Max);
    collider.friction_combine_rule(friction).restitution_combine_rule(bounce)
}
