use crate::{
    cache::Cache,
    process::{Cause, Deadline, Failure, Process},
    protocol::{From, FromHost, Limits, Log, Rows, Scenery, Settings, Start, Ticked, ToHost, View},
};
use game_interface::{
    description::{self, BadDescription, Description},
    inbox::Inbox,
};
use sandbox::{Memory, Options, Profile, Program, Protection};
use std::{
    fmt,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

/// How well games are locked in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Protect {
    /// For games of others. Each game keeps a permanent profile on this computer.
    Fully,
    /// The same with profiles that disappear with the game, for development and tests.
    FullyAndLeaveNothing,
    /// No restrictions. Only for the author's own game, on a system without a sandbox.
    Not,
}

/// How long a game process may take. Then it is ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Deadlines {
    pub compile: Duration,
    /// See [`Setup::prepare`].
    pub prepare: Duration,
    /// Starting the process, loading the code, and the function `start` or `migrate` of the game.
    pub start: Duration,
    /// One tick. Longer than the limit for one call of a game, so that a development build can say
    /// where its endless loop is.
    pub tick: Duration,
}

/// Everything about how games are run. The defaults of [`Setup::new`] are meant for players.
#[derive(Clone, Debug)]
pub struct Setup {
    /// The program `game-host`.
    pub program: PathBuf,
    /// For a copy of the program. Restricted processes may read this folder, and only this one.
    pub programs: PathBuf,
    /// For compiled code.
    pub code: PathBuf,
    pub protect: Protect,
    /// Compile games with checks that name the line of an endless loop. Slower.
    pub development: bool,
    pub limits: Limits,
    /// Memory for everything in the process that is not the game, in bytes. A program that also draws needs more.
    pub besides: u64,
    /// How many threads may work on the bodies of a game. The results do not depend on it. 0 leaves it to the process,
    /// which takes half of them. A server with many games wants 1.
    pub threads: u32,
    /// A question for the companion, asked before a game starts for the first time on this computer, and in a process
    /// that ends afterwards. See `game_host::Companion::prepare`.
    pub prepare: Option<Vec<u8>>,
    /// What the companion of a game hears as the very first thing in every new process, see
    /// [`Running::set_opening`].
    pub opening: Vec<u8>,
    /// Immutable cooked scene bytes. Only the restricted process decodes them.
    pub level: Vec<u8>,
    pub deadlines: Deadlines,
    /// A checkpoint after so many ticks.
    pub save_every: u64,
    /// After so many failures without a healthy time between them, a game is not started again.
    pub give_up_after: u32,
    /// So many good ticks make old failures forgotten.
    pub healthy_after: u32,
}

impl Setup {
    /// Keeps everything in subfolders of `folder`.
    pub fn new(program: impl Into<PathBuf>, folder: impl Into<PathBuf>) -> Setup {
        let folder = folder.into();
        Setup {
            program: program.into(),
            programs: folder.join("programs"),
            code: folder.join("code"),
            protect: Protect::Fully,
            development: false,
            limits: Limits {
                module: 32 << 20,
                memory: 256 << 20,
                stack: 512 << 10,
                rows: 1 << 20,
                log: 16 << 10,
                call: 1000,
            },
            besides: 128 << 20,
            threads: 0,
            prepare: None,
            opening: Vec::new(),
            level: Vec::new(),
            deadlines: Deadlines {
                compile: Duration::from_secs(60),
                prepare: Duration::from_secs(60),
                start: Duration::from_secs(10),
                tick: Duration::from_secs(2),
            },
            save_every: 30,
            give_up_after: 4,
            healthy_after: 300,
        }
    }
    /// For the checkpoint and everything around it.
    fn large(&self) -> usize {
        usize::try_from(self.limits.memory + (1 << 20)).unwrap_or(usize::MAX).max(256 << 20)
    }
}

/// Starts games. Clones share everything.
#[derive(Clone)]
pub struct Supervisor(Arc<Inner>);

struct Inner {
    setup: Setup,
    program: Program,
    settings: Settings,
    cache: Cache,
}

/// How the current process of a game was loaded.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Loading {
    /// How long the compiler took, or `None` if compiled code was in the cache.
    pub compiled: Option<Duration>,
    /// Why code from the cache was not used.
    pub not_usable: Option<String>,
    /// How long the companion prepared for the first start, or why it could not. `None` if there was no reason to.
    pub prepared: Option<Result<Duration, Failure>>,
    /// From the start of the process to the end of `start`, `migrate`, or the restored checkpoint.
    pub ready: Duration,
    /// What happened to tables and fields when the code changed.
    pub notes: Vec<String>,
    /// What the game wrote in `start` or `migrate`.
    pub log: Log,
    /// The game ended itself in `start` or `migrate`, with this code.
    pub ended: Option<u32>,
}

impl Loading {
    fn last_words(&self) -> Option<Ticked> {
        self.ended.map(|code| Ticked { ended: Some(code), log: self.log.clone(), ..Ticked::default() })
    }
}

impl Supervisor {
    /// Copies the program to where restricted processes can read it.
    pub fn new(setup: Setup) -> Result<Supervisor, Failure> {
        let program = Program::install(&setup.program, &setup.programs)
            .map_err(|e| Failure::system("the game host is not usable", &e))?;
        let cache = Cache::new(&setup.code).map_err(|e| Failure::system("no folder for compiled code", &e))?;
        let settings = Settings { development: setup.development, build: program.hash().into(), limits: setup.limits };
        Ok(Supervisor(Arc::new(Inner { setup, program, settings, cache })))
    }

    /// Prepare graphics for a future client without opening a game or window.
    pub fn warm_graphics(&self, name: &str) -> Result<(), Failure> {
        if let Some(question) = &self.0.setup.prepare
            && self.never_prepared(question, name)
        {
            let profile = profile(Protect::Fully, name)?;
            self.prepare(question, name, profile.as_ref())?;
        }
        Ok(())
    }

    /// Populate the ordinary local cache during transfer. No game code is run.
    pub fn warm(&self, module: Vec<u8>) -> Result<bool, Failure> {
        let game = Module::new(module)?;
        if self.0.cache.get(&game.hash, self.0.setup.development).is_some() {
            return Ok(false);
        }
        let profile = profile(Protect::FullyAndLeaveNothing, &format!("prepare-{}", game.hash))?;
        self.compile(&game, profile.as_ref(), &mut Loading::default())?;
        Ok(true)
    }

    /// Begins a new game. `name` identifies the game on this computer.
    ///
    /// A failure here is final: a game that cannot start is broken, and trying again helps nobody.
    pub fn start(&self, name: &str, module: Vec<u8>, start: Start) -> Result<Running, Failure> {
        let game = Module::new(module)?;
        let profile = profile(self.0.setup.protect, name)?;
        let around = Around { scenery: start.scenery.clone(), opening: self.0.setup.opening.clone() };
        let (prepared, loaded) = std::thread::scope(|scope| {
            let question = self.0.setup.prepare.as_ref().filter(|q| self.never_prepared(q, name));
            let preparing = question.map(|q| scope.spawn(|| self.prepare(q, name, profile.as_ref())));
            let loaded = self.load(&game, profile.as_ref(), &around, preparing.is_some(), From::Start(start));
            let prepared = preparing.and_then(|p| p.join().ok());
            if let Ok((process, ..)) = &loaded {
                process.send(ToHost::Prepared);
            }
            (prepared, loaded)
        });
        let (process, mut loading, saved) = loaded?;
        loading.prepared = prepared;
        tracing::info!(game = name, ready = ?loading.ready, compiled = ?loading.compiled, "game started");
        let ended = loading.last_words();
        Ok(Running {
            supervisor: self.clone(),
            name: name.into(),
            game,
            around,
            process: ended.is_none().then_some(process),
            profile,
            loading,
            tick: saved.tick,
            saved,
            asked: None,
            ended,
            broken: None,
            gave_up: None,
            failures: 0,
            healthy: 0,
        })
    }

    /// Starts a process that begins at `from`, and waits for its first checkpoint.
    ///
    /// The process exists before the code is compiled, so that its companion can show already that something happens.
    /// With `wait`, it does not touch what another process prepares, until it hears [`ToHost::Prepared`].
    fn load(
        &self,
        game: &Module,
        profile: Option<&Profile>,
        around: &Around,
        wait: bool,
        from: From,
    ) -> Result<(Process, Loading, Saved), Failure> {
        let Inner { setup, settings, cache, .. } = &*self.0;
        let mut loading = Loading::default();
        let mut began = Instant::now();
        // Room for the game, for a checkpoint that arrives and one that leaves, and for the rest.
        let process = self.process("play", profile, 3 * setup.limits.memory + setup.besides)?;
        process.send(ToHost::Open {
            scenery: around.scenery.clone(),
            threads: setup.threads,
            wait,
            companion: around.opening.clone(),
            level: setup.level.clone(),
        });
        let cached = cache.get(&game.hash, setup.development);
        let mut code = match cached {
            Some(code) => code,
            None => {
                let code = self.compile(game, profile, &mut loading)?;
                began += loading.compiled.unwrap_or_default();
                code
            }
        };
        loop {
            let hash = *game.hash.as_bytes();
            process.send(ToHost::Play { settings: settings.clone(), module: hash, code, from: from.clone() });
            let deadline = Deadline::after(setup.deadlines.start);
            match process.receive("start", deadline)? {
                FromHost::Ready { notes, log, ended } => {
                    (loading.ready, loading.notes, loading.log) = (began.elapsed(), notes, log);
                    if ended.is_some() {
                        loading.ended = ended;
                        return Ok((process, loading, Saved { tick: 0, checkpoint: Vec::new() }));
                    }
                    process.send(ToHost::Save);
                    return match process.receive("start", deadline)? {
                        FromHost::Saved { tick, checkpoint } => Ok((process, loading, Saved { tick, checkpoint })),
                        other => Err(Process::unexpected("start", &other)),
                    };
                }
                FromHost::NotUsable { why } if loading.compiled.is_none() => {
                    tracing::info!(module = %game.hash, why, "compiling again");
                    loading.not_usable = Some(why);
                    code = self.compile(game, profile, &mut loading)?;
                }
                other => return Err(Process::unexpected("start", &other)),
            }
        }
    }

    /// Compiles in a process of its own, and keeps the result.
    ///
    /// The process has the identity of the game. Processes with the same identity may touch each
    /// other, so a module that takes over the compiler can only harm itself.
    fn compile(&self, game: &Module, profile: Option<&Profile>, loading: &mut Loading) -> Result<Vec<u8>, Failure> {
        let Inner { setup, settings, cache, .. } = &*self.0;
        let began = Instant::now();
        let process = self.process("compile", profile, 2 << 30)?;
        process.send(ToHost::Compile { settings: settings.clone(), module: game.bytes.to_vec() });
        let code = match process.receive("compiling", Deadline::after(setup.deadlines.compile))? {
            FromHost::Compiled { code } => code,
            other => return Err(Process::unexpected("compiling", &other)),
        };
        if let Err(e) = cache.put(&game.hash, setup.development, &code) {
            tracing::warn!("compiled code cannot be stored: {e}");
        }
        loading.compiled = Some(began.elapsed());
        Ok(code)
    }

    /// Lets the companion do in a process of its own what is slow only once for each game and computer.
    ///
    /// The memory for it is gone with that process, instead of staying for as long as the game runs. If it fails, the
    /// companion does the same later, beside the game. So this is tried once, and a failure does not stop the game.
    fn prepare(&self, question: &[u8], name: &str, profile: Option<&Profile>) -> Result<Duration, Failure> {
        let setup = &self.0.setup;
        let (began, deadline) = (Instant::now(), Deadline::after(setup.deadlines.prepare));
        let done = self.process("prepare", profile, setup.besides).and_then(|process| {
            process.send(ToHost::Ask { question: question.to_vec() });
            match process.receive("preparing", deadline)? {
                FromHost::Answer { .. } => process.let_it_end("preparing", deadline),
                other => Err(Process::unexpected("preparing", &other)),
            }
        });
        if let Err(why) = &done {
            tracing::warn!(game = name, "nothing is prepared: {why}");
        }
        done.map(|()| began.elapsed())
    }

    /// `true` only once for each game, program and question.
    fn never_prepared(&self, question: &[u8], name: &str) -> bool {
        let Inner { setup, program, cache, .. } = &*self.0;
        let key = [name.as_bytes(), program.hash().as_bytes(), question].map(|part| *blake3::hash(part).as_bytes());
        // A profile that disappears with its game knows nothing yet.
        setup.protect == Protect::FullyAndLeaveNothing || cache.first_time(&blake3::hash(key.as_flattened()))
    }

    fn process(&self, role: &str, profile: Option<&Profile>, memory: u64) -> Result<Process, Failure> {
        let protection = profile.map_or(Protection::None, Protection::Full);
        Process::start(&self.0.program, &Options { arguments: &[role], protection, memory }, self.0.setup.large())
    }
}

/// Every game gets a name that no other game can choose, and that says nothing about it.
fn profile(protect: Protect, name: &str) -> Result<Option<Profile>, Failure> {
    let made = match protect {
        Protect::Not => return Ok(None),
        Protect::Fully => Profile::open(&format!("game-{}", &blake3::hash(name.as_bytes()).to_hex()[..32])),
        Protect::FullyAndLeaveNothing => Profile::temporary(),
    };
    made.map(Some).map_err(|e| Failure::system("the game cannot be locked in", &e))
}

/// What every new process of a game hears first.
struct Around {
    scenery: Option<Scenery>,
    opening: Vec<u8>,
}

/// The code of a game as it travels.
struct Module {
    bytes: Arc<[u8]>,
    hash: blake3::Hash,
    /// What its tables look like, for the next version.
    description: Vec<u8>,
    /// The same, read.
    described: Description,
}
impl Module {
    fn new(bytes: Vec<u8>) -> Result<Module, Failure> {
        let wrong = |e: BadDescription| Failure::new(Cause::Game, e.to_string());
        let description = description::find(&bytes).map_err(wrong)?.to_vec();
        let described = Description::parse(&description).map_err(wrong)?;
        Ok(Module { hash: blake3::hash(&bytes), bytes: bytes.into(), description, described })
    }
}

/// What a tick led to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    Ticked(Ticked),
    /// The game failed and continues after `tick`, which can be some ticks ago.
    Restarted {
        why: Failure,
        tick: u64,
    },
}

/// A game that failed too often, or that has ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GaveUp {
    pub failures: u32,
    pub last: Failure,
}
impl fmt::Display for GaveUp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "the game failed {} times in a row and is not started again. {}", self.failures, self.last)
    }
}
impl std::error::Error for GaveUp {}

/// The state of a game between two ticks.
struct Saved {
    tick: u64,
    checkpoint: Vec<u8>,
}

/// One game under supervision. Dropping this ends its process.
pub struct Running {
    supervisor: Supervisor,
    name: String,
    game: Module,
    around: Around,
    // Before the profile, because a process must be gone before its profile can be removed.
    process: Option<Process>,
    profile: Option<Profile>,
    loading: Loading,
    saved: Saved,
    /// The tick whose checkpoint is on its way.
    asked: Option<u64>,
    tick: u64,
    ended: Option<Ticked>,
    /// Something failed outside a tick. The next one deals with it.
    broken: Option<Failure>,
    gave_up: Option<GaveUp>,
    failures: u32,
    healthy: u32,
}

impl Running {
    /// Runs one tick, or restarts the game if that fails. An error means that it failed too often,
    /// and only [`change`](Running::change) can help. After its end, a game answers with its last tick.
    pub fn tick(&mut self, inbox: &Inbox) -> Result<Event, GaveUp> {
        if let Some(gave_up) = &self.gave_up {
            return Err(gave_up.clone());
        }
        if let Some(last) = &self.ended {
            return Ok(Event::Ticked(last.clone()));
        }
        let result = match self.broken.take() {
            Some(why) => Err(why),
            None => self.try_tick(inbox),
        };
        match result {
            Ok(ticked) => Ok(Event::Ticked(ticked)),
            Err(why) => self.recover(why),
        }
    }

    fn try_tick(&mut self, inbox: &Inbox) -> Result<Ticked, Failure> {
        let doing = format!("tick {}", self.tick + 1);
        let limit = self.supervisor.0.setup.deadlines.tick;
        let ticked = match self.exchange(ToHost::Tick { inbox: inbox.as_bytes().to_vec() }, &doing, limit)? {
            FromHost::Ticked(ticked) if ticked.tick == self.tick + 1 => ticked,
            other => return Err(Process::unexpected(&doing, &other)),
        };
        self.tick = ticked.tick;
        self.healthy += 1;
        if self.healthy >= self.supervisor.0.setup.healthy_after {
            self.failures = 0;
        }
        if let Some(code) = ticked.ended {
            tracing::info!(game = self.name, tick = self.tick, code, "the game ended itself");
            self.ended = Some(ticked.clone());
            self.process = None;
        } else if self.tick.is_multiple_of(self.supervisor.0.setup.save_every.max(1)) && self.asked.is_none() {
            // The answer comes while the game waits for its next tick, and is taken then.
            self.asked = Some(self.tick);
            self.send(ToHost::Save);
        }
        Ok(ticked)
    }

    /// A look at the game from outside. Costs time, so it is for tools and tests.
    pub fn look(&mut self) -> Result<View, Failure> {
        let limit = self.supervisor.0.setup.deadlines.tick;
        let result = match self.exchange(ToHost::Look, "looking", limit) {
            Ok(FromHost::Seen(view)) => return Ok(view),
            Ok(other) => Process::unexpected("looking", &other),
            Err(why) => why,
        };
        self.broken = Some(result.clone());
        Err(result)
    }

    /// What the tables of the game are called, and which columns they have.
    pub fn description(&self) -> &Description {
        &self.game.described
    }

    /// Some rows of a table, at most [`Rows::MOST`] of them. For tools, and it changes nothing. The values have the sizes
    /// of the description, but they come from a game, so nothing else about them is true for sure.
    pub fn rows(&mut self, table: usize, first: u32, count: u32) -> Result<Rows, Failure> {
        let Some(info) = self.game.described.tables.get(table) else {
            return Err(Failure::new(Cause::Game, "the game has no table with this number"));
        };
        let size: usize = info.columns.iter().map(|c| usize::from(c.size)).sum();
        let count = count.min(Rows::MOST);
        let limit = self.supervisor.0.setup.deadlines.tick;
        let result = match self.exchange(ToHost::Rows { table: table as u32, first, count }, "reading a table", limit) {
            Ok(FromHost::Rows(rows))
                if rows.ids.len() <= count as usize && rows.values.len() == rows.ids.len() * size =>
            {
                return Ok(rows);
            }
            Ok(other) => Process::unexpected("reading a table", &other),
            Err(why) => why,
        };
        self.broken = Some(result.clone());
        Err(result)
    }

    /// Asks the companion of the game, which lives in the same process and sees its tables, for example to draw them.
    /// This library does not know what question and answer mean. Like everything from there, the answer is not to be
    /// trusted.
    ///
    /// After a failure, the next tick continues the game from its last checkpoint in a new process.
    pub fn ask(&mut self, question: Vec<u8>, limit: Duration) -> Result<Vec<u8>, Failure> {
        let result = match self.exchange(ToHost::Ask { question }, "asking", limit) {
            Ok(FromHost::Answer { answer }) => return Ok(answer),
            Ok(other) => Process::unexpected("asking", &other),
            Err(why) => why,
        };
        self.broken = Some(result.clone());
        Err(result)
    }

    /// Continues with other code. The tables move over, see "Reload" in the interface.
    ///
    /// If the new version does not work, the old one goes on as if nothing had happened. A game that
    /// was given up continues with the new version from its last checkpoint.
    pub fn change(&mut self, module: Vec<u8>) -> Result<&Loading, Failure> {
        let new = Module::new(module)?;
        if self.process.is_some() && self.broken.is_none() && self.asked != Some(self.tick) {
            // Without an answer, the last checkpoint has to do.
            self.asked = Some(self.tick);
            self.send(ToHost::Save);
        }
        let limit = self.supervisor.0.setup.deadlines.tick;
        while self.asked.is_some() && self.process.is_some() {
            match self.receive("saving", Deadline::after(limit)) {
                Ok(None) => {}
                Ok(Some(other)) => self.broken = Some(Process::unexpected("saving", &other)),
                Err(why) => self.broken = Some(why),
            }
            if self.broken.is_some() {
                break;
            }
        }
        let from = if new.hash == self.game.hash {
            From::Checkpoint(self.saved.checkpoint.clone())
        } else {
            From::Changed { description: self.game.description.clone(), checkpoint: self.saved.checkpoint.clone() }
        };
        let (process, loading, saved) = self.supervisor.load(&new, self.profile.as_ref(), &self.around, false, from)?;
        tracing::info!(game = self.name, tick = saved.tick, "the game continues with other code");
        self.ended = loading.last_words();
        self.process = self.ended.is_none().then_some(process);
        (self.tick, self.saved, self.game, self.loading) = (saved.tick, saved, new, loading);
        (self.asked, self.broken, self.gave_up) = (None, None, None);
        (self.failures, self.healthy) = (0, 0);
        Ok(&self.loading)
    }

    /// What the companion shall hear when the game gets its next process, for example where its window was.
    pub fn set_opening(&mut self, opening: Vec<u8>) {
        self.around.opening = opening;
    }

    /// How often per second this version of the game wants to be called.
    pub fn ticks_per_second(&self) -> u32 {
        self.game.described.ticks
    }
    /// The last tick that was completed.
    pub fn current_tick(&self) -> u64 {
        self.tick
    }
    /// The tick of the last checkpoint. After a failure the game continues from here.
    pub fn saved_tick(&self) -> u64 {
        self.saved.tick
    }
    pub fn loading(&self) -> &Loading {
        &self.loading
    }
    /// The process the game runs in right now. It has another one after every restart.
    pub fn process_id(&self) -> Option<u32> {
        self.process.as_ref().map(Process::id)
    }
    pub fn memory(&self) -> Option<Memory> {
        self.process.as_ref()?.memory().ok()
    }

    // ---- Inside ----

    fn send(&self, message: ToHost) {
        if let Some(process) = &self.process {
            process.send(message);
        }
    }
    fn exchange(&mut self, question: ToHost, doing: &str, limit: Duration) -> Result<FromHost, Failure> {
        self.send(question);
        let deadline = Deadline::after(limit);
        loop {
            if let Some(answer) = self.receive(doing, deadline)? {
                return Ok(answer);
            }
        }
    }
    /// The next message. Checkpoints come at any time and are put aside.
    fn receive(&mut self, doing: &str, deadline: Deadline) -> Result<Option<FromHost>, Failure> {
        let process = self.process.as_ref();
        let process = process.ok_or_else(|| Failure::new(Cause::Died, format!("{doing}: the game does not run")))?;
        match process.receive(doing, deadline)? {
            FromHost::Saved { tick, checkpoint } if self.asked == Some(tick) => {
                self.saved = Saved { tick, checkpoint };
                self.asked = None;
                Ok(None)
            }
            other => Ok(Some(other)),
        }
    }

    /// Continues from the last checkpoint in a new process.
    fn recover(&mut self, why: Failure) -> Result<Event, GaveUp> {
        let mut last = why.clone();
        loop {
            self.process = None;
            self.asked = None;
            self.failures += 1;
            self.healthy = 0;
            tracing::warn!(game = self.name, failure = self.failures, cause = ?last.cause, "{last}");
            if self.failures >= self.supervisor.0.setup.give_up_after {
                let gave_up = GaveUp { failures: self.failures, last };
                tracing::error!(game = self.name, "{gave_up}");
                self.gave_up = Some(gave_up.clone());
                return Err(gave_up);
            }
            let from = From::Checkpoint(self.saved.checkpoint.clone());
            match self.supervisor.load(&self.game, self.profile.as_ref(), &self.around, false, from) {
                Ok((process, loading, saved)) => {
                    self.process = Some(process);
                    (self.tick, self.saved, self.loading) = (saved.tick, saved, loading);
                    return Ok(Event::Restarted { why, tick: self.tick });
                }
                Err(e) => last = e,
            }
        }
    }
}
