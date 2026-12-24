//! Meshes, textures and materials in our own form. Whatever exists as one of these types is checked and goes to the
//! graphics card without another look at it. Knows neither the card nor any file format (`import` does that part).

mod colour;
mod image;
mod material;
mod mesh;
mod shape;
pub mod shapes;
mod texture;

use std::fmt;

pub use colour::{Light, Srgb};
pub use image::Image;
pub use material::{Material, Textures};
pub use mesh::{
    Bounds, Grid, Level, MAX_LEVELS, MAX_SIZE, MAX_SLOTS, MAX_VERTICES, Mesh, MeshParts, Place, Surface, UvGrid,
};
pub use shape::{Faces, Shape, Vertex};
pub use texture::{Meaning, Packing, Texture};

/// Something about a mesh, texture or material is not allowed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error(pub String);

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

pub(crate) fn error<T>(why: impl Into<String>) -> Result<T, Error> {
    Err(Error(why.into()))
}
