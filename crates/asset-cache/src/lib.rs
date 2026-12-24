//! Engine-local cache for checked import results. Readers rebuild validated assets
//! from named values. No source parser, native code or graphics API is involved.
use assets::{
    Grid, Level, Light, Material, Meaning, Mesh, MeshParts, Packing, Place, Surface, Texture, Textures, UvGrid,
};
use serde::{Deserialize, Serialize};

const TAG: &[u8; 8] = b"ASSET\0\0\0";
#[derive(Default)]
pub struct Model {
    pub meshes: Vec<(Mesh, Vec<usize>)>,
    pub materials: Vec<Material<usize>>,
    pub textures: Vec<Texture>,
}

#[derive(Serialize, Deserialize)]
struct Stored {
    meshes: Vec<Geometry>,
    paints: Vec<Paint>,
    textures: Vec<Image>,
}
#[derive(Serialize, Deserialize)]
struct Geometry {
    origin: [f32; 3],
    step: f32,
    uv: [f32; 2],
    uv_step: f32,
    places: Vec<([u16; 3], u16)>,
    surfaces: Vec<([i16; 2], [u16; 2])>,
    indices: Vec<u16>,
    levels: Vec<(u32, u32, u32, u32, f32)>,
    slots: Vec<usize>,
}
#[derive(Serialize, Deserialize)]
struct Paint {
    base: [f32; 3],
    glow: [f32; 3],
    roughness: f32,
    metal: f32,
    normal: f32,
    occlusion: f32,
    cut: f32,
    textures: [Option<usize>; 4],
}
#[derive(Serialize, Deserialize)]
struct Image {
    kind: u8,
    blocks: bool,
    width: u32,
    height: u32,
    levels: u32,
    bytes: Vec<u8>,
}
impl Model {
    pub fn pack(&self) -> Result<Vec<u8>, String> {
        let meshes = self
            .meshes
            .iter()
            .map(|(m, slots)| Geometry {
                origin: m.grid().origin.to_array(),
                step: m.grid().step,
                uv: m.uv_grid().origin,
                uv_step: m.uv_grid().step,
                places: m.places().iter().map(|v| (v.at, v.more)).collect(),
                surfaces: m.surfaces().iter().map(|v| (v.normal, v.uv)).collect(),
                indices: m.indices().to_vec(),
                levels: m
                    .levels()
                    .iter()
                    .map(|l| (l.solid.start, l.solid.end, l.thin.start, l.thin.end, l.error))
                    .collect(),
                slots: slots.clone(),
            })
            .collect();
        let paints = self
            .materials
            .iter()
            .map(|m| Paint {
                base: m.base.0,
                glow: m.glow.0,
                roughness: m.roughness,
                metal: m.metal,
                normal: m.normal_strength,
                occlusion: m.occlusion_strength,
                cut: m.cut_off,
                textures: [m.textures.base, m.textures.normal, m.textures.surface, m.textures.glow],
            })
            .collect();
        let textures = self
            .textures
            .iter()
            .map(|t| Image {
                kind: match t.meaning() {
                    Meaning::Colour => 1,
                    Meaning::Numbers => 2,
                    Meaning::Normals => 3,
                },
                blocks: t.packing() == Packing::Blocks,
                width: t.width(),
                height: t.height(),
                levels: t.levels(),
                bytes: (0..t.levels()).flat_map(|i| t.level(i).iter().copied()).collect(),
            })
            .collect();
        let mut bytes = TAG.to_vec();
        bytes.extend(postcard::to_allocvec(&Stored { meshes, paints, textures }).map_err(|e| e.to_string())?);
        Ok(bytes)
    }
    pub fn read(bytes: &[u8]) -> Result<Self, String> {
        let raw = bytes.strip_prefix(TAG).ok_or("unsupported asset cache version")?;
        let (stored, left) = postcard::take_from_bytes::<Stored>(raw).map_err(|e| format!("bad cached asset: {e}"))?;
        if !left.is_empty()
            || stored.textures.len() > 1024
            || stored.meshes.len() > 65535
            || stored.paints.len() > 65535
        {
            return Err("invalid cached asset limits".into());
        }
        let mut model = Self::default();
        for t in stored.textures {
            let kind = match t.kind {
                1 => Meaning::Colour,
                2 => Meaning::Numbers,
                3 => Meaning::Normals,
                _ => return Err("unknown texture kind".into()),
            };
            let packing = if t.blocks { Packing::Blocks } else { Packing::Plain };
            model.textures.push(Texture::new(kind, packing, t.width, t.height, t.levels, t.bytes).map_err(|e| e.0)?);
        }
        for m in stored.paints {
            if m.textures.iter().flatten().any(|i| *i >= model.textures.len()) {
                return Err("missing texture in asset".into());
            }
            let [base, normal, surface, glow] = m.textures;
            let mat = Material {
                base: Light(m.base),
                glow: Light(m.glow),
                roughness: m.roughness,
                metal: m.metal,
                normal_strength: m.normal,
                occlusion_strength: m.occlusion,
                cut_off: m.cut,
                textures: Textures { base, normal, surface, glow },
            };
            mat.check().map_err(|e| e.0)?;
            model.materials.push(mat);
        }
        for g in stored.meshes {
            let mesh = Mesh::new(MeshParts {
                grid: Grid { origin: g.origin.into(), step: g.step },
                uv_grid: UvGrid { origin: g.uv, step: g.uv_step },
                places: g.places.into_iter().map(|(at, more)| Place { at, more }).collect(),
                surfaces: g.surfaces.into_iter().map(|(normal, uv)| Surface { normal, uv }).collect(),
                indices: g.indices,
                levels: g
                    .levels
                    .into_iter()
                    .map(|(a, b, c, d, error)| Level { solid: a..b, thin: c..d, error })
                    .collect(),
            })
            .map_err(|e| e.0)?;
            if g.slots.len() != mesh.slots() as usize || g.slots.iter().any(|n| *n >= model.materials.len()) {
                return Err("missing material in asset".into());
            }
            model.meshes.push((mesh, g.slots));
        }
        Ok(model)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn checked_roundtrip() {
        let model = Model {
            meshes: vec![(assets::shapes::ball().pack().expect("ball"), vec![0])],
            materials: vec![Material::default()],
            textures: vec![Texture::uniform(Meaning::Colour, [8, 20, 90, 255])],
        };
        let bytes = model.pack().expect("encode");
        assert!(Model::read(&bytes[..bytes.len() - 1]).is_err());
        let again = Model::read(&bytes).expect("decode");
        assert_eq!(again.meshes, model.meshes);
        assert_eq!(again.textures, model.textures);
        assert_eq!(again.pack().expect("re-encode"), bytes);
    }
}
