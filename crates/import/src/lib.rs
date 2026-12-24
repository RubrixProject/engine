//! Turns model and image files into meshes, textures and materials of our own. For tools: a player, a server and a game
//! get the result and never the file.
//!
//! **Files are hostile.** Nobody has to trust a model before opening it: every number is checked before it is used,
//! everything has a limit, and other files are read only from the folder of the model. A damaged file is an [`Error`].

mod detail;
mod file;
mod images;
mod materials;
mod model;
mod numbers;
#[doc(hidden)]
pub mod testing;

use std::fmt;
use std::path::Path;

use assets::{Image, Material, Mesh, Texture};

/// Why a file was refused, for the person who chose it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error(pub String);

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

impl From<assets::Error> for Error {
    fn from(e: assets::Error) -> Error {
        Error(e.0)
    }
}

pub(crate) fn error<T>(why: impl Into<String>) -> Result<T, Error> {
    Err(Error(why.into()))
}

/// Text from a file, short and without anything that a terminal would obey.
pub(crate) fn shown(text: &str) -> String {
    text.chars().take(80).flat_map(char::escape_debug).collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settings {
    /// Larger textures become smaller, to this many pixels on their longer side.
    pub largest_texture: u32,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings { largest_texture: 2048 }
    }
}

/// The content of a model file.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Model {
    /// Everything in the file as few meshes. They belong together: place each of them at the same placement.
    pub parts: Vec<Part>,
    /// The textures are places in `textures`.
    pub materials: Vec<Material<usize>>,
    pub textures: Vec<Texture>,
    /// What the file has and we left out, one sentence each.
    pub notes: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub mesh: Mesh,
    /// For each slot of the mesh a place in [`Model::materials`].
    pub materials: Vec<usize>,
}

/// Reads a `.gltf` or `.glb` file and the files it refers to.
pub fn model(path: &Path, settings: &Settings) -> Result<Model, Error> {
    let named = |e: Error| Error(format!("{}: {e}", path.display()));
    let bytes = file::read(path).map_err(named)?;
    let folder = path.parent().unwrap_or(Path::new(""));
    model_from(&bytes, settings, &mut |name| file::read(&folder.join(name))).map_err(named)
}

/// The same for a file that is in memory already. `beside` finds the files it refers to. The names were checked: they
/// never lead out of the folder of the model.
pub fn model_from(
    bytes: &[u8],
    settings: &Settings,
    beside: &mut dyn FnMut(&Path) -> Result<Vec<u8>, Error>,
) -> Result<Model, Error> {
    model::build(&file::File::open(bytes, beside)?, settings)
}

/// Reads a PNG or JPEG image.
pub fn image(bytes: &[u8]) -> Result<Image, Error> {
    images::decode(bytes)
}
