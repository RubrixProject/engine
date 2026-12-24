//! A game in the sandbox, seen from outside: single pictures and what was measured, for tools and tests.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use gpu::Backend;
use scenes::{Picture, Pixels, mb, ms};
use seat::{Opening, Screen};
use serde_json::{Map, Value};
use supervisor::{Event, Failure, Inbox, Protect, Running, Setup, Start, Supervisor, Ticked};

/// Pictures of games come through a pipe that takes 64 MB at once.
pub const MOST_PIXELS: u32 = 16 << 20;

/// How to run games with the program `player` inside, so that nothing stays behind on this computer. Every start is
/// then the very first one for this game.
pub fn setup(program: impl Into<PathBuf>, folder: impl Into<PathBuf>, opening: &Opening) -> Setup {
    // A real driver keeps the memory that it needs to compile shaders, so that happens somewhere else. WARP would
    // forget what it has compiled.
    let prepare = (opening.backend != Backend::Warp.name()).then(|| opening.backend.clone().into_bytes());
    Setup {
        protect: Protect::FullyAndLeaveNothing,
        besides: 1 << 30,
        prepare,
        opening: opening.to_bytes(),
        ..Setup::new(program, folder)
    }
}

/// One tick with what the players do in it. A game that fails is an error here, even if it could go on.
pub fn tick(running: &mut Running, inbox: &Inbox) -> Result<Ticked, Failure> {
    match running.tick(inbox) {
        Ok(Event::Ticked(ticked)) => Ok(ticked),
        Ok(Event::Restarted { why, .. }) => Err(why),
        Err(gave_up) => Err(gave_up.last),
    }
}

/// A game that is drawn when somebody asks.
pub struct Show {
    running: Running,
    size: Pixels,
    look: [f32; 2],
    /// Between the moment when somebody wanted this game and the moment when its process began.
    before: Duration,
}

impl Show {
    /// Starts a game. The clock began together with the work that shall be measured.
    pub fn open(
        supervisor: &Supervisor,
        name: &str,
        module: Vec<u8>,
        start: Start,
        opening: &Opening,
        clock: Instant,
    ) -> Result<Show, Failure> {
        let Screen::Asked(width, height) = opening.screen else { return Err(seat::nonsense("a window")) };
        let mut before = clock.elapsed();
        let running = supervisor.start(name, module, start)?;
        before += running.loading().compiled.unwrap_or_default();
        Ok(Show { running, size: (width, height), look: opening.look, before })
    }

    /// Goes on in a new process, which finds everything that the first one left for later: compiled code, and shaders
    /// that the driver knows already. The clock begins again.
    pub fn start_again(&mut self, module: Vec<u8>) -> Result<(), Failure> {
        self.running.change(module)?;
        self.before = Duration::ZERO;
        Ok(())
    }

    /// Where the player looks from now on: angle around y, and angle up.
    pub fn look(&mut self, look: [f32; 2]) {
        self.look = look;
    }

    /// The next pictures have another size.
    pub fn resize(&mut self, size: Pixels) -> Result<(), Failure> {
        seat::resize(&mut self.running, size)?;
        self.size = size;
        Ok(())
    }

    /// See [`tick`].
    pub fn tick(&mut self, inbox: &Inbox) -> Result<Ticked, Failure> {
        tick(&mut self.running, inbox)
    }

    /// Draws a frame, so far between the last two ticks. Returns how long it only waited for the card, if that is true.
    pub fn draw(&mut self, blend: f32) -> Result<Duration, Failure> {
        seat::draw(&mut self.running, blend, self.look)
    }

    /// What was measured in there. With `forget`, all times begin again afterwards.
    pub fn facts(&mut self, forget: bool) -> Result<Map<String, Value>, Failure> {
        let mut facts = seat::facts(&mut self.running, forget)?;
        // Its clock began with the process.
        if let Some(Value::Object(start)) = facts.get_mut("start_ms") {
            let before = self.before.as_secs_f64() * 1e3;
            start.values_mut().for_each(|v| *v = ms(v.as_f64().unwrap_or(0.0) + before).into());
        }
        add_memory(&mut facts, &self.running);
        Ok(facts)
    }

    /// The last frame.
    pub fn picture(&mut self) -> Result<Picture, Failure> {
        let (width, height) = self.size;
        Ok(Picture { width, height, pixels: seat::picture(&mut self.running, self.size)? })
    }

    pub fn running(&mut self) -> &mut Running {
        &mut self.running
    }
}

/// Everybody who takes part counts: this program and the restricted one.
fn add_memory(facts: &mut Map<String, Value>, running: &Running) {
    if let Some(Value::Object(memory)) = facts.get_mut("memory_mb") {
        let own = sandbox::Memory::of_this_program().map_or(0, |m| m.private);
        let inside = running.memory().map_or(0, |m| m.private);
        memory.insert("private".into(), mb(own + inside).into());
        memory.insert("private_inside".into(), mb(inside).into());
    }
}
