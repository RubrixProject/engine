//! A window for one of our own tools. It says everything that happens to it: each key, each letter, each step of the
//! mouse. Games never get one, see [`Window`](crate::Window) for those.
//!
//! It has a thread of its own as well, so moving or stretching it never stops the tool. The tool waits with
//! [`Tool::events`] and draws when there is a reason to.

use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use crate::{Handle, Kind, Place, native_tool as native};

/// How a window looks from the outside.
#[derive(Clone, Debug)]
pub struct Dress {
    pub title: String,
    /// Colours of the bar with the title, where the system allows that: behind it, of the letters, and of the edge.
    pub bar: [[u8; 3]; 3],
    /// Pictures for the bar and for the task bar: side in pixels, then four bytes for each pixel.
    pub icons: Vec<(u32, Vec<u8>)>,
    /// Not smaller than this, in units of 1/96 inch.
    pub least: (u32, u32),
}

/// What a pointer looks like, so that people see what a click would do.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Pointer {
    #[default]
    Arrow,
    /// Something to click.
    Hand,
    Text,
    Cross,
    Move,
    Grab,
    Grabbing,
    AcrossWidth,
    AcrossHeight,
    /// From the upper left to the lower right.
    Falling,
    /// From the lower left to the upper right.
    Rising,
    No,
    Wait,
    /// Nobody sees it.
    Hidden,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Left,
    Right,
    Middle,
    Back,
    Forward,
}

/// Keys that change what others mean.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Held {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// Where the pointer is, in pixels from the upper left corner.
    Pointer(f64, f64),
    /// It has left the window.
    PointerGone,
    /// While the window holds the mouse: how far the hand has moved it, right and down.
    Motion(f64, f64),
    Button {
        button: Button,
        down: bool,
    },
    /// To the right and up. In lines of text, or in pixels for something as fine as a touch pad.
    Wheel {
        lines: bool,
        by: (f64, f64),
    },
    Key {
        /// What stands on the key, such as `z`, `Enter` or `ArrowUp`. Shift does not count.
        label: Option<String>,
        /// Where the key is, with the names of an American keyboard, such as `KeyY`.
        place: Option<String>,
        down: bool,
        repeated: bool,
    },
    Text(String),
    /// Letters that somebody is still putting together, for languages that need that. Empty when they have finished.
    Composing(String),
    Held(Held),
    Focus(bool),
    /// Files lie above the window, or were let go there.
    FilesAbove(usize),
    Files(Vec<PathBuf>),
    /// Somebody wants to close the window. It stays until the tool drops it.
    Close,
}

/// How things are at the moment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct State {
    /// The inside in pixels. Nothing if the window is minimised.
    pub size: (u32, u32),
    /// Pixels for each 1/96 inch. People choose it in the settings of their display.
    pub scale: f64,
    pub place: Place,
    pub focus: bool,
    /// The mouse belongs to the tool, and the pointer stays where it was.
    pub holds_mouse: bool,
}

/// Says something in a small box of the system, for a tool that has no window to say it in: it could not open one, or it
/// is about to end. Comes back when somebody has read it. Nobody calls this in automated work.
pub fn alarm(title: &str, text: &str) {
    native::alarm(title, text);
}

/// What somebody is asked to choose.
#[derive(Clone, Debug)]
pub enum Ask {
    /// Files that exist. Each filter has a name and endings such as `png`.
    Files {
        title: String,
        filters: Vec<(String, Vec<String>)>,
        several: bool,
    },
    Folder {
        title: String,
    },
}

pub(crate) struct Shared {
    pub state: State,
    pub events: Vec<Event>,
    /// Somebody wants attention without an event.
    pub woken: bool,
    /// For windows that are away: text that was copied. They never touch what the person has copied.
    pub own_copy: String,
}

#[derive(Clone)]
pub(crate) struct Share(Arc<(Mutex<Shared>, Condvar)>);

impl Share {
    pub fn new(state: State) -> Share {
        let shared = Shared { state, events: Vec::new(), woken: false, own_copy: String::new() };
        Share(Arc::new((Mutex::new(shared), Condvar::new())))
    }

    pub fn open(&self) -> MutexGuard<'_, Shared> {
        // Nothing in there can be half done.
        self.0.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn say(&self, event: Event) {
        let mut shared = self.open();
        // A fast mouse sends a thousand places in a second. Only the last one matters, unless something lies between.
        match (&event, shared.events.last_mut()) {
            (Event::Pointer(..), Some(last @ Event::Pointer(..))) => *last = event,
            (Event::Motion(x, y), Some(Event::Motion(right, down))) => (*right, *down) = (*right + x, *down + y),
            _ => shared.events.push(event),
        }
        drop(shared);
        self.0.1.notify_all();
    }

    pub fn wake(&self) {
        self.open().woken = true;
        self.0.1.notify_all();
    }

    fn wait(&self, longest: Duration, into: &mut Vec<Event>) -> State {
        let nothing = |shared: &mut Shared| shared.events.is_empty() && !shared.woken;
        let (mut shared, _) =
            self.0.1.wait_timeout_while(self.open(), longest, nothing).unwrap_or_else(PoisonError::into_inner);
        shared.woken = false;
        into.append(&mut shared.events);
        shared.state
    }
}

/// Lets other threads end the waiting of [`Tool::events`].
#[derive(Clone)]
pub struct Waker(Share);

impl Waker {
    pub fn wake(&self) {
        self.0.wake();
    }
}

/// Dropping it closes the window. Whoever draws into it has to stop before.
pub struct Tool {
    share: Share,
    native: native::Native,
    away: bool,
}

impl Tool {
    /// Makes a window that nobody sees yet, so that nobody sees it empty either. See [`Tool::show`].
    pub fn open(dress: Dress, kind: Kind) -> Result<Tool, String> {
        let size = match kind {
            Kind::Visible(_) => (0, 0),
            Kind::Away(width, height) => (width, height),
        };
        let place = Place { x: 0, y: 0, width: size.0, height: size.1, large: false, whole: false };
        let share = Share::new(State { size, scale: 1.0, place, focus: false, holds_mouse: false });
        let native = native::Native::open(dress, kind, share.clone())?;
        Ok(Tool { share, native, away: matches!(kind, Kind::Away(..)) })
    }

    /// For whoever draws into it.
    pub fn handle(&self) -> Handle {
        self.native.handle()
    }

    /// The first picture is there.
    pub fn show(&self) {
        self.native.show();
    }

    pub fn state(&self) -> State {
        self.share.open().state
    }

    /// Waits until something happens, but not longer than this, and adds it to the list.
    pub fn events(&self, longest: Duration, into: &mut Vec<Event>) -> State {
        self.share.wait(longest, into)
    }

    pub fn waker(&self) -> Waker {
        Waker(self.share.clone())
    }

    pub fn set_title(&self, title: &str) {
        self.native.set_title(title);
    }

    pub fn set_bar(&self, bar: [[u8; 3]; 3]) {
        self.native.set_bar(bar);
    }

    pub fn set_pointer(&self, pointer: Pointer) {
        self.native.set_pointer(pointer);
    }

    /// Keeps the pointer where it is, and says [`Event::Motion`] instead. For looking around without an edge.
    pub fn hold_mouse(&self, hold: bool) {
        self.native.hold_mouse(hold);
    }

    /// Somebody writes at this place: x, y, width and height in pixels. Languages with many letters show a list there.
    pub fn set_writing(&self, place: Option<[f64; 4]>) {
        self.native.set_writing(place);
    }

    /// Text for other programs.
    pub fn copy(&self, text: &str) -> Result<(), String> {
        if self.away {
            text.clone_into(&mut self.share.open().own_copy);
            return Ok(());
        }
        self.native.copy(text)
    }

    /// Text from other programs, if there is any.
    pub fn copied(&self) -> Option<String> {
        if self.away {
            return Some(self.share.open().own_copy.clone()).filter(|t| !t.is_empty());
        }
        self.native.copied()
    }

    /// Lets the person choose files or a folder, in the usual window of the system. Waits for them, so call it on a
    /// thread that has the time. Nothing if they changed their mind. A window that is away asks nobody.
    pub fn ask(&self, what: &Ask) -> Result<Asking, String> {
        Ok(Asking { what: what.clone(), owner: if self.away { None } else { Some(self.native.owner()) } })
    }
}

/// A question that can be asked on any thread.
pub struct Asking {
    what: Ask,
    owner: Option<native::Owner>,
}

impl Asking {
    pub fn wait(self) -> Result<Vec<PathBuf>, String> {
        match self.owner {
            Some(owner) => native::ask(&self.what, owner),
            None => Err("a window for tests asks nobody".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_last_place_of_a_fast_mouse_counts() {
        let place = Place { x: 0, y: 0, width: 1, height: 1, large: false, whole: false };
        let share = Share::new(State { size: (1, 1), scale: 1.0, place, focus: true, holds_mouse: false });
        for n in 0..5 {
            share.say(Event::Pointer(f64::from(n), 0.0));
        }
        share.say(Event::Button { button: Button::Left, down: true });
        share.say(Event::Pointer(9.0, 9.0));
        share.say(Event::Motion(1.0, 2.0));
        share.say(Event::Motion(3.0, -1.0));
        let mut events = Vec::new();
        share.wait(Duration::ZERO, &mut events);
        // The button went down at the place before it, not at the one behind it.
        let button = Event::Button { button: Button::Left, down: true };
        assert_eq!(events, [Event::Pointer(4.0, 0.0), button, Event::Pointer(9.0, 9.0), Event::Motion(4.0, 1.0)]);
    }

    #[test]
    fn another_thread_ends_the_waiting() {
        let place = Place { x: 0, y: 0, width: 1, height: 1, large: false, whole: false };
        let share = Share::new(State { size: (1, 1), scale: 1.0, place, focus: true, holds_mouse: false });
        let waker = Waker(share.clone());
        let began = std::time::Instant::now();
        std::thread::scope(|scope| {
            scope.spawn(move || waker.wake());
            share.wait(Duration::from_secs(30), &mut Vec::new());
        });
        assert!(began.elapsed() < Duration::from_secs(20));
        // It counts once.
        let began = std::time::Instant::now();
        share.wait(Duration::from_millis(20), &mut Vec::new());
        assert!(began.elapsed() >= Duration::from_millis(15));
    }
}
