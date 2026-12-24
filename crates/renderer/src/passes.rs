//! Pipelines for drawing, and what they expect.

use gpu::{
    Cull as Sides, Depth, DrawPipeline, DrawSpec, Edge, Filter, Format, Gpu, Layout, MAX_TEXTURES, Sampler, Slot,
    VertexKind, Vertices,
};

use crate::Error;
use crate::guides::{GridNow, Lines, Marking};
use crate::shaders::Shaders;

pub(crate) struct Passes {
    /// Views, objects, meshes, materials.
    pub scene: Layout,
    /// All textures, and how they are read.
    pub textures: Layout,
    /// A shot, all shadow maps, and the effects that run.
    pub light: Layout,
    /// A shot and the light that its camera received.
    pub tone_layout: Layout,
    /// A shot, the marks on top of it, and their texture.
    pub marks_layout: Layout,
    pub repeating: Sampler,
    pub shadow_edge: Sampler,
    pub smooth: Sampler,
    /// For things without holes, and for thin ones.
    pub surface: [DrawPipeline; 2],
    pub shadow: [DrawPipeline; 2],
    pub sky: DrawPipeline,
    pub particles: DrawPipeline,
    pub tone: DrawPipeline,
    pub marks: DrawPipeline,
    pub guides: Option<GuidePasses>,
}

/// Outlines and a grid. Only tools want them.
pub(crate) struct GuidePasses {
    /// The mask, with the average of all samples.
    pub mask_layout: Layout,
    /// Everything that is marked, without holes and thin. Then the same, as far as nothing hides it.
    pub mark: [[DrawPipeline; 2]; 2],
    pub outline: DrawPipeline,
    pub grid: DrawPipeline,
}

const PLACE: Vertices<'static> = Vertices { stride: 8, per_object: false, parts: &[(0, VertexKind::Wholes, 0)] };
const OBJECT: Vertices<'static> = Vertices { stride: 4, per_object: true, parts: &[(3, VertexKind::Whole, 0)] };
const SURFACE: Vertices<'static> =
    Vertices { stride: 8, per_object: false, parts: &[(1, VertexKind::SignedPair, 0), (2, VertexKind::Pair, 4)] };

impl Passes {
    pub fn new(gpu: &Gpu, shaders: &Shaders, samples: u32, guides: bool) -> Result<Passes, Error> {
        let scene = gpu.layout("scene", &[Slot::Uniform, Slot::Read, Slot::Read, Slot::Read])?;
        let textures = gpu.layout("textures", &[Slot::Textures(MAX_TEXTURES), Slot::Sampler])?;
        let light = gpu.layout("light", &[Slot::UniformRow, Slot::DepthLayers, Slot::Compare, Slot::Read])?;
        let picture = if samples == 1 { Slot::Texture } else { Slot::Samples };
        let tone_layout = gpu.layout("tone", &[Slot::UniformRow, picture])?;
        let marks_layout = gpu.layout("marks", &[Slot::UniformRow, Slot::Read, Slot::Texture, Slot::Sampler])?;

        let depth =
            Depth { format: Format::Depth, write: true, equal: false, hidden: false, bias: (0, 0.0), clamp: false };
        let spec = DrawSpec {
            name: "",
            shader: &shaders.make(gpu, "surface"),
            vertex: "surface_corner",
            fragment: None,
            layouts: &[&scene, &textures, &light],
            // The number of the view.
            immediates: 4,
            vertices: &[PLACE, OBJECT, SURFACE],
            colours: &[Format::Light],
            depth: Some(depth),
            samples,
            cull: Sides::Back,
            see_through: false,
        };
        let shadow_shader = shaders.make(gpu, "shadow");
        // Both sides are drawn, so that a wall without a back throws a shadow too.
        let shadow = DrawSpec {
            shader: &shadow_shader,
            layouts: &[&scene, &textures],
            colours: &[],
            depth: Some(Depth { format: Format::ShadowDepth, bias: (0, -1.5), clamp: true, ..depth }),
            samples: 1,
            cull: Sides::None,
            ..spec
        };
        let solid = DrawSpec { name: "solid", fragment: Some("surface_solid"), ..spec };
        let thin = DrawSpec { name: "thin", fragment: Some("surface_thin"), cull: Sides::None, ..spec };
        let shadow_solid = DrawSpec { name: "shadow", vertex: "shadow_solid", vertices: &[PLACE, OBJECT], ..shadow };
        let shadow_thin =
            DrawSpec { name: "thin shadow", vertex: "shadow_thin", fragment: Some("shadow_holes"), ..shadow };
        let sky = DrawSpec {
            name: "sky",
            vertex: "sky_corner",
            fragment: Some("sky_behind"),
            vertices: &[],
            depth: Some(Depth { write: false, equal: true, ..depth }),
            cull: Sides::None,
            ..spec
        };
        let particles = DrawSpec {
            name: "particles",
            shader: &shaders.make(gpu, "particles"),
            vertex: "particle_corner",
            fragment: Some("particle"),
            depth: Some(Depth { write: false, ..depth }),
            see_through: true,
            ..sky
        };
        let tone = DrawSpec {
            name: "tone",
            shader: &shaders.make(gpu, "tone"),
            vertex: "whole_picture",
            fragment: Some(if samples == 1 { "tone_one" } else { "tone_four" }),
            layouts: &[&tone_layout],
            immediates: 0,
            vertices: &[],
            colours: &[Format::ColourSrgb],
            depth: None,
            samples: 1,
            cull: Sides::None,
            see_through: false,
        };
        let marks = DrawSpec {
            name: "marks",
            shader: &shaders.make(gpu, "marks"),
            vertex: "mark_corner",
            fragment: Some("mark"),
            layouts: &[&marks_layout],
            see_through: true,
            ..tone
        };
        let guides = if guides {
            let shader = shaders.make(gpu, "guides");
            let mask_layout = gpu.layout("mask", &[Slot::Texture])?;
            // Drawn like shadows: from both sides. But only into the mask.
            let mark = DrawSpec {
                name: "mark",
                shader: &shader,
                vertex: "marked_corner",
                fragment: Some("marked_solid"),
                layouts: &[&scene, &textures],
                immediates: size_of::<Marking>() as u32,
                colours: &[Format::Plain],
                depth: Some(Depth { write: false, hidden: true, ..depth }),
                samples,
                cull: Sides::None,
                see_through: true,
                ..spec
            };
            // Its surface lies exactly where it was drawn before. A little closer to the eye, so that it always counts.
            let seen = DrawSpec { depth: Some(Depth { write: false, equal: true, bias: (16, 1.0), ..depth }), ..mark };
            let outline = DrawSpec {
                name: "outline",
                vertex: "whole_picture",
                fragment: Some("outline"),
                layouts: &[&mask_layout],
                immediates: size_of::<Lines>() as u32,
                vertices: &[],
                colours: &[Format::ColourSrgb],
                depth: None,
                samples: 1,
                ..mark
            };
            let grid = DrawSpec {
                name: "grid",
                vertex: "grid_corner",
                fragment: Some("grid_lines"),
                layouts: &[&light],
                immediates: size_of::<GridNow>() as u32,
                vertices: &[],
                colours: &[Format::Light],
                depth: Some(Depth { write: false, ..depth }),
                ..mark
            };
            let thin = |spec| DrawSpec { name: "thin mark", fragment: Some("marked_thin"), ..spec };
            Some(GuidePasses {
                mark: [
                    [gpu.draw_pipeline(&mark)?, gpu.draw_pipeline(&thin(mark))?],
                    [gpu.draw_pipeline(&seen)?, gpu.draw_pipeline(&thin(seen))?],
                ],
                outline: gpu.draw_pipeline(&outline)?,
                grid: gpu.draw_pipeline(&grid)?,
                mask_layout,
            })
        } else {
            None
        };
        let make = |spec| move || gpu.draw_pipeline(spec);
        let ((solid, thin), ((shadow_solid, shadow_thin), ((sky, particles), (tone, marks)))) = gpu.both(
            || gpu.both(make(&solid), make(&thin)),
            || {
                gpu.both(
                    || gpu.both(make(&shadow_solid), make(&shadow_thin)),
                    || gpu.both(|| gpu.both(make(&sky), make(&particles)), || gpu.both(make(&tone), make(&marks))),
                )
            },
        );
        Ok(Passes {
            surface: [solid?, thin?],
            shadow: [shadow_solid?, shadow_thin?],
            sky: sky?,
            particles: particles?,
            tone: tone?,
            marks: marks?,
            guides,
            repeating: gpu.sampler("repeating", Filter::Smooth(8), Edge::Repeat)?,
            shadow_edge: gpu.sampler("shadow edge", Filter::Compare, Edge::Clamp)?,
            smooth: gpu.sampler("smooth", Filter::Smooth(1), Edge::Clamp)?,
            scene,
            textures,
            light,
            tone_layout,
            marks_layout,
        })
    }
}
