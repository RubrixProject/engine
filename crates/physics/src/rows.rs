//! What the rows of a game say about bodies. `contracts/docs/game-interface.md`, "Bodies", says what the columns mean.

use bytemuck::{AnyBitPattern, Pod, Zeroable, bytes_of, cast_slice, try_pod_read_unaligned};
use game_interface::description::{Kind as Of, Role};
use game_interface::{bodies, looks, usual};
use glam::{Quat, Vec3};
use runtime::{Column, Table, Values};

use crate::forms;
use crate::world::{Form, Kind, Motion, Stuff, Turns};

/// Nothing solid is further from the middle, in metres. Numbers are exact to a millimetre here.
pub const FAR: f32 = 16_000.0;
/// Smallest and largest scale of a body.
pub const SIZES: std::ops::RangeInclusive<f32> = 0.01..=4_000.0;
/// Largest scale of a body that moves by itself.
pub const LARGEST_FREE: f32 = 100.0;
/// Heaviest body, in kilograms.
pub const HEAVIEST: f32 = 1e7;
/// Metres per second. Nothing gets faster by itself, either.
pub const FASTEST: f32 = 400.0;
/// Radians per second.
pub const FASTEST_SPIN: f32 = 40.0;

/// Everything that one row says, as bits, so that comparing is cheap and exact. Values without a column stay as they
/// are, so nobody takes them for a change.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Pod, Zeroable)]
pub(crate) struct Row {
    /// What gives the body its form.
    pub solid: u64,
    pub jump: u64,
    pub place: [u32; 3],
    /// Four numbers, or one angle.
    pub turn: [u32; 4],
    pub scale: [u32; 3],
    pub velocity: [u32; 3],
    pub spin: [u32; 3],
    pub walk: [u32; 3],
    pub mass: u32,
    pub friction: u32,
    pub bounce: u32,
    pub body: u8,
    pub touch: u8,
    pub ground: u8,
    pub reserved: [u8; 5],
}

const ONE: u32 = 1f32.to_bits();

impl Row {
    /// Before anybody has looked at it.
    pub const NEW: Row = Row {
        solid: looks::BLOCK,
        jump: 0,
        place: [0; 3],
        turn: [0, 0, 0, ONE],
        scale: [ONE; 3],
        velocity: [0; 3],
        spin: [0; 3],
        walk: [0; 3],
        mass: 0,
        friction: usual::FRICTION.to_bits(),
        bounce: 0,
        body: bodies::NONE,
        touch: 0,
        ground: 0,
        reserved: [0; 5],
    };
}

pub(crate) fn numbers<const N: usize>(bits: [u32; N]) -> [f32; N] {
    bits.map(f32::from_bits)
}

pub(crate) fn vec3(bits: [u32; 3]) -> Vec3 {
    Vec3::from(numbers(bits))
}

/// Why a row has no body.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u16)]
pub(crate) enum Fault {
    Body = 1,
    Solid = 2,
    Place = 4,
    Turn = 8,
    Scale = 16,
    Mass = 32,
    Surface = 64,
    Broken = 128,
    TooMany = 256,
}

/// The columns of one table that matter for bodies.
pub(crate) struct Columns<'a> {
    pub place: Column<'a>,
    body: Values<'a>,
    solid: Option<Values<'a>>,
    pub turn: Option<Column<'a>>,
    scale: Option<Values<'a>>,
    one_scale: bool,
    pub velocity: Option<Column<'a>>,
    pub spin: Option<Column<'a>>,
    mass: Option<Values<'a>>,
    friction: Option<Values<'a>>,
    bounce: Option<Values<'a>>,
    walk: Option<Values<'a>>,
    pub ground: Option<Column<'a>>,
    touch: Option<Values<'a>>,
    jump: Option<Values<'a>>,
}

/// One value of a column whose kind has exactly this size. The runtime has checked the sizes, so zero is never used.
#[inline]
fn number<T: AnyBitPattern>(values: &Values<'_>, row: usize) -> T {
    values.get(row).and_then(|b| try_pod_read_unaligned(b).ok()).unwrap_or(T::zeroed())
}

impl<'a> Columns<'a> {
    /// `None` if the rows of this table have no bodies.
    pub fn of(table: &Table<'a>) -> Option<Columns<'a>> {
        let values = |role| table.with_role(role).map(|c| c.values);
        Some(Columns {
            place: table.with_role(Role::Position)?,
            body: values(Role::Body)?,
            solid: values(Role::Solid).or(values(Role::Look)),
            turn: table.with_role(Role::Rotation),
            scale: values(Role::Scale),
            one_scale: table.with_role(Role::Scale).is_some_and(|c| c.info.kind == Of::F32),
            velocity: table.with_role(Role::Velocity),
            spin: table.with_role(Role::Spin),
            mass: values(Role::Mass),
            friction: values(Role::Friction),
            bounce: values(Role::Bounce),
            walk: values(Role::Walk),
            ground: table.with_role(Role::Ground),
            touch: values(Role::Touch),
            jump: values(Role::Jump),
        })
    }

    pub fn turn_is_angle(&self) -> bool {
        self.turn.is_some_and(|c| c.info.kind == Of::F32)
    }

    /// `old` is what it said before.
    #[inline]
    pub fn read(&self, row: usize, old: &Row) -> Row {
        let one = |values: &Option<Values<'_>>, or: u32| values.as_ref().map_or(or, |v| number(v, row));
        let three = |values: Option<&Values<'_>>, or: [u32; 3]| values.map_or(or, |v| number(v, row));
        Row {
            body: number(&self.body, row),
            solid: self.solid.as_ref().map_or(old.solid, |v| number(v, row)),
            jump: self.jump.as_ref().map_or(0, |v| {
                let mut all = [0; 8];
                let bytes = v.get(row).unwrap_or_default();
                all.iter_mut().zip(bytes).for_each(|(to, from)| *to = *from);
                u64::from_le_bytes(all)
            }),
            place: number(&self.place.values, row),
            turn: match &self.turn {
                None => old.turn,
                Some(c) if c.info.kind == Of::F32 => [number(&c.values, row), 0, 0, 0],
                Some(c) => number(&c.values, row),
            },
            scale: match &self.scale {
                None => old.scale,
                Some(v) if self.one_scale => [number(v, row); 3],
                Some(v) => number(v, row),
            },
            velocity: three(self.velocity.as_ref().map(|c| &c.values), old.velocity),
            spin: three(self.spin.as_ref().map(|c| &c.values), old.spin),
            walk: three(self.walk.as_ref(), old.walk),
            mass: one(&self.mass, old.mass),
            friction: one(&self.friction, old.friction),
            bounce: one(&self.bounce, old.bounce),
            touch: self.touch.as_ref().map_or(0, |v| number(v, row)),
            ground: self.ground.as_ref().map_or(old.ground, |c| number(&c.values, row)),
            reserved: [0; 5],
        }
    }

    pub fn turns(&self) -> Turns {
        match self.turn {
            None => Turns::Never,
            Some(_) if self.turn_is_angle() => Turns::Upright,
            Some(_) => Turns::Freely,
        }
    }
}

impl Row {
    /// Does this row want a body that is made in another way than that of the old one?
    pub fn is_made_differently(&self, old: &Row) -> bool {
        (self.body, self.solid, self.scale) != (old.body, old.solid, old.scale)
    }

    pub fn kind(&self) -> Result<Option<Kind>, Fault> {
        Ok(Some(match self.body {
            bodies::NONE => return Ok(None),
            bodies::RESTS => Kind::Rests,
            bodies::MOVED => Kind::Moved,
            bodies::FREE => Kind::Free,
            bodies::CHARACTER => Kind::Character,
            bodies::ZONE => Kind::Zone,
            _ => return Err(Fault::Body),
        }))
    }

    pub fn form(&self, kind: Kind) -> Result<Form, Fault> {
        let scale = vec3(self.scale);
        let largest = match kind {
            Kind::Free | Kind::Character => LARGEST_FREE,
            _ => *SIZES.end(),
        };
        // A flat square has no height, so nobody has to give it one.
        let flat = self.solid == looks::PLANE;
        let sizes = numbers(self.scale);
        if !sizes.iter().enumerate().all(|(axis, s)| flat && axis == 1 || (*SIZES.start()..=largest).contains(s)) {
            return Err(Fault::Scale);
        }
        match kind {
            Kind::Character => forms::stature(self.solid, scale).map(Form::Person),
            _ => forms::solid(self.solid, scale).map(Form::Solid),
        }
        .ok_or(Fault::Solid)
    }

    pub fn motion(&self, is_angle: bool) -> Result<Motion, Fault> {
        let place = vec3(self.place);
        if !place.abs().cmple(Vec3::splat(FAR)).all() {
            return Err(Fault::Place);
        }
        let turn = numbers(self.turn);
        let turn = if is_angle {
            if !turn[0].is_finite() {
                return Err(Fault::Turn);
            }
            Quat::from_rotation_y(turn[0])
        } else {
            let length = Quat::from_array(turn).length();
            if !(1e-3..=1e3).contains(&length) {
                return Err(Fault::Turn);
            }
            Quat::from_array(turn) / length
        };
        Ok(Motion { place, turn, velocity: self.velocity(), spin: self.spin() })
    }

    pub fn velocity(&self) -> Vec3 {
        limited(vec3(self.velocity), FASTEST)
    }

    pub fn spin(&self) -> Vec3 {
        limited(vec3(self.spin), FASTEST_SPIN)
    }

    pub fn stuff(&self, kind: Kind) -> Result<Stuff, Fault> {
        let [mass, friction, bounce] = numbers([self.mass, self.friction, self.bounce]);
        // A gram is not much for a thing of a centimetre.
        let usual = if kind == Kind::Character { Some(80.0) } else { None };
        let mass = match mass {
            0.0 => usual,
            m if (0.001..=HEAVIEST).contains(&m) => Some(m),
            _ => return Err(Fault::Mass),
        };
        if !((0.0..=10.0).contains(&friction) && (0.0..=1.0).contains(&bounce)) {
            return Err(Fault::Surface);
        }
        Ok(Stuff { mass, friction, bounce, touch: self.touch != 0 })
    }

    pub fn explain(&self, fault: Fault) -> String {
        let number =
            |v: f32| if v == 0.0 || (1e-3..1e6).contains(&v.abs()) { format!("{v}") } else { format!("{v:e}") };
        let list = |all: &[u32]| all.iter().map(|v| number(f32::from_bits(*v))).collect::<Vec<_>>().join(", ");
        match fault {
            Fault::Body => format!("there is no body of the kind {}", self.body),
            Fault::Solid => format!("there is no solid form with the number {}", self.solid),
            Fault::Place => format!("the place ({}) is further than {FAR} m from the middle", list(&self.place)),
            Fault::Turn => format!("the rotation ({}) has no direction", list(&self.turn)),
            Fault::Scale => format!(
                "the scale ({}) is no size for a body. Possible are {} to {}, and up to {LARGEST_FREE} for bodies that \
                 move by themselves",
                list(&self.scale),
                SIZES.start(),
                SIZES.end()
            ),
            Fault::Mass => format!("the mass {} is not possible. The heaviest is {HEAVIEST} kg", list(&[self.mass])),
            Fault::Surface => format!(
                "friction {} or bounce {} is not possible. They go from 0 to 10 and from 0 to 1",
                list(&[self.friction]),
                list(&[self.bounce])
            ),
            Fault::Broken => "its movement has no meaning any more".into(),
            Fault::TooMany => "there are too many bodies".into(),
        }
    }
}

/// Without the overflow of a very long vector.
fn limited(v: Vec3, most: f32) -> Vec3 {
    v.clamp(Vec3::splat(-most), Vec3::splat(most)).clamp_length_max(most)
}

/// One value in every row, as a column.
pub(crate) fn column(rows: &[Row], role: Role, size: usize) -> Option<Values<'_>> {
    let offset = match role {
        Role::Position => std::mem::offset_of!(Row, place),
        Role::Rotation => std::mem::offset_of!(Row, turn),
        Role::Velocity => std::mem::offset_of!(Row, velocity),
        Role::Spin => std::mem::offset_of!(Row, spin),
        Role::Ground => std::mem::offset_of!(Row, ground),
        _ => return None,
    };
    let (bytes, stride) = (cast_slice::<Row, u8>(rows), size_of::<Row>());
    let end = bytes.len().checked_sub(stride)? + offset + size;
    Some(Values::new(bytes.get(offset..end)?, size, stride))
}

/// The bytes of a value as a game stores it.
pub(crate) fn bytes(value: &impl Pod, size: usize) -> &[u8] {
    &bytes_of(value)[..size]
}
