//! One scan of public columns per publication, then a spatial query per recipient.
//! Each field keeps its last change tick. A receipt advances only rows actually
//! included in that datagram, never rows deferred for lack of space.
use crate::{codec, message, send};
use game_interface::{
    command::Accept,
    description::{Role, marks},
};
use glam::Vec3;
use network::{self as net, Action, take};
use runtime::{Command, Inbox, Input, RowId, Tables};
use std::collections::{BTreeMap, HashMap};
use supervisor::relay;

type Key = (u8, RowId);
type Cell = (i32, i32);

#[derive(Default)]
struct Row {
    seen: u32,
    pose: u64,
    owner: u32,
    marks: u32,
    place: Option<Vec3>,
    // Packed bytes shared by all players, offsets and last modification per column.
    data: Vec<u8>,
    columns: Vec<(usize, u32)>,
}
#[derive(Default)]
struct Index {
    rows: HashMap<Key, Row>,
    cells: HashMap<Cell, Vec<Key>>,
    global: Vec<Key>,
    eyes: HashMap<u32, Vec3>,
}

fn cell(pos: Vec3) -> Cell {
    let part = |n: f32| (n / 64.).floor().clamp(-1e8, 1e8) as i32;
    (part(pos.x), part(pos.z))
}
impl Index {
    fn sample(&mut self, tables: &Tables<'_>, tick: u32) {
        self.eyes.clear();
        self.global.clear();
        self.cells.retain(|_, v| {
            let keep = !v.is_empty();
            v.clear();
            keep
        });
        for (i, t) in tables.iter().enumerate() {
            let marks = t.info.marks;
            if marks & marks::REPLICATED == 0 {
                continue;
            }
            let owner = t.with_role(Role::Player);
            let position = t.with_role(Role::Position);
            let mut offsets = [0; 65];
            let mut pose = 0;
            for (j, c) in t.info.columns.iter().enumerate() {
                if matches!(c.role, Some(Role::Position | Role::Rotation | Role::Jump | Role::Ground)) {
                    pose |= 1u64 << j;
                }
                offsets[j + 1] = offsets[j] + codec::width(c);
            }
            for (r, id) in t.ids().iter().enumerate() {
                let key = (i as u8, *id);
                if self.rows.len() >= 65536 && !self.rows.contains_key(&key) {
                    continue;
                }
                let row = self.rows.entry(key).or_default();
                row.seen = tick;
                row.pose = pose;
                row.marks = marks;
                row.owner = owner.as_ref().and_then(|c| c.values.get(r)).map_or(0, bytemuck::pod_read_unaligned);
                row.place = position.as_ref().and_then(|c| c.values.get(r)).map(bytemuck::pod_read_unaligned);
                if let Some(pos) = row.place {
                    if row.owner != 0 {
                        self.eyes.entry(row.owner).or_insert(pos);
                    }
                    self.cells.entry(cell(pos)).or_default().push(key);
                } else {
                    self.global.push(key)
                }
                row.data.resize(offsets[t.info.columns.len()], 0);
                row.columns.resize(t.info.columns.len(), (0, 0));
                for (j, column) in t.columns().enumerate() {
                    let Some(raw) = column.values.get(r) else { continue };
                    let mut packed = [0; 256];
                    let dst = &mut row.data[offsets[j]..offsets[j + 1]];
                    let next = &mut packed[..dst.len()];
                    codec::encode(column.info, raw, next);
                    if next != dst || row.columns[j].1 == 0 {
                        dst.copy_from_slice(next);
                        row.columns[j] = (offsets[j + 1], tick);
                    }
                }
            }
        }
        self.rows.retain(|_, r| r.seen == tick);
    }
    fn near(&self, id: u32, mut visit: impl FnMut(Key, &Row, f32)) {
        let eye = self.eyes.get(&id).copied().unwrap_or_default();
        let (x, z) = cell(eye);
        let mut consider = |key: &Key| {
            let row = &self.rows[key];
            if row.marks & marks::OWNER != 0 && row.owner != id {
                return;
            }
            let far = row.place.map_or(0., |p| p.distance_squared(eye));
            let radius = if row.marks & marks::NEAR != 0 { 32. } else { 128. };
            if far <= radius * radius || row.owner == id {
                visit(*key, row, far)
            }
        };
        self.global.iter().for_each(&mut consider);
        for i in x - 2..=x + 2 {
            for j in z - 2..=z + 2 {
                if let Some(rows) = self.cells.get(&(i, j)) {
                    rows.iter().for_each(&mut consider);
                }
            }
        }
    }
}

#[derive(Default)]
struct Visible {
    number: u32,
    present: u32,
    ack: u32,
    sent: u32,
    history: u32,
    age: u32,
    partial: u8,
}
impl Visible {
    fn confirm(&mut self, tick: u32, bits: u32) {
        if tick <= self.ack {
            return;
        }
        let common = if tick >= self.sent {
            self.history.checked_shl(tick - self.sent).unwrap_or(0)
        } else {
            self.history.checked_shr(self.sent - tick).unwrap_or(0)
        } & bits;
        if common != 0 {
            self.ack = self.ack.max(tick.saturating_sub(common.trailing_zeros()));
        }
    }
}
#[derive(Default)]
struct Peer {
    present: bool,
    online: bool,
    invalid: bool,
    seen: HashMap<Key, Visible>,
    next: u32,
    candidates: Vec<(u32, Key)>,
    packet: Vec<u8>,
    scratch: Vec<u8>,
    // A sliding input window, with a small playout delay to absorb reordering.
    actions: [Option<Action>; 32],
    consumed: u32,
    newest: u32,
    previous: Action,
    missing: u32,
    receipts: (u32, u32),
    rates: HashMap<u16, (u32, u16)>,
    reliable: u32,
    refused: u32,
    sounds: Vec<(f32, [u8; 25])>,
}
impl Peer {
    fn receive(&mut self, mut bytes: &[u8], tick: u32) -> Option<()> {
        if take::<1>(&mut bytes)?[0] != net::INPUT {
            return None;
        }
        let sequence = u32::from_le_bytes(take(&mut bytes)?);
        let ack = u32::from_le_bytes(take(&mut bytes)?);
        let bits = u32::from_le_bytes(take(&mut bytes)?);
        if sequence == 0
            || sequence > self.consumed.saturating_add(32)
            || ack > tick
            || bytes.is_empty()
            || bytes.len() > 48
            || !bytes.len().is_multiple_of(8)
        {
            return None;
        }
        // Commit nothing until every sample, including the oldest, is valid.
        if bytes.len() / 8 > sequence as usize || bytes.as_chunks::<8>().0.iter().any(|a| Action::read(*a).is_none()) {
            return None;
        }
        if ack >= self.receipts.0 {
            self.receipts = (ack, bits);
        }
        let mut n = sequence;
        while !bytes.is_empty() {
            let a = Action::read(take(&mut bytes)?)?;
            if n > self.consumed {
                self.actions[(n % 32) as usize].get_or_insert(a);
            }
            n = n.checked_sub(1)?;
        }
        self.newest = self.newest.max(sequence);
        Some(())
    }
    fn step(&mut self, id: u32) -> Input {
        // Never skip ahead because the sender asks. Stop when the buffer is empty,
        // so a paused client can resume at its next sequence number.
        if self.newest > self.consumed && (self.consumed != 0 || self.newest >= 6) {
            self.consumed += 1;
            if let Some(a) = self.actions[(self.consumed % 32) as usize].take() {
                self.missing = 0;
                self.previous = a;
                return codec::input(id, a);
            }
        }
        self.missing = self.missing.saturating_add(1);
        if self.missing > 3 {
            self.previous.buttons = 0;
            self.previous.right = 0;
            self.previous.forward = 0;
        }
        codec::input(id, self.previous)
    }
    fn request(
        &mut self,
        id: u32,
        bytes: &[u8],
        rules: &[Accept],
        tick: u32,
        hz: u32,
        inbox: &mut Inbox,
    ) -> Option<()> {
        let (&net::REQUEST, body) = bytes.split_first()? else { return None };
        let m = message(id, body)?;
        let rule = rules.iter().find(|r| r.kind == m.kind && r.bytes == m.bytes)?;
        self.rates.retain(|_, (then, _)| tick.saturating_sub(*then) < hz);
        if self.rates.len() >= 64 && !self.rates.contains_key(&m.kind) {
            return None;
        }
        let (_, count) = self.rates.entry(m.kind).or_insert((tick, 0));
        if *count >= rule.per_second {
            return None;
        }
        *count += 1;
        inbox.message(&m);
        Some(())
    }
    fn publish(&mut self, id: u32, index: &Index, tick: u32, out: &mut Vec<u8>) {
        let candidates = &mut self.candidates;
        candidates.clear();
        let (receipt, bits) = self.receipts;
        index.near(id, |key, row, far| {
            if self.seen.len() >= net::ROWS && !self.seen.contains_key(&key) {
                return;
            }
            let v = self.seen.entry(key).or_default();
            v.present = tick;
            v.confirm(receipt, bits);
            if v.number == 0 || row.columns.iter().any(|&(_, t)| t > v.ack) {
                let priority = if row.owner == id {
                    60
                } else if row.marks & marks::IMPORTANT != 0 {
                    12
                } else if far < 400. {
                    3
                } else {
                    0
                };
                candidates.push((u32::MAX - v.age.saturating_add(priority), key));
                v.age = v.age.saturating_add(1);
            }
        });
        let buf = &mut self.scratch;
        let mut stream_budget = 2048usize;
        self.seen.retain(|_, v| {
            if v.present == tick {
                return true;
            }
            if v.number != 0 {
                buf.clear();
                buf.push(net::REMOVE);
                codec::number(buf, v.number.into());
                relay::push(out, id, relay::STREAM, buf);
            }
            false
        });
        candidates.sort_unstable();
        let packet = &mut self.packet;
        packet.clear();
        packet.push(net::STATE);
        packet.extend_from_slice(&tick.to_le_bytes());
        packet.extend_from_slice(&self.consumed.to_le_bytes());
        for &(_, key) in candidates.iter() {
            let Some(v) = self.seen.get_mut(&key) else { continue };
            let row = &index.rows[&key];
            buf.clear();
            if v.number == 0 {
                if stream_budget < row.data.len() + 20 && stream_budget != 2048 {
                    continue;
                }
                self.next = self.next.saturating_add(1);
                v.number = self.next;
                buf.push(net::CREATE);
                codec::number(buf, v.number.into());
                buf.push(key.0);
                buf.extend_from_slice(&tick.to_le_bytes());
                buf.extend_from_slice(&key.1.0.to_le_bytes());
                buf.extend_from_slice(&row.data);
                stream_budget = stream_budget.saturating_sub(buf.len());
                relay::push(out, id, relay::STREAM, buf);
                v.ack = tick;
            } else {
                codec::number(buf, v.number.into());
                buf.push(key.0);
                let mut mask = 0;
                for (j, &(_, changed)) in row.columns.iter().enumerate() {
                    if changed > v.ack {
                        mask |= 1u64 << j;
                    }
                }
                // Remote characters need poses more often than other fields.
                // Only complete updates advance the baseline. Stagger them
                // by row so a large group does not burst in the same frame.
                let short = row.owner != 0
                    && row.owner != id
                    && v.partial < 2
                    && row.pose & mask != 0
                    && !(tick / 4).wrapping_add(v.number).is_multiple_of(3);
                if short {
                    mask &= row.pose;
                }
                codec::number(buf, mask);
                let mut start = 0;
                for (j, &(end, _)) in row.columns.iter().enumerate() {
                    if mask & (1 << j) != 0 {
                        buf.extend_from_slice(&row.data[start..end]);
                    }
                    start = end;
                }
                if buf.len() > net::DATAGRAM - 9 {
                    if stream_budget != 2048 {
                        continue;
                    }
                    let mut full = packet[..9].to_vec();
                    full.extend_from_slice(buf);
                    relay::push(out, id, relay::STREAM, &full);
                    stream_budget = 0;
                    v.ack = tick;
                } else {
                    let allowance = (455 + index.eyes.len().saturating_sub(16) * 13).min(net::DATAGRAM);
                    if packet.len() + buf.len() > allowance && packet.len() > 9 {
                        continue;
                    }
                    packet.extend_from_slice(buf);
                    if short {
                        v.partial += 1;
                    } else {
                        v.partial = 0;
                        v.history = v.history.checked_shl(tick - v.sent).unwrap_or(0) | 1;
                        v.sent = tick;
                    }
                }
            }
            v.age = 0;
        }
        relay::push(out, id, relay::DATAGRAM, packet);
    }
}

/// A room has no clocks of its own. Its caller supplies the game tick.
#[derive(Default)]
pub struct Room {
    peers: BTreeMap<u32, Peer>,
    index: Index,
    rules: Vec<Accept>,
    inbox: Inbox,
    out: Vec<u8>,
}
impl Room {
    /// Roster comes from the authenticated endpoint. A silent player remains for the grace period.
    pub fn before(&mut self, tick: u32, hz: u32, batch: &[u8]) -> Result<&Inbox, &'static str> {
        self.inbox.clear();
        for p in self.peers.values_mut() {
            p.present = false;
            p.online = false;
            p.reliable = 0;
        }
        relay::read(batch, |id, lane, bytes| {
            if id == 0 {
                return;
            }
            if matches!(lane, relay::JOIN | relay::PRESENT) {
                if self.peers.len() >= net::PLAYERS && !self.peers.contains_key(&id) {
                    return;
                }
                let p = self.peers.entry(id).or_default();
                if lane == relay::JOIN {
                    *p = Peer::default();
                }
                p.present = true;
                p.online = bytes != [0];
                return;
            }
            let Some(p) = self.peers.get_mut(&id).filter(|p| p.online && !p.invalid) else { return };
            let accepted = match lane {
                relay::DATAGRAM => p.receive(bytes, tick),
                relay::STREAM if p.reliable < 8 => {
                    p.reliable += 1;
                    p.request(id, bytes, &self.rules, tick, hz, &mut self.inbox)
                }
                _ => None,
            };
            if accepted.is_none() {
                p.refused += 1;
                if p.refused > 32 {
                    p.invalid = true;
                }
            }
        })?;
        self.peers.retain(|_, p| p.present);
        for (&id, p) in &mut self.peers {
            if p.invalid {
                relay::push(&mut self.out, id, relay::REJECT, &[]);
                continue;
            }
            self.inbox.input(p.step(id));
        }
        Ok(&self.inbox)
    }
    pub fn after(&mut self, tick: u32, tables: &Tables<'_>, commands: &[Command]) {
        self.rules.clear();
        self.rules
            .extend(commands.iter().filter_map(|c| if let Command::Accept(a) = c { Some(*a) } else { None }).take(64));
        let publish = tick.is_multiple_of((tables.ticks() / 15).max(1));
        if publish {
            self.index.sample(tables, tick);
        }
        for (&id, p) in &mut self.peers {
            if !p.online || p.invalid {
                continue;
            }
            if publish {
                p.publish(id, &self.index, tick, &mut self.out);
            }

            for command in commands.iter().take(256) {
                match command {
                    Command::Event(m) if m.player == 0 || m.player == id => send(&mut self.out, id, net::EVENT, m),
                    Command::Sound(_) | Command::Effect(_) => {
                        let (kind, pos, bytes) = match command {
                            Command::Sound(s) => (net::SOUND, s.position, bytemuck::bytes_of(s)),
                            Command::Effect(e) => (net::EFFECT, e.position, bytemuck::bytes_of(e)),
                            _ => continue,
                        };
                        let eye = self.index.eyes.get(&id).copied().unwrap_or_default();
                        if eye.distance_squared(pos.into()) > 32. * 32. {
                            continue;
                        }
                        let mut buf = [kind; 25];
                        buf[1..].copy_from_slice(bytes);
                        // Coalesce transient presentation effects at the send rate. A
                        // crowd's distant footsteps must not crowd out nearby impacts.
                        let distance = eye.distance_squared(pos.into());
                        if p.sounds.len() < 2 {
                            p.sounds.push((distance, buf));
                        } else {
                            let far = usize::from(p.sounds[1].0 > p.sounds[0].0);
                            if p.sounds[far].0 > distance {
                                p.sounds[far] = (distance, buf);
                            }
                        }
                    }
                    _ => {}
                }
            }
            if publish {
                for (_, sound) in p.sounds.drain(..) {
                    relay::push(&mut self.out, id, relay::STREAM, &sound);
                }
            }
        }
    }
    pub fn drain(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.out)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use game_interface::{
        VERSION,
        description::{Column, Description, Kind, Table},
        inbox,
        records::Records,
    };
    use runtime::{Source, Values};

    // The marker is present in memory in both runs. Only one table is private.
    struct World {
        marker: [u8; 16],
        position: [f32; 3],
        owner: u32,
    }
    impl Source for World {
        fn ids(&self, _: usize) -> &[RowId] {
            const ID: [RowId; 1] = [RowId::new(0, 1)];
            &ID
        }
        fn values(&self, _: usize, c: usize) -> Values<'_> {
            let v = match c {
                0 => bytemuck::bytes_of(&self.position),
                1 => bytemuck::bytes_of(&self.owner),
                _ => self.marker.as_slice(),
            };
            Values::new(v, v.len(), v.len())
        }
    }
    #[test]
    fn visibility_is_per_player_and_unconfirmed_changes_return() {
        let mut world = World { marker: *b"private sentinel", position: [0.; 3], owner: 2 };
        let col = |number, kind, size, role| Column { number, kind, size, role, name: String::new(), of: 0 };
        let table = Table {
            number: 1,
            name: "seat".into(),
            marks: 0,
            columns: vec![
                col(1, Kind::Vec3, 12, Some(Role::Position)),
                col(2, Kind::U32, 4, Some(Role::Player)),
                col(3, Kind::Bytes, 16, None),
            ],
        };
        let mut desc = Description { version: VERSION, ticks: 60, tables: vec![table] };
        let mut room = Room::default();
        let mut players = Vec::new();
        for id in 1..=2 {
            relay::push(&mut players, id, relay::PRESENT, &[]);
        }
        let mut seen = |tick, desc: &Description, world: &World| {
            room.before(tick - 1, 60, &players).unwrap();
            room.after(tick, &Tables::new(desc, world), &[]);
            let mut got = Vec::new();
            relay::read(&room.drain(), |id, _, data| {
                if data.windows(16).any(|w| w == world.marker) {
                    got.push(id);
                }
            })
            .unwrap();
            got
        };
        assert!(seen(4, &desc, &world).is_empty());
        desc.tables[0].marks = marks::REPLICATED | marks::OWNER;
        assert_eq!(seen(8, &desc, &world), [2]);
        assert!(seen(12, &desc, &world).is_empty());
        world.marker[0] += 1;
        assert_eq!(seen(16, &desc, &world), [2]);
        assert_eq!(seen(20, &desc, &world), [2]);
        desc.tables[0].marks = marks::REPLICATED | marks::NEAR;
        world.owner = 0; // No player follows this object now.
        world.position[0] = 33.;
        assert!(seen(24, &desc, &world).is_empty());
        world.position[0] = 31.;
        assert_eq!(seen(28, &desc, &world), [1, 2]);
    }

    #[test]
    fn garbage_future_and_excess_intent_cannot_take_extra_steps() {
        let mut peer = Peer::default();
        let mut packet = vec![net::INPUT];
        packet.extend_from_slice(&6u32.to_le_bytes());
        packet.extend([0; 8]);
        for n in (1..=6).rev() {
            packet.extend(Action { buttons: n, ..Default::default() }.bytes());
        }
        for n in 0..packet.len() {
            if n < 21 || !(n - 13).is_multiple_of(8) {
                assert!(peer.receive(&packet[..n], 12).is_none());
            }
        }
        let mut future = packet.clone();
        future[1..5].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(peer.receive(&future, 12).is_none());
        assert_eq!(peer.step(1).buttons, 0);
        for _ in 0..1000 {
            peer.receive(&packet, 12).unwrap();
        }
        for n in 1..=6 {
            assert_eq!(peer.step(1).buttons, n);
        }
        for _ in 0..4 {
            peer.step(1);
        }
        assert_eq!(peer.step(1).buttons, 0);
        let mut room = Room::default();
        room.rules.push(Accept { kind: 3, bytes: 1, per_second: 1, reserved: 0 });
        let mut batch = Vec::new();
        for id in 1..=2 {
            relay::push(&mut batch, id, relay::PRESENT, &[]);
        }
        for _ in 0..64 {
            relay::push(&mut batch, 1, relay::STREAM, &[net::REQUEST; 2048]);
        }
        for req in [[net::REQUEST, 4, 0, 9], [net::REQUEST, 3, 0, 7], [net::REQUEST, 3, 0, 8]] {
            relay::push(&mut batch, 2, relay::STREAM, &req);
        }
        let got = room.before(1, 60, &batch).unwrap();
        let records: Vec<_> = Records::new(got.as_bytes()).flatten().collect();
        assert_eq!(records.len(), 2);
        let message = records[0].read::<game_interface::command::Message>().unwrap();
        assert_eq!((message.player, message.data[0]), (2, 7));
        assert_eq!(records[1].kind, inbox::kinds::INPUT);
        assert!(room.peers[&1].invalid && !room.peers[&2].invalid);
    }
}
