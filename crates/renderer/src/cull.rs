//! Lets the card decide what each view sees. The steps are described in `shaders/cull.wgsl`.

use gpu::{Bind, Buffer, ComputePipeline, ComputeSpec, Frame, Gpu, Group, Layout, Slot, Uses};

use crate::Error;
use crate::chunks::CHUNK;
use crate::record;
use crate::shaders::Shaders;
use crate::store::Store;

/// Views of one frame: cameras, and what the sun sees around each of them. The number of a view has 4 bits.
pub(crate) const MAX_VIEWS: usize = 16;
/// Workgroups in one line, as in the shader.
const LINE: u32 = 1024;
/// Levels that are counted. The last one stands for objects that are too small to see.
const LEVELS: u64 = 8;
const BLOCK: u64 = 256;
/// Numbers for each view that are read back.
pub(crate) const STATS: usize = 16;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, bytemuck::Pod, bytemuck::Zeroable)]
struct Sizes {
    ranks: u32,
    slots: u32,
    draws: u32,
}

pub(crate) struct Cull {
    scene: Layout,
    work: Layout,
    /// The list of chunks while it is written, and when it is finished.
    lists: [Layout; 2],
    steps: Steps,
    views: Buffer,
    arguments: Buffer,
    tables: Option<Tables>,
}

struct Steps {
    look_at_chunks: ComputePipeline,
    look_at_objects: ComputePipeline,
    add_in_blocks: ComputePipeline,
    add_blocks: ComputePipeline,
    write_objects: ComputePipeline,
    write_draws: ComputePipeline,
}

/// Memory for the results, and how large it is.
struct Tables {
    all: [Buffer; 8],
    version: u64,
    scene: Group,
    work: Group,
    lists: [Group; 2],
}
const VISIBLE: usize = 5;
const DRAWS: usize = 6;
const STATS_AT: usize = 7;

impl Cull {
    pub fn new(gpu: &Gpu, shaders: &Shaders) -> Result<Cull, Error> {
        let shader = shaders.make(gpu, "cull");
        let scene =
            gpu.layout("scene", &[Slot::Uniform, Slot::Read, Slot::Read, Slot::Read, Slot::Read, Slot::Read])?;
        let work = gpu.layout("work", &[Slot::Write; 8])?;
        let lists = [gpu.layout("list", &[Slot::Write])?, gpu.layout("finished list", &[Slot::Read])?];
        let step = |entry, list: usize| {
            let layouts = &[&scene, &work, &lists[list]];
            gpu.compute_pipeline(&ComputeSpec {
                shader: &shader,
                entry,
                layouts,
                immediates: size_of::<Sizes>() as u32,
            })
        };
        let steps = Steps {
            look_at_chunks: step("look_at_chunks", 0)?,
            look_at_objects: step("look_at_objects", 1)?,
            add_in_blocks: step("add_in_blocks", 1)?,
            add_blocks: step("add_blocks", 1)?,
            write_objects: step("write_objects", 1)?,
            write_draws: step("write_draws", 1)?,
        };
        let views = gpu.buffer("views", (MAX_VIEWS * size_of::<record::View>()) as u64, Uses::UNIFORM)?;
        let arguments = gpu.buffer("chunks to look at", 16, Uses::TABLE | Uses::ARGUMENTS)?;
        Ok(Cull { scene, work, lists, steps, views, arguments, tables: None })
    }

    /// The views of this frame, for shaders.
    pub fn views(&self) -> &Buffer {
        &self.views
    }

    /// Numbers of the visible objects, and arguments of the draws. Both for all views behind each other.
    pub fn results(&self) -> Option<(&Buffer, &Buffer)> {
        self.tables.as_ref().map(|t| (&t.all[VISIBLE], &t.all[DRAWS]))
    }

    pub fn run(
        &mut self,
        frame: &mut Frame<'_>,
        store: &Store,
        views: &[record::View],
        chunks: usize,
        ranks: usize,
        draws: u32,
    ) -> Result<(), Error> {
        let sizes = Sizes { ranks: ranks as u32, slots: (chunks * CHUNK) as u32, draws };
        self.make_room(frame.gpu(), store, sizes, views.len() as u64)?;
        let Some(tables) = &self.tables else { return Ok(()) };
        frame.upload(&self.views, 0, bytemuck::cast_slice(views))?;
        frame.upload(&self.arguments, 0, bytemuck::cast_slice(&[0u32, 0, 1, 0]))?;

        let count = views.len() as u32;
        let mut pass = frame.compute("cull");
        pass.group(0, &tables.scene);
        pass.group(1, &tables.work);
        let all = sizes.ranks.div_ceil(64);
        let s = &self.steps;
        pass.pipeline(&s.look_at_chunks);
        pass.group(2, &tables.lists[0]);
        pass.immediates(&sizes);
        pass.run(all.min(LINE), all.div_ceil(LINE), count);
        pass.pipeline(&s.look_at_objects);
        pass.group(2, &tables.lists[1]);
        pass.immediates(&sizes);
        pass.run_from(&self.arguments, 0);
        pass.pipeline(&s.add_in_blocks);
        pass.immediates(&sizes);
        pass.run(sizes.ranks.div_ceil(BLOCK as u32), 1, count);
        pass.pipeline(&s.add_blocks);
        pass.immediates(&sizes);
        pass.run(count, 1, 1);
        pass.pipeline(&s.write_objects);
        pass.immediates(&sizes);
        pass.run_from(&self.arguments, 0);
        pass.pipeline(&s.write_draws);
        pass.immediates(&sizes);
        pass.run(draws.div_ceil(64), count, 1);
        drop(pass);
        frame.read(&tables.all[STATS_AT], 0..(views.len() * STATS * 4) as u64)?;
        Ok(())
    }

    /// There is nothing to look at. Lets go of the scene that was drawn before, which may not exist any more.
    pub fn rest(&mut self) {
        self.tables = None;
    }

    /// Makes the tables large enough. Nothing in them has to survive.
    fn make_room(&mut self, gpu: &Gpu, store: &Store, sizes: Sizes, views: u64) -> Result<(), Error> {
        let (ranks, slots) = (u64::from(sizes.ranks), u64::from(sizes.slots));
        let needed = [
            ranks * 4,
            ranks * 32,
            ranks * 8,
            ranks * 16,
            (ranks.div_ceil(BLOCK) + 2) * LEVELS * 4,
            slots * 4,
            u64::from(sizes.draws) * 20,
            (STATS * 4) as u64,
        ]
        .map(|bytes| bytes * views);
        let old = self.tables.take();
        let fits = |t: &Tables| t.all.iter().zip(needed).all(|(b, n)| n <= b.size());
        let all = match old {
            Some(tables) if fits(&tables) => {
                if tables.version == store.version {
                    self.tables = Some(tables);
                    return Ok(());
                }
                tables.all
            }
            old => {
                let names = ["list", "codes", "counts", "within", "sums", "visible", "draws", "stats"];
                let uses = |n| match n {
                    VISIBLE => Uses::TABLE | Uses::VERTEX,
                    DRAWS => Uses::TABLE | Uses::ARGUMENTS,
                    _ => Uses::TABLE,
                };
                let mut all = Vec::with_capacity(needed.len());
                for (n, (name, bytes)) in names.into_iter().zip(needed).enumerate() {
                    // A quarter more than before, so that a growing scene does not cost new tables in every frame.
                    let before = old.as_ref().map_or(0, |t| t.all[n].size());
                    let size = if bytes <= before { before } else { bytes.max(before + before / 4) };
                    all.push(gpu.buffer(name, size.min(gpu.max_buffer()).max(bytes), uses(n))?);
                }
                let Ok(all) = <[Buffer; 8]>::try_from(all) else { return Ok(()) };
                all
            }
        };
        let tables = [&store.objects, &store.meshes, &store.chunks, &store.ranks, &store.draws];
        let mut binds = vec![Bind::Buffer(&self.views)];
        binds.extend(tables.map(|t| Bind::Buffer(&t.buffer)));
        self.tables = Some(Tables {
            version: store.version,
            scene: gpu.group("scene", &self.scene, &binds)?,
            work: gpu.group("work", &self.work, &all.each_ref().map(Bind::Buffer))?,
            lists: [
                gpu.group("list", &self.lists[0], &[Bind::Buffer(&self.arguments)])?,
                gpu.group("list", &self.lists[1], &[Bind::Buffer(&self.arguments)])?,
            ],
            all,
        });
        Ok(())
    }
}

impl Cull {
    pub fn look_back(&self, gpu: &Gpu, scene: &crate::Scene, view: usize) -> Result<Vec<(u32, u32)>, Error> {
        let Some(tables) = &self.tables else { return Ok(Vec::new()) };
        let rows = u64::from(scene.draws.0 + scene.draws.1);
        let slots = (scene.chunk_count() * CHUNK) as u64;
        let Some(store) = scene.store.as_ref().filter(|_| rows > 0) else { return Ok(Vec::new()) };
        let read = |buffer: &Buffer, first: u64, words: u64| -> Result<Vec<u32>, Error> {
            Ok(bytemuck::pod_collect_to_vec(&gpu.read_buffer(buffer, first * 4..(first + words) * 4)?))
        };
        let draws = read(&tables.all[DRAWS], view as u64 * rows * 5, rows * 5)?;
        let visible = read(&tables.all[VISIBLE], 0, tables.all[VISIBLE].size() / 4)?;
        let levels = read(&store.draws.buffer, 0, rows * 8)?;
        let mut seen = Vec::new();
        for (draw, row) in draws.as_chunks::<5>().0.iter().zip(levels.as_chunks::<8>().0) {
            let first = draw[4] as usize;
            assert!(
                draw[4] as u64 >= view as u64 * slots && draw[4] as u64 + draw[1] as u64 <= (view as u64 + 1) * slots
            );
            seen.extend(visible[first..first + draw[1] as usize].iter().map(|slot| (*slot, row[3])));
        }
        Ok(seen)
    }
}
