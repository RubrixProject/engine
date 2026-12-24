//! Pictures of scenes, of games and of models from files. Behind `dev render` and the picture tests. Nothing here opens a window.

pub mod imported;

use renderer::Error;
use scenes::{Set, Wish};

/// The only scene that needs the tools for foreign files. All others are in the crate `scenes`.
const IMPORTED: &str = "imported";

/// Name and purpose of every scene.
pub fn names() -> impl Iterator<Item = (&'static str, &'static str)> {
    scenes::names().chain([(IMPORTED, "a model that was a glTF file before")])
}

/// See [`scenes::build`].
pub fn build(name: &str, wish: &Wish) -> Result<Set, Error> {
    if name == IMPORTED { imported::written(wish) } else { scenes::build(name, wish) }
}
