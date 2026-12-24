//! Draws a game: again and again into a window, or once into a picture when somebody asks.

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use game_host::Preparing;
use glam::Vec3;
use gpu::Backend;
use renderer::{Camera, Detail, Error, Position, Scene};
use scenes::{Picture, Session, Times};
use seat::{Opening, Place, Screen};
use serde_json::{Map, Value, json};
use window::{Kind, Window};

use crate::clock::Clock;
use crate::eye::Eye;

/// How long nobody draws when a window cannot be seen.
const HIDDEN: Duration = Duration::from_millis(30);

/// Everything that is seen, as it was after the last tick.
pub struct World {
    pub scene: Scene,
    pub eye: Eye,
    pub clock: Clock,
    /// When a key went down that has had its effect in the last tick, and in no picture yet.
    pub pressed: Option<Instant>,
}

/// What the thread of the game asks the one that draws.
pub enum Order {
    /// `true` forgets all times afterwards.
    Facts(bool, Sender<Map<String, Value>>),
    /// The next picture of the window.
    Picture(Sender<Picture>),
}

/// Lies between the threads.
#[derive(Default)]
pub struct Shared {
    /// `None` until the game is there.
    world: Mutex<Option<World>>,
    arrived: Condvar,
    pub window: OnceLock<Window>,
    /// Nobody draws any more.
    pub stop: AtomicBool,
    /// Why nobody draws any more.
    pub trouble: Mutex<Option<String>>,
}

/// Whoever panicked while holding a lock has already ended this process.
pub fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Shared {
    pub fn bring(&self, world: World) {
        *lock(&self.world) = Some(world);
        self.arrived.notify_all();
    }

    /// Works with the world, if it is there.
    pub fn with<R>(&self, work: impl FnOnce(&mut World) -> R) -> Option<R> {
        lock(&self.world).as_mut().map(work)
    }

    /// Waits for the world. `false` if it will never come.
    fn wait(&self) -> bool {
        let nothing = |world: &mut Option<World>| world.is_none() && !self.stop.load(Relaxed);
        let world = self.arrived.wait_while(lock(&self.world), nothing).unwrap_or_else(PoisonError::into_inner);
        world.is_some()
    }

    pub fn stop(&self) {
        // Under the lock, so that nobody misses it between looking and waiting.
        let _world = lock(&self.world);
        self.stop.store(true, Relaxed);
        self.arrived.notify_all();
    }
}

fn card(opening: &Opening) -> Result<(gpu::Settings, Detail), String> {
    let backend: Backend = opening.backend.parse().map_err(|e| format!("{e}"))?;
    let [error, smallest] = opening.detail;
    Ok((gpu::Settings::new(backend), Detail { error, smallest }))
}

/// Waits until everything is prepared. Before that, the driver would compile all shaders here, too, and keep the memory
/// for it.
fn session(
    opening: &Opening,
    size: Option<(u32, u32)>,
    preparing: Preparing,
    clock: Instant,
) -> Result<Session, String> {
    let (card, detail) = card(opening)?;
    preparing.wait();
    let prepared = clock.elapsed();
    let mut session = Session::open(&card, size, detail, clock).map_err(|e| e.to_string())?;
    session.reached_after("prepared", prepared);
    Ok(session)
}

/// Draws one small picture of nothing. After that, the driver knows all shaders.
pub fn prepare(backend: &str) -> Result<(), String> {
    let (card, detail) = card(&Opening::new("", backend, Screen::Asked(64, 64)))?;
    let draw = || {
        let mut session = Session::open(&card, Some((64, 64)), detail, Instant::now())?;
        let mut nothing = Scene::new();
        session.load(&mut nothing)?;
        session.draw(&mut nothing, Camera::new(Position::default()))
    };
    draw().map(|_| ()).map_err(|e: Error| e.to_string())
}

/// Draws only when somebody asks.
pub struct Easel {
    session: Session,
    loaded: bool,
}

impl Easel {
    pub fn open(opening: &Opening, size: (u32, u32), preparing: Preparing, clock: Instant) -> Result<Easel, String> {
        let session = session(opening, Some(size), preparing, clock)?;
        Ok(Easel { session, loaded: false })
    }

    /// Returns how long it only waited for the card.
    pub fn draw(&mut self, world: &mut World, blend: f32, look: [f32; 2]) -> Result<Duration, Error> {
        if !std::mem::replace(&mut self.loaded, true) {
            self.session.load(&mut world.scene)?;
        }
        world.scene.blend = blend;
        self.session.draw(&mut world.scene, world.eye.camera(look, blend))
    }

    pub fn resize(&mut self, size: (u32, u32)) -> Result<(), Error> {
        self.session.resize(size)
    }

    pub fn facts(&mut self, world: &World, forget: bool) -> Result<Map<String, Value>, Error> {
        let facts = self.session.facts(&world.scene);
        if forget {
            self.session.forget_times()?;
        }
        facts
    }

    pub fn picture(&self) -> Result<Picture, Error> {
        self.session.picture()
    }
}

/// Opens the window and draws into it until somebody says stop. The clock began together with the process.
pub fn run(
    shared: &Shared,
    opening: &Opening,
    preparing: Preparing,
    orders: &Receiver<Order>,
    clock: Instant,
) -> Result<(), String> {
    let kind = match opening.screen {
        Screen::Window(place) => Kind::Visible(place.map(from_seat)),
        Screen::Away(width, height) => Kind::Away(width, height),
        Screen::Asked(..) => return Err("nobody draws into a window without one".into()),
    };
    // The window is there long before the card is ready, so that the player sees that something happens.
    let (session, opened) = std::thread::scope(|scope| {
        let session = scope.spawn(|| session(opening, None, preparing, clock));
        let window = Window::open(&opening.title, kind).map(|window| {
            window.controls(|c| c.look_to(opening.look));
            (shared.window.get_or_init(|| window), clock.elapsed())
        });
        (session.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic)), window)
    });
    let (window, opened) = opened?;
    let say = |e: Error| e.to_string();
    let mut session = session?;
    let mut screen =
        gpu::Screen::new(session.gpu(), window.handle(), window.state().size).map_err(|e| e.to_string())?;
    if !shared.wait() {
        return Ok(());
    }
    shared.with(|world| session.load(&mut world.scene)).unwrap_or(Ok(())).map_err(say)?;

    let shortest = Duration::from_secs(1).checked_div(opening.rate).unwrap_or_default();
    let mut due = Instant::now();
    let (mut between, mut keys) = (Times::default(), Times::default());
    let mut last: Option<Instant> = None;
    let mut wanted: Option<Sender<Picture>> = None;
    while !shared.stop.load(Relaxed) {
        for order in orders.try_iter() {
            match order {
                Order::Picture(to) => wanted = Some(to),
                Order::Facts(forget, to) => {
                    let mut facts =
                        shared.with(|w| session.facts(&w.scene)).unwrap_or_else(|| Ok(Map::new())).map_err(say)?;
                    facts.insert("between_ms".into(), between.facts());
                    facts.insert("key_ms".into(), keys.facts());
                    facts.insert("window".into(), about(window, opened));
                    let _ = to.send(facts);
                    if forget {
                        session.forget_times().map_err(say)?;
                        (between, keys, last) = (Times::default(), Times::default(), None);
                    }
                }
            }
        }
        screen.resize(window.state().size);
        let Some(next) = screen.next(session.gpu()).map_err(|e| e.to_string())? else {
            last = None;
            std::thread::sleep(HIDDEN);
            continue;
        };
        session.wait().map_err(say)?;
        if !shortest.is_zero() {
            std::thread::sleep(due.saturating_duration_since(Instant::now()));
            due = (due + shortest).max(Instant::now());
        }
        // Nothing between here and the picture waits for anybody, so the mouse is as fresh as it can be.
        let now = Instant::now();
        let look = window.controls(|c| c.look(now));
        let mut pressed = None;
        let draw = |world: &mut World| {
            let blend = world.clock.blend(now);
            world.scene.blend = blend;
            if blend > 0.0 {
                pressed = world.pressed.take();
            }
            session.draw_into(&mut world.scene, world.eye.camera(look, blend), next.texture())
        };
        shared.with(draw).transpose().map_err(say)?;
        if let Some(to) = wanted.take() {
            let picture = Picture::read(session.gpu(), next.texture()).map_err(|e| e.to_string())?;
            let _ = to.send(picture);
        }
        next.show(session.gpu()).map_err(|e| e.to_string())?;
        if let Some(pressed) = pressed {
            // This picture waits for the card, so that we know when it was finished.
            session.finish().map_err(say)?;
            keys.add(pressed.elapsed());
        }
        if let Some(last) = last.replace(now) {
            between.add(now - last);
        }
    }
    Ok(())
}

fn about(window: &Window, opened: Duration) -> Value {
    let state = window.state();
    json!({
        "opened_ms": scenes::ms(opened.as_secs_f64() * 1e3),
        "size": [state.size.0, state.size.1],
        "focus": state.focus,
    })
}

fn from_seat(place: Place) -> window::Place {
    let Place { x, y, width, height, large, whole } = place;
    window::Place { x, y, width, height, large, whole }
}

pub fn to_seat(place: window::Place) -> Place {
    let window::Place { x, y, width, height, large, whole } = place;
    Place { x, y, width, height, large, whole }
}

/// Where somebody stands who wants to see everything up to this distance.
pub fn overview(reach: f32) -> Camera {
    let r = reach.max(4.0);
    looking(Vec3::new(0.25 * r, 0.22 * r + 4.0, 0.8 * r), Vec3::new(0.0, 0.0, -0.35 * r))
}

pub fn looking(eye: Vec3, target: Vec3) -> Camera {
    let [eye, target] = [eye, target].map(|p| Position::near(p).unwrap_or_default());
    Camera::new(eye).looking_at(target)
}
