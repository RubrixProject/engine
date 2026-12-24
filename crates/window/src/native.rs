//! The window itself, with winit.

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, mpsc};
use std::thread::JoinHandle;
use std::time::Instant;

use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use winit::event::{DeviceEvent, DeviceId, ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop, EventLoopProxy};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::platform::windows::{
    AnyThread, EventLoopBuilderExtWindows, WindowAttributesExtWindows, WindowBorrowExtWindows, WindowExtWindows,
};
use winit::raw_window_handle::{
    DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, WindowHandle as RawWindow,
};
use winit::window::{CursorGrabMode, Fullscreen, Window, WindowId, WindowLevel};

use crate::controls::{KEYS, MICE, MOUSE};
use crate::{Kind, Place, Share, Shared, gamepad, open};

/// The keys of [`KEYS`], as this library calls them.
const CODES: [KeyCode; KEYS.len()] = [
    KeyCode::KeyW,
    KeyCode::KeyS,
    KeyCode::KeyA,
    KeyCode::KeyD,
    KeyCode::ArrowUp,
    KeyCode::ArrowDown,
    KeyCode::ArrowLeft,
    KeyCode::ArrowRight,
    KeyCode::Space,
    KeyCode::ShiftLeft,
    KeyCode::ShiftRight,
    KeyCode::KeyE,
    KeyCode::KeyF,
    KeyCode::Digit1,
    KeyCode::Digit2,
    KeyCode::Digit3,
    KeyCode::Digit4,
];
/// The buttons of [`MICE`].
const BUTTONS: [MouseButton; MICE.len()] = [MouseButton::Left, MouseButton::Right];
/// Size of the first window, before the display settings make everything larger.
const USUAL: LogicalSize<f64> = LogicalSize::new(1280.0, 720.0);
/// Far away from every monitor.
pub const AWAY: PhysicalPosition<i32> = PhysicalPosition::new(-20_000, -20_000);

/// The inside of a window, for whoever draws. It keeps the window alive in memory, but not on the screen.
#[derive(Clone)]
pub struct Handle(Arc<AnyThread<Arc<Window>>>);

impl Handle {
    pub fn new(window: Arc<Window>) -> Handle {
        // SAFETY: Windows forbids to use a window from another thread in some ways: destroying it, or changing it while
        // its own thread waits. The handle goes only to a graphics driver, which may be called from anywhere. After the
        // window is gone, Windows answers with errors to whoever still uses the handle.
        #[allow(unsafe_code)]
        Handle(Arc::new(unsafe { window.any_thread() }))
    }
}

impl HasWindowHandle for Handle {
    fn window_handle(&self) -> Result<RawWindow<'_>, HandleError> {
        self.0.window_handle()
    }
}
impl HasDisplayHandle for Handle {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        self.0.display_handle()
    }
}

enum Order {
    Title(String),
    Close,
}

pub struct Native {
    orders: EventLoopProxy<Order>,
    thread: Option<JoinHandle<()>>,
    handle: Handle,
}

impl Native {
    pub fn open(title: &str, kind: Kind, share: Share) -> Result<Native, String> {
        let (tell, told) = mpsc::channel();
        let title = title.to_owned();
        let work = move || {
            let made = EventLoop::with_user_event().with_any_thread(true).build();
            let events = match made {
                Ok(events) => events,
                Err(e) => return drop(tell.send(Err(format!("no window: {e}")))),
            };
            let orders = events.create_proxy();
            let mut app =
                App { title, kind, share, tell: Some((tell, orders)), window: None, alt: false, focus: Arc::default() };
            if let Err(e) = events.run_app(&mut app) {
                open(&app.share).notes.push(format!("the window has gone: {e}"));
            }
            // Whatever happens, nobody waits for a window that is not there.
            open(&app.share).state.closing = true;
        };
        let thread = std::thread::Builder::new().name("window".into()).spawn(work).map_err(|e| e.to_string())?;
        let (window, orders) = told.recv().map_err(|_| "the thread of the window has gone".to_owned())??;
        Ok(Native { orders, thread: Some(thread), handle: Handle::new(window) })
    }

    pub fn handle(&self) -> Handle {
        self.handle.clone()
    }

    pub fn set_title(&self, title: &str) {
        let _ = self.orders.send_event(Order::Title(title.into()));
    }
}

impl Drop for Native {
    fn drop(&mut self) {
        let _ = self.orders.send_event(Order::Close);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

type Opened = Result<(Arc<Window>, EventLoopProxy<Order>), String>;

struct App {
    title: String,
    kind: Kind,
    share: Share,
    /// Until the window is there, somebody waits for it.
    tell: Option<(mpsc::Sender<Opened>, EventLoopProxy<Order>)>,
    window: Option<Arc<Window>>,
    alt: bool,
    /// Whether the window has the focus. The thread of the gamepads ends when this is gone.
    focus: Arc<AtomicBool>,
}

/// Whether somebody could reach a window at this place with the mouse.
pub fn is_on(place: &Place, monitor: (PhysicalPosition<i32>, PhysicalSize<u32>)) -> bool {
    let (at, size) = monitor;
    let (left, top) = (i64::from(at.x), i64::from(at.y));
    let (right, bottom) = (left + i64::from(size.width), top + i64::from(size.height));
    let (x, y) = (i64::from(place.x), i64::from(place.y));
    let seen = (x + i64::from(place.width)).min(right) - x.max(left);
    seen >= 100 && (top - 20..bottom - 40).contains(&y)
}

impl App {
    fn create(&self, events: &ActiveEventLoop) -> Result<Window, String> {
        let wanted = Window::default_attributes().with_title(&self.title);
        let wanted = match self.kind {
            Kind::Away(width, height) => wanted
                .with_inner_size(PhysicalSize::new(width, height))
                .with_position(AWAY)
                .with_decorations(false)
                .with_active(false)
                .with_window_level(WindowLevel::AlwaysOnBottom)
                .with_visible(false)
                .with_skip_taskbar(true),
            Kind::Visible(place) => {
                let reachable = |p: &Place| events.available_monitors().any(|m| is_on(p, (m.position(), m.size())));
                match place.filter(reachable) {
                    None => wanted.with_inner_size(USUAL),
                    Some(p) => wanted
                        .with_inner_size(PhysicalSize::new(p.width.max(200), p.height.max(200)))
                        .with_position(PhysicalPosition::new(p.x, p.y))
                        .with_maximized(p.large)
                        .with_fullscreen(p.whole.then_some(Fullscreen::Borderless(None))),
                }
            }
        };
        let window = events.create_window(wanted).map_err(|e| format!("no window: {e}"))?;
        if self.is_away() {
            // When somebody closes a window, Windows gives the focus to the next one, wherever that is. It leaves out
            // those that are disabled.
            window.set_enable(false);
            window.set_visible(true);
        }
        Ok(window)
    }

    fn is_away(&self) -> bool {
        matches!(self.kind, Kind::Away(..))
    }

    /// Writes down where the window is and how large.
    fn look_at_window(&self) {
        let Some(window) = &self.window else { return };
        let size = window.inner_size();
        let small = window.is_minimized().unwrap_or(false);
        let mut shared = open(&self.share);
        let state = &mut shared.state;
        state.size = if small { (0, 0) } else { (size.width, size.height) };
        if small {
            return;
        }
        (state.place.whole, state.place.large) = (window.fullscreen().is_some(), window.is_maximized());
        if !state.place.whole && !state.place.large {
            if let Ok(at) = window.outer_position() {
                (state.place.x, state.place.y) = (at.x, at.y);
            }
            (state.place.width, state.place.height) = (size.width, size.height);
        }
    }

    /// Gives the mouse to the game, or back to the player.
    fn hold_mouse(&self, hold: bool) {
        let Some(window) = &self.window else { return };
        if open(&self.share).state.mouse == hold {
            return;
        }
        let done = if hold {
            window.set_cursor_grab(CursorGrabMode::Locked).or_else(|_| window.set_cursor_grab(CursorGrabMode::Confined))
        } else {
            window.set_cursor_grab(CursorGrabMode::None)
        };
        // A failed grab must leave a pointer and a way to try again.
        let captured = hold && done.is_ok();
        window.set_cursor_visible(!captured);
        let mut shared = open(&self.share);
        shared.state.mouse = captured;
        if let Err(e) = done {
            shared.notes.push(format!("the mouse cannot be {}: {e}", if hold { "held" } else { "freed" }));
        }
    }

    fn change_whole(&self) {
        if let Some(window) = &self.window {
            let whole = window.fullscreen().is_none();
            window.set_fullscreen(whole.then_some(Fullscreen::Borderless(None)));
            self.look_at_window();
        }
    }

    fn key(&mut self, key: KeyCode, down: bool, repeated: bool) {
        match key {
            KeyCode::Escape if down => self.hold_mouse(false),
            KeyCode::F11 if down && !repeated => self.change_whole(),
            KeyCode::Enter if down && !repeated && self.alt => self.change_whole(),
            _ => self.press(CODES.iter().position(|code| *code == key), down),
        }
    }

    /// The first places belong to the keys, and the ones behind them to the mouse.
    fn press(&self, source: Option<usize>, down: bool) {
        let Some(source) = source else { return };
        let Shared { controls, .. } = &mut *open(&self.share);
        match KEYS.iter().map(|k| k.1).chain(MICE).nth(source) {
            Some(means) if down => controls.press(source, means, Instant::now()),
            _ => controls.release(source),
        }
    }
}

impl ApplicationHandler<Order> for App {
    fn resumed(&mut self, events: &ActiveEventLoop) {
        let Some((tell, orders)) = self.tell.take() else { return };
        match self.create(events) {
            Ok(window) => {
                let window = Arc::new(window);
                self.window = Some(window.clone());
                self.look_at_window();
                if !self.is_away() {
                    let (life, share) = (Arc::downgrade(&self.focus), self.share.clone());
                    let pads = move || gamepad::listen(life, share);
                    if let Err(e) = std::thread::Builder::new().name("gamepads".into()).spawn(pads) {
                        open(&self.share).notes.push(format!("gamepads do not work: {e}"));
                    }
                }
                let _ = tell.send(Ok((window, orders)));
            }
            Err(e) => {
                let _ = tell.send(Err(e));
                events.exit();
            }
        }
    }

    fn user_event(&mut self, events: &ActiveEventLoop, order: Order) {
        match (order, &self.window) {
            (Order::Title(title), Some(window)) => window.set_title(&title),
            (Order::Title(_), None) => {}
            (Order::Close, _) => {
                self.hold_mouse(false);
                self.window = None;
                events.exit();
            }
        }
    }

    fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::Resized(_) | WindowEvent::Moved(_) => self.look_at_window(),
            WindowEvent::CloseRequested => open(&self.share).state.closing = true,
            WindowEvent::Focused(focus) if self.is_away() => open(&self.share).state.focus = focus,
            // Whatever reaches a window for tests was not meant for it.
            _ if self.is_away() => {}
            WindowEvent::Focused(focus) => {
                self.focus.store(focus, Relaxed);
                if !focus {
                    self.hold_mouse(false);
                    self.alt = false;
                }
                let mut shared = open(&self.share);
                shared.state.focus = focus;
                shared.controls.release_all(Instant::now());
            }
            // Old input can still be queued after Alt+Tab. A background
            // window must never grab the pointer or latch a released key.
            _ if !self.focus.load(Relaxed) => {}
            WindowEvent::ModifiersChanged(held) => self.alt = held.state().alt_key(),
            WindowEvent::KeyboardInput { event, .. } => {
                if let PhysicalKey::Code(key) = event.physical_key {
                    self.key(key, event.state == ElementState::Pressed, event.repeat);
                }
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let down = state == ElementState::Pressed;
                if down && !open(&self.share).state.mouse {
                    // This click was for the window and not for the game.
                    return self.hold_mouse(true);
                }
                self.press(BUTTONS.iter().position(|b| *b == button).map(|n| KEYS.len() + n), down);
            }
            _ => {}
        }
    }

    fn device_event(&mut self, _: &ActiveEventLoop, _: DeviceId, event: DeviceEvent) {
        if let DeviceEvent::MouseMotion { delta: (right, down) } = event {
            let mut shared = open(&self.share);
            if shared.state.focus && shared.state.mouse {
                shared.controls.turn(right * MOUSE, down * MOUSE);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_have_the_same_names_here_and_in_the_list() {
        assert_eq!(CODES.map(|code| format!("{code:?}")), KEYS.map(|(name, _)| name.to_owned()));
    }

    #[test]
    fn a_window_that_nobody_could_reach_is_not_opened_there() {
        let monitor = (PhysicalPosition::new(0, 0), PhysicalSize::new(1920, 1080));
        let place = |x, y| Place { x, y, width: 800, height: 600, large: false, whole: false };
        assert!(is_on(&place(0, 0), monitor) && is_on(&place(-8, -8), monitor) && is_on(&place(-600, 500), monitor));
        for (x, y) in [(-750, 0), (1900, 0), (0, 1070), (0, -300), (i32::MAX, i32::MAX), (i32::MIN, i32::MIN)] {
            assert!(!is_on(&place(x, y), monitor), "{x} {y}");
        }
    }
}
