use crate::{Error, Light, error};

/// How a surface looks: a row of numbers for the one shader that draws everything. `T` names a texture, for example
/// by its place in a [`Vec`] or by its number on the card.
#[derive(Clone, Debug, PartialEq)]
pub struct Material<T> {
    /// Colour of the surface, multiplied with the texture and with the colour of the object.
    pub base: Light,
    /// 0 is a mirror, 1 is chalk.
    pub roughness: f32,
    /// 0 for everything except bare metal, which is 1.
    pub metal: f32,
    /// Light that the surface sends out by itself.
    pub glow: Light,
    /// How deep the normal map looks. 1 as painted, 0 flat.
    pub normal_strength: f32,
    /// How much the painted shadows of corners count, 0 to 1.
    pub occlusion_strength: f32,
    /// Where the texture is less opaque than this, there is nothing. 0 switches it off. Only for the thin faces of a mesh.
    pub cut_off: f32,
    pub textures: Textures<T>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Textures<T> {
    /// Colour, and opacity for cut-outs.
    pub base: Option<T>,
    pub normal: Option<T>,
    /// Red: open to the sky or in a corner. Green: roughness. Blue: metal. The order of glTF.
    pub surface: Option<T>,
    pub glow: Option<T>,
}

impl<T> Default for Textures<T> {
    fn default() -> Textures<T> {
        Textures { base: None, normal: None, surface: None, glow: None }
    }
}

impl<T> Default for Material<T> {
    fn default() -> Material<T> {
        Material {
            base: Light::WHITE,
            roughness: 0.7,
            metal: 0.0,
            glow: Light::NONE,
            normal_strength: 1.0,
            occlusion_strength: 1.0,
            cut_off: 0.0,
            textures: Textures::default(),
        }
    }
}

impl<T> Material<T> {
    /// A plain surface.
    pub fn plain(base: impl Into<Light>, roughness: f32) -> Material<T> {
        Material { base: base.into(), roughness, ..Material::default() }
    }

    /// Bare metal in this colour.
    pub fn metal(base: impl Into<Light>, roughness: f32) -> Material<T> {
        Material { base: base.into(), roughness, metal: 1.0, ..Material::default() }
    }

    pub fn glowing(self, glow: Light) -> Material<T> {
        Material { glow, ..self }
    }

    /// Every number must be finite and make sense. Light may be stronger than 1.
    pub fn check(&self) -> Result<(), Error> {
        let shares = [
            ("roughness", self.roughness),
            ("metal", self.metal),
            ("occlusion_strength", self.occlusion_strength),
            ("cut_off", self.cut_off),
        ];
        for (name, value) in shares {
            if !(0.0..=1.0).contains(&value) {
                return error(format!("{name} of a material is {value}, allowed is 0 to 1"));
            }
        }
        for (name, light) in [("base", self.base), ("glow", self.glow)] {
            if !light.0.iter().all(|c| (0.0..=1e5).contains(c)) {
                return error(format!("{name} of a material is {:?}, allowed is 0 to 100,000", light.0));
            }
        }
        if !(0.0..=16.0).contains(&self.normal_strength) {
            return error(format!("normal_strength of a material is {}, allowed is 0 to 16", self.normal_strength));
        }
        Ok(())
    }

    /// Names the textures in another way, or refuses one.
    pub fn with_textures<U, E>(&self, mut name: impl FnMut(&T) -> Result<U, E>) -> Result<Material<U>, E> {
        let mut one = |t: &Option<T>| t.as_ref().map(&mut name).transpose();
        Ok(Material {
            base: self.base,
            roughness: self.roughness,
            metal: self.metal,
            glow: self.glow,
            normal_strength: self.normal_strength,
            occlusion_strength: self.occlusion_strength,
            cut_off: self.cut_off,
            textures: Textures {
                base: one(&self.textures.base)?,
                normal: one(&self.textures.normal)?,
                surface: one(&self.textures.surface)?,
                glow: one(&self.textures.glow)?,
            },
        })
    }
}
