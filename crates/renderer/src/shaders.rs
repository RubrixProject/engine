//! All shader text of this crate.

use gpu::{Gpu, Ready, Shader, Shared};

use crate::particles::KINDS;
use crate::record::{Burst, DrawRow, Kind, LampRow, Mark, MaterialRow, MeshRow, Shot, View};
use crate::{Error, refuse};

const FILES: [(&str, &str); 11] = [
    ("common.wgsl", include_str!("shaders/common.wgsl")),
    ("scatter.wgsl", include_str!("shaders/scatter.wgsl")),
    ("blend.wgsl", include_str!("shaders/blend.wgsl")),
    ("cull.wgsl", include_str!("shaders/cull.wgsl")),
    ("light.wgsl", include_str!("shaders/light.wgsl")),
    ("surface.wgsl", include_str!("shaders/surface.wgsl")),
    ("shadow.wgsl", include_str!("shaders/shadow.wgsl")),
    ("particles.wgsl", include_str!("shaders/particles.wgsl")),
    ("marks.wgsl", include_str!("shaders/marks.wgsl")),
    ("tone.wgsl", include_str!("shaders/tone.wgsl")),
    ("guides.wgsl", include_str!("shaders/guides.wgsl")),
];

/// Our shaders for DX12, translated before. The test `translated` makes this file, and fails when it is old.
const READY: Ready = Ready::new(include_bytes!("shaders/ready.dxbc"));

pub(crate) struct Shaders {
    records: String,
    files: Vec<(&'static str, String)>,
}

impl Shaders {
    /// `edits` replaces text once each. For tests that want a mistake in a shader.
    pub fn new(edits: &[(String, String)]) -> Result<Shaders, Error> {
        let mut files: Vec<_> = FILES.iter().map(|(name, text)| (*name, (*text).to_owned())).collect();
        for (from, to) in edits {
            let Some((_, text)) = files.iter_mut().find(|(_, text)| text.contains(from.as_str())) else {
                return refuse(format!("no shader contains '{from}'"));
            };
            *text = text.replacen(from.as_str(), to, 1);
        }
        // In front of everything else, because WGSL wants it there.
        let mut records = "enable wgpu_binding_array;\n".to_owned();
        for record in [
            View::declaration(),
            MeshRow::declaration(),
            DrawRow::declaration(),
            MaterialRow::declaration(),
            LampRow::declaration(),
            Shot::declaration(),
            Kind::declaration(),
            Burst::declaration(),
            Mark::declaration(),
        ] {
            records += &record;
        }
        records += &kinds();
        Ok(Shaders { records, files })
    }

    /// One file, with everything it may use in front of it.
    pub fn make(&self, gpu: &Gpu, name: &str) -> Shader {
        let mut parts = vec![("records", self.records.as_str())];
        let mut add = |wanted: &str| {
            parts.extend(self.files.iter().filter(|(n, _)| *n == wanted).map(|(n, text)| (*n, text.as_str())));
        };
        add("common.wgsl");
        if ["surface", "particles"].contains(&name) {
            add("light.wgsl");
        }
        add(&format!("{name}.wgsl"));
        gpu.shader_with(name, &parts, READY)
    }
}

/// All kinds of effects as a table in a shader.
fn kinds() -> String {
    let list = |numbers: &[f32]| numbers.iter().map(|n| format!("{n:?}")).collect::<Vec<_>>().join(", ");
    let rows = KINDS.map(|k| {
        let Kind { life, speed, rise, gravity, drag, size, start, streak, colour, opacity, late_colour, twinkle } = k;
        let pairs = [life, speed, rise].map(|pair| format!("vec2f({})", list(&pair))).join(", ");
        format!(
            "Kind({pairs}, {}, vec2f({}), {}, vec3f({}), {opacity:?}, vec3f({}), {twinkle:?})",
            list(&[gravity, drag]),
            list(&size),
            list(&[start, streak]),
            list(&colour),
            list(&late_colour),
        )
    });
    format!("const KINDS = array({});\n", rows.join(", "))
}
