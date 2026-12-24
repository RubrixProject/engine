//! Things that live on the card: buffers, textures, samplers, and groups that hand them to shaders.

use std::num::NonZeroU32;
use std::ops::{BitOr, Range};
use std::sync::{Arc, Mutex, PoisonError};

use crate::{Error, Gpu};

/// What a buffer is used for. Copying into it and out of it is always possible.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Uses(wgpu::BufferUsages);

impl Uses {
    /// Read or written by shaders as a table.
    pub const TABLE: Uses = Uses(wgpu::BufferUsages::STORAGE);
    /// Small, and the same for a whole pass.
    pub const UNIFORM: Uses = Uses(wgpu::BufferUsages::UNIFORM);
    pub const VERTEX: Uses = Uses(wgpu::BufferUsages::VERTEX);
    pub const INDEX: Uses = Uses(wgpu::BufferUsages::INDEX);
    /// Holds the arguments of draws or of compute work.
    pub const ARGUMENTS: Uses = Uses(wgpu::BufferUsages::INDIRECT);
}

impl BitOr for Uses {
    type Output = Uses;
    fn bitor(self, other: Uses) -> Uses {
        Uses(self.0 | other.0)
    }
}

pub struct Buffer {
    pub(crate) raw: wgpu::Buffer,
    size: u64,
}

impl Buffer {
    pub fn size(&self) -> u64 {
        self.size
    }

    /// Refuses ranges outside of the buffer, where wgpu would stop the program.
    pub(crate) fn part(&self, range: &Range<u64>) -> Result<wgpu::BufferSlice<'_>, Error> {
        if range.start >= range.end || range.end > self.size {
            return Err(Error::invalid("buffer", format!("bytes {range:?} of a buffer with {}", self.size)));
        }
        Ok(self.raw.slice(range.clone()))
    }
}

/// How the pixels of a texture are stored. Whether numbers mean light or an sRGB code is part of it, so that a
/// shader never has to know.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Format {
    /// Finished pictures and colours of materials. Shaders read and write light, the card converts.
    ColourSrgb,
    /// Four numbers from 0 to 1.
    Plain,
    /// One number from 0 to 1.
    One,
    /// Like `ColourSrgb`, compressed to a quarter.
    CompressedColourSrgb,
    /// Like `Plain`, compressed to a quarter.
    CompressedPlain,
    /// Two numbers from 0 to 1, compressed to a quarter: normal maps.
    CompressedPair,
    /// Light without an upper limit, three small floats.
    Light,
    /// Exact enough for a camera that sees from centimetres to kilometres.
    Depth,
    /// Half as large. Enough for a shadow map, where depth is spread evenly over a few hundred metres.
    ShadowDepth,
    /// One whole number for every pixel.
    Number,
}

impl Format {
    pub(crate) fn native(self) -> wgpu::TextureFormat {
        match self {
            Format::ColourSrgb => wgpu::TextureFormat::Rgba8UnormSrgb,
            Format::Plain => wgpu::TextureFormat::Rgba8Unorm,
            Format::One => wgpu::TextureFormat::R8Unorm,
            Format::CompressedColourSrgb => wgpu::TextureFormat::Bc7RgbaUnormSrgb,
            Format::CompressedPlain => wgpu::TextureFormat::Bc7RgbaUnorm,
            Format::CompressedPair => wgpu::TextureFormat::Bc5RgUnorm,
            Format::Light => wgpu::TextureFormat::Rg11b10Ufloat,
            Format::Depth => wgpu::TextureFormat::Depth32Float,
            Format::ShadowDepth => wgpu::TextureFormat::Depth16Unorm,
            Format::Number => wgpu::TextureFormat::R32Uint,
        }
    }

    /// Pixels are stored in squares with this side.
    pub fn block_side(self) -> u32 {
        match self {
            Format::CompressedColourSrgb | Format::CompressedPlain | Format::CompressedPair => 4,
            _ => 1,
        }
    }

    pub fn block_bytes(self) -> u32 {
        match self {
            Format::CompressedColourSrgb | Format::CompressedPlain | Format::CompressedPair => 16,
            Format::ShadowDepth => 2,
            Format::One => 1,
            _ => 4,
        }
    }

    /// Bytes of one row of blocks and the number of such rows, for a picture of this size.
    pub fn rows(self, width: u32, height: u32) -> (u32, u32) {
        (width.div_ceil(self.block_side()) * self.block_bytes(), height.div_ceil(self.block_side()))
    }
}

#[derive(Clone, Copy, Debug)]
pub struct TextureSpec<'a> {
    pub name: &'a str,
    pub format: Format,
    pub width: u32,
    pub height: u32,
    /// 0 for an ordinary texture, otherwise the number of pictures on top of each other.
    pub layers: u32,
    /// The picture and its smaller versions, each half as large.
    pub levels: u32,
    /// Samples for each pixel, 1 or 4.
    pub samples: u32,
    /// Can passes draw into it?
    pub target: bool,
}

impl<'a> TextureSpec<'a> {
    pub fn new(name: &'a str, format: Format, width: u32, height: u32) -> TextureSpec<'a> {
        TextureSpec { name, format, width, height, layers: 0, levels: 1, samples: 1, target: false }
    }

    pub fn target(self) -> TextureSpec<'a> {
        TextureSpec { target: true, ..self }
    }
}

pub struct Texture {
    pub(crate) raw: wgpu::Texture,
    /// Everything, for shaders.
    pub(crate) view: wgpu::TextureView,
    /// One picture each, for drawing.
    pub(crate) layers: Vec<wgpu::TextureView>,
    format: Format,
}

impl Texture {
    /// The next picture of a window, which nobody but the window made.
    pub(crate) fn of_window(raw: wgpu::Texture, format: Format) -> Texture {
        let view = raw.create_view(&wgpu::TextureViewDescriptor::default());
        Texture { layers: vec![view.clone()], view, raw, format }
    }

    pub fn width(&self) -> u32 {
        self.raw.width()
    }
    pub fn height(&self) -> u32 {
        self.raw.height()
    }
    pub fn levels(&self) -> u32 {
        self.raw.mip_level_count()
    }
    pub fn format(&self) -> Format {
        self.format
    }
    /// Width and height of one of the smaller versions.
    pub fn level_size(&self, level: u32) -> (u32, u32) {
        ((self.width() >> level).max(1), (self.height() >> level).max(1))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Filter {
    /// Between pixels and between smaller versions. The number is for surfaces seen at an angle, 1 to 16.
    Smooth(u16),
    /// Answers how much of the surroundings is not nearer than a given depth. Greater depth means nearer.
    Compare,
}

/// What lies beyond the border of a texture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Repeat,
    Clamp,
}

pub struct Sampler(pub(crate) wgpu::Sampler);

/// What a shader finds at one place of a group.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    Uniform,
    /// One of several rows of the same kind. [`DrawPass::group_at`](crate::DrawPass::group_at) says which one. Better
    /// than an array in the shader, which doubled the time that DX12 needed to translate it.
    UniformRow,
    /// A table that is only read.
    Read,
    /// A table that a compute shader changes.
    Write,
    Texture,
    /// A texture with several samples for each pixel, read one by one.
    Samples,
    Depth,
    /// Depth pictures on top of each other.
    DepthLayers,
    /// Up to this many textures, chosen by number in the shader.
    Textures(u32),
    Sampler,
    Compare,
}

/// The order of things in a group.
pub struct Layout {
    pub(crate) raw: wgpu::BindGroupLayout,
    pub(crate) slots: Vec<Slot>,
}

/// Something for a slot.
#[derive(Clone, Copy)]
pub enum Bind<'a> {
    Buffer(&'a Buffer),
    /// A part of a buffer: where it begins, in steps of 256 bytes, and how long it is.
    Part(&'a Buffer, u64, u64),
    Texture(&'a Texture),
    Textures(&'a [&'a Texture]),
    Sampler(&'a Sampler),
}

pub struct Group {
    pub(crate) raw: wgpu::BindGroup,
    _room: Option<Room>,
}

/// Counts groups with textures. When DX12 has no room for one more, wgpu gives up the whole card, so it never gets there.
#[derive(Default)]
pub(crate) struct Rooms(Mutex<Taken>);

#[derive(Default)]
struct Taken {
    /// By groups that exist, and by those that are gone.
    all: u32,
    /// Since somebody last waited for the card. An unfinished frame may still need them.
    gone: u32,
}

/// The room of one group.
struct Room(Arc<Rooms>);

impl Drop for Room {
    fn drop(&mut self) {
        self.0.0.lock().unwrap_or_else(PoisonError::into_inner).gone += 1;
    }
}

impl Gpu {
    /// At least 4 bytes, and a multiple of 4.
    pub fn buffer(&self, name: &str, size: u64, uses: Uses) -> Result<Buffer, Error> {
        let size = size.max(4).next_multiple_of(4);
        if size > self.max_buffer() {
            return Err(Error::invalid(name, format!("{size} bytes, but one buffer holds {}", self.max_buffer())));
        }
        let usage = uses.0 | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC;
        let description = wgpu::BufferDescriptor { label: Some(name), size, usage, mapped_at_creation: false };
        Ok(Buffer { raw: self.make(name, |d| d.create_buffer(&description))?, size })
    }

    pub fn texture(&self, spec: &TextureSpec<'_>) -> Result<Texture, Error> {
        let mut usage = wgpu::TextureUsages::TEXTURE_BINDING;
        if spec.samples == 1 {
            usage |= wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST;
        }
        if spec.target {
            usage |= wgpu::TextureUsages::RENDER_ATTACHMENT;
        }
        let layers = spec.layers.max(1);
        let description = wgpu::TextureDescriptor {
            label: Some(spec.name),
            size: wgpu::Extent3d { width: spec.width, height: spec.height, depth_or_array_layers: layers },
            mip_level_count: spec.levels,
            sample_count: spec.samples,
            dimension: wgpu::TextureDimension::D2,
            format: spec.format.native(),
            usage,
            view_formats: &[],
            texture_binding_view_dimension: None,
        };
        let raw = self.make(spec.name, |d| d.create_texture(&description))?;
        let dimension =
            |stack| if stack { wgpu::TextureViewDimension::D2Array } else { wgpu::TextureViewDimension::D2 };
        let view = |first: u32, stack: bool, levels: Option<u32>| {
            raw.create_view(&wgpu::TextureViewDescriptor {
                label: Some(spec.name),
                dimension: Some(dimension(stack)),
                base_array_layer: first,
                array_layer_count: Some(if stack { layers } else { 1 }),
                mip_level_count: levels,
                ..Default::default()
            })
        };
        self.make(spec.name, |_| Texture {
            view: view(0, spec.layers > 0, None),
            layers: if spec.target { (0..layers).map(|l| view(l, false, Some(1))).collect() } else { Vec::new() },
            raw: raw.clone(),
            format: spec.format,
        })
    }

    pub fn sampler(&self, name: &str, filter: Filter, edge: Edge) -> Result<Sampler, Error> {
        let address = match edge {
            Edge::Repeat => wgpu::AddressMode::Repeat,
            Edge::Clamp => wgpu::AddressMode::ClampToEdge,
        };
        let (anisotropy, compare) = match filter {
            Filter::Smooth(n) => (n, None),
            Filter::Compare => (1, Some(wgpu::CompareFunction::GreaterEqual)),
        };
        let description = wgpu::SamplerDescriptor {
            label: Some(name),
            address_mode_u: address,
            address_mode_v: address,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: if compare.is_some() {
                wgpu::MipmapFilterMode::Nearest
            } else {
                wgpu::MipmapFilterMode::Linear
            },
            anisotropy_clamp: anisotropy,
            compare,
            ..Default::default()
        };
        self.make(name, |d| Sampler(d.create_sampler(&description)))
    }

    pub fn layout(&self, name: &str, slots: &[Slot]) -> Result<Layout, Error> {
        use wgpu::{
            BindingType as Type, BufferBindingType, SamplerBindingType, ShaderStages, TextureSampleType,
            TextureViewDimension as View,
        };
        let texture =
            |sample_type, view_dimension, multisampled| Type::Texture { sample_type, view_dimension, multisampled };
        let light = TextureSampleType::Float { filterable: true };
        let everywhere = ShaderStages::VERTEX_FRAGMENT | ShaderStages::COMPUTE;
        let looking = ShaderStages::FRAGMENT | ShaderStages::COMPUTE;
        let entries: Vec<_> = slots
            .iter()
            .zip(0..)
            .map(|(slot, binding)| {
                let chosen_later = *slot == Slot::UniformRow;
                let buffer = |ty| Type::Buffer { ty, has_dynamic_offset: chosen_later, min_binding_size: None };
                let (visibility, ty) = match slot {
                    Slot::Uniform | Slot::UniformRow => (everywhere, buffer(BufferBindingType::Uniform)),
                    Slot::Read => (everywhere, buffer(BufferBindingType::Storage { read_only: true })),
                    Slot::Write => (ShaderStages::COMPUTE, buffer(BufferBindingType::Storage { read_only: false })),
                    Slot::Texture | Slot::Textures(_) => (looking, texture(light, View::D2, false)),
                    Slot::Samples => (looking, texture(TextureSampleType::Float { filterable: false }, View::D2, true)),
                    Slot::Depth => (looking, texture(TextureSampleType::Depth, View::D2, false)),
                    Slot::DepthLayers => (everywhere, texture(TextureSampleType::Depth, View::D2Array, false)),
                    Slot::Sampler => (looking, Type::Sampler(SamplerBindingType::Filtering)),
                    Slot::Compare => (everywhere, Type::Sampler(SamplerBindingType::Comparison)),
                };
                let count = if let Slot::Textures(most) = slot { NonZeroU32::new(*most) } else { None };
                wgpu::BindGroupLayoutEntry { binding, visibility, ty, count }
            })
            .collect();
        let description = wgpu::BindGroupLayoutDescriptor { label: Some(name), entries: &entries };
        self.make(name, |d| Layout { raw: d.create_bind_group_layout(&description), slots: slots.to_vec() })
    }

    pub fn group(&self, name: &str, layout: &Layout, binds: &[Bind<'_>]) -> Result<Group, Error> {
        let lists: Vec<Vec<&wgpu::TextureView>> = binds
            .iter()
            .map(|b| if let Bind::Textures(many) = b { many.iter().map(|t| &t.view).collect() } else { Vec::new() })
            .collect();
        let entries: Vec<_> = binds
            .iter()
            .zip(&lists)
            .zip(0..)
            .map(|((bind, list), binding)| wgpu::BindGroupEntry {
                binding,
                resource: match bind {
                    Bind::Buffer(b) => b.raw.as_entire_binding(),
                    Bind::Part(b, offset, size) => wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: &b.raw,
                        offset: *offset,
                        size: wgpu::BufferSize::new(*size),
                    }),
                    Bind::Texture(t) => wgpu::BindingResource::TextureView(&t.view),
                    Bind::Textures(_) => wgpu::BindingResource::TextureViewArray(list),
                    Bind::Sampler(s) => wgpu::BindingResource::Sampler(&s.0),
                },
            })
            .collect();
        let room = if binds.iter().any(|b| matches!(b, Bind::Textures(_))) { Some(self.room(name)?) } else { None };
        let description = wgpu::BindGroupDescriptor { label: Some(name), layout: &layout.raw, entries: &entries };
        let raw = self.make(name, |d| d.create_bind_group(&description))?;
        Ok(Group { raw, _room: room })
    }

    /// Room for one more group with textures.
    fn room(&self, name: &str) -> Result<Room, Error> {
        let mut taken = self.rooms.0.lock().unwrap_or_else(PoisonError::into_inner);
        if taken.all >= self.texture_groups {
            self.wait_until_idle()?;
            taken.all -= std::mem::take(&mut taken.gone);
        }
        if taken.all >= self.texture_groups {
            let message = format!("{} groups with textures exist, and there is room for no more", taken.all);
            return Err(Error::invalid(name, message));
        }
        taken.all += 1;
        Ok(Room(self.rooms.clone()))
    }
}
