//! Paints the panels of our own tools (D-0015). egui says which triangles, and this draws them with our graphics layer,
//! so that a tool uses one device for its panels and for the pictures of the renderer in them. Never part of a game.
//!
//! The target holds finished colours ([`Format::Plain`]), because egui mixes colours and not light.

pub mod input;
pub mod letters;
use std::collections::HashMap;

use egui::epaint::{ClippedPrimitive, ImageDelta, Primitive, Vertex, textures::TexturesDelta};
use egui::{Color32, Rect, TextureId};
use gpu::{
    Bind, Buffer, ColourTarget, Cull, DrawPipeline, DrawSpec, Edge, Error, Filter, Format, Frame, Frames, Gpu, Group,
    Layout, Sampler, Slot, Target, Texture, TextureSpec, Uses, VertexKind, Vertices,
};

/// Something that triangles are filled with.
struct Image {
    /// Pictures of the renderer belong to somebody else.
    own: Option<Texture>,
    group: Group,
    picture: bool,
}

pub struct Painter {
    layout: Layout,
    /// For images of egui, and for pictures of the renderer.
    pipelines: [DrawPipeline; 2],
    smooth: Sampler,
    vertices: Buffer,
    indices: Buffer,
    images: HashMap<TextureId, Image>,
    frames: Frames,
    pictures: u64,
}

/// What a paint job needed, for measurements.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Painted {
    pub triangles: usize,
    pub draws: usize,
}

impl Painter {
    pub fn new(gpu: &Gpu) -> Result<Painter, Error> {
        let layout = gpu.layout("panels", &[Slot::Texture, Slot::Sampler])?;
        let shader = gpu.shader("panels", &[("panels.wgsl", include_str!("panels.wgsl"))])?;
        let pipeline = |fragment| {
            gpu.draw_pipeline(&DrawSpec {
                name: fragment,
                shader: &shader,
                vertex: "corner",
                fragment: Some(fragment),
                layouts: &[&layout],
                immediates: 8,
                vertices: &[Vertices {
                    stride: size_of::<Vertex>() as u64,
                    per_object: false,
                    parts: &[(0, VertexKind::Floats, 0), (1, VertexKind::Floats, 8), (2, VertexKind::Bytes, 16)],
                }],
                colours: &[Format::Plain],
                depth: None,
                samples: 1,
                cull: Cull::None,
                see_through: true,
            })
        };
        Ok(Painter {
            pipelines: [pipeline("panel")?, pipeline("picture")?],
            layout,
            smooth: gpu.sampler("panels", Filter::Smooth(1), Edge::Clamp)?,
            vertices: gpu.buffer("panel corners", 1 << 20, Uses::VERTEX)?,
            indices: gpu.buffer("panel triangles", 1 << 19, Uses::INDEX)?,
            images: HashMap::new(),
            frames: Frames::new(gpu)?,
            pictures: 0,
        })
    }

    /// Makes a picture of the renderer usable in panels. The texture has to have the format [`Format::ColourSrgb`].
    pub fn add_picture(&mut self, gpu: &Gpu, texture: &Texture) -> Result<TextureId, Error> {
        self.pictures += 1;
        let id = TextureId::User(self.pictures);
        self.replace_picture(gpu, id, texture)?;
        Ok(id)
    }

    /// Shows another picture in the place of an earlier one, for example after its size has changed.
    pub fn replace_picture(&mut self, gpu: &Gpu, id: TextureId, texture: &Texture) -> Result<(), Error> {
        let group = gpu.group("picture", &self.layout, &[Bind::Texture(texture), Bind::Sampler(&self.smooth)])?;
        self.images.insert(id, Image { own: None, group, picture: texture.format() == Format::ColourSrgb });
        Ok(())
    }

    pub fn remove_picture(&mut self, id: TextureId) {
        self.images.remove(&id);
    }

    /// Paints everything into a texture and sends it to the card. `points` says how many pixels one unit of egui has.
    /// Behind the panels lies `ground`.
    pub fn paint(
        &mut self,
        gpu: &Gpu,
        target: &Texture,
        points: f32,
        ground: Color32,
        shapes: &[ClippedPrimitive],
        mut textures: TexturesDelta,
    ) -> Result<Painted, Error> {
        // egui complains about changes that nobody looks at, also after an error.
        let (set, free) = (std::mem::take(&mut textures.set), std::mem::take(&mut textures.free));
        let Painter { frames, images, layout, smooth, vertices, indices, .. } = self;
        let mut frame = frames.begin(gpu)?;
        for (id, changes) in &set {
            for change in changes {
                update(gpu, &mut frame, images, (layout, smooth), *id, change)?;
            }
        }
        let meshes =
            || shapes.iter().filter_map(|s| if let Primitive::Mesh(m) = &s.primitive { Some(m) } else { None });
        let corners: Vec<&[u8]> = meshes().map(|m| bytemuck::cast_slice(&m.vertices)).collect();
        let triangles: Vec<&[u8]> = meshes().map(|m| bytemuck::cast_slice(&m.indices)).collect();
        grow(gpu, vertices, "panel corners", Uses::VERTEX, &corners)?;
        grow(gpu, indices, "panel triangles", Uses::INDEX, &triangles)?;
        frame.upload_parts(vertices, 0, &corners)?;
        frame.upload_parts(indices, 0, &triangles)?;

        let (width, height) = (target.width(), target.height());
        let clear = ground.to_normalized_gamma_f32().map(f64::from);
        let colour = ColourTarget { texture: target, layer: 0, clear: Some(clear), resolve: None };
        let mut done = Painted::default();
        {
            let mut pass = frame.draw("panels", &Target { colour: Some(colour), depth: None })?;
            pass.vertices(0, &self.vertices);
            pass.wide_indices(&self.indices);
            let (mut corner, mut index) = (0, 0);
            for shape in shapes {
                let Primitive::Mesh(mesh) = &shape.primitive else { continue };
                let (first, base) = (index, corner);
                index += mesh.indices.len() as u32;
                corner += mesh.vertices.len() as i32;
                let Some([x, y, w, h]) = pixels(shape.clip_rect, points, (width, height)) else { continue };
                let Some(image) = self.images.get(&mesh.texture_id) else { continue };
                pass.pipeline(&self.pipelines[usize::from(image.picture)]);
                pass.immediates(&[width as f32 / points, height as f32 / points]);
                pass.group(0, &image.group);
                pass.within(x, y, w, h);
                pass.draw_indexed(first..index, base, 0..1);
                done.triangles += mesh.indices.len() / 3;
                done.draws += 1;
            }
        }
        frame.submit()?;
        for id in &free {
            self.images.remove(id);
        }
        Ok(done)
    }

    /// Waits until the card is not too far behind for another picture.
    pub fn wait(&mut self, gpu: &Gpu) -> Result<(), Error> {
        self.frames.wait(gpu)
    }

    /// Milliseconds of the card for the panels of the last picture it finished.
    pub fn card_ms(&mut self) -> Option<f64> {
        let mut last = None;
        while let Some(done) = self.frames.next_finished() {
            last = Some(done.total);
        }
        last
    }
}

fn update(
    gpu: &Gpu,
    frame: &mut Frame<'_>,
    images: &mut HashMap<TextureId, Image>,
    (layout, smooth): (&Layout, &Sampler),
    id: TextureId,
    change: &ImageDelta,
) -> Result<(), Error> {
    let egui::ImageData::Color(image) = &change.image;
    let [width, height] = image.resolution().map(|n| n as u32);
    let bytes: &[u8] = bytemuck::cast_slice(image.pixels());
    let [x, y] = change.pos.unwrap_or_default().map(|n| n as u32);
    if change.pos.is_none() {
        let texture = gpu.texture(&TextureSpec::new("panel image", Format::Plain, width, height))?;
        let group = gpu.group("panel image", layout, &[Bind::Texture(&texture), Bind::Sampler(smooth)])?;
        images.insert(id, Image { own: Some(texture), group, picture: false });
    }
    match images.get(&id) {
        Some(Image { own: Some(texture), .. }) => frame.upload_part(texture, 0, x..x + width, y..y + height, bytes),
        _ => Err(Error::Missing("the panel image that a part belongs to".into())),
    }
}

/// Makes a buffer large enough. It grows in large steps, so this is rare.
fn grow(gpu: &Gpu, buffer: &mut Buffer, name: &str, uses: Uses, parts: &[&[u8]]) -> Result<(), Error> {
    let size: usize = parts.iter().map(|p| p.len()).sum();
    if size as u64 > buffer.size() {
        *buffer = gpu.buffer(name, (size as u64).next_power_of_two(), uses)?;
    }
    Ok(())
}

/// The part of the target that a rectangle in points covers. `None` if that is nothing.
fn pixels(clip: Rect, points: f32, (width, height): (u32, u32)) -> Option<[u32; 4]> {
    let at = |value: f32, most: u32| (value * points).round().clamp(0.0, most as f32) as u32;
    let (left, right) = (at(clip.min.x, width), at(clip.max.x, width));
    let (top, bottom) = (at(clip.min.y, height), at(clip.max.y, height));
    (right > left && bottom > top).then_some([left, top, right - left, bottom - top])
}
