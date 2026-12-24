//! Where the camera is. A game says which row it follows, and the player says where it looks. Both together become a
//! camera for every picture, see `contracts/docs/game-interface.md`, "Cameras and words".

use bytemuck::{AnyBitPattern, try_pod_read_unaligned};
use game_interface::{RowId, description::Role, usual};
use glam::{Quat, Vec3};
use renderer::{Camera, Position};
use runtime::{Table, Tables, Values};

/// A camera is never further away from what it looks at, in metres.
const FURTHEST: f32 = 1000.0;
/// It keeps this distance from walls. The corners of a picture are a little closer than its middle.
const RADIUS: f32 = 0.25;
/// Closer than this, it would be inside of the figure that it follows.
const INSIDE: f32 = 0.9;
/// When a wall is gone, the camera goes back by this part of the way in every second, like a spring.
const BACK: f32 = 4.0;

/// How much of a way is free, from 0 to 1: `start, way, radius, past`, see `Physics::free_part`.
pub type Free<'a> = &'a dyn Fn(Vec3, Vec3, f32, (u32, RowId)) -> f32;

/// Follows a row of the game.
#[derive(Clone, Copy)]
pub struct Eye {
    /// Without a game that says something, somebody else decides.
    fixed: Camera,
    /// `None` if the game has no camera for this player.
    follow: Option<Follow>,
    /// Where the player looked in the last picture.
    look: [f32; 2],
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Follow {
    table: u32,
    row: RowId,
    /// Changes when the row jumps.
    jump: u64,
    /// What the camera looks at, at the last two ticks.
    from: Vec3,
    to: Vec3,
    /// The same, of the distance from there.
    far_from: f32,
    far_to: f32,
}

impl Follow {
    /// Only this part of the distance is free.
    fn with_room(self, part: f32) -> Follow {
        let far = self.far_to * part;
        Follow { far_from: far, far_to: far, ..self }
    }

    /// Goes on from where the camera was before. `step` is the part of the way that it goes back in one tick.
    fn after(self, old: Option<Follow>, step: f32) -> Follow {
        let Some(old) = old.filter(|old| (old.table, old.row, old.jump) == (self.table, self.row, self.jump)) else {
            return self;
        };
        let next = Follow { from: old.to, ..self };
        if old.far_to >= self.far_to {
            // At once, or there would be a wall in the picture.
            return next;
        }
        Follow { far_from: old.far_to, far_to: old.far_to + (self.far_to - old.far_to) * step.min(1.0), ..next }
    }
}

fn read<T: AnyBitPattern>(values: Option<Values<'_>>, row: usize) -> Option<T> {
    values?.get(row).and_then(|bytes| try_pod_read_unaligned(bytes).ok())
}

impl Eye {
    pub fn new(look: [f32; 2], fixed: Camera) -> Eye {
        Eye { fixed, follow: None, look }
    }

    /// Looks at the game after a tick. Between two of them, a camera does not ask what is in its way.
    pub fn update(&mut self, tables: &Tables<'_>, player: u32, free: Free<'_>) {
        let next = tables.iter().find_map(|table| camera_of(&table, tables, player, free));
        let back = rotation(self.look) * Vec3::Z;
        self.follow = next.map(|next| {
            let part = free(next.to, back * next.far_to, RADIUS, (next.table, next.row));
            next.with_room(part).after(self.follow, BACK / tables.ticks().max(1) as f32)
        });
    }

    /// The row through whose eyes the player looks, with the number of its table. It must not be in the picture.
    pub fn inside(&self) -> Option<(u32, RowId)> {
        self.follow.filter(|follow| follow.far_to < INSIDE).map(|follow| (follow.table, follow.row))
    }

    /// Where the player hears from: the place that the camera looks at, so that what is close to their figure is close
    /// to them. Left and right are those of the picture.
    pub fn ear(&self) -> (Vec3, Quat) {
        match self.follow {
            Some(follow) => (follow.to, rotation(self.look)),
            None => (self.fixed.position.metres().as_vec3(), self.fixed.rotation),
        }
    }

    /// The camera for a picture. `blend` says how far it is between the last two ticks, and `look` where the player
    /// looks: angle around y, and angle up.
    pub fn camera(&mut self, look: [f32; 2], blend: f32) -> Camera {
        self.look = look;
        let Some(Follow { from, to, far_from, far_to, .. }) = self.follow else { return self.fixed };
        let rotation = rotation(look);
        let place = from.lerp(to, blend) + rotation * Vec3::Z * (far_from + (far_to - far_from) * blend);
        Camera { rotation, ..Camera::new(Position::near(place).unwrap_or_default()) }
    }
}

fn rotation([angle, up]: [f32; 2]) -> Quat {
    Quat::from_rotation_y(angle) * Quat::from_rotation_x(up)
}

fn values<'a>(table: &Table<'a>, role: Role) -> Option<Values<'a>> {
    table.with_role(role).map(|column| column.values)
}

/// The first camera of this table that belongs to the player.
fn camera_of(table: &Table<'_>, tables: &Tables<'_>, player: u32, free: Free<'_>) -> Option<Follow> {
    let follow = table.with_role(Role::Follow)?;
    let whose = values(table, Role::Player);
    let row = (0..table.rows()).find(|row| whose.is_none() || read(whose, *row) == Some(player))?;
    let id: RowId = read(Some(follow.values), row)?;

    let target = tables.iter().find(|t| t.info.number == follow.info.of)?;
    let at = target.ids().iter().position(|other| *other == id)?;
    let place: [f32; 3] = read(values(&target, Role::Position), at)?;
    let eye = read(values(table, Role::Eye), row).unwrap_or(usual::EYE);
    let distance = read(values(table, Role::Distance), row).unwrap_or(usual::DISTANCE);
    let mut jump = [0; 8];
    if let Some(bytes) = values(&target, Role::Jump).and_then(|v| v.get(at)) {
        jump[..bytes.len().min(8)].copy_from_slice(&bytes[..bytes.len().min(8)]);
    }
    let (place, eye) = (Vec3::from(place), Vec3::from(eye));
    let far = if distance.is_finite() { distance.clamp(0.0, FURTHEST) } else { usual::DISTANCE };
    // A point above a head can be in a ceiling. Half of the way to it is in the figure, so nothing else is there.
    let part = free(place + eye / 2.0, eye / 2.0, RADIUS, (follow.info.of, id));
    let to = place + eye * (1.0 + part) / 2.0;
    let jump = u64::from_le_bytes(jump);
    to.is_finite().then_some(Follow { table: follow.info.of, row: id, jump, from: to, to, far_from: far, far_to: far })
}

#[cfg(test)]
mod tests {
    use super::*;

    const STILL: Follow =
        Follow { table: 1, row: RowId::NONE, jump: 0, from: Vec3::ZERO, to: Vec3::ZERO, far_from: 5.0, far_to: 5.0 };

    #[test]
    fn a_wall_brings_the_camera_closer_at_once_and_lets_it_go_slowly() {
        let near = STILL.with_room(0.2).after(Some(STILL), 0.1);
        assert_eq!((near.far_from, near.far_to), (1.0, 1.0));
        let first = STILL.after(Some(near), 0.1);
        assert_eq!((first.far_from, first.far_to), (1.0, 1.4));
        let mut last = first;
        for _ in 0..60 {
            let next = STILL.after(Some(last), 0.1);
            assert!(next.far_from == last.far_to && next.far_to > last.far_to);
            last = next;
        }
        assert!(last.far_to > 4.9 && last.far_to < 5.0);
        // A game that ticks rarely.
        assert_eq!(STILL.after(Some(near), 4.0).far_to, 5.0);
    }

    #[test]
    fn a_jump_takes_the_camera_with_it() {
        let there = Follow { to: Vec3::X, from: Vec3::X, ..STILL };
        assert_eq!(there.after(Some(STILL), 0.1).from, Vec3::ZERO);
        let jumped = Follow { jump: 1, ..there };
        assert_eq!(jumped.after(Some(STILL.with_room(0.1)), 0.1), jumped);
    }

    #[test]
    fn whoever_looks_through_eyes_does_not_see_the_head() {
        let mut eye = Eye::new([0.0; 2], Camera::new(Position::default()));
        for (part, inside) in [(1.0, false), (0.1, true)] {
            eye.follow = Some(STILL.with_room(part));
            assert_eq!(eye.inside(), inside.then_some((1, RowId::NONE)));
        }
    }
}
