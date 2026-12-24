//! Two kinds of colour that must never be mixed up, so they are two types.

/// Light: red, green and blue, where twice the number is twice as bright. What shaders calculate with.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Light(pub [f32; 3]);

/// The numbers of a colour picker or an image file: 128 looks half as bright as 255, but is a fifth of the light.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Srgb(pub [u8; 3]);

impl Light {
    pub const NONE: Light = Light([0.0; 3]);
    pub const WHITE: Light = Light([1.0; 3]);

    pub fn times(self, factor: f32) -> Light {
        Light(self.0.map(|c| c * factor))
    }

    /// The nearest code of a colour picker. Light above 1 becomes 1.
    pub fn code(self) -> Srgb {
        Srgb(self.0.map(|c| (encode(c.clamp(0.0, 1.0)) * 255.0).round() as u8))
    }

    /// How bright it looks, whatever the colour.
    pub fn brightness(self) -> f32 {
        self.0[0] * 0.2126 + self.0[1] * 0.7152 + self.0[2] * 0.0722
    }
}

impl Srgb {
    pub const WHITE: Srgb = Srgb([255; 3]);

    /// From a number such as `0xE8A33D`.
    pub const fn hex(code: u32) -> Srgb {
        Srgb([(code >> 16) as u8, (code >> 8) as u8, code as u8])
    }

    pub fn light(self) -> Light {
        Light(self.0.map(|code| decode(f32::from(code) / 255.0)))
    }
}

impl From<Srgb> for Light {
    fn from(code: Srgb) -> Light {
        code.light()
    }
}

/// The official curve from a code to light, both from 0 to 1.
pub(crate) fn decode(code: f32) -> f32 {
    if code <= 0.04045 { code / 12.92 } else { ((code + 0.055) / 1.055).powf(2.4) }
}

/// The way back.
pub(crate) fn encode(light: f32) -> f32 {
    if light <= 0.003_130_8 { light * 12.92 } else { 1.055 * light.powf(1.0 / 2.4) - 0.055 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_directions_agree() {
        for code in 0..=255u8 {
            let colour = Srgb([code, 255 - code, 7]);
            assert_eq!(colour.light().code(), colour);
        }
        assert_eq!(Light([9.0, -1.0, f32::NAN]).code().0[..2], [255, 0]);
        assert!((Srgb::hex(0x80_80_80).light().0[0] - 0.2159).abs() < 0.001);
    }
}
