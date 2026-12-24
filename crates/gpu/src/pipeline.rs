//! Shaders and pipelines.

use std::sync::OnceLock;
use std::sync::atomic::Ordering;

use crate::ready::{self, Key, Ready};
use crate::resource::{Format, Layout};
use crate::{Backend, Error, Gpu, device};

/// WGSL. Access outside of a table and endless loops stay harmless, that part is always on.
pub struct Shader {
    name: String,
    /// All parts behind each other, and where each of them ends.
    text: String,
    parts: Vec<(String, u32)>,
    ready: Ready,
    /// Checked by wgpu. Only made when something in it is not ready.
    checked: OnceLock<Result<wgpu::ShaderModule, Error>>,
}

pub struct ComputePipeline(pub(crate) wgpu::ComputePipeline);
pub struct DrawPipeline(pub(crate) wgpu::RenderPipeline);

pub struct ComputeSpec<'a> {
    pub shader: &'a Shader,
    /// Name of the function in the shader, and of the pipeline.
    pub entry: &'a str,
    pub layouts: &'a [&'a Layout],
    /// Bytes that are set directly in a pass, up to 64.
    pub immediates: u32,
}

/// One number or group of numbers of a vertex.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VertexKind {
    /// Four whole numbers of 16 bits.
    Wholes,
    /// Two numbers from -1 to 1, 16 bits each.
    SignedPair,
    /// Two numbers from 0 to 1, 16 bits each.
    Pair,
    /// One whole number of 32 bits.
    Whole,
    /// Two ordinary numbers.
    Floats,
    /// Four numbers from 0 to 1, 8 bits each.
    Bytes,
}

/// One buffer that feeds vertices.
pub struct Vertices<'a> {
    /// Bytes from one entry to the next.
    pub stride: u64,
    /// One entry for every object instead of one for every vertex.
    pub per_object: bool,
    /// Location in the shader, kind, and byte within the entry.
    pub parts: &'a [(u32, VertexKind, u64)],
}

/// Which sides of triangles are left out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cull {
    Back,
    Front,
    None,
}

/// How a pipeline uses the depth picture. Greater means nearer everywhere: 1 is close to the eye, 0 is infinitely far.
/// Floats are finest near 0, so this spreads their precision evenly over the distance.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Depth {
    /// [`Format::Depth`] or [`Format::ShadowDepth`].
    pub format: Format,
    pub write: bool,
    /// Also draw where the depth is equal. For the sky, which lies at 0.
    pub equal: bool,
    /// Also draw what something else hides.
    pub hidden: bool,
    /// Moves surfaces away from the eye: a fixed part and one that grows with the slope. For shadow maps.
    pub bias: (i32, f32),
    /// Things in front of the near end are pressed onto it instead of being cut off. For shadow maps.
    pub clamp: bool,
}

pub struct DrawSpec<'a> {
    pub name: &'a str,
    pub shader: &'a Shader,
    pub vertex: &'a str,
    pub fragment: Option<&'a str>,
    pub layouts: &'a [&'a Layout],
    pub immediates: u32,
    pub vertices: &'a [Vertices<'a>],
    pub colours: &'a [Format],
    pub depth: Option<Depth>,
    pub samples: u32,
    pub cull: Cull,
    /// What it draws lies over what is there already. Its fourth number says how much of that it hides, and the others
    /// are added as they are.
    pub see_through: bool,
}

impl Gpu {
    /// Puts a shader together from named parts, in this order. Errors name the part and the line in it.
    pub fn shader(&self, name: &str, parts: &[(&str, &str)]) -> Result<Shader, Error> {
        let shader = self.shader_with(name, parts, Ready::default());
        self.checked(&shader)?;
        Ok(shader)
    }

    /// The same, with what was translated before. Only what is not in there is looked at, when a pipeline needs it. So
    /// a mistake shows there.
    pub fn shader_with(&self, name: &str, parts: &[(&str, &str)], ready: Ready) -> Shader {
        let lines = |text: &str| text.bytes().filter(|b| *b == b'\n').count() as u32;
        Shader {
            name: name.to_owned(),
            text: parts.iter().map(|(_, text)| *text).collect(),
            parts: parts.iter().map(|(file, text)| ((*file).to_owned(), lines(text))).collect(),
            ready,
            checked: OnceLock::new(),
        }
    }

    fn checked(&self, shader: &Shader) -> Result<wgpu::ShaderModule, Error> {
        let make = || {
            let source = wgpu::ShaderSource::Wgsl(shader.text.as_str().into());
            let mut said = None;
            let made = self.make(&shader.name, |d| {
                let label = Some(shader.name.as_str());
                let module = d.create_shader_module(wgpu::ShaderModuleDescriptor { label, source });
                said = Some(device::now(module.get_compilation_info()));
                module
            });
            let messages = said.map(|s| s.messages).unwrap_or_default();
            match messages.iter().find(|m| m.message_type == wgpu::CompilationMessageType::Error) {
                Some(message) => Err(locate(shader, message)),
                None => made,
            }
        };
        shader.checked.get_or_init(make).clone()
    }

    /// The code for some functions of a shader that work together in one pipeline: from the file if all of them are
    /// ready, otherwise wgpu translates them.
    fn stages(
        &self,
        shader: &Shader,
        functions: &[(&'static str, &str)],
        layouts: &[&Layout],
        immediates: u32,
        samples: u32,
    ) -> Result<Vec<wgpu::ShaderModule>, Error> {
        let slots: Vec<_> = layouts.iter().map(|l| &l.slots).collect();
        // The code of one function also depends on the others: what one hands over, the next one receives.
        let about = format!("{functions:?} {slots:?} {immediates} {}", samples > 1);
        let keys: Vec<(&'static str, Key)> = functions
            .iter()
            .map(|(stage, _)| {
                let mut hash = blake3::Hasher::new();
                hash.update(stage.as_bytes()).update(about.as_bytes()).update(shader.text.as_bytes());
                (*stage, *hash.finalize().as_bytes())
            })
            .collect();
        let can = self.device.features().contains(wgpu::Features::PASSTHROUGH_SHADERS);
        let possible = can && self.backend() != Backend::Vulkan && !self.validation && !ready::recording(&keys);
        let found: Vec<_> = keys.iter().filter_map(|(_, key)| shader.ready.find(key)).collect();
        if !possible || found.len() < functions.len() {
            self.translated.fetch_add(functions.len() as u32, Ordering::Relaxed);
            return Ok(vec![self.checked(shader)?; functions.len()]);
        }
        let module = |(code, (_, name)): (&'static [u8], &(&str, &str))| {
            let entry_point = wgpu::PassthroughShaderEntryPoint { name: (*name).into(), workgroup_size: (0, 0, 0) };
            let description = wgpu::ShaderModuleDescriptorPassthrough {
                label: Some(&shader.name),
                entry_points: vec![entry_point].into(),
                dxil: Some(code.into()),
                ..Default::default()
            };
            // SAFETY: the code is part of this program. Microsoft's compiler made it from what wgpu itself wrote for the
            // same text, functions and layouts, with all checks of bounds and loops in it.
            #[allow(unsafe_code)]
            self.make(&shader.name, |d| unsafe { d.create_shader_module_passthrough(description) })
        };
        found.into_iter().zip(functions).map(module).collect()
    }

    /// How many functions of shaders had to be translated since the card was opened, because they were not ready.
    pub fn translated(&self) -> u32 {
        self.translated.load(Ordering::Relaxed)
    }

    fn pipeline_layout(&self, name: &str, layouts: &[&Layout], immediates: u32) -> Result<wgpu::PipelineLayout, Error> {
        let groups: Vec<_> = layouts.iter().map(|l| Some(&l.raw)).collect();
        let description = wgpu::PipelineLayoutDescriptor {
            label: Some(name),
            bind_group_layouts: &groups,
            immediate_size: immediates,
        };
        self.make(name, |d| d.create_pipeline_layout(&description))
    }

    pub fn compute_pipeline(&self, spec: &ComputeSpec<'_>) -> Result<ComputePipeline, Error> {
        let layout = self.pipeline_layout(spec.entry, spec.layouts, spec.immediates)?;
        let modules = self.stages(spec.shader, &[("cs", spec.entry)], spec.layouts, spec.immediates, 1)?;
        let description = wgpu::ComputePipelineDescriptor {
            label: Some(spec.entry),
            layout: Some(&layout),
            module: &modules[0],
            entry_point: Some(spec.entry),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            cache: None,
        };
        self.make(spec.entry, |d| ComputePipeline(d.create_compute_pipeline(&description)))
    }

    pub fn draw_pipeline(&self, spec: &DrawSpec<'_>) -> Result<DrawPipeline, Error> {
        let layout = self.pipeline_layout(spec.name, spec.layouts, spec.immediates)?;
        let functions: Vec<_> =
            [("vs", spec.vertex)].into_iter().chain(spec.fragment.map(|entry| ("ps", entry))).collect();
        let modules = self.stages(spec.shader, &functions, spec.layouts, spec.immediates, spec.samples)?;
        let attributes: Vec<Vec<wgpu::VertexAttribute>> = spec
            .vertices
            .iter()
            .map(|v| {
                v.parts
                    .iter()
                    .map(|&(shader_location, kind, offset)| wgpu::VertexAttribute {
                        shader_location,
                        offset,
                        format: match kind {
                            VertexKind::Wholes => wgpu::VertexFormat::Uint16x4,
                            VertexKind::SignedPair => wgpu::VertexFormat::Snorm16x2,
                            VertexKind::Pair => wgpu::VertexFormat::Unorm16x2,
                            VertexKind::Whole => wgpu::VertexFormat::Uint32,
                            VertexKind::Floats => wgpu::VertexFormat::Float32x2,
                            VertexKind::Bytes => wgpu::VertexFormat::Unorm8x4,
                        },
                    })
                    .collect()
            })
            .collect();
        let buffers: Vec<_> = spec
            .vertices
            .iter()
            .zip(&attributes)
            .map(|(v, attributes)| {
                Some(wgpu::VertexBufferLayout {
                    array_stride: v.stride,
                    step_mode: if v.per_object { wgpu::VertexStepMode::Instance } else { wgpu::VertexStepMode::Vertex },
                    attributes,
                })
            })
            .collect();
        let blend = spec.see_through.then_some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING);
        let targets: Vec<_> = spec
            .colours
            .iter()
            .map(|f| Some(wgpu::ColorTargetState { blend, ..wgpu::ColorTargetState::from(f.native()) }))
            .collect();
        let options = wgpu::PipelineCompilationOptions::default;
        let description = wgpu::RenderPipelineDescriptor {
            label: Some(spec.name),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &modules[0],
                entry_point: Some(spec.vertex),
                compilation_options: options(),
                buffers: &buffers,
            },
            primitive: wgpu::PrimitiveState {
                front_face: wgpu::FrontFace::Ccw,
                cull_mode: match spec.cull {
                    Cull::Back => Some(wgpu::Face::Back),
                    Cull::Front => Some(wgpu::Face::Front),
                    Cull::None => None,
                },
                unclipped_depth: spec.depth.is_some_and(|d| d.clamp),
                ..Default::default()
            },
            depth_stencil: spec.depth.map(|d| wgpu::DepthStencilState {
                format: d.format.native(),
                depth_write_enabled: Some(d.write),
                depth_compare: Some(match (d.hidden, d.equal) {
                    (true, _) => wgpu::CompareFunction::Always,
                    (false, true) => wgpu::CompareFunction::GreaterEqual,
                    (false, false) => wgpu::CompareFunction::Greater,
                }),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState { constant: d.bias.0, slope_scale: d.bias.1, clamp: 0.0 },
            }),
            multisample: wgpu::MultisampleState { count: spec.samples, ..Default::default() },
            fragment: spec.fragment.map(|entry| wgpu::FragmentState {
                module: &modules[1],
                entry_point: Some(entry),
                compilation_options: options(),
                targets: &targets,
            }),
            multiview_mask: None,
            cache: None,
        };
        self.make(spec.name, |d| DrawPipeline(d.create_render_pipeline(&description)))
    }
}

/// Turns a line of the whole text into a part and a line in it.
fn locate(shader: &Shader, message: &wgpu::CompilationMessage) -> Error {
    let mut line = message.location.map_or(1, |l| l.line_number);
    for (file, lines) in &shader.parts {
        if line <= *lines {
            return Error::Shader { file: file.clone(), line, message: message.message.clone() };
        }
        line -= lines;
    }
    Error::Shader { file: shader.name.clone(), line, message: message.message.clone() }
}
