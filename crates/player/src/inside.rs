//! The companion of a game: hears about every tick, and answers whoever is outside.

use std::sync::{Arc, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use game_host::{Companion, Preparing, Scenery, Step};
use game_interface::{command::Command, effects};
use glam::Vec3;
use renderer::{Effect, Error, Particles, Position, Scene};
use scenes::{Times, Wish};
use seat::{Now, Opening, Question, Screen};
use serde_json::{Map, Value, json};
use sound::{Ear, Mixer, Play, Speakers};
use stage::{Looks, Stage};
use window::controls::TOOL;

use crate::clock::Clock;
use crate::eye::Eye;
use crate::painter::{self, Easel, Order, Shared, World, lock};

/// Longest time between an order to the thread that draws and its answer.
const ANSWER: Duration = Duration::from_secs(20);

/// Lives beside a game in the sandbox. For the program `player`.
#[derive(Default)]
pub struct Inside(Option<Player>, Option<level_format::Level>);

struct Player {
    number: u32,
    opening: Opening,
    shared: Arc<Shared>,
    /// Scenery is built while the game is loaded.
    scene: Option<JoinHandle<Result<Scene, Error>>>,
    /// Sounds are calculated while the game is loaded.
    sounds: Option<JoinHandle<Result<Mixer, String>>>,
    /// `None` if there is none to be had. A game goes on without sounds.
    mixer: Option<Mixer>,
    /// The author knows already that a number has no sound, and that one has no effect.
    told: [bool; 2],
    pictures: Pictures,
    stage: Option<Stage>,
    on_stage: Times,
    /// When a key went down that the next tick hears of.
    pressed: Option<Instant>,
    notes: Vec<String>,
}

/// Who draws.
enum Pictures {
    /// Somebody else, all the time.
    Always { thread: Option<JoinHandle<()>>, orders: mpsc::Sender<Order> },
    /// The thread of the game, when it is asked. Until then, the card is opened.
    Asked(Option<JoinHandle<Result<Easel, String>>>, Option<Box<Easel>>),
}

fn spawn<T: Send + 'static>(name: &str, work: impl FnOnce() -> T + Send + 'static) -> Result<JoinHandle<T>, String> {
    std::thread::Builder::new().name(name.into()).spawn(work).map_err(|e| format!("no memory for a thread: {e}"))
}

fn join<T>(thread: JoinHandle<T>) -> T {
    thread.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic))
}

impl Player {
    fn open(
        scenery: Option<&Scenery>,
        opening: Opening,
        preparing: Preparing,
        level: Option<level_format::Level>,
    ) -> Result<Player, String> {
        let clock = Instant::now();
        let shared = Arc::new(Shared::default());
        let scenery = scenery.cloned();
        let scene = spawn("scenery", move || match (level, scenery) {
            (Some(level), _) => scenes::authored(level, None).map(|set| set.scene),
            (None, Some(Scenery { name, count, seed, open })) => {
                let count = (count != 0).then_some(count as usize);
                scenes::build(&name, &Wish { count, seed, open, ..Wish::default() }).map(|set| set.scene)
            }
            (None, None) => Ok(Scene::new()),
        })?;
        let speakers = match opening.screen {
            Screen::Away(..) if opening.sound => Speakers::Mute,
            _ if opening.sound => Speakers::Loud,
            _ => Speakers::None,
        };
        let sounds = Some(spawn("sounds", move || Mixer::open(speakers))?);
        let wanted = opening.clone();
        let pictures = if let Screen::Asked(width, height) = opening.screen {
            let open = move || Easel::open(&wanted, (width, height), preparing, clock);
            Pictures::Asked(Some(spawn("card", open)?), None)
        } else {
            let (orders, given) = mpsc::channel();
            let shared = shared.clone();
            let work = move || {
                // A panic would only end this thread, and the player would look at a picture that stands still.
                let run = || painter::run(&shared, &wanted, preparing, &given, clock);
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(run));
                if let Err(why) = result.unwrap_or_else(|_| Err("the engine made a mistake while drawing".into())) {
                    *lock(&shared.trouble) = Some(why);
                }
            };
            Pictures::Always { thread: Some(spawn("pictures", work)?), orders }
        };
        let (mixer, told, stage, on_stage, pressed, notes) = Default::default();
        let scene = Some(scene);
        Ok(Player {
            number: seat::PLAYER,
            opening,
            shared,
            scene,
            sounds,
            mixer,
            told,
            pictures,
            stage,
            on_stage,
            pressed,
            notes,
        })
    }

    /// Nobody draws if this fails, so the game has to begin again in a new process.
    fn check(&self) -> Result<(), String> {
        lock(&self.shared.trouble).clone().map_or(Ok(()), Err)
    }

    /// The game is there for the first time.
    fn begin(&mut self, step: &Step<'_>) -> Result<(), Error> {
        let Step { tables, physics, commands } = step;
        let mut scene = self.scene.take().map_or_else(|| Ok(Scene::new()), join)?;
        let mut stage = Stage::new(Looks::new(&mut scene)?);
        let fixed = match self.opening.camera {
            Some([x, y, z, a, b, c]) => painter::looking(Vec3::new(x, y, z), Vec3::new(a, b, c)),
            None => painter::overview(stage::reach(tables)),
        };
        let mut eye = Eye::new(self.opening.look, fixed);
        if self.opening.camera.is_none() {
            eye.update(tables, self.number, &|start, way, radius, past| {
                physics.free_part(tables, start, way, radius, past)
            });
            stage.hide(eye.inside());
        }
        stage.update(tables, &mut scene)?;
        stage.words(tables, self.number, &mut scene.overlay)?;
        self.notes = stage.take_notes();
        self.stage = Some(stage);
        match self.sounds.take().map(join) {
            Some(Ok(mixer)) => self.mixer = Some(mixer),
            Some(Err(why)) => self.notes.push(format!("there are no sounds: {why}")),
            None => {}
        }
        let unknown = effects(commands, &mut scene.particles);
        self.hear(commands, &eye, Duration::ZERO);
        self.tell(1, "effect", unknown);
        let clock = Clock::new(tables.ticks(), Instant::now());
        self.shared.bring(World { scene, eye, clock, pressed: None });
        Ok(())
    }

    /// Plays the sounds of a tick for somebody who gets to this place while it lasts.
    fn hear(&mut self, commands: &[Command], eye: &Eye, tick: Duration) {
        let Some(mixer) = &mut self.mixer else { return };
        let (place, turn) = eye.ear();
        mixer.listen(Ear { place, turn }, tick);
        let unknown = mixer.play(commands.iter().filter_map(|command| match command {
            Command::Sound(s) => Some(Play { sound: s.sound, place: s.position.into(), volume: s.volume }),
            _ => None,
        }));
        self.tell(0, "sound", unknown);
    }

    /// Tells the author once that there is nothing with this number.
    fn tell(&mut self, kind: usize, name: &str, unknown: Option<u64>) {
        if let Some(number) = unknown
            && !std::mem::replace(&mut self.told[kind], true)
        {
            self.notes.push(format!("there is no {name} with the number {number}"));
        }
    }

    fn after(&mut self, step: &Step<'_>) -> Result<(), Error> {
        let Step { tables, physics, commands } = step;
        let Some(stage) = &mut self.stage else { return self.begin(step) };
        let began = Instant::now();
        let follow = self.opening.camera.is_none();
        let pressed = self.pressed.take();
        let update = |world: &mut World| {
            // Whatever comes now takes less time than one picture.
            if follow {
                world.eye.update(tables, self.number, &|start, way, radius, past| {
                    physics.free_part(tables, start, way, radius, past)
                });
                stage.hide(world.eye.inside());
            }
            stage.update(tables, &mut world.scene)?;
            stage.words(tables, self.number, &mut world.scene.overlay)?;
            world.scene.particles.advance(1.0 / tables.ticks().max(1) as f32);
            let unknown = effects(commands, &mut world.scene.particles);
            world.clock.tick(began);
            world.pressed = world.pressed.or(pressed);
            Ok::<_, Error>((unknown, world.eye))
        };
        let updated = self.shared.with(update).transpose()?;
        self.notes.extend(stage.take_notes());
        if let Some((unknown, eye)) = updated {
            self.tell(1, "effect", unknown);
            self.hear(commands, &eye, Duration::from_secs(1) / tables.ticks().max(1));
        }
        self.on_stage.add(began.elapsed());
        Ok(())
    }

    fn now(&mut self) -> Now {
        let Some(window) = self.shared.window.get() else { return Now::default() };
        let state = window.state();
        let actions = window.controls(|c| c.take(Instant::now()));
        self.pressed = actions.pressed;
        Now {
            buttons: actions.buttons,
            axes: actions.axes,
            size: state.size,
            place: Some(painter::to_seat(state.place)),
            focus: state.focus,
            mouse: state.mouse,
            closing: state.closing,
        }
    }

    /// The easel, as soon as the card is open.
    fn easel(&mut self) -> Result<&mut Easel, String> {
        let Pictures::Asked(opening, easel) = &mut self.pictures else {
            return Err("this game is drawn all the time, and not when somebody asks".into());
        };
        if let Some(thread) = opening.take() {
            *easel = Some(Box::new(join(thread)?));
        }
        easel.as_deref_mut().ok_or("there is no card".into())
    }

    /// Lets the thread that draws do something, and waits for the answer.
    fn order<T>(&self, order: impl FnOnce(mpsc::Sender<T>) -> Order) -> Result<T, String> {
        let Pictures::Always { orders, .. } = &self.pictures else { return Err("nobody draws".into()) };
        let (to, answer) = mpsc::channel();
        let _ = orders.send(order(to));
        answer
            .recv_timeout(ANSWER)
            .map_err(|_| self.check().err().unwrap_or_else(|| "the thread that draws does not answer".into()))
    }

    fn facts(&mut self, forget: bool) -> Result<Map<String, Value>, String> {
        let mut facts = if let Pictures::Always { .. } = self.pictures {
            self.order(|to| Order::Facts(forget, to))?
        } else {
            let shared = self.shared.clone();
            let easel = self.easel()?;
            shared.with(|world| easel.facts(world, forget)).transpose().map_err(|e| e.to_string())?.unwrap_or_default()
        };
        // The time of the whole frame is measured outside. This is the part of it that draws.
        let draw = facts.get("cpu_ms").cloned();
        let shown = self.stage.as_ref().map_or(0, Stage::shown);
        let letters = self.shared.with(|world| world.scene.overlay.marks().len());
        facts.insert(
            "game".into(),
            json!({ "shown": shown, "letters": letters, "stage_ms": self.on_stage.facts(), "draw_ms": draw }),
        );
        if let Some(window) = self.shared.window.get() {
            self.notes.extend(window.take_notes());
        }
        if let Some(mixer) = &mut self.mixer {
            self.notes.extend(mixer.take_note());
            let sounds = json!({ "playing": mixer.playing(), "left_out": mixer.left_out(), "device": mixer.device() });
            facts.insert("sounds".into(), sounds);
        }
        facts.insert("notes".into(), json!(self.notes));
        if forget {
            self.on_stage = Times::default();
        }
        Ok(facts)
    }

    fn answer(&mut self, question: Question) -> Result<Vec<u8>, String> {
        self.check()?;
        match question {
            Question::Now => Ok(self.now().to_bytes()),
            Question::Look(look) => {
                if let Some(window) = self.shared.window.get() {
                    window.controls(|c| c.look_to(look));
                }
                Ok(Vec::new())
            }
            Question::Press(keys) => {
                if let Some(window) = self.shared.window.get() {
                    window.controls(|c| match keys {
                        0 => c.release(TOOL),
                        keys => c.press(TOOL, keys, Instant::now()),
                    });
                }
                Ok(Vec::new())
            }
            Question::Draw { blend, look } => {
                let shared = self.shared.clone();
                let easel = self.easel()?;
                let waited = shared.with(|world| easel.draw(world, blend, look)).transpose();
                let waited = waited.map_err(|e| e.to_string())?.unwrap_or_default();
                Ok(waited.as_secs_f64().to_string().into_bytes())
            }
            Question::Facts(forget) => self.facts(forget).map(|facts| Value::from(facts).to_string().into_bytes()),
            Question::Picture if matches!(self.pictures, Pictures::Always { .. }) => {
                self.order(Order::Picture).map(|picture| picture.pixels)
            }
            Question::Size(width, height) => {
                if u64::from(width) * u64::from(height) > u64::from(crate::MOST_PIXELS) {
                    return Err(format!("a picture with {width} x {height} pixels is too large"));
                }
                self.easel()?.resize((width, height)).map(|()| Vec::new()).map_err(|e| e.to_string())
            }
            Question::Picture => self.easel()?.picture().map(|p| p.pixels).map_err(|e| e.to_string()),
        }
    }
}

/// Lets the effects of a tick begin. Returns the number of one that nobody knows, if there was one.
fn effects(commands: &[Command], particles: &mut Particles) -> Option<u64> {
    let mut unknown = None;
    for command in commands {
        let Command::Effect(wanted) = command else { continue };
        let effect = match wanted.effect {
            effects::SPARKS => Effect::Sparks,
            effects::DUST => Effect::Dust,
            effects::SMOKE => Effect::Smoke,
            effects::GLITTER => Effect::Glitter,
            other => {
                unknown = Some(other);
                continue;
            }
        };
        if let Some(place) = Position::near(wanted.position.into()) {
            particles.begin(effect, place, wanted.scale);
        }
    }
    unknown
}

impl Drop for Player {
    fn drop(&mut self) {
        self.shared.stop();
        // The window may only go after everybody who draws into it.
        if let Pictures::Always { thread, .. } = &mut self.pictures
            && let Some(thread) = thread.take()
        {
            let _ = thread.join();
        }
    }
}

impl Companion for Inside {
    fn scenery(&mut self, level: level_format::Level) {
        self.1 = Some(level);
    }
    fn prepare(&mut self, question: &[u8]) -> Result<(), String> {
        painter::prepare(std::str::from_utf8(question).map_err(|e| e.to_string())?)
    }

    fn open(&mut self, scenery: Option<&Scenery>, question: &[u8], preparing: Preparing) -> Result<(), String> {
        let opening = Opening::from_bytes(question).ok_or("this program does not know what to open")?;
        self.0 = Some(Player::open(scenery, opening, preparing, self.1.take())?);
        Ok(())
    }

    fn local_player(&mut self, number: u32) {
        if let Some(p) = &mut self.0 {
            p.number = number;
        }
    }
    fn after(&mut self, step: &Step<'_>) -> Result<(), String> {
        let player = self.0.as_mut().ok_or("nothing was opened")?;
        player.check()?;
        player.after(step).map_err(|e| e.to_string())
    }

    fn ask(&mut self, question: &[u8]) -> Result<Vec<u8>, String> {
        let question = Question::from_bytes(question).ok_or("nobody here understands this question")?;
        self.0.as_mut().ok_or("nothing was opened")?.answer(question)
    }
}

// A tool only knows the seat.
const _: () = assert!(seat::FORWARD == window::controls::walk::FORWARD);
