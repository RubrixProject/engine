//! Draws a scene that lives on the graphics card.
//!
//! A [`Scene`] holds meshes and objects. A [`Renderer`] draws it from any number of cameras into textures. Nothing here
//! knows about games, files or windows.

mod camera;
mod canvas;
mod chunks;
mod cull;
mod guides;
mod look;
mod overlay;
mod particles;
mod passes;
mod position;
mod record;
mod renderer;
mod report;
mod scene;
mod shaders;
mod store;

use std::fmt;

pub use camera::{Camera, Detail};
pub use guides::{Grid, Guides, Marked, Outline};
pub use look::{Lamp, MAX_LAMPS, Shadow, Surroundings};
pub use overlay::{Mark, Overlay};
pub use particles::{Effect, MAX_PARTICLES, Particles};
pub use position::{CELL, Placement, Position};
pub use renderer::{Renderer, Settings, Shot};
pub use report::{Report, Seen};
pub use scene::{MAX_OBJECTS, MaterialId, MeshId, Move, Object, ObjectId, Scene, TextureId};

/// Why something could not be drawn or added.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// The card failed or refused.
    Card(gpu::Error),
    /// The caller asked for something impossible.
    Refused(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Card(e) => e.fmt(f),
            Error::Refused(why) => f.write_str(why),
        }
    }
}

impl std::error::Error for Error {}

impl From<gpu::Error> for Error {
    fn from(e: gpu::Error) -> Error {
        Error::Card(e)
    }
}

impl From<assets::Error> for Error {
    fn from(e: assets::Error) -> Error {
        Error::Refused(e.0)
    }
}

pub(crate) fn refuse<T>(why: impl Into<String>) -> Result<T, Error> {
    Err(Error::Refused(why.into()))
}
