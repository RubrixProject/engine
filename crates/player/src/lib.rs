//! What a player sees and does. [`Inside`] lives beside a game in the sandbox: it opens the window, draws the game into
//! it, and says what the player wants. [`Show`] is the other end of the same conversation, for tools and tests that ask
//! for single pictures.
//!
//! Four threads share the work, so that no one stops the others: one runs the ticks of the game, one draws, one belongs
//! to the window, and one to the speakers. Between them lies one [`World`](painter::World) under a lock, and whoever has to wait for the
//! card or for the monitor does it without the lock.

mod clock;
mod eye;
mod inside;
mod painter;
mod show;

pub use inside::Inside;
pub use show::{MOST_PIXELS, Show, setup, tick};
