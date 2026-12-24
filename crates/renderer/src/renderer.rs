//! The passes of a frame.

use std::collections::VecDeque;
use std::ops::Range;
use std::time::Duration;

use assets::Light;
use gpu::{
    Bind, Buffer, ColourTarget, DepthTarget, DrawPass, DrawPipeline, Format, Frames, Gpu, Group, Target, Texture,
    TextureSpec, Uses,
};

use crate::camera::Detail;
use crate::canvas::Canvases;
use crate::cull::{Cull, MAX_VIEWS, STATS};
use crate::guides::{Marks, Shown};
use crate::look::Shadow;
use crate::particles::{EACH, MAX_BURSTS};
use crate::passes::Passes;
use crate::record::{self, View};
use crate::report::Report;
use crate::shaders::Shaders;
use crate::store::{Pipes, Store};
use crate::{Camera, Error, Scene, refuse};

/// Bytes in each step of [`Renderer::load`]. Drivers keep the memory of finished uploads for some seconds, so larger steps
/// need more of it, and they are not faster.
const LOAD: u64 = 4 << 20;

/// Pictures in one frame.
const MAX_SHOTS: usize = 8;
/// Bytes from one shot to the next in their buffer. Cards want such rows to begin at multiples of 256.
const SHOT: u64 = (size_of::<record::Shot>() as u64).next_multiple_of(256);

/// How a renderer is made.
#[derive(Clone, Debug)]
pub struct Settings {
    /// Bytes that one frame may bring to the card at most. Moving objects come on top. Large scenes appear over
    /// several frames, instead of stopping the picture.
    pub upload: u64,
    /// 4 for smooth edges, or 1. With 4, a picture needs four times the memory while it is drawn.
    pub samples: u32,
    pub shadow: Shadow,
    /// For tests: replaces text in shaders, to see that a comparison of pictures notices.
    pub edits: Vec<(String, String)>,
    /// Can pictures show [`Scene::guides`]? Only tools for building need that.
    pub guides: bool,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings { upload: 4 << 20, samples: 4, shadow: Shadow::default(), edits: Vec::new(), guides: false }
    }
}

/// A picture that shall be taken.
pub struct Shot<'a> {
    pub camera: Camera,
    pub detail: Detail,
    /// Shall [`Scene::overlay`] and [`Scene::guides`] be seen? A mirror, for example, does not want that.
    pub overlay: bool,
    /// Receives the picture. Made with [`Renderer::picture`].
    pub picture: &'a Texture,
}

pub struct Renderer {
    frames: Frames,
    upload: u64,
    samples: u32,
    shadow: Shadow,
    pipes: Pipes,
    cull: Cull,
    passes: Passes,
    shots: Buffer,
    shadow_maps: Texture,
    /// The effects of all shots behind each other.
    bursts: Buffer,
    light: Group,
    canvases: Canvases,
    groups: Groups,
    // Used again in every frame, so that nothing is allocated.
    views: Vec<View>,
    rows: Vec<record::Shot>,
    order: Vec<(f32, usize)>,
    burst_rows: Vec<record::Burst>,
    /// Where the effects of each shot are in this list.
    burst_parts: Vec<Range<u32>>,
    /// Everything with an outline. Only for tools.
    marks: Option<Marks>,
    /// For each frame that is not reported yet: its number, and how many of the views belong to one picture.
    under_way: VecDeque<(u64, usize)>,
    /// Views for each picture of the last frame.
    each: usize,
    report: Report,
}

impl Renderer {
    pub fn new(gpu: &Gpu, settings: &Settings) -> Result<Renderer, Error> {
        let Settings { upload, samples, shadow, edits, guides } = settings;
        if ![1, 4].contains(samples) || !shadow.is_possible() {
            return refuse(format!("impossible settings: {samples} samples, {shadow:?}"));
        }
        let shaders = Shaders::new(edits)?;
        let ((pipes, cull), passes) = gpu.both(
            || gpu.both(|| Pipes::new(gpu, &shaders), || Cull::new(gpu, &shaders)),
            || Passes::new(gpu, &shaders, *samples, *guides),
        );
        let passes = passes?;
        let shots = gpu.buffer("shots", MAX_SHOTS as u64 * SHOT, Uses::UNIFORM)?;
        let side = if shadow.steps == 0 { 1 } else { shadow.size };
        let spec = TextureSpec::new("shadows", Format::ShadowDepth, side, side).target();
        let shadow_maps = gpu.texture(&TextureSpec { layers: shadow.steps.max(1), ..spec })?;
        let bursts = gpu.buffer("effects", (MAX_BURSTS * size_of::<record::Burst>()) as u64, Uses::TABLE)?;
        let binds = [
            Bind::Part(&shots, 0, SHOT),
            Bind::Texture(&shadow_maps),
            Bind::Sampler(&passes.shadow_edge),
            Bind::Buffer(&bursts),
        ];
        Ok(Renderer {
            frames: Frames::new(gpu)?,
            upload: *upload,
            samples: *samples,
            shadow: *shadow,
            pipes: pipes?,
            cull: cull?,
            light: gpu.group("light", &passes.light, &binds)?,
            passes,
            shots,
            shadow_maps,
            bursts,
            canvases: Canvases::default(),
            groups: Groups::default(),
            views: Vec::new(),
            rows: Vec::new(),
            order: Vec::new(),
            burst_rows: Vec::new(),
            burst_parts: Vec::new(),
            marks: if *guides { Some(Marks::new(gpu)?) } else { None },
            under_way: VecDeque::new(),
            each: 1,
            report: Report::default(),
        })
    }

    /// A texture that can receive pictures.
    pub fn picture(gpu: &Gpu, width: u32, height: u32) -> Result<Texture, Error> {
        Ok(gpu.texture(&TextureSpec::new("picture", Format::ColourSrgb, width, height).target())?)
    }

    /// Brings a whole scene to the card at once, without a limit. For tools that have no picture to keep moving.
    pub fn load(&mut self, gpu: &Gpu, scene: &mut Scene) -> Result<(), Error> {
        while scene.is_loading() {
            let mut frame = self.frames.begin(gpu)?;
            scene.sync(&mut frame, &self.pipes, LOAD)?;
            frame.submit()?;
        }
        self.frames.finish(gpu)?;
        self.frames.trim();
        scene.trim(gpu)
    }

    /// Writes down what all pictures of this frame look at. Returns how many views belong to each: the camera, then what
    /// the sun sees around it.
    fn look(&mut self, scene: &mut Scene, shots: &[Shot<'_>]) -> Result<usize, Error> {
        let around = &scene.surroundings;
        if !around.is_possible() {
            return refuse("the surroundings of a scene contain an impossible number");
        }
        let steps = if around.sun == Light::NONE { 0 } else { self.shadow.steps };
        let each = 1 + steps as usize;
        if shots.len() > MAX_SHOTS || shots.len() * each > MAX_VIEWS {
            let most = MAX_SHOTS.min(MAX_VIEWS / each);
            return refuse(format!("{} pictures at once, allowed are {most} with these shadows", shots.len()));
        }
        self.views.clear();
        self.rows.clear();
        self.burst_rows.clear();
        self.burst_parts.clear();
        scene.particles.begin_frame();
        for Shot { camera, detail, picture, .. } in shots {
            let (width, height) = (picture.width(), picture.height());
            let size = (width as f32, height as f32);
            let aspect = size.0 / size.1;
            let view = camera.view(width, height, *detail);
            let mut row = around.shot(camera, size, &view, &mut self.order);
            let first = self.burst_rows.len() as u32;
            let (rows, order) = (&mut self.burst_rows, &mut self.order);
            scene.particles.collect(camera, scene.blend, view.pixels, size.0 * size.1, rows, order);
            self.burst_parts.push(first..self.burst_rows.len() as u32);
            self.views.push(view);
            (row.steps, row.reach) = (steps, self.shadow.reach);
            for step in 0..steps {
                let Some(sun) = self.shadow.view(step, camera, aspect, around.towards_sun()) else {
                    return refuse("a camera is at the edge of the world");
                };
                self.views.push(sun.view);
                row.shadows[step as usize] = gpu::Mat4(sun.from_eye.to_cols_array_2d());
                row.texels[step as usize] = sun.texel;
            }
            self.rows.push(row);
        }
        Ok(each)
    }

    /// Draws one frame: the scene as each shot sees it.
    pub fn draw(&mut self, gpu: &Gpu, scene: &mut Scene, shots: &[Shot<'_>]) -> Result<(), Error> {
        let each = self.look(scene, shots)?;
        let mut frame = self.frames.begin(gpu)?;
        scene.sync(&mut frame, &self.pipes, self.upload)?;
        let Some(store) = &scene.store else { return Ok(()) };
        let (solid, thin) = scene.draws;
        let rows = solid + thin;
        if rows == 0 {
            self.cull.rest();
        } else if !shots.is_empty() {
            self.cull.run(&mut frame, store, &self.views, scene.chunk_count(), scene.rank_count(), rows)?;
        }
        for (n, row) in self.rows.iter().enumerate() {
            frame.upload(&self.shots, n as u64 * SHOT, bytemuck::bytes_of(row))?;
        }
        frame.upload(&self.bursts, 0, bytemuck::cast_slice(&self.burst_rows))?;
        let shot = Bind::Part(&self.shots, 0, SHOT);
        scene.overlay.sync(&mut frame, &self.passes.marks_layout, shot, &self.passes.smooth)?;
        if let Some(marks) = &mut self.marks {
            marks.begin_frame();
            for (n, Shot { camera, overlay, picture, .. }) in shots.iter().enumerate() {
                let size = (picture.width(), picture.height());
                if *overlay {
                    marks.collect(scene, camera, &self.views[n * each], size);
                } else {
                    marks.shown.push(Shown::default());
                }
            }
            marks.upload(&mut frame)?;
        }
        self.groups.refresh(gpu, &self.passes, self.cull.views(), store)?;
        let objects = self.groups.scene.as_ref().zip(self.groups.textures.as_ref()).zip(self.cull.results()).map(
            |(((_, scene), (_, textures)), (visible, draws))| Objects {
                scene,
                textures,
                store,
                visible,
                draws,
                solid,
                thin,
            },
        );

        for (n, Shot { camera, picture, overlay, .. }) in shots.iter().enumerate() {
            let first = n * each;
            let row = (n as u64 * SHOT) as u32;
            if let Some(objects) = &objects {
                for step in 1..each {
                    let depth =
                        DepthTarget { texture: &self.shadow_maps, layer: step - 1, clear: Some(0.0), keep: true };
                    let mut pass = frame.draw("shadow", &Target { colour: None, depth: Some(depth) })?;
                    objects.draw(&mut pass, &self.passes.shadow, None, (first + step) as u32);
                }
            }
            let bursts = &self.burst_parts[n];
            let size = (picture.width(), picture.height());
            let shot = Bind::Part(&self.shots, 0, SHOT);
            let guides = self.passes.guides.as_ref().filter(|_| *overlay);
            let grid = guides
                .zip(scene.guides.grid(camera, scene.surroundings.exposure))
                .map(|(guides, now)| (&guides.grid, now));
            let shown = self.marks.as_ref().map(|marks| (marks, &marks.shown[n]));
            let outlines = guides.zip(shown.filter(|(_, shown)| !shown.draws.is_empty() && shown.area[2..] != [0, 0]));
            let mask = outlines.as_ref().map(|(guides, _)| &guides.mask_layout);
            let canvas = self.canvases.get(&mut frame, size, self.samples, &self.passes.tone_layout, shot, mask)?;
            let more = !bursts.is_empty() || grid.is_some();
            let target = Target {
                colour: Some(ColourTarget { texture: &canvas.light, layer: 0, clear: Some([0.0; 4]), resolve: None }),
                depth: Some(DepthTarget {
                    texture: &canvas.depth,
                    layer: 0,
                    clear: Some(0.0),
                    keep: more || outlines.is_some(),
                }),
            };
            let mut pass = frame.draw("surface", &target)?;
            if let Some(objects) = &objects {
                objects.draw(&mut pass, &self.passes.surface, Some((&self.light, row)), first as u32);
            }
            if let Some((_, textures)) = &self.groups.textures
                && let Some((_, scene)) = &self.groups.scene
            {
                pass.pipeline(&self.passes.sky);
                pass.group(0, scene);
                pass.group(1, textures);
                pass.group_at(2, &self.light, row);
                pass.draw(0..3, 0..1);
            }
            drop(pass);

            if more
                && let Some((_, textures)) = &self.groups.textures
                && let Some((_, scene)) = &self.groups.scene
            {
                let keep = outlines.is_some();
                let target = Target {
                    colour: Some(ColourTarget { texture: &canvas.light, layer: 0, clear: None, resolve: None }),
                    depth: Some(DepthTarget { texture: &canvas.depth, layer: 0, clear: None, keep }),
                };
                let mut pass = frame.draw("particles", &target)?;
                if let Some((pipeline, now)) = &grid {
                    pass.pipeline(pipeline);
                    pass.group_at(0, &self.light, row);
                    pass.immediates(now);
                    pass.draw(0..3, 0..1);
                }
                if !bursts.is_empty() {
                    pass.pipeline(&self.passes.particles);
                    pass.group(0, scene);
                    pass.group(1, textures);
                    pass.group_at(2, &self.light, row);
                    // Two triangles each. One object with many corners is faster than many small objects.
                    pass.draw(bursts.start * EACH * 6..bursts.end * EACH * 6, 0..1);
                }
            }

            if let Some((guides, (marks, shown))) = &outlines
                && let (Some(objects), Some(mask)) = (&objects, &canvas.mask)
            {
                // Without several samples, there is nothing to take an average of.
                let (drawn, whole) =
                    if self.samples == 1 { (&mask.whole, None) } else { (&mask.drawn, Some(&mask.whole)) };
                let target = Target {
                    colour: Some(ColourTarget { texture: drawn, layer: 0, clear: Some([0.0; 4]), resolve: whole }),
                    depth: Some(DepthTarget { texture: &canvas.depth, layer: 0, clear: None, keep: false }),
                };
                let mut pass = frame.draw("mask", &target)?;
                for (all, pipelines) in [(true, &guides.mark[0]), (false, &guides.mark[1])] {
                    for draw in &marks.draws[shown.draws.clone()] {
                        let Some(marking) = draw.marking(first as u32, all) else { continue };
                        pass.pipeline(&pipelines[usize::from(draw.thin)]);
                        pass.group(0, objects.scene);
                        pass.group(1, objects.textures);
                        pass.immediates(&marking);
                        pass.vertices(0, &objects.store.places.buffer);
                        pass.vertices(1, &marks.objects);
                        pass.vertices(2, &objects.store.surfaces.buffer);
                        pass.indices(&objects.store.indices.buffer);
                        pass.draw_indexed(draw.indices.clone(), draw.base, draw.objects.clone());
                    }
                }
            }

            let colour = ColourTarget { texture: picture, layer: 0, clear: Some([0.0; 4]), resolve: None };
            let mut pass = frame.draw("tone", &Target { colour: Some(colour), depth: None })?;
            pass.pipeline(&self.passes.tone);
            pass.group_at(0, &canvas.tone, row);
            pass.draw(0..3, 0..1);
            if let Some((guides, (_, shown))) = &outlines
                && let Some(mask) = &canvas.mask
            {
                let [x, y, width, height] = shown.area;
                pass.within(x, y, width, height);
                pass.pipeline(&guides.outline);
                pass.group(0, &mask.group);
                pass.immediates(&scene.guides.lines());
                pass.draw(0..3, 0..1);
                pass.within(0, 0, size.0, size.1);
            }
            if *overlay && let Some((group, count)) = scene.overlay.on_card() {
                pass.pipeline(&self.passes.marks);
                pass.group_at(0, group, row);
                pass.draw(0..count * 6, 0..1);
            }
        }
        frame.submit()?;
        if self.under_way.len() >= 16 {
            self.under_way.pop_front();
        }
        self.under_way.push_back((self.frames.number(), each));
        self.each = each;
        Ok(())
    }

    /// Waits until the card can take another frame, so that the next [`Renderer::draw`] does not have to.
    pub fn wait(&mut self, gpu: &Gpu) -> Result<(), Error> {
        Ok(self.frames.wait(gpu)?)
    }

    /// How long the last call of [`Renderer::draw`] waited for the card.
    pub fn waited(&self) -> Duration {
        self.frames.waited()
    }

    /// Waits until everything is drawn.
    pub fn finish(&mut self, gpu: &Gpu) -> Result<(), Error> {
        Ok(self.frames.finish(gpu)?)
    }

    /// What the card did in the oldest frame that nobody has asked about yet. Known one or two frames later.
    pub fn next_report(&mut self) -> Option<&Report> {
        let done = self.frames.next_finished()?;
        let mut each = 1;
        while let Some((number, views)) = self.under_way.pop_front_if(|(number, _)| *number <= done.number) {
            if number == done.number {
                each = views;
            }
        }
        self.report.read(done, STATS, each);
        Some(&self.report)
    }

    /// Which places of the table a camera saw in the last frame, and in which level. Waits. For tests.
    #[doc(hidden)]
    pub fn look_back(&self, gpu: &Gpu, scene: &Scene, shot: usize) -> Result<Vec<(u32, u32)>, Error> {
        self.cull.look_back(gpu, scene, shot * self.each)
    }
}

/// Groups that point to the tables and textures of the scene that was drawn last.
#[derive(Default)]
struct Groups {
    scene: Option<(u64, Group)>,
    textures: Option<(u64, Group)>,
}

impl Groups {
    fn refresh(&mut self, gpu: &Gpu, passes: &Passes, views: &Buffer, store: &Store) -> Result<(), Error> {
        let outdated = |group: &Option<(u64, Group)>, version| group.as_ref().is_none_or(|(v, _)| *v != version);
        if outdated(&self.scene, store.version) {
            let tables = [views, &store.objects.buffer, &store.meshes.buffer, &store.materials.buffer];
            self.scene = Some((store.version, gpu.group("scene", &passes.scene, &tables.map(Bind::Buffer))?));
        }
        if outdated(&self.textures, store.textures_version) && !store.textures.is_empty() {
            let all: Vec<&Texture> = store.textures.iter().collect();
            let binds = [Bind::Textures(&all), Bind::Sampler(&passes.repeating)];
            self.textures = Some((store.textures_version, gpu.group("textures", &passes.textures, &binds)?));
        }
        Ok(())
    }
}

/// Everything that draws of objects need.
struct Objects<'a> {
    scene: &'a Group,
    textures: &'a Group,
    store: &'a Store,
    visible: &'a Buffer,
    draws: &'a Buffer,
    /// How many draws there are for things without holes, and behind them for thin things.
    solid: u32,
    thin: u32,
}

impl Objects<'_> {
    /// Draws what one view sees. `light` is a group and where its shot begins.
    fn draw(
        &self,
        pass: &mut DrawPass<'_>,
        [solid, thin]: &[DrawPipeline; 2],
        light: Option<(&Group, u32)>,
        view: u32,
    ) {
        for (pipeline, first, count) in [(solid, 0, self.solid), (thin, self.solid, self.thin)] {
            if count == 0 {
                continue;
            }
            pass.pipeline(pipeline);
            pass.group(0, self.scene);
            pass.group(1, self.textures);
            if let Some((light, shot)) = light {
                pass.group_at(2, light, shot);
            }
            pass.immediates(&view);
            pass.vertices(0, &self.store.places.buffer);
            pass.vertices(1, self.visible);
            pass.vertices(2, &self.store.surfaces.buffer);
            pass.indices(&self.store.indices.buffer);
            let row = view * (self.solid + self.thin) + first;
            pass.draw_many(self.draws, u64::from(row) * 20, count);
        }
    }
}
