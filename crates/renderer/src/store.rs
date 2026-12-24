//! The scene as it lies on the card, and how changes get there.

use std::sync::atomic::{AtomicU64, Ordering};

use assets::{Meaning, Mesh, Packing};
use bytemuck::cast_slice;
use gpu::{Bind, Buffer, ComputePipeline, ComputeSpec, Format, Frame, Gpu, Group, Layout, Slot, TextureSpec, Uses};

use crate::Error;
use crate::record::{MaterialRow, MeshRow, Packed};
use crate::shaders::Shaders;

/// A table on the card. It grows when it has to and keeps its content.
pub(crate) struct Table {
    name: &'static str,
    uses: Uses,
    pub buffer: Buffer,
    /// Bytes with a meaning.
    used: u64,
}

impl Table {
    fn new(gpu: &Gpu, name: &'static str, uses: Uses) -> Result<Table, Error> {
        Ok(Table { name, uses, buffer: gpu.buffer(name, 4096, uses)?, used: 0 })
    }

    /// Makes room. True if there is a new buffer now, so that everything that points to the old one is outdated.
    pub fn reserve(&mut self, frame: &mut Frame<'_>, bytes: u64) -> Result<bool, Error> {
        let before = self.used;
        self.used = self.used.max(bytes);
        if bytes <= self.buffer.size() {
            return Ok(false);
        }
        // A quarter more than before, so that many small steps do not copy everything each time.
        let roomy = (self.buffer.size() + self.buffer.size() / 4).min(frame.gpu().max_buffer());
        let larger = frame.gpu().buffer(self.name, bytes.max(roomy).next_multiple_of(4096), self.uses)?;
        frame.copy(&self.buffer, 0, &larger, 0, before)?;
        self.buffer = larger;
        Ok(true)
    }

    /// Replaces everything.
    fn write(&mut self, frame: &mut Frame<'_>, bytes: &[u8]) -> Result<bool, Error> {
        self.used = 0;
        let new = self.reserve(frame, bytes.len() as u64)?;
        frame.upload(&self.buffer, 0, bytes)?;
        Ok(new)
    }
}

/// Tables that are changed row by row.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Rows {
    Objects,
    Chunks,
}

/// A number that no other set of buffers has, also not in another scene. So one renderer can draw several scenes.
fn new_version() -> u64 {
    static LAST: AtomicU64 = AtomicU64::new(0);
    LAST.fetch_add(1, Ordering::Relaxed) + 1
}

/// Everything on the card that belongs to one scene.
pub(crate) struct Store {
    pub objects: Table,
    pub chunks: Table,
    /// Numbers of the chunks, sorted by mesh.
    pub ranks: Table,
    pub meshes: Table,
    pub materials: Table,
    /// Complete ones only.
    pub textures: Vec<gpu::Texture>,
    /// Changes with every new texture.
    pub textures_version: u64,
    /// One row for each range of indices that may be drawn.
    pub draws: Table,
    pub places: Table,
    pub surfaces: Table,
    pub indices: Table,
    /// Changes with every new buffer.
    pub version: u64,

    changes: Table,
    moves: Table,
    /// How many objects are in `moves`.
    moving: u32,
    groups: Option<(u64, [Group; 3])>,
    staged: Vec<u32>,
    runs: Vec<(Rows, Scatter)>,
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Scatter {
    count: u32,
    words: u32,
    first: u32,
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Blend {
    count: u32,
    share: f32,
}

/// The shaders that change tables. One set for all scenes.
pub(crate) struct Pipes {
    layout: Layout,
    scatter: ComputePipeline,
    blend: ComputePipeline,
}

impl Pipes {
    pub fn new(gpu: &Gpu, shaders: &Shaders) -> Result<Pipes, Error> {
        let layout = gpu.layout("changes", &[Slot::Read, Slot::Write])?;
        let pipe = |name: &str, entry: &str, immediates: u32| -> Result<ComputePipeline, Error> {
            let shader = shaders.make(gpu, name);
            Ok(gpu.compute_pipeline(&ComputeSpec { shader: &shader, entry, layouts: &[&layout], immediates })?)
        };
        let scatter = pipe("scatter", "scatter_rows", size_of::<Scatter>() as u32)?;
        let blend = pipe("blend", "blend_rows", size_of::<Blend>() as u32)?;
        Ok(Pipes { layout, scatter, blend })
    }
}

impl Store {
    pub fn new(gpu: &Gpu) -> Result<Store, Error> {
        let table = |name, uses| Table::new(gpu, name, uses);
        Ok(Store {
            objects: table("objects", Uses::TABLE)?,
            chunks: table("chunks", Uses::TABLE)?,
            ranks: table("ranks", Uses::TABLE)?,
            meshes: table("meshes", Uses::TABLE)?,
            materials: table("materials", Uses::TABLE)?,
            textures: Vec::new(),
            textures_version: new_version(),
            draws: table("draws", Uses::TABLE)?,
            places: table("places", Uses::VERTEX)?,
            surfaces: table("surfaces", Uses::VERTEX)?,
            indices: table("indices", Uses::INDEX)?,
            version: new_version(),
            changes: table("changes", Uses::TABLE)?,
            moves: table("moves", Uses::TABLE)?,
            moving: 0,
            groups: None,
            staged: Vec::new(),
            runs: Vec::new(),
        })
    }

    /// Room for so many objects.
    pub fn reserve_chunks(&mut self, frame: &mut Frame<'_>, chunks: usize) -> Result<(), Error> {
        let objects = (chunks * crate::chunks::CHUNK * size_of::<Packed>()) as u64;
        let new = self.objects.reserve(frame, objects)?
            | self.chunks.reserve(frame, (chunks * size_of::<Packed>()) as u64)?;
        self.outdated(new);
        Ok(())
    }

    /// Room for the vertices, the indices and the row of one more mesh.
    pub fn reserve_mesh(
        &mut self,
        frame: &mut Frame<'_>,
        meshes: usize,
        vertices: u64,
        indices: u64,
    ) -> Result<(), Error> {
        let new = self.meshes.reserve(frame, (meshes * size_of::<MeshRow>()) as u64)?
            | self.places.reserve(frame, vertices * 8)?
            | self.surfaces.reserve(frame, vertices * 8)?
            | self.indices.reserve(frame, indices * 2)?;
        self.outdated(new);
        Ok(())
    }

    /// Is one of the buffers new? Then everything that points to the old ones has to be made again.
    fn outdated(&mut self, new: bool) {
        if new {
            self.version = new_version();
        }
    }

    /// Copies the next part of a mesh, behind the bytes that are done already. Takes what it copies from `left` and
    /// returns it.
    pub fn upload_mesh(
        &mut self,
        frame: &mut Frame<'_>,
        mesh: &Mesh,
        first: (u64, u64),
        done: u64,
        left: &mut u64,
    ) -> Result<u64, Error> {
        let parts: [(&Table, u64, &[u8]); 3] = [
            (&self.places, first.0 * 8, cast_slice(mesh.places())),
            (&self.surfaces, first.0 * 8, cast_slice(mesh.surfaces())),
            (&self.indices, first.1 * 2, cast_slice(mesh.indices())),
        ];
        let (mut begin, mut copied) = (0, 0);
        for (table, offset, bytes) in parts {
            let size = bytes.len() as u64;
            // How far this part is. Parts behind an unfinished one have to wait.
            let Some(at) = (done + copied).checked_sub(begin).filter(|at| *at < size) else {
                begin += size;
                continue;
            };
            let some = (size - at).min(left.next_multiple_of(4));
            frame.upload(&table.buffer, offset + at, &bytes[at as usize..(at + some) as usize])?;
            *left = left.saturating_sub(some);
            copied += some;
            begin += size;
        }
        Ok(copied)
    }

    /// An empty texture for this content.
    pub fn new_texture(gpu: &Gpu, content: &assets::Texture) -> Result<gpu::Texture, Error> {
        let format = match (content.meaning(), content.packing()) {
            (Meaning::Colour, Packing::Plain) => Format::ColourSrgb,
            (Meaning::Colour, Packing::Blocks) => Format::CompressedColourSrgb,
            (Meaning::Numbers | Meaning::Normals, Packing::Plain) => Format::Plain,
            (Meaning::Numbers, Packing::Blocks) => Format::CompressedPlain,
            (Meaning::Normals, Packing::Blocks) => Format::CompressedPair,
        };
        let spec = TextureSpec::new("texture", format, content.width(), content.height());
        Ok(gpu.texture(&TextureSpec { levels: content.levels(), ..spec })?)
    }

    /// Copies the next rows of a texture, beginning at a row of one of its versions, and moves this place on. Takes what
    /// it copies from `left`. The texture is complete when `level` arrives behind the last version.
    pub fn upload_texture(
        frame: &mut Frame<'_>,
        content: &assets::Texture,
        to: &gpu::Texture,
        (level, row): (&mut u32, &mut u32),
        left: &mut u64,
    ) -> Result<(), Error> {
        while *left > 0 && *level < content.levels() {
            let (width, height) = content.level_size(*level);
            let (bytes, rows) = to.format().rows(width, height);
            let some = ((*left / u64::from(bytes)) as u32).clamp(1, rows - *row);
            let part = (*row * bytes) as usize..((*row + some) * bytes) as usize;
            frame.upload_rows(to, *level, *row..*row + some, &content.level(*level)[part])?;
            *left = left.saturating_sub(u64::from(some * bytes));
            *row += some;
            if *row == rows {
                (*level, *row) = (*level + 1, 0);
            }
        }
        Ok(())
    }

    /// From now on shaders may use this texture. Its number is its place in the list.
    pub fn keep_texture(&mut self, texture: gpu::Texture) {
        self.textures.push(texture);
        self.textures_version = new_version();
    }

    pub fn write_materials(&mut self, frame: &mut Frame<'_>, first: u32, rows: &[MaterialRow]) -> Result<(), Error> {
        let offset = u64::from(first) * size_of::<MaterialRow>() as u64;
        let new = self.materials.reserve(frame, offset + size_of_val(rows) as u64)?;
        self.outdated(new);
        Ok(frame.upload(&self.materials.buffer, offset, cast_slice(rows))?)
    }

    pub fn write_ranks(&mut self, frame: &mut Frame<'_>, ranks: &[u32]) -> Result<(), Error> {
        let new = self.ranks.write(frame, cast_slice(ranks))?;
        self.outdated(new);
        Ok(())
    }

    pub fn write_draws(&mut self, frame: &mut Frame<'_>, draws: &[u8]) -> Result<(), Error> {
        let new = self.draws.write(frame, draws)?;
        self.outdated(new);
        Ok(())
    }

    /// Objects that change with the next [`Store::flush`].
    pub fn stage_objects(&mut self, rows: &[(u32, Packed)]) {
        self.stage(Rows::Objects, rows);
    }

    pub fn stage_chunks(&mut self, rows: &[(u32, Packed)]) {
        self.stage(Rows::Chunks, rows);
    }

    fn stage(&mut self, table: Rows, rows: &[(u32, Packed)]) {
        if !rows.is_empty() {
            let first = self.staged.len() as u32;
            self.staged.extend(rows.iter().map(|(row, _)| *row));
            self.staged.extend(rows.iter().flat_map(|(_, content)| content));
            let words = size_of::<Packed>() as u32 / 4;
            self.runs.push((table, Scatter { count: rows.len() as u32, words, first }));
        }
    }

    /// Replaces the list of moving objects: 21 numbers for each, see `shaders/blend.wgsl`.
    pub fn write_moves(&mut self, frame: &mut Frame<'_>, moves: &[u32]) -> Result<(), Error> {
        self.moving = (moves.len() / MOVE) as u32;
        let new = self.moves.write(frame, cast_slice(moves))?;
        self.outdated(new);
        Ok(())
    }

    /// Records the copies and the shaders that bring staged rows to their places.
    pub fn flush(&mut self, frame: &mut Frame<'_>, pipes: &Pipes) -> Result<(), Error> {
        if self.runs.is_empty() {
            return Ok(());
        }
        let new = self.changes.write(frame, cast_slice(&self.staged))?;
        self.outdated(new);
        self.staged.clear();
        self.refresh_groups(frame.gpu(), pipes)?;
        let Some((_, [objects, chunks, _])) = &self.groups else { return Ok(()) };
        let mut pass = frame.compute("upload");
        pass.pipeline(&pipes.scatter);
        for (table, scatter) in self.runs.drain(..) {
            pass.group(0, if table == Rows::Objects { objects } else { chunks });
            pass.immediates(&scatter);
            pass.run(scatter.count.div_ceil(64), 1, 1);
        }
        Ok(())
    }

    /// Puts all moving objects where they are between two ticks.
    pub fn blend(&mut self, frame: &mut Frame<'_>, pipes: &Pipes, share: f32) -> Result<(), Error> {
        if self.moving == 0 {
            return Ok(());
        }
        self.refresh_groups(frame.gpu(), pipes)?;
        let Some((_, [_, _, moves])) = &self.groups else { return Ok(()) };
        let mut pass = frame.compute("blend");
        pass.pipeline(&pipes.blend);
        pass.group(0, moves);
        pass.immediates(&Blend { count: self.moving, share });
        pass.run(self.moving.div_ceil(64), 1, 1);
        Ok(())
    }

    /// Gives back what only a large load needed.
    pub fn trim(&mut self, gpu: &Gpu) -> Result<(), Error> {
        self.staged = Vec::new();
        self.groups = None;
        self.changes = Table::new(gpu, "changes", Uses::TABLE)?;
        self.outdated(true);
        Ok(())
    }

    fn refresh_groups(&mut self, gpu: &Gpu, pipes: &Pipes) -> Result<(), Error> {
        if self.groups.as_ref().is_none_or(|(version, _)| *version != self.version) {
            let group = |from: &Table, to: &Table| {
                gpu.group("changes", &pipes.layout, &[Bind::Buffer(&from.buffer), Bind::Buffer(&to.buffer)])
            };
            let all = [
                group(&self.changes, &self.objects)?,
                group(&self.changes, &self.chunks)?,
                group(&self.moves, &self.objects)?,
            ];
            self.groups = Some((self.version, all));
        }
        Ok(())
    }
}

/// Numbers for each moving object.
pub(crate) const MOVE: usize = 21;
