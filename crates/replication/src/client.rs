//! A checked, column-oriented replica is the only source for the remote picture.
//! Predict with a private copy of the game. Keep just the local character from it.
use crate::{
    codec, message, send,
    timeline::{Clock, Sample, Track},
};
use game_interface::{
    command::{self, Message},
    description::{Kind, Role, Table, marks},
    records::Record,
};
use glam::{Quat, Vec3};
use network::{self as net, compact, take};
use physics::Physics;
use runtime::{Command, Description, Game, Inbox, Input, RowId, Seen, Source, Tables, Values, check_values};
use std::{
    collections::{HashMap, VecDeque},
    time::Instant,
};
use supervisor::relay;

#[derive(Default)]
struct Column {
    size: usize,
    data: Vec<u8>,
}
impl Column {
    fn at(&self, r: usize) -> &[u8] {
        &self.data[r * self.size..(r + 1) * self.size]
    }
    fn put(&mut self, r: usize) -> &mut [u8] {
        &mut self.data[r * self.size..(r + 1) * self.size]
    }
}
#[derive(Default)]
struct Rows {
    ids: Vec<RowId>,
    numbers: Vec<u32>,
    last: Vec<u32>,
    tracks: Vec<Track>,
    fields: Vec<Column>,
    poses: Vec<Vec3>,
    stands: Vec<u8>,
    velocities: Vec<Vec3>,
    turns: Vec<u8>,
    physical: Vec<u8>,
}
impl Rows {
    fn field(&self, t: &Table, r: usize, role: Role) -> Option<&[u8]> {
        Some(self.fields.get(t.with_role(role)?)?.at(r))
    }
    fn owner(&self, t: &Table, r: usize) -> u32 {
        self.field(t, r, Role::Player).map_or(0, bytemuck::pod_read_unaligned)
    }
    fn position(&self, t: &Table, r: usize) -> Option<Vec3> {
        self.field(t, r, Role::Position).map(bytemuck::pod_read_unaligned)
    }
    fn sample(&mut self, t: &Table, r: usize, tick: u32) {
        let Some(point) = self.position(t, r) else { return };
        let turn = match self.field(t, r, Role::Rotation) {
            Some(bytes) if bytes.len() == 4 => Quat::from_rotation_y(bytemuck::pod_read_unaligned(bytes)),
            Some(bytes) => {
                let q: Quat = bytemuck::pod_read_unaligned(bytes);
                if q.length_squared() > 0.01 { q.normalize() } else { Quat::IDENTITY }
            }
            _ => Quat::IDENTITY,
        };
        let mut jump = [0; 8];
        if let Some(v) = self.field(t, r, Role::Jump) {
            jump[..v.len()].copy_from_slice(v);
        }
        let ground = self.field(t, r, Role::Ground).map_or(1, |b| b[0]);
        let speed = self.field(t, r, Role::Velocity).map_or(Vec3::ZERO, bytemuck::pod_read_unaligned);
        self.tracks[r].add(Sample { tick, point, turn, jump: u64::from_le_bytes(jump), ground, speed });
    }
}
#[derive(Default)]
struct Replica {
    tables: Vec<Rows>,
    places: HashMap<u32, (usize, usize)>,
    latest: u32,
    bytes: usize,
    seen: Seen,
}
impl Replica {
    fn new(desc: &Description) -> Self {
        let tables = desc
            .tables
            .iter()
            .map(|t| Rows {
                fields: t.columns.iter().map(|c| Column { size: c.size as usize, ..Default::default() }).collect(),
                ..Default::default()
            })
            .collect();
        Self { tables, ..Self::default() }
    }
    fn create(&mut self, desc: &Description, mut data: &[u8]) -> Option<()> {
        let n = u32::try_from(compact(&mut data)?).ok()?;
        let i = take::<1>(&mut data)?[0] as usize;
        let tick = u32::from_le_bytes(take(&mut data)?);
        let id = RowId(u64::from_le_bytes(take(&mut data)?));
        if n <= self.latest
            || self.places.len() >= net::ROWS
            || id.is_none()
            || id.slot() >= 1 << 20
            || id.generation() == u32::MAX
        {
            return None;
        }
        let t = desc.tables.get(i)?;
        if t.marks & marks::REPLICATED == 0 {
            return None;
        }
        let rows = &mut self.tables[i];
        let r = rows.ids.len();
        self.bytes += rows.fields.iter().map(|c| c.size).sum::<usize>();
        if self.bytes > 8 << 20 {
            return None;
        }
        for (c, f) in t.columns.iter().zip(&mut rows.fields) {
            f.data.resize(f.data.len() + f.size, 0);
            codec::decode(c, &mut data, f.put(r))?;
        }
        if !data.is_empty() {
            return None;
        }
        rows.ids.push(id);
        rows.numbers.push(n);
        rows.last.push(tick);
        rows.tracks.push(Track::default());
        rows.sample(t, r, tick);
        self.places.insert(n, (i, r));
        self.latest = n;
        Some(())
    }
    fn remove(&mut self, mut data: &[u8]) -> Option<()> {
        let n = u32::try_from(compact(&mut data)?).ok()?;
        if !data.is_empty() {
            return None;
        }
        let (i, r) = self.places.remove(&n)?;
        let rows = &mut self.tables[i];
        rows.ids.swap_remove(r);
        rows.numbers.swap_remove(r);
        rows.tracks.swap_remove(r);
        rows.last.swap_remove(r);
        let end = rows.ids.len();
        if r != end {
            self.places.insert(rows.numbers[r], (i, r));
        }
        for f in &mut rows.fields {
            f.data.copy_within(end * f.size.., r * f.size);
            f.data.truncate(end * f.size);
            self.bytes -= f.size;
        }
        Some(())
    }
    fn change(&mut self, desc: &Description, tick: u32, mut data: &[u8]) -> Option<bool> {
        let mut complete = true;
        while !data.is_empty() {
            let n = u32::try_from(compact(&mut data)?).ok()?;
            let i = take::<1>(&mut data)?[0] as usize;
            let t = desc.tables.get(i)?;
            let mask = compact(&mut data)?;
            if mask == 0
                || mask.checked_shr(t.columns.len() as u32).unwrap_or(0) != 0
                || t.marks & marks::REPLICATED == 0
            {
                return None;
            }
            let rows = &mut self.tables[i];
            let place = if let Some(&(table, r)) = self.places.get(&n) {
                if table != i {
                    return None;
                }
                // A reordered full update behind a newer partial pose did
                // not reach its baseline. Do not acknowledge it as complete.
                complete &= rows.last[r] <= tick;
                (rows.last[r] < tick).then_some(r)
            } else {
                // Datagram overtook its spawn. Leave it unacknowledged.
                complete &= n <= self.latest;
                None
            };
            for (j, c) in t.columns.iter().enumerate() {
                if mask & (1 << j) == 0 {
                    continue;
                }
                if let Some(r) = place {
                    codec::decode(c, &mut data, rows.fields[j].put(r))?;
                } else {
                    data = data.get(codec::width(c)..)?;
                }
            }
            if let Some(r) = place {
                rows.last[r] = tick;
                rows.sample(t, r, tick);
            }
        }
        Some(complete)
    }
    fn check(&mut self, desc: &Description) -> Result<(), String> {
        let mut seen = std::mem::take(&mut self.seen);
        let result = check_values(&Tables::new(desc, self), 1 << 20, &mut seen).map_err(|e| e.message);
        self.seen = seen;
        result
    }
    fn prepare(&mut self, desc: &Description, id: u32) -> Option<(usize, usize)> {
        let mut mine = None;
        for (i, (rows, t)) in self.tables.iter_mut().zip(&desc.tables).enumerate() {
            let Some(body) = t.with_role(Role::Body) else { continue };
            rows.physical.clear();
            for r in 0..rows.ids.len() {
                let kind = rows.fields[body].at(r)[0];
                // Remote characters and loose objects always belong to the authority.
                let use_body = match kind {
                    4 if rows.owner(t, r) == id && mine.is_none() => {
                        mine = Some((i, r));
                        4
                    }
                    1 | 2 => kind,
                    _ => 0,
                };
                rows.physical.push(use_body);
            }
        }
        mine
    }
}
impl Source for Replica {
    fn ids(&self, i: usize) -> &[RowId] {
        &self.tables[i].ids
    }
    fn values(&self, i: usize, j: usize) -> Values<'_> {
        let f = &self.tables[i].fields[j];
        Values::new(&f.data, f.size, f.size)
    }
}
struct View<'a> {
    desc: &'a Description,
    world: &'a Replica,
    prediction: bool,
}
impl Source for View<'_> {
    fn ids(&self, i: usize) -> &[RowId] {
        self.world.ids(i)
    }
    fn values(&self, i: usize, j: usize) -> Values<'_> {
        let rows = &self.world.tables[i];
        let field = &self.desc.tables[i].columns[j];
        let size = field.size as usize;
        let bytes = match (self.prediction, field.role) {
            (true, Some(Role::Body)) => &rows.physical[..],
            (false, Some(Role::Ground)) if !rows.stands.is_empty() => &rows.stands,
            (false, Some(Role::Velocity)) if !rows.velocities.is_empty() => bytemuck::cast_slice(&rows.velocities),
            (false, Some(Role::Position)) => bytemuck::cast_slice(&rows.poses),
            (false, Some(Role::Rotation)) if !rows.turns.is_empty() => &rows.turns[..],
            _ => return self.world.values(i, j),
        };
        Values::new(bytes, size, size)
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct Report {
    pub tick: u32,
    pub consumed: u32,
    pub replayed: u32,
    pub micros: u32,
    pub error: f32,
    pub own: Option<Vec3>,
    pub row: u64,
    pub colour: u32,
    pub other: Option<Vec3>,
    pub behind: f32,
    pub rows: u32,
    pub events: u32,
}
#[derive(Default)]
pub struct Client {
    replica: Replica,
    local: u32,
    confirmed: u32,
    receipt: u32,
    bits: u32,
    consumed: u32,
    previous: Input,
    history: VecDeque<(u32, Input)>,
    clock: Clock,
    predicted: Option<Vec3>,
    offset: Vec3,
    commands: Vec<Command>,
    messages: Vec<Message>,
    inbox: Inbox,
    report: Report,
}
impl Client {
    pub fn report(&self) -> Report {
        self.report
    }
    fn receive(&mut self, id: u32, desc: &Description, lane: u8, packet: &[u8]) -> Option<()> {
        let (&kind, mut data) = packet.split_first()?;
        if packet.len() > net::FRAME || lane == relay::DATAGRAM && (kind != net::STATE || packet.len() > net::DATAGRAM)
        {
            return None;
        }
        match kind {
            net::CREATE => self.replica.create(desc, data)?,
            net::REMOVE => self.replica.remove(data)?,
            net::RESET if data.is_empty() => {
                *self = Self { replica: Replica::new(desc), ..Self::default() };
            }
            net::STATE => {
                let tick = u32::from_le_bytes(take(&mut data)?);
                let consumed = u32::from_le_bytes(take(&mut data)?);
                if consumed > self.local || tick == 0 || tick > u32::MAX - 256 {
                    return None;
                }
                let complete = self.replica.change(desc, tick, data)?;
                self.clock.hear(self.local, tick);
                if complete {
                    if tick > self.receipt {
                        self.bits = self.bits.checked_shl(tick - self.receipt).unwrap_or_default();
                        self.receipt = tick;
                    }
                    self.bits |= 1u32.checked_shl(self.receipt - tick).unwrap_or_default();
                }
                if tick > self.confirmed {
                    self.confirmed = tick;
                    self.consumed = consumed;
                }
            }
            net::EVENT if self.messages.len() < 256 => self.messages.push(message(id, data)?),
            net::SOUND | net::EFFECT if self.commands.len() < 1024 => {
                let kind = if kind == net::SOUND { command::kinds::SOUND } else { command::kinds::EFFECT };
                self.commands.push(Command::read(&Record { kind, payload: data }).ok()?);
            }
            _ => return None,
        }
        Some(())
    }

    /// Consume arrivals and one intent. The caller chooses when to draw.
    pub fn advance(
        &mut self,
        game: &mut Game,
        physics: &mut Physics,
        raw: Input,
        batch: &[u8],
    ) -> Result<Vec<u8>, String> {
        let id = raw.player;
        let code = game.code().clone();
        let desc = code.description();
        if self.replica.tables.is_empty() {
            self.replica = Replica::new(desc);
        }
        self.commands.clear();
        let before = self.confirmed;
        let mut good = true;
        relay::read(batch, |_, lane, data| {
            if good {
                good = self.receive(id, desc, lane, data).is_some();
            }
        })?;
        if !good {
            return Err("invalid frame from the server".into());
        }
        if !batch.is_empty() {
            self.replica.check(desc)?;
        }
        self.local = self.local.checked_add(1).ok_or("session length limit")?;
        self.clock.step(self.local, desc.ticks);
        let current = codec::input(id, codec::action(raw));
        self.report = Report {
            tick: self.confirmed,
            consumed: self.consumed,
            events: self.messages.len() as u32,
            rows: self.replica.places.len() as u32,
            behind: (self.confirmed as f32 - self.clock.view) / desc.ticks as f32,
            ..Report::default()
        };
        let mut out = Vec::new();
        let mine = self.replica.prepare(desc, id);
        if self.confirmed != before || (self.confirmed > 0 && self.predicted.is_none() && mine.is_some()) {
            while self.history.front().is_some_and(|(tick, _)| *tick <= self.consumed) {
                if let Some((_, input)) = self.history.pop_front() {
                    self.previous = input;
                }
            }
            if let Some((i, r)) = mine {
                let started = Instant::now();
                let view = View { desc, world: &self.replica, prediction: true };
                self.previous.player = id;
                game.rebase(self.confirmed, &view, self.previous).map_err(|e| e.message)?;
                physics.reconcile(&Tables::new(desc, &view)).map_err(|e| e.message)?;
                let row = self.replica.tables[i].ids[r];
                let mut last = self.replica.tables[i].position(&desc.tables[i], r);
                for (_, past) in self.history.iter().rev().take(24).rev() {
                    last = simulate(game, physics, &mut self.inbox, *past, &[], i, row)?;
                    self.report.replayed += 1;
                }
                if let (Some(a), Some(b)) = (self.predicted, last) {
                    self.report.error = a.distance(b);
                    self.offset =
                        if self.report.error < 1.5 { (self.offset + a - b).clamp_length_max(0.6) } else { Vec3::ZERO };
                }
                self.predicted = last;
                self.report.micros = started.elapsed().as_micros() as u32;
            } else {
                // A game can use events and requests without having a character.
                // Rebase its local view with the preceding local button state.
                self.predicted = None;
                let prior = self.history.back().map(|(_, i)| *i).unwrap_or(Input { player: id, ..self.previous });
                game.rebase(self.confirmed, &self.replica, prior).map_err(|e| e.message)?;
            }
        }
        if let Some((i, r)) = mine
            && self.predicted.is_some()
        {
            self.predicted =
                simulate(game, physics, &mut self.inbox, current, &self.messages, i, self.replica.tables[i].ids[r])?;
        } else if self.confirmed != 0 {
            self.inbox.clear();
            self.inbox.predict(id);
            self.inbox.input(current);
            for m in &self.messages {
                self.inbox.message(m);
            }
            game.tick(&self.inbox).map_err(|e| e.message)?;
        }
        if self.confirmed != 0 {
            for cmd in game.commands().accepted().iter().take(64) {
                if let Command::Request(m) = cmd {
                    send(&mut out, id, net::REQUEST, m);
                } else if matches!(cmd, Command::Effect(_)) && !self.messages.is_empty() {
                    self.commands.push(*cmd);
                }
            }
            self.messages.clear();
        }
        self.history.push_back((self.local, current));
        if self.history.len() > 64 {
            self.history.pop_front();
        }
        if self.local.is_multiple_of(3) || self.local == 1 {
            let mut input = vec![net::INPUT];
            input.extend_from_slice(&self.local.to_le_bytes());
            input.extend_from_slice(&self.receipt.to_le_bytes());
            input.extend_from_slice(&self.bits.to_le_bytes());
            for (_, sample) in self.history.iter().rev().take(6) {
                input.extend_from_slice(&codec::action(*sample).bytes())
            }
            relay::push(&mut out, id, relay::DATAGRAM, &input);
        }
        self.offset *= 0.76;
        // A jumping avatar needs the same time as its capsule, not the
        // older ground bit in the last server packet.
        let own_motion = mine.and_then(|(i, r)| {
            let id = self.replica.tables[i].ids[r];
            game.with_tables(|t| {
                physics.newest(t).look(|tables| {
                    let table = tables.iter().nth(i)?;
                    let row = table.ids().iter().position(|v| *v == id)?;
                    let grounded = table.with_role(Role::Ground)?.values.get(row)?[0];
                    let speed = bytemuck::pod_read_unaligned::<Vec3>(table.with_role(Role::Velocity)?.values.get(row)?);
                    Some((grounded, speed))
                })
            })
        });
        for (i, (rows, t)) in self.replica.tables.iter_mut().zip(&desc.tables).enumerate() {
            if t.with_role(Role::Position).is_none() {
                continue;
            }
            rows.poses.clear();
            rows.stands.clear();
            rows.velocities.clear();
            rows.turns.clear();
            for r in 0..rows.ids.len() {
                let (mut point, mut turn) = rows.tracks[r].show(self.clock.view, desc.ticks).unwrap_or_default();
                if Some((i, r)) == mine {
                    if let Some(predicted) = self.predicted {
                        point = predicted + self.offset;
                    }
                    self.report.own = Some(point);
                    self.report.row = rows.ids[r].0;
                    self.report.colour = rows.field(t, r, Role::Colour).map_or(0, bytemuck::pod_read_unaligned);
                    turn = Quat::from_rotation_y(current.axes[2]);
                } else if self.confirmed != 0 && rows.owner(t, r) != 0 && self.report.other.is_none() {
                    self.report.other = Some(point);
                }
                if let Some(ground) = rows.field(t, r, Role::Ground) {
                    let ground = ground[0];
                    let motion = if Some((i, r)) == mine { own_motion } else { rows.tracks[r].motion(self.clock.view) };
                    rows.stands.push(motion.map_or(ground, |v| v.0));
                    if let Some(speed) = rows.field(t, r, Role::Velocity) {
                        let speed = bytemuck::pod_read_unaligned::<Vec3>(speed);
                        rows.velocities.push(motion.map_or(speed, |v| v.1));
                    }
                }
                rows.poses.push(point);
                if let Some(col) = t.with_role(Role::Rotation) {
                    if t.columns[col].kind == Kind::F32 {
                        rows.turns.extend_from_slice(&(2. * turn.y.atan2(turn.w)).to_le_bytes());
                    } else {
                        rows.turns.extend_from_slice(bytemuck::bytes_of(&turn));
                    }
                }
            }
        }
        Ok(out)
    }
    pub fn show<R>(&self, desc: &Description, f: impl FnOnce(&Tables<'_>, &[Command]) -> R) -> R {
        f(&Tables::new(desc, &View { desc, world: &self.replica, prediction: false }), &self.commands)
    }
}

fn simulate(
    game: &mut Game,
    physics: &mut Physics,
    inbox: &mut Inbox,
    input: Input,
    messages: &[Message],
    i: usize,
    row: RowId,
) -> Result<Option<Vec3>, String> {
    inbox.clear();
    inbox.predict(input.player);
    inbox.input(input);
    for m in messages {
        inbox.message(m);
    }
    inbox.extend(physics.inbox());
    game.tick(inbox).map_err(|e| e.message)?;
    game.with_tables(|t| {
        physics.advance(t, game.current_tick(), &[]).map_err(|e| e.message)?;
        Ok(physics.newest(t).look(|tables| {
            let table = tables.iter().nth(i)?;
            let r = table.ids().iter().position(|&id| id == row)?;
            Some(bytemuck::pod_read_unaligned(table.with_role(Role::Position)?.values.get(r)?))
        }))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use game_interface::VERSION;
    use game_interface::description::Column as Info;

    #[test]
    fn damaged_or_private_rows_never_reach_the_view() {
        let column = Info { number: 1, name: "ready".into(), kind: Kind::Bool, size: 1, role: None, of: 0 };
        let table = Table { number: 1, name: "status".into(), marks: marks::REPLICATED, columns: vec![column] };
        let mut desc = Description { version: VERSION, ticks: 60, tables: vec![table] };
        let mut create = vec![net::CREATE, 1, 0];
        create.extend(1u32.to_le_bytes());
        create.extend(RowId::new(0, 1).0.to_le_bytes());
        create.push(1);
        let new = || Client { replica: Replica::new(&desc), ..Default::default() };
        for n in 0..create.len() {
            assert!(new().receive(1, &desc, relay::STREAM, &create[..n]).is_none());
        }
        let mut client = new();
        assert!(client.receive(1, &desc, relay::STREAM, &create).is_some());
        assert!(client.replica.check(&desc).is_ok());
        assert!(client.receive(1, &desc, relay::STREAM, &create).is_none());
        let mut delta = vec![net::STATE];
        delta.extend(2u32.to_le_bytes());
        delta.extend(0u32.to_le_bytes());
        delta.extend([1, 0, 1, 2]); // a bool cannot be two
        assert!(client.receive(1, &desc, relay::DATAGRAM, &delta).is_some());
        assert!(client.replica.check(&desc).is_err());
        assert!(client.receive(1, &desc, relay::STREAM, &vec![net::EVENT; net::FRAME + 1]).is_none());
        assert!(client.receive(1, &desc, relay::DATAGRAM, &create).is_none());
        let mut client = new();
        desc.tables[0].marks = 0;
        assert!(client.receive(1, &desc, relay::STREAM, &create).is_none());
    }
}
