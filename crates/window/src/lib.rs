//! A window with a player in front of it. Keys, mouse and gamepads become [`Actions`], and nobody else learns which key
//! was pressed. The only crate that knows winit and gilrs, and nothing that a server uses may depend on it (D-0013).
//!
//! A [`Window`] lives on a thread of its own, so dragging it does not stop a game, and a slow game does not stop the
//! window. Only one can be opened in the life of a process. Tests open one that is [`Kind::Away`]: it is outside of every
//! monitor, never takes the focus, and hears nothing.

pub mod controls;
#[cfg(windows)]
mod gamepad;
#[cfg(windows)]
mod native;
#[cfg(not(windows))]
#[path = "nowhere.rs"]
mod native;
#[cfg(windows)]
mod native_tool;
#[cfg(not(windows))]
#[path = "nowhere_tool.rs"]
mod native_tool;
pub mod tool;

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

pub use controls::{Actions, Controls};
pub use native::Handle;

/// Where a window is, so that the next one can be there too.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    /// Left upper corner of the frame, in pixels of the desktop.
    pub x: i32,
    pub y: i32,
    /// Size of the inside, in pixels.
    pub width: u32,
    pub height: u32,
    /// As large as the desktop, with its frame. The numbers above say where it was before.
    pub large: bool,
    /// Without a frame, and as large as the monitor.
    pub whole: bool,
}

/// What kind of window somebody wants.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// For a person. At this place, or in the middle if there is none, or if no monitor is there any more.
    Visible(Option<Place>),
    /// For tests, with an inside of this size.
    Away(u32, u32),
}

/// How things are at the moment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct State {
    /// The inside in pixels. Nothing if the window is minimised.
    pub size: (u32, u32),
    pub place: Place,
    /// Keys go to this window.
    pub focus: bool,
    /// The mouse belongs to the game: it turns the camera, and nobody sees a pointer.
    pub mouse: bool,
    /// The player wants to leave. The window stays until somebody drops it.
    pub closing: bool,
}

/// What the thread of the window shares with everybody else.
struct Shared {
    controls: Controls,
    state: State,
    notes: Vec<String>,
}

type Share = Arc<Mutex<Shared>>;

fn open(share: &Share) -> MutexGuard<'_, Shared> {
    // Nothing in there can be half done.
    share.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Dropping it closes the window. Whoever draws into it has to stop before.
pub struct Window {
    share: Share,
    native: native::Native,
}

impl Window {
    /// Opens a window and waits until it is there.
    pub fn open(title: &str, kind: Kind) -> Result<Window, String> {
        let (width, height) = match kind {
            Kind::Visible(_) => (0, 0),
            Kind::Away(width, height) => (width, height),
        };
        let place = Place { x: 0, y: 0, width, height, large: false, whole: false };
        let state = State { size: (width, height), place, focus: false, mouse: false, closing: false };
        let share = Arc::new(Mutex::new(Shared { controls: Controls::new(Instant::now()), state, notes: Vec::new() }));
        let native = native::Native::open(title, kind, share.clone())?;
        Ok(Window { share, native })
    }

    /// For whoever draws into it.
    pub fn handle(&self) -> Handle {
        self.native.handle()
    }

    pub fn state(&self) -> State {
        open(&self.share).state
    }

    /// What the player holds, and where they look.
    pub fn controls<R>(&self, work: impl FnOnce(&mut Controls) -> R) -> R {
        work(&mut open(&self.share).controls)
    }

    pub fn set_title(&self, title: &str) {
        self.native.set_title(title);
    }

    /// What did not work, in words for a person.
    pub fn take_notes(&self) -> Vec<String> {
        std::mem::take(&mut open(&self.share).notes)
    }
}
