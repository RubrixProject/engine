//! Materials of glTF as rows of ours, and the textures they use.

use std::collections::HashMap;

use assets::{Image, Light, Material, Meaning, Texture, Textures};
use gltf::json;
use gltf::json::extensions::texture::TextureTransform;
use gltf::json::material::AlphaMode;
use gltf::json::texture::WrappingMode;
use gltf::json::validation::Checked;

use crate::file::File;
use crate::{Error, Settings, error, images, shown};

/// Textures of one model, and pixels of all its images together.
const MAX_TEXTURES: usize = 1024;
const MAX_PIXELS: u64 = 1 << 30;

type Others = serde_json::Map<String, serde_json::Value>;

/// How the texture coordinates of a file become ours.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Coordinates {
    /// Which of the sets.
    pub set: u32,
    pub offset: [f32; 2],
    pub scale: [f32; 2],
    pub rotation: f32,
}

impl Default for Coordinates {
    fn default() -> Coordinates {
        Coordinates { set: 0, offset: [0.0; 2], scale: [1.0; 2], rotation: 0.0 }
    }
}

impl Coordinates {
    fn new(set: u32, transform: Option<&TextureTransform>) -> Coordinates {
        match transform {
            Some(t) => Coordinates {
                set: t.tex_coord.unwrap_or(set),
                offset: t.offset.0,
                scale: t.scale.0,
                rotation: t.rotation.0,
            },
            None => Coordinates { set, ..Coordinates::default() },
        }
    }

    fn are_possible(&self) -> bool {
        [self.offset, self.scale, [self.rotation, 0.0]].as_flattened().iter().all(|v| v.abs() <= 1e4)
    }

    /// Where a place of the file lies in the texture.
    pub fn apply(&self, [u, v]: [f32; 2]) -> [f32; 2] {
        // Against the clock as seen on the image, where v runs down.
        let (sin, cos) = self.rotation.sin_cos();
        let (u, v) = (u * self.scale[0], v * self.scale[1]);
        [cos * u + sin * v + self.offset[0], cos * v - sin * u + self.offset[1]]
    }
}

/// What building a mesh needs to know about its material.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Use {
    /// Seen from both sides, or with holes.
    pub thin: bool,
    /// Its normal map needs directions along the texture.
    pub bumpy: bool,
    pub coordinates: Coordinates,
    /// All its textures repeat beyond their edge. Ours always do.
    pub repeats: bool,
}

/// Which texture somebody wants: images, and what for.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Wanted {
    Colour {
        image: usize,
        cut_off: u8,
    },
    Normals {
        image: usize,
    },
    /// Dark corners from one image, roughness and metal from another.
    Surface {
        corners: Option<usize>,
        rest: Option<usize>,
    },
}

/// Collects the materials that meshes really use.
pub(crate) struct Materials<'a> {
    file: &'a File<'a>,
    settings: &'a Settings,
    pub all: Vec<Material<usize>>,
    pub uses: Vec<Use>,
    pub textures: Vec<Texture>,
    pub notes: Vec<String>,
    pixels: u64,
    /// From the number in the file (none is the default material) to ours.
    known: HashMap<Option<usize>, usize>,
    made: HashMap<Wanted, usize>,
}

impl<'a> Materials<'a> {
    pub fn new(file: &'a File<'a>, settings: &'a Settings) -> Materials<'a> {
        Materials {
            file,
            settings,
            all: Vec::new(),
            uses: Vec::new(),
            textures: Vec::new(),
            notes: Vec::new(),
            pixels: 0,
            known: HashMap::new(),
            made: HashMap::new(),
        }
    }

    /// Our number for a material of the file.
    pub fn get(&mut self, n: Option<usize>) -> Result<usize, Error> {
        if let Some(known) = self.known.get(&n) {
            return Ok(*known);
        }
        let own = self.all.len();
        let (material, how) = match n {
            None => self.read(&json::Material::default(), "without a name")?,
            Some(n) => {
                let Some(source) = self.file.root.materials.get(n) else {
                    return error(format!(
                        "the model uses material {n} and has only {}",
                        self.file.root.materials.len()
                    ));
                };
                let name = source.name.as_deref().map_or_else(|| n.to_string(), shown);
                self.read(source, &name).map_err(|e| Error(format!("material {name}: {e}")))?
            }
        };
        self.known.insert(n, own);
        self.all.push(material);
        self.uses.push(how);
        Ok(own)
    }

    fn read(&mut self, source: &json::Material, name: &str) -> Result<(Material<usize>, Use), Error> {
        let Checked::Valid(mode) = source.alpha_mode else {
            return error("unknown kind of transparency");
        };
        let rough = &source.pbr_metallic_roughness;
        let [r, g, b, opacity] = rough.base_color_factor.0;
        // What is less opaque than this disappears. The factor of the material belongs to the texture.
        let cut_off = match mode {
            AlphaMode::Opaque => 0.0,
            AlphaMode::Mask => source.alpha_cutoff.unwrap_or_default().0,
            AlphaMode::Blend => {
                self.notes.push(format!(
                    "Material {name} is transparent. It has holes instead, where it is less than half opaque."
                ));
                0.5
            }
        };
        let cut_off = if cut_off > 0.0 { (cut_off / opacity.max(1e-3)).min(1.0) } else { cut_off };

        let base = rough.base_color_texture.as_ref();
        let rest = rough.metallic_roughness_texture.as_ref();
        let glowing = source.emissive_texture.as_ref();
        let (normal, corners) = (source.normal_texture.as_ref(), source.occlusion_texture.as_ref());
        // Two of the five say in another way how they are moved.
        let moved = |others: Option<&Others>| {
            others.and_then(|o| o.get("KHR_texture_transform")).map(|v| serde_json::from_value(v.clone()))
        };
        let damaged = |e: serde_json::Error| Error(format!("cannot read how a texture is moved: {e}"));
        let ordinary = |t: &json::texture::Info| {
            Coordinates::new(t.tex_coord, t.extensions.as_ref().and_then(|e| e.texture_transform.as_ref()))
        };
        let mut places = Vec::new();
        places.extend(base.map(ordinary));
        if let Some(t) = normal {
            let transform = moved(t.extensions.as_ref().map(|e| &e.others)).transpose().map_err(damaged)?;
            places.push(Coordinates::new(t.tex_coord, transform.as_ref()));
        }
        places.extend(rest.map(ordinary));
        if let Some(t) = corners {
            let transform = moved(t.extensions.as_ref().map(|e| &e.others)).transpose().map_err(damaged)?;
            places.push(Coordinates::new(t.tex_coord, transform.as_ref()));
        }
        places.extend(glowing.map(ordinary));
        // One set of coordinates for all textures of a material: that of the colour, if there is one.
        let coordinates = places.first().copied().unwrap_or_default();
        if places.iter().any(|p| *p != coordinates) {
            self.notes
                .push(format!("The textures of material {name} lie differently on the model. All follow the first."));
        }
        if !coordinates.are_possible() {
            return error("impossible texture coordinates");
        }

        let glow = source.emissive_factor.0;
        let strength = source.extensions.as_ref().and_then(|e| e.emissive_strength.as_ref());
        let strength = strength.map_or(1.0, |s| s.emissive_strength.0);
        let (normal_strength, occlusion_strength) =
            (normal.map_or(1.0, |t| t.scale), corners.map_or(1.0, |t| t.strength.0));
        let indices = [
            base.map(|t| t.index),
            normal.map(|t| t.index),
            rest.map(|t| t.index),
            corners.map(|t| t.index),
            glowing.map(|t| t.index),
        ];
        let repeats = indices.into_iter().flatten().all(|t| self.repeats(t));
        let base = base.map(|t| self.image_of(t.index)).transpose()?;
        let glowing = glowing.map(|t| self.image_of(t.index)).transpose()?;
        let normal = normal.map(|t| self.image_of(t.index)).transpose()?;
        let rest = rest.map(|t| self.image_of(t.index)).transpose()?;
        let corners = corners.map(|t| self.image_of(t.index)).transpose()?;

        let holes = (cut_off.clamp(0.0, 1.0) * 255.0).round() as u8;
        let textures = Textures {
            base: base.map(|image| self.texture(Wanted::Colour { image, cut_off: holes })).transpose()?,
            normal: normal.map(|image| self.texture(Wanted::Normals { image })).transpose()?,
            surface: match (corners, rest) {
                (None, None) => None,
                (corners, rest) => Some(self.texture(Wanted::Surface { corners, rest })?),
            },
            glow: glowing.map(|image| self.texture(Wanted::Colour { image, cut_off: 0 })).transpose()?,
        };
        let material = Material {
            base: Light([r, g, b]),
            roughness: rough.roughness_factor.0,
            metal: rough.metallic_factor.0,
            glow: Light(glow).times(strength),
            normal_strength,
            occlusion_strength,
            cut_off,
            textures,
        };
        material.check()?;
        let bumpy = textures.normal.is_some();
        Ok((material, Use { thin: source.double_sided || cut_off > 0.0, bumpy, coordinates, repeats }))
    }

    /// The image behind a texture of the file.
    fn image_of(&self, texture: json::Index<json::Texture>) -> Result<usize, Error> {
        let texture = texture.value();
        let source = self.file.root.textures.get(texture).map(|t| t.source.value());
        match source {
            Some(image) if image < self.file.root.images.len() => Ok(image),
            _ => error(format!("texture {texture} has no image that we can read")),
        }
    }

    fn repeats(&self, texture: json::Index<json::Texture>) -> bool {
        let sampler = self.file.root.textures.get(texture.value()).and_then(|t| t.sampler);
        let sampler = sampler.and_then(|s| self.file.root.samplers.get(s.value()));
        sampler.is_none_or(|s| [s.wrap_s, s.wrap_t].iter().all(|w| *w == Checked::Valid(WrappingMode::Repeat)))
    }

    fn decode(&mut self, n: usize) -> Result<Image, Error> {
        let bytes = match (&self.file.images[n], &self.file.root.images[n].buffer_view) {
            (Some(bytes), _) => bytes.as_slice(),
            (None, Some(view)) => self.file.view(view.value())?.0,
            (None, None) => return error(format!("image {n} is nowhere")),
        };
        let image = images::decode(bytes).map_err(|e| Error(format!("image {n}: {e}")))?;
        self.pixels += image.pixels().len() as u64;
        if self.pixels > MAX_PIXELS {
            return error(format!("its images have more than {MAX_PIXELS} pixels together"));
        }
        Ok(image)
    }

    /// Every texture is made once, however many materials use it.
    fn texture(&mut self, wanted: Wanted) -> Result<usize, Error> {
        if let Some(made) = self.made.get(&wanted) {
            return Ok(*made);
        }
        if self.textures.len() >= MAX_TEXTURES {
            return error(format!("more than {MAX_TEXTURES} textures"));
        }
        let (image, meaning, cut_off) = match wanted {
            Wanted::Colour { image, cut_off } => (self.decode(image)?, Meaning::Colour, f32::from(cut_off) / 255.0),
            Wanted::Normals { image } => (self.decode(image)?, Meaning::Normals, 0.0),
            Wanted::Surface { corners, rest } => {
                let same = corners == rest;
                let corners = corners.filter(|_| !same).map(|n| self.decode(n)).transpose()?;
                let rest = rest.map(|n| self.decode(n)).transpose()?;
                (surface(rest, corners, same)?, Meaning::Numbers, 0.0)
            }
        };
        let made = self.textures.len();
        self.textures.push(compress::texture(image, meaning, cut_off, self.settings.largest_texture)?);
        self.made.insert(wanted, made);
        Ok(made)
    }
}

/// One image out of two: red says how open a place is, green how rough, blue how much metal. `same` if one image says
/// everything. Otherwise the red of the first one means nothing.
fn surface(rest: Option<Image>, corners: Option<Image>, same: bool) -> Result<Image, Error> {
    let size = |image: &Option<Image>| image.as_ref().map_or((1, 1), |i| (i.width(), i.height()));
    let (a, b) = (size(&rest), size(&corners));
    let (width, height) = (a.0.max(b.0), a.1.max(b.1));
    let fit = |image: Option<Image>| image.map(|i| i.resized(width, height, Meaning::Numbers));
    let (rest, corners) = (fit(rest), fit(corners));
    let at = |image: &Option<Image>, n: usize| image.as_ref().map(|i| i.pixels()[n]);
    Ok(Image::paint(width, height, |x, y| {
        let n = y as usize * width as usize + x as usize;
        let [red, green, blue, _] = at(&rest, n).unwrap_or([255; 4]);
        [at(&corners, n).map_or(if same { red } else { 255 }, |c| c[0]), green, blue, 255]
    })?)
}
