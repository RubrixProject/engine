//! The window of a tool, with winit, and what only Windows itself can do: other programs' text, and choosing files.

use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;
use std::sync::{Arc, mpsc};
use std::thread::JoinHandle;
use std::time::Duration;

use windows::Win32::Foundation::{ERROR_CANCELLED, HWND};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoCreateInstance, CoInitializeEx,
    CoTaskMemFree, CoUninitialize,
};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    FOS_ALLOWMULTISELECT, FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, FileOpenDialog, IFileOpenDialog,
    SIGDN_FILESYSPATH,
};
use windows::core::{HSTRING, PCWSTR};
use windows_sys::Win32::Foundation::GlobalFree;
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
};
use windows_sys::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock};
use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use winit::event::{DeviceEvent, DeviceId, ElementState, Ime, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop, EventLoopProxy};
use winit::keyboard::{Key, PhysicalKey};
use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;
use winit::platform::windows::{Color, EventLoopBuilderExtWindows, WindowAttributesExtWindows, WindowExtWindows};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::{CursorGrabMode, CursorIcon, Icon, Theme, Window, WindowId, WindowLevel};

use crate::native::{AWAY, Handle, is_on};
use crate::tool::{Ask, Button, Dress, Event, Held, Pointer, Share};
use crate::{Kind, Place};

/// Text with 16 bits for each letter, among the things that programs hand to each other.
const TEXT: u32 = 13;
/// Another program may be busy with what was copied, for a moment.
const TRIES: u32 = 10;
/// How long the thread of the window may need for a small thing.
const SOON: Duration = Duration::from_secs(2);

enum Order {
    Show,
    Title(String),
    Bar([[u8; 3]; 3]),
    Pointer(Pointer),
    Hold(bool),
    Writing(Option<[f64; 4]>),
    Copy(String, mpsc::Sender<Result<(), String>>),
    Copied(mpsc::Sender<Option<String>>),
    Close,
}

pub struct Native {
    orders: EventLoopProxy<Order>,
    thread: Option<JoinHandle<()>>,
    handle: Handle,
    owner: isize,
}

/// The window that waits while somebody chooses files.
pub struct Owner(isize);

impl Native {
    pub fn open(dress: Dress, kind: Kind, share: Share) -> Result<Native, String> {
        let (tell, told) = mpsc::channel();
        let work = move || {
            let events = match EventLoop::with_user_event().with_any_thread(true).build() {
                Ok(events) => events,
                Err(e) => return drop(tell.send(Err(format!("no window: {e}")))),
            };
            let orders = events.create_proxy();
            let mut app = App { dress, kind, share, tell: Some((tell, orders)), window: None };
            let _ = events.run_app(&mut app);
            // Whatever happens, nobody waits for a window that is not there.
            app.share.say(Event::Close);
        };
        let thread = std::thread::Builder::new().name("window".into()).spawn(work).map_err(|e| e.to_string())?;
        let (window, orders) = told.recv().map_err(|_| "the thread of the window has gone".to_owned())??;
        let handle = Handle::new(window);
        let owner = match handle.window_handle().map(|h| h.as_raw()) {
            Ok(RawWindowHandle::Win32(raw)) => raw.hwnd.get(),
            _ => return Err("this window has no handle".into()),
        };
        Ok(Native { orders, thread: Some(thread), handle, owner })
    }

    pub fn handle(&self) -> Handle {
        self.handle.clone()
    }

    pub fn owner(&self) -> Owner {
        Owner(self.owner)
    }

    fn order(&self, order: Order) {
        let _ = self.orders.send_event(order);
    }

    pub fn show(&self) {
        self.order(Order::Show);
    }

    pub fn set_title(&self, title: &str) {
        self.order(Order::Title(title.into()));
    }

    pub fn set_bar(&self, bar: [[u8; 3]; 3]) {
        self.order(Order::Bar(bar));
    }

    pub fn set_pointer(&self, pointer: Pointer) {
        self.order(Order::Pointer(pointer));
    }

    pub fn hold_mouse(&self, hold: bool) {
        self.order(Order::Hold(hold));
    }

    pub fn set_writing(&self, place: Option<[f64; 4]>) {
        self.order(Order::Writing(place));
    }

    pub fn copy(&self, text: &str) -> Result<(), String> {
        let (tell, told) = mpsc::channel();
        self.order(Order::Copy(text.into(), tell));
        told.recv_timeout(SOON).map_err(|_| "the window does not answer".to_owned())?
    }

    pub fn copied(&self) -> Option<String> {
        let (tell, told) = mpsc::channel();
        self.order(Order::Copied(tell));
        told.recv_timeout(SOON).ok()?
    }
}

impl Drop for Native {
    fn drop(&mut self) {
        self.order(Order::Close);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

type Opened = Result<(Arc<Window>, EventLoopProxy<Order>), String>;

struct App {
    dress: Dress,
    kind: Kind,
    share: Share,
    /// Until the window is there, somebody waits for it.
    tell: Option<(mpsc::Sender<Opened>, EventLoopProxy<Order>)>,
    window: Option<Arc<Window>>,
}

fn colour([r, g, b]: [u8; 3]) -> Color {
    Color::from_rgb(r, g, b)
}

/// Light letters mean a dark bar, and its buttons have to fit.
fn theme([_, letters, _]: &[[u8; 3]; 3]) -> Theme {
    if letters.iter().map(|c| u32::from(*c)).sum::<u32>() > 382 { Theme::Dark } else { Theme::Light }
}

impl App {
    fn is_away(&self) -> bool {
        matches!(self.kind, Kind::Away(..))
    }

    fn create(&self, events: &ActiveEventLoop) -> Result<Window, String> {
        let Dress { title, bar, icons, least } = &self.dress;
        let icon = |wanted: u32| {
            let best = icons.iter().min_by_key(|(side, _)| side.abs_diff(wanted))?;
            Icon::from_rgba(best.1.clone(), best.0, best.0).ok()
        };
        let [behind, letters, edge] = bar.map(colour);
        let wanted = Window::default_attributes()
            .with_title(title)
            .with_theme(Some(theme(bar)))
            .with_title_background_color(Some(behind))
            .with_title_text_color(letters)
            .with_border_color(Some(edge))
            // Nobody sees it before there is something to see.
            .with_visible(false);
        let wanted = match self.kind {
            Kind::Away(width, height) => wanted
                .with_inner_size(PhysicalSize::new(width, height))
                .with_position(AWAY)
                .with_decorations(false)
                .with_active(false)
                .with_window_level(WindowLevel::AlwaysOnBottom)
                .with_drag_and_drop(false)
                .with_skip_taskbar(true),
            Kind::Visible(place) => {
                let wanted = wanted
                    .with_window_icon(icon(16))
                    .with_taskbar_icon(icon(48))
                    .with_min_inner_size(LogicalSize::new(least.0, least.1));
                let reachable = |p: &Place| events.available_monitors().any(|m| is_on(p, (m.position(), m.size())));
                match place.filter(reachable) {
                    // A tool wants all the room there is, until somebody says otherwise.
                    None => wanted.with_inner_size(LogicalSize::new(1440.0, 860.0)).with_maximized(true),
                    Some(p) => wanted
                        .with_inner_size(PhysicalSize::new(p.width.max(400), p.height.max(300)))
                        .with_position(PhysicalPosition::new(p.x, p.y))
                        .with_maximized(p.large),
                }
            }
        };
        events.create_window(wanted).map_err(|e| format!("no window: {e}"))
    }

    /// Writes down where the window is and how large.
    fn look_at_window(&self) {
        let Some(window) = &self.window else { return };
        let size = window.inner_size();
        let small = window.is_minimized().unwrap_or(false);
        let mut shared = self.share.open();
        let state = &mut shared.state;
        state.size = if small { (0, 0) } else { (size.width, size.height) };
        state.scale = if self.is_away() { 1.0 } else { window.scale_factor() };
        if !small {
            state.place.large = window.is_maximized();
            if !state.place.large {
                if let Ok(at) = window.outer_position() {
                    (state.place.x, state.place.y) = (at.x, at.y);
                }
                (state.place.width, state.place.height) = (size.width, size.height);
            }
        }
        drop(shared);
        self.share.wake();
    }

    fn hold_mouse(&self, hold: bool) {
        let Some(window) = &self.window else { return };
        if self.is_away() || self.share.open().state.holds_mouse == hold {
            return;
        }
        let held = if hold {
            window.set_cursor_grab(CursorGrabMode::Locked).or_else(|_| window.set_cursor_grab(CursorGrabMode::Confined))
        } else {
            window.set_cursor_grab(CursorGrabMode::None)
        };
        // A failed grab must leave a pointer.
        let holds = hold && held.is_ok();
        window.set_cursor_visible(!holds);
        self.share.open().state.holds_mouse = holds;
    }

    fn order(&self, window: &Window, order: Order) {
        match order {
            Order::Close => {}
            Order::Show if self.is_away() => {
                // Disabled, so that Windows never gives it the focus.
                window.set_enable(false);
                window.set_visible(true);
            }
            Order::Show => window.set_visible(true),
            Order::Title(title) => window.set_title(&title),
            Order::Bar(bar) => {
                let [behind, letters, edge] = bar.map(colour);
                window.set_theme(Some(theme(&bar)));
                window.set_title_background_color(Some(behind));
                window.set_title_text_color(letters);
                window.set_border_color(Some(edge));
            }
            // Its mouse is somebody else's, who may be working.
            Order::Pointer(_) if self.is_away() => {}
            Order::Pointer(pointer) => {
                let icon = match pointer {
                    Pointer::Arrow => CursorIcon::Default,
                    Pointer::Hand => CursorIcon::Pointer,
                    Pointer::Text => CursorIcon::Text,
                    Pointer::Cross => CursorIcon::Crosshair,
                    Pointer::Move => CursorIcon::Move,
                    Pointer::Grab => CursorIcon::Grab,
                    Pointer::Grabbing => CursorIcon::Grabbing,
                    Pointer::AcrossWidth => CursorIcon::EwResize,
                    Pointer::AcrossHeight => CursorIcon::NsResize,
                    Pointer::Falling => CursorIcon::NwseResize,
                    Pointer::Rising => CursorIcon::NeswResize,
                    Pointer::No => CursorIcon::NotAllowed,
                    Pointer::Wait => CursorIcon::Progress,
                    Pointer::Hidden => return window.set_cursor_visible(false),
                };
                window.set_cursor_visible(!self.share.open().state.holds_mouse);
                window.set_cursor(icon);
            }
            Order::Hold(hold) => self.hold_mouse(hold),
            Order::Writing(place) => {
                window.set_ime_allowed(place.is_some());
                if let Some([x, y, width, height]) = place {
                    window.set_ime_cursor_area(PhysicalPosition::new(x, y), PhysicalSize::new(width, height));
                }
            }
            Order::Copy(text, tell) => drop(tell.send(copy(&text))),
            Order::Copied(tell) => drop(tell.send(copied())),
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
                let _ = tell.send(Ok((window, orders)));
            }
            Err(e) => {
                let _ = tell.send(Err(e));
                events.exit();
            }
        }
    }

    fn user_event(&mut self, events: &ActiveEventLoop, order: Order) {
        if matches!(order, Order::Close) {
            self.hold_mouse(false);
            self.window = None;
            events.exit();
        } else if let Some(window) = &self.window {
            self.order(window, order);
        }
    }

    fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::Resized(_) | WindowEvent::Moved(_) | WindowEvent::ScaleFactorChanged { .. } => {
                self.look_at_window();
            }
            // Whatever reaches a window for tests was not meant for it.
            _ if self.is_away() => {}
            WindowEvent::CloseRequested => self.share.say(Event::Close),
            WindowEvent::Focused(focus) => {
                self.share.open().state.focus = focus;
                if !focus {
                    self.hold_mouse(false);
                }
                self.share.say(Event::Focus(focus));
            }
            WindowEvent::ModifiersChanged(now) => {
                let now = now.state();
                self.share.say(Event::Held(Held {
                    shift: now.shift_key(),
                    ctrl: now.control_key(),
                    alt: now.alt_key(),
                }));
            }
            WindowEvent::KeyboardInput { event, is_synthetic, .. } => {
                let down = event.state == ElementState::Pressed;
                if is_synthetic && down {
                    // Held before the window got the focus, so it was meant for another one.
                    return;
                }
                let label = match event.key_without_modifiers() {
                    Key::Character(letters) => Some(letters.to_string()),
                    Key::Named(name) => Some(format!("{name:?}")),
                    _ => None,
                };
                let place = match event.physical_key {
                    PhysicalKey::Code(code) => Some(format!("{code:?}")),
                    PhysicalKey::Unidentified(_) => None,
                };
                self.share.say(Event::Key { label, place, down, repeated: event.repeat });
                if let Some(text) = event.text.filter(|t| down && !t.chars().any(char::is_control)) {
                    self.share.say(Event::Text(text.to_string()));
                }
            }
            WindowEvent::Ime(Ime::Preedit(text, _)) => self.share.say(Event::Composing(text)),
            WindowEvent::Ime(Ime::Commit(text)) => {
                self.share.say(Event::Composing(String::new()));
                self.share.say(Event::Text(text));
            }
            WindowEvent::CursorMoved { position, .. } => self.share.say(Event::Pointer(position.x, position.y)),
            WindowEvent::CursorLeft { .. } => self.share.say(Event::PointerGone),
            WindowEvent::MouseWheel { delta, .. } => self.share.say(match delta {
                MouseScrollDelta::LineDelta(x, y) => Event::Wheel { lines: true, by: (x.into(), y.into()) },
                MouseScrollDelta::PixelDelta(by) => Event::Wheel { lines: false, by: (by.x, by.y) },
            }),
            WindowEvent::MouseInput { state, button, .. } => {
                let button = match button {
                    MouseButton::Left => Button::Left,
                    MouseButton::Right => Button::Right,
                    MouseButton::Middle => Button::Middle,
                    MouseButton::Back => Button::Back,
                    MouseButton::Forward => Button::Forward,
                    MouseButton::Other(_) => return,
                };
                self.share.say(Event::Button { button, down: state == ElementState::Pressed });
            }
            WindowEvent::HoveredFile(_) => {
                let mut shared = self.share.open();
                // One event for each file, and all of them come together.
                let more = match shared.events.last() {
                    Some(Event::FilesAbove(n)) => *n + 1,
                    _ => 1,
                };
                if more > 1 {
                    shared.events.pop();
                }
                drop(shared);
                self.share.say(Event::FilesAbove(more));
            }
            WindowEvent::HoveredFileCancelled => self.share.say(Event::FilesAbove(0)),
            WindowEvent::DroppedFile(path) => {
                let mut shared = self.share.open();
                if let Some(Event::Files(files)) = shared.events.last_mut() {
                    files.push(path);
                } else {
                    drop(shared);
                    self.share.say(Event::Files(vec![path]));
                }
            }
            _ => {}
        }
    }

    fn device_event(&mut self, _: &ActiveEventLoop, _: DeviceId, event: DeviceEvent) {
        if let DeviceEvent::MouseMotion { delta: (right, down) } = event {
            let state = self.share.open().state;
            if state.focus && state.holds_mouse {
                self.share.say(Event::Motion(right, down));
            }
        }
    }
}

/// Opens what programs hand to each other, does something with it, and closes it again.
fn exchange<R>(work: impl FnOnce() -> Result<R, String>) -> Result<R, String> {
    for _ in 0..TRIES {
        // SAFETY: opening has no conditions. Whoever opens has to close, which happens below in every case, on the same
        // thread. `work` runs only in between.
        #[allow(unsafe_code)]
        unsafe {
            if OpenClipboard(std::ptr::null_mut()) != 0 {
                let done = work();
                CloseClipboard();
                return done;
            }
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    Err("another program does not let go of what was copied".into())
}

fn copy(text: &str) -> Result<(), String> {
    let letters: Vec<u16> = text.encode_utf16().chain([0]).collect();
    exchange(|| {
        // SAFETY: called between opening and closing. The block has room for all letters and the 0 behind them, and is
        // written only while it is locked. It belongs to Windows if the last call succeeds, and to us otherwise.
        #[allow(unsafe_code)]
        unsafe {
            EmptyClipboard();
            let block = GlobalAlloc(GMEM_MOVEABLE, letters.len() * 2);
            let place = if block.is_null() { std::ptr::null_mut() } else { GlobalLock(block) };
            if place.is_null() {
                return Err("there is no memory for so much text".into());
            }
            std::ptr::copy_nonoverlapping(letters.as_ptr(), place.cast::<u16>(), letters.len());
            GlobalUnlock(block);
            if SetClipboardData(TEXT, block).is_null() {
                GlobalFree(block);
                return Err("Windows does not take the copied text".into());
            }
        }
        Ok(())
    })
}

fn copied() -> Option<String> {
    let read = || {
        // SAFETY: called between opening and closing, and until then the block stays where it is. Only as many letters
        // are read as the block has room for, and only while it is locked.
        #[allow(unsafe_code)]
        unsafe {
            let block = GetClipboardData(TEXT);
            let place = if block.is_null() { std::ptr::null_mut() } else { GlobalLock(block) };
            if place.is_null() {
                return Ok(None);
            }
            let letters = std::slice::from_raw_parts(place.cast::<u16>(), GlobalSize(block) / 2);
            let end = letters.iter().position(|l| *l == 0).unwrap_or(letters.len());
            let text = String::from_utf16_lossy(&letters[..end]);
            GlobalUnlock(block);
            Ok(Some(text))
        }
    };
    exchange(read).ok().flatten().filter(|text| !text.is_empty())
}

/// The usual window of Windows for choosing files. It has to be made on a thread with a certain kind of COM, so it gets
/// one of its own.
pub fn ask(what: &Ask, Owner(owner): Owner) -> Result<Vec<PathBuf>, String> {
    let work = || {
        // SAFETY: the thread is new, so nobody has prepared COM on it in another way. It is given back below, after
        // everything that was made in between is gone.
        #[allow(unsafe_code)]
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE).ok().map_err(|e| e.message())?;
            let done = choose(what, HWND(owner as *mut _));
            CoUninitialize();
            done
        }
    };
    std::thread::scope(|scope| {
        let thread = std::thread::Builder::new().name("choosing files".into()).spawn_scoped(scope, work);
        let thread = thread.map_err(|e| e.to_string())?;
        thread.join().unwrap_or_else(|_| Err("choosing files went wrong".into()))
    })
}

fn choose(what: &Ask, owner: HWND) -> Result<Vec<PathBuf>, String> {
    let (title, filters, options) = match what {
        Ask::Files { title, filters, several } => {
            let many = if *several { FOS_ALLOWMULTISELECT } else { Default::default() };
            (title, filters.as_slice(), FOS_FILEMUSTEXIST | many)
        }
        Ask::Folder { title } => (title, [].as_slice(), FOS_PICKFOLDERS),
    };
    let names: Vec<[HSTRING; 2]> = filters
        .iter()
        .map(|(name, endings)| {
            let list: Vec<String> = endings.iter().map(|e| format!("*.{e}")).collect();
            [HSTRING::from(name), HSTRING::from(list.join(";"))]
        })
        .collect();
    let specs: Vec<COMDLG_FILTERSPEC> = names
        .iter()
        .map(|[name, spec]| COMDLG_FILTERSPEC { pszName: PCWSTR(name.as_ptr()), pszSpec: PCWSTR(spec.as_ptr()) })
        .collect();
    let say = |e: windows::core::Error| e.message();
    // SAFETY: COM is ready on this thread. All text lives until the end of this function, and Windows copies it. Every
    // path that Windows hands over is given back after it was read.
    #[allow(unsafe_code)]
    unsafe {
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).map_err(say)?;
        dialog.SetTitle(&HSTRING::from(title)).map_err(say)?;
        dialog.SetOptions(options | FOS_FORCEFILESYSTEM).map_err(say)?;
        if !specs.is_empty() {
            dialog.SetFileTypes(&specs).map_err(say)?;
        }
        match dialog.Show(Some(owner)) {
            Err(e) if e.code() == ERROR_CANCELLED.to_hresult() => return Ok(Vec::new()),
            other => other.map_err(say)?,
        }
        let chosen = dialog.GetResults().map_err(say)?;
        let mut paths = Vec::new();
        for n in 0..chosen.GetCount().map_err(say)? {
            let name = chosen.GetItemAt(n).and_then(|item| item.GetDisplayName(SIGDN_FILESYSPATH)).map_err(say)?;
            paths.push(PathBuf::from(std::ffi::OsString::from_wide(name.as_wide())));
            CoTaskMemFree(Some(name.0.cast()));
        }
        Ok(paths)
    }
}

pub fn alarm(title: &str, text: &str) {
    let (title, text) = (HSTRING::from(title), HSTRING::from(text));
    // SAFETY: both texts end with a zero and live until somebody has closed the box.
    #[allow(unsafe_code)]
    unsafe {
        MessageBoxW(std::ptr::null_mut(), text.as_ptr(), title.as_ptr(), MB_OK | MB_ICONERROR);
    }
}
