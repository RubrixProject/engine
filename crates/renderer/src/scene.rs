//! What there is to see: meshes, textures, materials and objects. The scene collects what changed, and each frame brings
//! a limited part of it to the card.

use std::collections::VecDeque;

use assets::{Level, Material, Meaning, Mesh, Srgb, Texture};
use bytemuck::cast_slice;
use gpu::{Frame, Gpu, MAX_TEXTURES};

use crate::chunks::{CHUNK, Chunk, Chunks, Newcomer, Sphere};
use crate::guides::Guides;
use crate::look::Surroundings;
use crate::overlay::Overlay;
use crate::particles::Particles;
use crate::record::{DrawRow, MaterialRow, MeshRow, PLACEMENT, Packed, pack, pack_placement};
use crate::store::{MOVE, Pipes, Store};
use crate::{Error, Placement, refuse};

/// Objects that one scene can hold. They would need 900 MB on the card.
pub const MAX_OBJECTS: usize = 1 << 24;
/// All textures together, and all places, surfaces and indices of meshes, stay below this many bytes each. No card of a
/// player has room for more, and a mistake must not fill the memory of the computer.
const MAX_BYTES: u64 = 1 << 30;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct MeshId(pub(crate) u16);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TextureId(pub(crate) u16);

/// A material, or the first of several that lie behind each other for a mesh that needs them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct MaterialId(pub(crate) u16);

impl MaterialId {
    /// White and a little rough, so that only the colour of the object counts. Every scene has it.
    pub const PLAIN: MaterialId = MaterialId(0);
}

/// Names an object as long as it exists. The number of a removed object is never mistaken for a newer one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ObjectId {
    index: u32,
    generation: u32,
}

/// Something to be seen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Object {
    pub placement: Placement,
    pub mesh: MeshId,
    pub material: MaterialId,
    /// Multiplied with the colour of the material.
    pub colour: Srgb,
    /// Will it move often? Then its changes skip the queue, and the card looks at it in every frame.
    pub moving: bool,
}

/// The way of a moving object from one tick of the game to the next.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Move {
    pub object: ObjectId,
    pub from: Placement,
    pub to: Placement,
}

/// Where the object with a certain number is, in one `u32`: a place on the card, a place in the list of new objects
/// (with [`NEW`]), or nowhere.
#[derive(Clone, Copy)]
struct Entry {
    generation: u32,
    place: u32,
}
const NEW: u32 = 1 << 31;
const NOWHERE: u32 = u32::MAX;

struct New {
    /// [`NOWHERE`] if it was removed before anybody saw it.
    index: u32,
    record: Packed,
    newcomer: Newcomer,
}

/// A row for the table of objects. Only the newest one for each place counts.
struct Change {
    slot: u32,
    stamp: u32,
    record: Packed,
}

/// Something on its way to the card. The order is kept, and an object always comes after everything it uses. So
/// whatever is drawn is complete.
enum Job {
    Mesh {
        number: usize,
        mesh: Mesh,
        done: u64,
    },
    /// With the next row of the next smaller version.
    Texture {
        texture: Texture,
        on_card: Option<gpu::Texture>,
        level: u32,
        row: u32,
    },
    Materials {
        first: u32,
        rows: Vec<MaterialRow>,
    },
    Objects {
        list: Vec<Change>,
        done: usize,
    },
}

pub(crate) struct MeshInfo {
    pub bounds: assets::Bounds,
    /// How many materials it needs.
    slots: u32,
    pub levels: Vec<Level>,
    row: MeshRow,
    pub first_vertex: u32,
    pub first_index: u32,
    /// Completely on the card.
    ready: bool,
}

pub struct Scene {
    pub surroundings: Surroundings,
    /// Where moving objects are between the last two states of the game: 0 is the older one, 1 the newer one.
    pub blend: f32,
    pub particles: Particles,
    /// Lies on top of those pictures that want it.
    pub overlay: Overlay,
    /// Outlines and a grid, for tools.
    pub guides: Guides,
    count: usize,
    entries: Vec<Entry>,
    free: Vec<u32>,
    new: Vec<New>,
    chunks: Chunks,
    /// The newest change for each place on the card.
    latest: Vec<u32>,
    stamp: u32,
    urgent: Vec<Change>,
    queue: VecDeque<Job>,
    meshes: Vec<MeshInfo>,
    vertices: u64,
    indices: u64,
    textures: u32,
    texture_bytes: u64,
    materials: u32,
    /// The first ones, which are on the card.
    materials_ready: u32,
    moves: Vec<(ObjectId, [u32; MOVE - 1])>,
    /// The list was replaced, and the old one is still on the card.
    moves_replaced: bool,
    /// Objects of the list were removed or have another place.
    moves_outdated: bool,
    /// Objects that got another placement while the list was not drawn yet.
    moved_away: Vec<ObjectId>,
    pub(crate) store: Option<Store>,
    /// Draws without holes, then draws of thin things.
    pub(crate) draws: (u32, u32),
    draws_outdated: bool,
    // Used again in every frame, so that nothing is allocated.
    rows: Vec<(u32, Packed)>,
    ranks: Vec<u32>,
    starts: Vec<u32>,
    words: Vec<u32>,
    old_moves: Vec<(ObjectId, [u32; MOVE - 1])>,
    /// For the number of each object, where it is in the old list.
    old_places: Vec<u32>,
}

impl Default for Scene {
    fn default() -> Scene {
        let white = Texture::uniform(Meaning::Numbers, [255; 4]);
        let plain = MaterialRow::new(&Material::default());
        Scene {
            surroundings: Surroundings::default(),
            blend: 0.0,
            particles: Particles::default(),
            overlay: Overlay::default(),
            guides: Guides::default(),
            count: 0,
            entries: Vec::new(),
            free: Vec::new(),
            new: Vec::new(),
            chunks: Chunks::default(),
            latest: Vec::new(),
            stamp: 0,
            urgent: Vec::new(),
            queue: VecDeque::from([
                Job::Texture { texture: white, on_card: None, level: 0, row: 0 },
                Job::Materials { first: 0, rows: vec![plain] },
            ]),
            meshes: Vec::new(),
            vertices: 0,
            indices: 0,
            textures: 1,
            texture_bytes: 4,
            materials: 1,
            materials_ready: 0,
            moves: Vec::new(),
            moves_replaced: false,
            moves_outdated: false,
            moved_away: Vec::new(),
            store: None,
            draws: (0, 0),
            draws_outdated: false,
            rows: Vec::new(),
            ranks: Vec::new(),
            starts: Vec::new(),
            words: Vec::new(),
            old_moves: Vec::new(),
            old_places: Vec::new(),
        }
    }
}

impl Scene {
    /// Empty, on a clear day.
    pub fn new() -> Scene {
        Scene::default()
    }

    /// How many objects there are, seen or not.
    pub fn len(&self) -> usize {
        self.count
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    /// Is there anything that is not on the card yet?
    pub fn is_loading(&self) -> bool {
        !(self.queue.is_empty() && self.new.is_empty() && self.urgent.is_empty())
    }

    pub fn add_mesh(&mut self, mesh: Mesh) -> Result<MeshId, Error> {
        let Ok(number) = u16::try_from(self.meshes.len()) else { return refuse("a scene holds at most 65,536 meshes") };
        let vertices = self.vertices + mesh.places().len() as u64;
        let indices = self.indices + mesh.indices().len().next_multiple_of(2) as u64;
        if vertices * 8 > MAX_BYTES || indices * 2 > MAX_BYTES {
            return refuse("all meshes of a scene together have too many vertices");
        }
        self.meshes.push(MeshInfo {
            bounds: mesh.bounds(),
            slots: mesh.slots(),
            levels: mesh.levels().to_vec(),
            row: MeshRow::new(&mesh),
            first_vertex: self.vertices as u32,
            first_index: self.indices as u32,
            ready: false,
        });
        (self.vertices, self.indices) = (vertices, indices);
        self.queue.push_back(Job::Mesh { number: usize::from(number), mesh, done: 0 });
        Ok(MeshId(number))
    }

    pub fn add_texture(&mut self, texture: Texture) -> Result<TextureId, Error> {
        if self.textures >= MAX_TEXTURES {
            return refuse(format!("a scene holds at most {MAX_TEXTURES} textures"));
        }
        let bytes = self.texture_bytes + texture.size() as u64;
        if bytes > MAX_BYTES {
            return refuse("all textures of a scene together have more than 1 GB");
        }
        self.texture_bytes = bytes;
        self.textures += 1;
        self.queue.push_back(Job::Texture { texture, on_card: None, level: 0, row: 0 });
        Ok(TextureId(self.textures as u16 - 1))
    }

    pub fn add_material(&mut self, material: &Material<TextureId>) -> Result<MaterialId, Error> {
        self.add_materials(std::slice::from_ref(material))
    }

    /// Adds materials behind each other, for a mesh that needs several. The result stands for the first one.
    pub fn add_materials(&mut self, all: &[Material<TextureId>]) -> Result<MaterialId, Error> {
        let first = self.materials;
        if all.is_empty() || first as usize + all.len() > 1 << 16 {
            return refuse(format!("{} materials at once, and a scene holds at most 65,536", all.len()));
        }
        self.check_materials(all)?;
        self.materials += all.len() as u32;
        self.queue.push_back(Job::Materials { first, rows: all.iter().map(MaterialRow::new).collect() });
        Ok(MaterialId(first as u16))
    }

    /// Gives materials that exist already another look, from the first one on. Everything that uses them changes.
    pub fn change_materials(&mut self, first: MaterialId, all: &[Material<TextureId>]) -> Result<(), Error> {
        let first = u32::from(first.0);
        if first as usize + all.len() > self.materials as usize {
            return refuse("this material is not in the scene");
        }
        self.check_materials(all)?;
        self.queue.push_back(Job::Materials { first, rows: all.iter().map(MaterialRow::new).collect() });
        Ok(())
    }

    fn check_materials(&self, all: &[Material<TextureId>]) -> Result<(), Error> {
        for material in all {
            material.check()?;
            material.with_textures(|t| {
                if u32::from(t.0) < self.textures {
                    Ok(*t)
                } else {
                    refuse("a material uses a texture that is not in the scene")
                }
            })?;
        }
        Ok(())
    }

    /// Checks an object and packs it.
    fn pack(&self, object: &Object) -> Result<(Packed, Newcomer), Error> {
        let Object { placement, mesh, material, colour, moving } = object;
        let Some(info) = self.meshes.get(usize::from(mesh.0)) else {
            return refuse("an object uses a mesh that is not in the scene");
        };
        if u32::from(material.0) + info.slots > self.materials {
            let (needs, has) = (info.slots, self.materials.saturating_sub(u32::from(material.0)));
            return refuse(format!("a mesh needs {needs} materials, and there are {has} from the given one on"));
        }
        if !placement.is_possible() {
            return refuse(format!("an object has an impossible placement: {placement:?}"));
        }
        let centre = placement.position.moved(placement.rotation * (placement.scale * info.bounds.centre));
        let Some(centre) = centre else { return refuse("an object lies outside of the world") };
        let sphere = Sphere { centre, radius: info.bounds.radius * placement.scale.max_element() };
        Ok((pack(placement, mesh.0, material.0, *colour), Newcomer { mesh: mesh.0, moving: *moving, sphere }))
    }

    pub fn add(&mut self, object: &Object) -> Result<ObjectId, Error> {
        let (record, newcomer) = self.pack(object)?;
        if self.count >= MAX_OBJECTS {
            return refuse(format!("a scene holds at most {MAX_OBJECTS} objects"));
        }
        let place = NEW | self.new.len() as u32;
        let index = match self.free.pop() {
            Some(index) => {
                self.entries[index as usize].place = place;
                index
            }
            None => {
                self.entries.push(Entry { generation: 0, place });
                self.entries.len() as u32 - 1
            }
        };
        self.new.push(New { index, record, newcomer });
        self.count += 1;
        Ok(ObjectId { index, generation: self.entries[index as usize].generation })
    }

    fn place(&self, id: ObjectId) -> Option<u32> {
        self.entries
            .get(id.index as usize)
            .filter(|e| e.generation == id.generation && e.place != NOWHERE)
            .map(|e| e.place)
    }

    pub fn contains(&self, id: ObjectId) -> bool {
        self.place(id).is_some()
    }

    pub fn change(&mut self, id: ObjectId, object: &Object) -> Result<(), Error> {
        let Some(place) = self.place(id) else { return refuse("this object does not exist any more") };
        let (record, newcomer) = self.pack(object)?;
        if self.moves_replaced {
            self.moved_away.push(id);
        }
        if place & NEW != 0 {
            self.new[(place & !NEW) as usize] = New { index: id.index, record, newcomer };
            return Ok(());
        }
        let chunk = &self.chunks.all()[place as usize / CHUNK];
        if (chunk.mesh, chunk.moving) == (newcomer.mesh, newcomer.moving) {
            self.chunks.cover(place, newcomer.sphere);
            let change = Self::stamped(&mut self.latest, &mut self.stamp, place, record);
            self.send(newcomer.moving, change);
        } else {
            self.leave(place);
            self.entries[id.index as usize].place = NEW | self.new.len() as u32;
            self.new.push(New { index: id.index, record, newcomer });
        }
        Ok(())
    }

    pub fn remove(&mut self, id: ObjectId) -> Result<(), Error> {
        let Some(place) = self.place(id) else { return refuse("this object does not exist any more") };
        if place & NEW != 0 {
            self.new[(place & !NEW) as usize].index = NOWHERE;
        } else {
            self.leave(place);
        }
        self.entries[id.index as usize] = Entry { generation: id.generation.wrapping_add(1), place: NOWHERE };
        self.free.push(id.index);
        self.count -= 1;
        Ok(())
    }

    /// Gives a place on the card back.
    fn leave(&mut self, slot: u32) {
        self.moves_outdated |= self.chunks.all()[slot as usize / CHUNK].moving;
        self.latest[slot as usize] = 0;
        self.chunks.release(slot);
    }

    /// Where moving objects come from and go to until the next tick. Replaces the list of the tick before: what is not
    /// in the new list stays where it was going. See [`Scene::blend`].
    ///
    /// If no frame has shown the list before, the next one shows the way of both ticks at once.
    pub fn set_moves(&mut self, moves: &[Move]) -> Result<(), Error> {
        self.old_moves.clear();
        if self.moves_replaced {
            std::mem::swap(&mut self.moves, &mut self.old_moves);
            self.old_places.resize(self.entries.len(), NOWHERE);
            for (n, (object, _)) in self.old_moves.iter().enumerate() {
                self.old_places[object.index as usize] = n as u32;
            }
            for object in &self.moved_away {
                self.old_places[object.index as usize] = NOWHERE;
            }
        }
        self.moved_away.clear();
        self.moves.clear();
        (self.moves_replaced, self.moves_outdated) = (true, true);
        for Move { object, from, to } in moves {
            let moving = match self.place(*object) {
                Some(place) if place & NEW != 0 => self.new[(place & !NEW) as usize].newcomer.moving,
                Some(place) => self.chunks.all()[place as usize / CHUNK].moving,
                None => return refuse("this object does not exist any more"),
            };
            if !moving || !from.is_possible() || !to.is_possible() {
                return refuse(format!("an object cannot move from {from:?} to {to:?}, or it was made for resting"));
            }
            let mut both = [0; MOVE - 1];
            both[..PLACEMENT].copy_from_slice(&pack_placement(from));
            both[PLACEMENT..].copy_from_slice(&pack_placement(to));
            if let Some(old) = self.old_places.get_mut(object.index as usize)
                && let Some((same, way)) = self.old_moves.get(std::mem::replace(old, NOWHERE) as usize)
                && same == object
            {
                both[..PLACEMENT].copy_from_slice(&way[..PLACEMENT]);
            }
            self.moves.push((*object, both));
        }
        // Whoever only moved in the first of the two ticks still has to arrive.
        for n in 0..self.old_moves.len() {
            let (object, way) = self.old_moves[n];
            let waits = std::mem::replace(&mut self.old_places[object.index as usize], NOWHERE) != NOWHERE;
            if waits && self.place(object).is_some() {
                self.moves.push((object, way));
            }
        }
        Ok(())
    }

    fn stamped(latest: &mut Vec<u32>, stamp: &mut u32, slot: u32, record: Packed) -> Change {
        // 0 means that nothing is on its way.
        *stamp = stamp.wrapping_add(1).max(1);
        if latest.len() <= slot as usize {
            latest.resize(slot as usize + 1, 0);
        }
        latest[slot as usize] = *stamp;
        Change { slot, stamp: *stamp, record }
    }

    /// Moving objects do not wait behind a large level that is just loading, unless something they use does.
    fn send(&mut self, moving: bool, change: Change) {
        let (mesh, material) = (&self.meshes[(change.record[1] >> 16) as usize], change.record[10] & 0xFFFF);
        if moving && mesh.ready && material + mesh.slots <= self.materials_ready {
            self.urgent.push(change);
        } else if let Some(Job::Objects { list, .. }) = self.queue.back_mut() {
            list.push(change);
        } else {
            self.queue.push_back(Job::Objects { list: vec![change], done: 0 });
        }
    }

    /// Gives all new objects a place on the card.
    fn place_new(&mut self) {
        if self.new.is_empty() {
            return;
        }
        let mut new = std::mem::take(&mut self.new);
        new.retain(|n| n.index != NOWHERE);
        let newcomers: Vec<Newcomer> = new.iter().map(|n| n.newcomer).collect();
        let mut slots = vec![0; new.len()];
        self.chunks.place(&newcomers, |n, slot| slots[n] = slot);
        self.latest.resize(self.chunks.all().len() * CHUNK, 0);
        // In the order of places, so that near things of the same kind arrive together.
        let mut order: Vec<u32> = (0..new.len() as u32).collect();
        order.sort_unstable_by_key(|n| slots[*n as usize]);
        for n in order {
            let (New { index, record, newcomer }, slot) = (&new[n as usize], slots[n as usize]);
            self.entries[*index as usize].place = slot;
            let change = Self::stamped(&mut self.latest, &mut self.stamp, slot, *record);
            self.send(newcomer.moving, change);
        }
        self.moves_outdated |= newcomers.iter().any(|n| n.moving);
    }

    /// Records everything that changes the scene on the card in this frame. Moving objects always, everything else as
    /// far as the limit in bytes allows.
    pub(crate) fn sync(&mut self, frame: &mut Frame<'_>, pipes: &Pipes, limit: u64) -> Result<(), Error> {
        let mut store = match self.store.take() {
            Some(store) => store,
            None => Store::new(frame.gpu())?,
        };
        let done = self.sync_with(&mut store, frame, pipes, limit);
        self.store = Some(store);
        done
    }

    fn sync_with(&mut self, store: &mut Store, frame: &mut Frame<'_>, pipes: &Pipes, limit: u64) -> Result<(), Error> {
        self.place_new();
        store.reserve_chunks(frame, self.chunks.all().len())?;
        if std::mem::take(&mut self.moves_replaced) {
            // Whoever is not in the new list arrives now.
            store.blend(frame, pipes, 1.0)?;
            self.moved_away.clear();
        }

        self.rows.clear();
        for change in self.urgent.drain(..) {
            if self.latest[change.slot as usize] == change.stamp {
                self.rows.push((change.slot, change.record));
                self.chunks.show(change.slot);
            }
        }
        let mut left = limit;
        while left > 0 {
            let finished = match self.queue.front_mut() {
                None => break,
                Some(Job::Mesh { number, mesh, done }) => {
                    let info = &mut self.meshes[*number];
                    if *done == 0 {
                        store.reserve_mesh(frame, *number + 1, self.vertices, self.indices)?;
                    }
                    let first = (u64::from(info.first_vertex), u64::from(info.first_index));
                    *done += store.upload_mesh(frame, mesh, first, *done, &mut left)?;
                    let finished = *done == mesh.size() as u64;
                    if finished {
                        frame.upload(
                            &store.meshes.buffer,
                            *number as u64 * size_of::<MeshRow>() as u64,
                            bytemuck::bytes_of(&info.row),
                        )?;
                        info.ready = true;
                        self.draws_outdated = true;
                    }
                    finished
                }
                Some(Job::Texture { texture, on_card, level, row }) => {
                    let target = match on_card {
                        Some(target) => target,
                        None => on_card.insert(Store::new_texture(frame.gpu(), texture)?),
                    };
                    Store::upload_texture(frame, texture, target, (level, row), &mut left)?;
                    let finished = *level == texture.levels();
                    if let Some(whole) = on_card.take_if(|_| finished) {
                        store.keep_texture(whole);
                    }
                    finished
                }
                Some(Job::Materials { first, rows }) => {
                    store.write_materials(frame, *first, rows)?;
                    left = left.saturating_sub(size_of_val(rows.as_slice()) as u64);
                    self.materials_ready = self.materials_ready.max(*first + rows.len() as u32);
                    true
                }
                Some(Job::Objects { list, done }) => {
                    let size = size_of::<Packed>() as u64 + 4;
                    // At least one, or a tiny limit would stop everything.
                    let some = ((left / size) as usize).max(1).min(list.len() - *done);
                    for change in &list[*done..*done + some] {
                        if self.latest[change.slot as usize] == change.stamp {
                            self.rows.push((change.slot, change.record));
                            self.chunks.show(change.slot);
                        }
                    }
                    *done += some;
                    left = left.saturating_sub(some as u64 * size);
                    *done == list.len()
                }
            };
            if finished {
                self.queue.pop_front();
            }
        }
        store.stage_objects(&self.rows);
        self.rows.clear();
        self.chunks.take_changed(|number, chunk| self.rows.push((number, pack_chunk(chunk))));
        store.stage_chunks(&self.rows);
        store.flush(frame, pipes)?;

        if self.chunks.take_ranks(self.meshes.len(), &mut self.ranks, &mut self.starts) {
            store.write_ranks(frame, &self.ranks)?;
            self.draws_outdated = true;
        }
        if std::mem::take(&mut self.draws_outdated) {
            self.write_draws(store, frame)?;
        }

        if std::mem::take(&mut self.moves_outdated) {
            self.words.clear();
            for (object, both) in &self.moves {
                let place = self.entries.get(object.index as usize).filter(|e| e.generation == object.generation);
                if let Some(entry) = place.filter(|e| e.place & NEW == 0) {
                    self.words.push(entry.place);
                    self.words.extend_from_slice(both);
                }
            }
            store.write_moves(frame, &self.words)?;
        }
        store.blend(frame, pipes, self.blend)
    }

    /// Gives back what only a large load needed.
    pub(crate) fn trim(&mut self, gpu: &Gpu) -> Result<(), Error> {
        self.rows = Vec::new();
        self.urgent = Vec::new();
        self.store.as_mut().map_or(Ok(()), |store| store.trim(gpu))
    }

    /// One row for each mesh and level that may be drawn: the finest level first, because it is closest to the eye and
    /// hides others.
    fn write_draws(&mut self, store: &mut Store, frame: &mut Frame<'_>) -> Result<(), Error> {
        let mut rows: Vec<DrawRow> = Vec::new();
        let mut counts = [0; 2];
        for (kind, count) in counts.iter_mut().enumerate() {
            for level in 0..assets::MAX_LEVELS {
                for (info, starts) in
                    self.meshes.iter().zip(self.starts.windows(2)).filter(|(m, s)| m.ready && s[0] < s[1])
                {
                    let Some(ranges) = info.levels.get(level) else { continue };
                    let range = if kind == 0 { &ranges.solid } else { &ranges.thin };
                    if !range.is_empty() {
                        rows.push(DrawRow {
                            count: range.end - range.start,
                            first: info.first_index + range.start,
                            base: info.first_vertex as i32,
                            level: level as u32,
                            ranks: [starts[0], starts[1]],
                            unused: [0; 2],
                        });
                        *count += 1;
                    }
                }
            }
        }
        self.draws = (counts[0], counts[1]);
        store.write_draws(frame, cast_slice(&rows))
    }

    /// Where an object lies in the table on the card. For tests, and for outlines.
    #[doc(hidden)]
    pub fn slot(&self, id: ObjectId) -> Option<u32> {
        self.place(id).filter(|p| p & NEW == 0)
    }

    /// The place of an object in the table on the card and the number of its mesh, if it can be drawn already.
    pub(crate) fn on_card(&self, id: ObjectId) -> Option<(u32, u32)> {
        let slot = self.slot(id)?;
        let chunk = &self.chunks.all()[slot as usize / CHUNK];
        (chunk.alive >> (slot as usize % CHUNK) & 1 == 1).then_some((slot, u32::from(chunk.mesh)))
    }

    pub(crate) fn mesh(&self, number: u32) -> &MeshInfo {
        &self.meshes[number as usize]
    }

    pub(crate) fn chunk_count(&self) -> usize {
        self.chunks.all().len()
    }

    pub(crate) fn rank_count(&self) -> usize {
        self.ranks.len()
    }
}

/// 12 numbers, see `Chunk` in `shaders/cull.wgsl`.
fn pack_chunk(chunk: &Chunk) -> Packed {
    let [x, y, z] = chunk.bounds.centre.cell.map(|c| u32::from(c as u16));
    let offset = chunk.bounds.centre.offset;
    let radius = if chunk.moving { -1.0 } else { chunk.bounds.radius };
    [
        x | y << 16,
        z | u32::from(chunk.mesh) << 16,
        chunk.alive as u32,
        (chunk.alive >> 32) as u32,
        offset.x.to_bits(),
        offset.y.to_bits(),
        offset.z.to_bits(),
        radius.to_bits(),
        chunk.largest.to_bits(),
        0,
        0,
        0,
    ]
}
