use crate::{
    Checkpoint, Code, Commands, Engine, ErrorKind, GameError, Limits, Mode, Tables,
    code::BEAT,
    layout::Layout,
    reload::{self, Note},
    tables::{Seen, check_values},
};
use game_interface::{
    Level,
    description::Description,
    exports, imports,
    inbox::{self, Inbox, MAX_ARGUMENT, Step},
    plain, records,
};
use wasmtime::{Caller, InstancePre, Linker, Memory, Module, ResourceLimiter, Store, Trap, TypedFunc, WasmBacktrace};

/// How a new game begins.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Start {
    /// All randomness of the game follows from this number.
    pub seed: u64,
    /// Free text for the game, for example the name of a map.
    pub argument: String,
}

/// One line that the game wrote for its author.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogLine {
    pub level: Level,
    /// Chosen by the game, but safe to print.
    pub text: String,
}

const MAX_LINE: usize = 1024;

/// One game in its own memory.
///
/// Make one with [`Game::new`], fill it once with [`start`](Game::start),
/// [`restore`](Game::restore) or [`reload`](Game::reload), then [`tick`](Game::tick) it. After an
/// error its memory may be half changed: drop it, and restore a [`Checkpoint`] into a new one.
pub struct Game {
    code: Code,
    store: Store<Host>,
    memory: Memory,
    reserve: TypedFunc<u32, u32>,
    start: TypedFunc<u32, u32>,
    tick: TypedFunc<u32, u32>,
    migrate: Option<TypedFunc<u32, u32>>,
    state: State,
    at: At,
    outbox: u32,
    layout: Layout,
    seen: Seen,
    inbox: Vec<u8>,
    commands: Commands,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    New,
    Running,
    Ended(u32),
    Failed,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Call {
    Start,
    Tick,
    Migrate,
}

/// What the engine itself knows about a running game.
#[derive(Clone, Copy)]
struct At {
    tick: u64,
    seed: u64,
}

/// The first record of an inbox. Part of the interface of [`Game`] only for games that run without
/// a module and have to get the same numbers. `ticks` is how many of them make a second.
pub fn step(tick: u64, seed: u64, ticks: u32) -> Step {
    // Neighbouring ticks need unrelated numbers, so the tick is mixed in (SplitMix64).
    let mut z = seed.wrapping_add(tick.wrapping_add(1).wrapping_mul(0x9e37_79b9_7f4a_7c15));
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    Step { tick, seed: z ^ (z >> 31), seconds: 1.0 / ticks as f32, reserved: 0 }
}

impl Game {
    /// An instance of the module that has not run yet.
    pub fn new(code: &Code) -> Result<Game, GameError> {
        let engine = &code.0.engine.0;
        let mut store = Store::new(&engine.wasmtime, Host::new(engine.settings.limits.clone()));
        store.limiter(|host| host);
        allow_time(&mut store, code);
        let instance = code.0.ready.instantiate(&mut store).map_err(|e| explain(&store, code, "loading", &e))?;
        let memory = instance.get_memory(&mut store, exports::MEMORY).expect("Code checked the exports");
        store.data_mut().memory = Some(memory);
        let mut function = |name| instance.get_typed_func(&mut store, name).expect("Code checked the exports");
        Ok(Game {
            reserve: function(exports::RESERVE),
            start: function(exports::START),
            tick: function(exports::TICK),
            migrate: code.0.can_migrate.then(|| function(exports::MIGRATE)),
            code: code.clone(),
            store,
            memory,
            state: State::New,
            at: At { tick: 0, seed: 0 },
            outbox: 0,
            layout: Layout::default(),
            seen: Seen::default(),
            inbox: Vec::new(),
            commands: Commands::default(),
        })
    }

    /// Begins a new game.
    pub fn start(&mut self, start: &Start) -> Result<(), GameError> {
        self.expect(State::New)?;
        if start.argument.len() > MAX_ARGUMENT {
            return Err(GameError::refused(format!("the argument is longer than {MAX_ARGUMENT} bytes")));
        }
        self.at = At { tick: 0, seed: start.seed };
        self.new_inbox();
        records::append(&mut self.inbox, inbox::kinds::ARGUMENT, &[start.argument.as_bytes()]);
        self.run(Call::Start)
    }

    /// Continues exactly where the checkpoint was made. The code must be the same.
    pub fn restore(&mut self, checkpoint: &Checkpoint) -> Result<(), GameError> {
        self.expect(State::New)?;
        if checkpoint.module != self.code.0.hash {
            return Err(GameError::refused("this checkpoint belongs to other code"));
        }
        self.continue_from(checkpoint);
        let bytes = checkpoint.memory();
        let missing = bytes.len().saturating_sub(self.memory_size());
        if missing > 0 {
            let grown = self.memory.grow(&mut self.store, missing.div_ceil(0x10000) as u64);
            grown
                .map_err(|_| GameError::new(ErrorKind::OutOfMemory, "the checkpoint is larger than the game may be"))?;
        }
        let (old, rest) = self.memory.data_mut(&mut self.store).split_at_mut(bytes.len());
        old.copy_from_slice(bytes);
        // A new memory is zero except for what the module puts there, so usually nothing is left
        // to do. Writing anyway would make the system provide all of these pages.
        if rest.iter().any(|b| *b != 0) {
            rest.fill(0);
        }
        self.outbox = checkpoint.outbox;
        self.read_output(false)
    }

    /// Continues with changed code: moves the tables of `checkpoint` into this new game.
    /// `old` describes the tables of the game that made it. The notes say what happened to them.
    pub fn reload(&mut self, old: &Description, checkpoint: &Checkpoint) -> Result<Vec<Note>, GameError> {
        self.expect(State::New)?;
        if self.migrate.is_none() {
            return Err(GameError::refused(format!(
                "the new version has no function \"{}\", so it cannot take over a running game",
                exports::MIGRATE
            )));
        }
        self.continue_from(checkpoint);
        let limits = self.code.limits();
        let mut layout = Layout::default();
        layout.read(old, checkpoint.memory(), checkpoint.outbox, limits)?;
        let view = layout.view(checkpoint.memory());
        let tables = Tables::new(old, &view);
        check_values(&tables, limits.rows, &mut self.seen)?;
        self.new_inbox();
        let notes = reload::write(&tables, &layout.generations, self.code.description(), &mut self.inbox)?;
        self.run(Call::Migrate)?;
        Ok(notes)
    }

    /// Reinstall the visible rows before replaying local inputs. This reuses the ordinary
    /// migration format, including ids, without running a game's upgrade logic.
    pub fn rebase(&mut self, tick: u32, source: &dyn crate::Source, previous: crate::Input) -> Result<(), GameError> {
        if self.migrate.is_none() {
            return Err(GameError::refused("prediction needs the migrate export"));
        }
        self.at.tick = u64::from(tick);
        self.new_inbox();
        let tables = Tables::new(self.code.description(), source);
        check_values(&tables, self.code.limits().rows, &mut self.seen)?;
        records::append(&mut self.inbox, inbox::kinds::PREDICT, &[&previous.player.to_le_bytes()]);
        records::append(&mut self.inbox, inbox::kinds::INPUT, &[bytemuck::bytes_of(&previous)]);
        for table in tables.iter() {
            reload::snapshot(&table, &mut self.inbox);
        }
        self.run(Call::Migrate)
    }

    /// Runs one tick. Afterwards tables and commands are checked and ready to read.
    pub fn tick(&mut self, input: &Inbox) -> Result<(), GameError> {
        self.expect(State::Running)?;
        self.at.tick += 1;
        self.new_inbox();
        self.inbox.extend_from_slice(input.as_bytes());
        self.run(Call::Tick)
    }

    /// The last tick, completed or not.
    pub fn current_tick(&self) -> u64 {
        self.at.tick
    }
    pub fn code(&self) -> &Code {
        &self.code
    }
    /// Memory of the game in bytes.
    pub fn memory_size(&self) -> usize {
        self.memory.data_size(&self.store)
    }
    /// The commands of the last completed call.
    pub fn commands(&self) -> &Commands {
        &self.commands
    }
    /// The code the game ended with, if it did.
    pub fn ended(&self) -> Option<u32> {
        if let State::Ended(code) = self.state { Some(code) } else { None }
    }
    /// Takes the lines the game wrote since the last time, also after an error. The number says
    /// how many more were dropped because of the limit.
    pub fn take_log(&mut self) -> (Vec<LogLine>, usize) {
        let host = self.store.data_mut();
        (std::mem::take(&mut host.log), std::mem::take(&mut host.log_dropped))
    }

    /// Copies the complete state into `to`. Fails if the game is not between two ticks.
    pub fn checkpoint(&self, to: &mut Checkpoint) -> Result<(), GameError> {
        self.expect(State::Running)?;
        to.module = self.code.0.hash;
        to.tick = self.at.tick;
        to.seed = self.at.seed;
        to.outbox = self.outbox;
        to.set_memory(self.memory.data(&self.store));
        Ok(())
    }

    /// Shows the tables of the last completed call to `look`.
    pub fn with_tables<R>(&self, look: impl FnOnce(&Tables<'_>) -> R) -> R {
        let view = self.layout.view(self.memory.data(&self.store));
        look(&Tables::new(self.code.description(), &view))
    }
    /// A number for everything visible: tables and commands. Equal numbers mean equal games.
    pub fn digest(&self) -> [u8; 32] {
        let commands = &self.memory.data(&self.store)[self.layout.commands.clone()];
        self.with_tables(|t| digest(t, commands))
    }

    // ---- Inside ----

    fn expect(&self, state: State) -> Result<(), GameError> {
        if self.state == state {
            return Ok(());
        }
        Err(GameError::refused(match self.state {
            State::New => "this game was not started",
            State::Running => "this game is running already",
            State::Ended(_) => "this game has ended",
            State::Failed => "this game has failed. Continue from a checkpoint",
        }))
    }
    fn continue_from(&mut self, checkpoint: &Checkpoint) {
        self.at = At { tick: checkpoint.tick, seed: checkpoint.seed };
        self.state = State::Failed; // until everything is in place
    }
    fn new_inbox(&mut self) {
        self.inbox.clear();
        let step = step(self.at.tick, self.at.seed, self.code.description().ticks);
        records::append(&mut self.inbox, inbox::kinds::STEP, &[bytemuck::bytes_of(&step)]);
    }

    /// Hands over the inbox, runs one function, and checks what came out.
    fn run(&mut self, call: Call) -> Result<(), GameError> {
        self.state = State::Failed; // until everything went well
        let bytes = u32::try_from(self.inbox.len()).map_err(|_| GameError::refused("the inbox is larger than 4 GB"))?;
        allow_time(&mut self.store, &self.code);
        self.store.data_mut().log_left = self.code.limits().log;
        let at = self.reserve.call(&mut self.store, bytes).map_err(|e| self.explain(call, &e))?;
        // The slice exists only between the two calls, so the game cannot see it change.
        let memory = self.memory.data_mut(&mut self.store);
        let Some(room) = memory.get_mut(at as usize..).and_then(|m| m.get_mut(..self.inbox.len())) else {
            return Err(GameError::output(format!(
                "the room for {bytes} bytes of inbox at {at:#x} is outside the memory of the game"
            )));
        };
        room.copy_from_slice(&self.inbox);
        let function = match call {
            Call::Start => &self.start,
            Call::Tick => &self.tick,
            Call::Migrate => self.migrate.as_ref().expect("reload() looked"),
        };
        self.outbox = function.call(&mut self.store, bytes).map_err(|e| self.explain(call, &e))?;
        self.read_output(true)
    }

    /// Checks everything the game shows. The commands count only right after a call.
    fn read_output(&mut self, with_commands: bool) -> Result<(), GameError> {
        let limits = self.code.limits();
        let memory = self.memory.data(&self.store);
        self.layout.read(self.code.description(), memory, self.outbox, limits)?;
        let view = self.layout.view(memory);
        check_values(&Tables::new(self.code.description(), &view), limits.rows, &mut self.seen)?;

        if !with_commands {
            self.layout.commands = 0..0;
        }
        self.commands.read(&memory[self.layout.commands.clone()])?;
        self.state = self.commands.ended().map_or(State::Running, State::Ended);
        Ok(())
    }

    fn explain(&self, call: Call, error: &wasmtime::Error) -> GameError {
        match call {
            Call::Start => explain(&self.store, &self.code, "start", error),
            Call::Migrate => explain(&self.store, &self.code, "migrate", error),
            Call::Tick => explain(&self.store, &self.code, &format!("tick {}", self.at.tick), error),
        }
    }
}

/// See [`Game::digest`]. Also for games that run without a module.
pub fn digest(tables: &Tables<'_>, commands: &[u8]) -> [u8; 32] {
    *blake3::Hasher::new().update(&tables.digest()).update(commands).finalize().as_bytes()
}

/// Development builds end a call by themselves when its time is over.
fn allow_time(store: &mut Store<Host>, code: &Code) {
    if code.0.engine.0.settings.mode == Mode::Development {
        let beats = code.limits().call.as_nanos().div_ceil(BEAT.as_nanos());
        store.set_epoch_deadline(u64::try_from(beats).unwrap_or(u64::MAX / 2).saturating_add(1));
    }
}

/// Turns an error of Wasmtime into words for the author of the game.
fn explain(store: &Store<Host>, code: &Code, during: &str, error: &wasmtime::Error) -> GameError {
    let (host, limits) = (store.data(), code.limits());
    let place = place(error);
    let (kind, what) = if let Some(wanted) = host.memory_refused {
        let mb = |bytes: usize| bytes.div_ceil(1 << 20);
        (
            ErrorKind::OutOfMemory,
            format!("the game wanted {} MB of memory. Its limit is {} MB", mb(wanted), mb(limits.memory)),
        )
    } else if let Some(text) = &host.panic {
        (ErrorKind::Panicked, text.clone())
    } else {
        match error.downcast_ref::<Trap>() {
            Some(Trap::Interrupt) => {
                (ErrorKind::TimedOut, format!("the game did not finish within {:?}. An endless loop?", limits.call))
            }
            Some(trap) if *trap == Trap::StackOverflow || (*trap == Trap::MemoryOutOfBounds && is_deep(error)) => {
                (ErrorKind::Trapped, "the stack of the game is full. A function that calls itself without end?".into())
            }
            Some(trap) => (ErrorKind::Trapped, trap.to_string()),
            None => (ErrorKind::Refused, plain(format!("{error:#}").as_bytes(), 1000)),
        }
    };
    GameError::new(kind, format!("{during}: {what}{place}"))
}

/// Rust keeps arrays on a second stack at the start of the memory. When that one is full, the game
/// reads before address 0. Then the list of calls is long and names the same few functions.
fn is_deep(error: &wasmtime::Error) -> bool {
    let Some(trace) = error.downcast_ref::<WasmBacktrace>() else { return false };
    let mut functions: Vec<u32> = trace.frames().iter().map(|f| f.func_index()).collect();
    let calls = functions.len();
    functions.sort_unstable();
    functions.dedup();
    calls >= 20 && functions.len() <= calls / 2
}

/// Where in the game it happened: file and line in development builds, else names of functions.
fn place(error: &wasmtime::Error) -> String {
    let Some(trace) = error.downcast_ref::<WasmBacktrace>() else { return String::new() };
    let mut lines = Vec::new();
    for frame in trace.frames() {
        // Without the hash at the end of Rust names, which says nothing to a person.
        let name = frame.func_name().map(|n| format!("{:#}", rustc_demangle::demangle(n)));
        // Several places if functions were inlined. The last one is in the function with the name.
        let symbols = frame.symbols();
        for (n, symbol) in symbols.iter().enumerate() {
            let (Some(file), Some(line)) = (symbol.file(), symbol.line()) else { continue };
            // An author can only look at their own code, not at libraries and our glue.
            let path = file.replace('\\', "/");
            if ["/library/", "cargo/registry/", "/sdk/src/"].iter().any(|other| path.contains(other)) {
                continue;
            }
            let name = name.as_ref().filter(|_| n + 1 == symbols.len());
            lines.push(format!("at {file}:{line}") + &name.map(|n| format!(" in {n}")).unwrap_or_default());
        }
        if symbols.is_empty() {
            lines.extend(name.map(|n| format!("in {n}")));
        }
    }
    lines.dedup();
    lines.iter().take(6).fold(String::new(), |all, line| all + "\n  " + &plain(line.as_bytes(), 300))
}

// ---- What the game can call ----

/// Everything the two functions of the engine and the memory limit need.
pub(crate) struct Host {
    limits: Limits,
    memory: Option<Memory>,
    log: Vec<LogLine>,
    log_left: usize,
    log_dropped: usize,
    panic: Option<String>,
    memory_refused: Option<usize>,
}

impl Host {
    fn new(limits: Limits) -> Host {
        let log_left = limits.log;
        Host { limits, memory: None, log: Vec::new(), log_left, log_dropped: 0, panic: None, memory_refused: None }
    }
}

impl ResourceLimiter for Host {
    fn memory_growing(&mut self, _: usize, wanted: usize, _: Option<usize>) -> wasmtime::Result<bool> {
        if wanted <= self.limits.memory {
            return Ok(true);
        }
        // Ending here gives a clear message. Most games would fail right after it anyway.
        self.memory_refused = Some(wanted);
        Err(wasmtime::Error::msg("memory limit"))
    }
    fn table_growing(&mut self, _: usize, wanted: usize, _: Option<usize>) -> wasmtime::Result<bool> {
        Ok(wanted <= 100_000) // one entry for each function whose address is taken
    }
    fn instances(&self) -> usize {
        1
    }
    fn memories(&self) -> usize {
        1
    }
    fn tables(&self) -> usize {
        4
    }
}

/// Connects the module with the functions of the engine.
pub(crate) fn link(engine: &Engine, module: &Module) -> Result<InstancePre<Host>, GameError> {
    fn text(caller: &Caller<'_, Host>, address: u32, bytes: u32, limit: usize) -> String {
        let memory = caller.data().memory.map(|m| m.data(caller)).unwrap_or_default();
        // One more than the limit, so that `plain` sees that something is missing.
        let end = address.saturating_add(bytes.min(limit as u32 + 1)) as usize;
        memory.get(address as usize..end).map_or("(text outside the memory of the game)".into(), |b| plain(b, limit))
    }
    let mut linker = Linker::new(&engine.0.wasmtime);
    let log = |mut caller: Caller<'_, Host>, level: u32, address: u32, bytes: u32| {
        let cost = (bytes as usize).min(MAX_LINE) + 16; // empty lines are not free
        if cost > caller.data().log_left {
            let host = caller.data_mut();
            host.log_left = 0;
            host.log_dropped += 1;
            return;
        }
        let text = text(&caller, address, bytes, MAX_LINE);
        let host = caller.data_mut();
        host.log_left -= cost;
        host.log.push(LogLine { level: Level::from_number(level), text });
    };
    let panic = |mut caller: Caller<'_, Host>, address: u32, bytes: u32| -> wasmtime::Result<()> {
        let text = text(&caller, address, bytes, 4 * MAX_LINE);
        caller.data_mut().panic = Some(text);
        Err(wasmtime::Error::msg("the game panicked"))
    };
    let linked = linker
        .func_wrap(imports::MODULE, imports::LOG, log)
        .and_then(|l| l.func_wrap(imports::MODULE, imports::PANIC, panic));
    let ready = linked.and_then(|l| l.instantiate_pre(module));
    ready.map_err(|e| {
        GameError::refused(plain(format!("the module does not fit the interface: {e:#}").as_bytes(), 1000))
    })
}
