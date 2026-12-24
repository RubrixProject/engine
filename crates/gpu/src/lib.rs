//! Computing and drawing on a graphics card, in types of our own. The only crate that knows wgpu (D-0009).
//!
//! Open a [`Gpu`], make buffers, textures and pipelines with it, then record [`Frame`]s. Whatever goes
//! wrong is an [`Error`], also a card that disappears in the middle of a frame. Nothing here opens a window. Whoever has
//! one can show pictures in it with a [`Screen`].

mod device;
mod dx12;
mod error;
mod frame;
mod installed;
mod memory;
mod pipeline;
mod ready;
mod record;
mod resource;
mod screen;
#[doc(hidden)]
pub mod testing;

pub use device::{Backend, Card, Gpu, Kind, MAX_TEXTURES, Settings, cards};
pub use error::Error;
pub use frame::{ColourTarget, ComputePass, DepthTarget, DrawPass, Finished, Frame, Frames, Target};
pub use installed::{Installed, installed};
pub use memory::Memory;
pub use pipeline::{ComputePipeline, ComputeSpec, Cull, Depth, DrawPipeline, DrawSpec, Shader, VertexKind, Vertices};
pub use ready::Ready;
#[doc(hidden)]
#[cfg(windows)]
pub use ready::translate;
#[doc(hidden)]
pub use ready::{Source, record};
pub use record::{Element, Mat4, Shared, round_up};
pub use resource::{Bind, Buffer, Edge, Filter, Format, Group, Layout, Sampler, Slot, Texture, TextureSpec, Uses};
pub use screen::{Next, Screen};
