//! The inside of every program that runs games in the sandbox: the whole `game-host`, and the larger part of programs
//! that also draw. The crate `supervisor` starts them, never a person.
//!
//! `<program> compile` turns a module into machine code. `<program> prepare` lets the companion work for the first start
//! of a game. `<program> play` runs one game until the supervisor closes the connection or the game fails. Everything
//! comes and goes through standard input and output. Such a program opens no files and has nothing worth stealing:
//! whoever escapes from WebAssembly ends up here.
//!
//! Servers use this crate, so it must never depend on graphics. Whoever wants to draw brings a [`Companion`].

pub use physics::Physics;
use runtime::{
    Checkpoint, Code, Command, Description, Engine, Game, GameError, Inbox, Limits, Mode, Settings, Start, Tables,
};
use scenery::Wish;
use std::{
    io::{stdin, stdout},
    process::ExitCode,
    sync::{Mutex, PoisonError, mpsc},
    time::{Duration, Instant},
};
use supervisor::protocol::{self, From, FromHost, Log, Rows, Ticked, ToHost, View};

use replication::{Client, Room};
pub use supervisor::Scenery;
use supervisor::{Level, relay};

type Link = protocol::Link<FromHost, ToHost>;

/// More threads do not make a usual number of bodies faster.
const MOST_THREADS: usize = 4;

/// What a [`Companion`] sees after every tick.
pub struct Step<'a> {
    /// Bodies are where they will be at the next tick.
    pub tables: &'a Tables<'a>,
    /// Knows what is around them.
    pub physics: &'a Physics,
    /// What the game wanted in this tick, such as sounds. There can be any number of them.
    pub commands: &'a [Command],
}

/// Whether another process still does what [`Companion::prepare`] does.
pub struct Preparing(mpsc::Receiver<()>);
impl Preparing {
    /// Nobody prepares anything.
    pub fn over() -> Preparing {
        Preparing(mpsc::channel().1)
    }

    /// Returns when it is over. At once if there is nothing to prepare, or if this process is about to end.
    pub fn wait(self) {
        let _ = self.0.recv();
    }
}

/// Lives in the process of a game and may look at its tables between two ticks, for example to draw them.
///
/// A game that escapes from WebAssembly can reach everything this has, so it must not know any secrets.
pub trait Companion {
    /// Visual data stays in the restricted process. A dedicated room ignores it.
    fn scenery(&mut self, _level: level_format::Level) {}
    /// The very first thing in a process that will run a game. The game is still being loaded, so whatever takes a
    /// while can begin here on another thread. `question` is `supervisor::Setup::opening`. Whoever does not wait for
    /// `_preparing` does the slow work of [`Companion::prepare`] at the same time, and again.
    fn open(&mut self, _scenery: Option<&Scenery>, _question: &[u8], _preparing: Preparing) -> Result<(), String> {
        Ok(())
    }

    /// The server assigned the local seat a session number.
    fn local_player(&mut self, _number: u32) {}

    /// The game is there, or it has made a step. An error has the same consequences as in [`Companion::ask`].
    fn after(&mut self, _step: &Step<'_>) -> Result<(), String> {
        Ok(())
    }

    /// Answers what somebody asked with `supervisor::Running::ask`. An error ends this process, and the game goes on in
    /// a new one from its last checkpoint.
    fn ask(&mut self, question: &[u8]) -> Result<Vec<u8>, String>;

    /// Does what is slow only once for each game and computer. A driver, for example, compiles all shaders and keeps
    /// them on the disk. This happens before the first start of a game, in a process that ends afterwards and has the
    /// same identity. The question is `supervisor::Setup::prepare`. After an error, the game starts anyway.
    fn prepare(&mut self, _question: &[u8]) -> Result<(), String> {
        Err("this program has nothing to prepare".into())
    }
}

/// The companion of games that are alone.
pub struct Nobody;
impl Companion for Nobody {
    fn ask(&mut self, _: &[u8]) -> Result<Vec<u8>, String> {
        Err("this program only runs games, and nobody in it answers questions".into())
    }
}

/// What this program says before it ends because of a mistake.
struct Stop {
    why: String,
    log: Log,
}
impl std::convert::From<GameError> for Stop {
    fn from(e: GameError) -> Stop {
        Stop { why: e.message, log: Log::default() }
    }
}
impl std::convert::From<&str> for Stop {
    fn from(why: &str) -> Stop {
        Stop { why: why.into(), log: Log::default() }
    }
}

/// Does everything that a program like this has to do. Call it first in `main`, with the arguments of the program
/// untouched, and return what it returns.
pub fn run(mut companion: impl Companion + Send) -> ExitCode {
    let role = std::env::args().nth(1).unwrap_or_default();
    if !["compile", "prepare", "play"].contains(&role.as_str()) {
        eprintln!("This program runs games inside the sandbox. It is started by the engine, not by hand.");
        return ExitCode::from(2);
    }
    // A panic here is a mistake of ours, and nobody sees the standard error output.
    static PANIC: Mutex<String> = Mutex::new(String::new());
    std::panic::set_hook(Box::new(|info| {
        *PANIC.lock().unwrap_or_else(PoisonError::into_inner) = format!("the engine made a mistake: {info}");
    }));
    // The supervisor is trusted, so there is no limit for what it sends.
    let mut link = Link::new(stdin(), stdout(), usize::MAX);
    // Games may use a large part of the stack, and the one of the main thread is small.
    let result = std::thread::scope(|scope| {
        let thread = std::thread::Builder::new().name("game".into()).stack_size(8 << 20);
        let work = || match role.as_str() {
            "compile" => compile(&mut link),
            "prepare" => prepare(&mut link, &mut companion),
            _ => play(&mut link, &mut companion),
        };
        thread.spawn_scoped(scope, work).map(|t| t.join())
    });
    let stop = match result {
        Ok(Ok(Ok(()))) => None,
        Ok(Ok(Err(stop))) => Some(stop),
        Ok(Err(_)) => Some(PANIC.lock().unwrap_or_else(PoisonError::into_inner).as_str().into()),
        Err(e) => Some(format!("the game process has no memory for a thread: {e}").as_str().into()),
    };
    let code = if stop.is_some() { ExitCode::FAILURE } else { ExitCode::SUCCESS };
    if let Some(Stop { why, log }) = stop {
        link.send(FromHost::Failed { why, log });
    }
    link.finish();
    code
}

fn engine(s: &protocol::Settings) -> Result<Engine, GameError> {
    let bytes = |v: u64| usize::try_from(v).unwrap_or(usize::MAX);
    let l = s.limits;
    Engine::new(Settings {
        mode: if s.development { Mode::Development } else { Mode::Release },
        limits: Limits {
            module: bytes(l.module),
            memory: bytes(l.memory),
            stack: bytes(l.stack).min(4 << 20),
            rows: bytes(l.rows),
            log: bytes(l.log),
            call: Duration::from_millis(l.call),
        },
        build: s.build.clone(),
    })
}

fn compile(link: &mut Link) -> Result<(), Stop> {
    let Ok(ToHost::Compile { settings, module }) = link.wait() else { return Ok(()) };
    let code = engine(&settings)?.compile(&module)?.to_entry()?;
    link.send(FromHost::Compiled { code });
    Ok(())
}

fn prepare(link: &mut Link, companion: &mut impl Companion) -> Result<(), Stop> {
    let Ok(ToHost::Ask { question }) = link.wait() else { return Ok(()) };
    companion.prepare(&question).map_err(|why| Stop { why, log: Log::default() })?;
    link.send(FromHost::Answer { answer: Vec::new() });
    Ok(())
}

/// A game and what the engine moves for it.
struct Running {
    game: Game,
    physics: Physics,
    room: Option<Room>,
    client: Option<Client>,
    received: Vec<u8>,
}

impl Running {
    /// The game has done its part. Now its bodies move on, and somebody else may look at them.
    fn go_on(&mut self, companion: &mut impl Companion) -> Result<(), Stop> {
        let Running { game, physics, room, .. } = self;
        let result = game.with_tables(|tables| {
            if game.ended().is_none() {
                physics.advance(tables, game.current_tick(), game.commands().accepted()).map_err(|e| e.message)?;
            }
            let commands = game.commands().accepted();
            physics.newest(tables).look(|tables| {
                if let Some(room) = room {
                    room.after(game.current_tick() as u32, tables, commands);
                }
                companion.after(&Step { tables, physics, commands })
            })
        });
        result.map_err(|why| Stop { why, log: self.log() })
    }

    /// Client traffic uses the companion pipe. It never advances an authoritative game.
    fn present(&mut self, companion: &mut impl Companion, bytes: &[u8]) -> Result<Vec<u8>, String> {
        let (raw, batch) = bytes.split_at_checked(24).ok_or("short local action")?;
        let mut words = raw.as_chunks::<4>().0.iter().copied().map(u32::from_le_bytes);
        let player = words.next().ok_or("no local player")?;
        let input = runtime::Input {
            player,
            buttons: words.next().unwrap_or_default(),
            axes: std::array::from_fn(|_| f32::from_bits(words.next().unwrap_or_default())),
        };
        let client = self.client.get_or_insert_with(Client::default);
        let mut out = client.advance(&mut self.game, &mut self.physics, input, batch)?;
        companion.local_player(player);
        client.show(self.game.code().description(), |tables, commands| {
            companion.after(&Step { tables, physics: &self.physics, commands })
        })?;
        let report = client.report();
        let mut facts = Vec::new();
        for n in [
            report.tick,
            report.consumed,
            report.replayed,
            report.micros,
            report.error.to_bits(),
            report.behind.to_bits(),
            report.rows,
            report.events,
        ] {
            facts.extend_from_slice(&n.to_le_bytes());
        }
        for pos in [report.own, report.other] {
            for v in pos.map(|v| v.to_array()).unwrap_or([f32::NAN; 3]) {
                facts.extend_from_slice(&v.to_le_bytes());
            }
        }
        facts.extend_from_slice(&report.row.to_le_bytes());
        facts.extend_from_slice(&report.colour.to_le_bytes());
        relay::push(&mut out, player, relay::METRICS, &facts);
        Ok(out)
    }

    /// What the author should read: lines of the game, and what the engine has to say about its bodies.
    fn log(&mut self) -> Log {
        let mut log = log(&mut self.game);
        log.lines.extend(self.physics.take_notes().into_iter().map(|note| (Level::Warning, note)));
        log
    }
}

fn play(link: &mut Link, companion: &mut impl Companion) -> Result<(), Stop> {
    // Whoever waits goes on when this is dropped, however this function ends.
    let (over, preparing) = mpsc::channel();
    let mut over = Some(over);
    let Some((mut running, notes)) = begin(link, companion, &mut over, Preparing(preparing))? else { return Ok(()) };
    running.go_on(companion)?;
    link.send(FromHost::Ready { notes, ended: running.game.ended(), log: running.log() });

    // Checkpoints that were sent come back here, so that their memory is used again.
    let (give_back, used) = mpsc::channel();
    // Ends without an error when the supervisor closes the connection.
    while let Ok(message) = link.wait() {
        match message {
            ToHost::Tick { inbox } => {
                let mut inbox = Inbox::from_bytes(inbox)?;
                if let Some(room) = &mut running.room {
                    let tick = running.game.current_tick() as u32;
                    let hz = running.game.code().description().ticks;
                    inbox.extend(room.before(tick, hz, &running.received)?);
                    running.received.clear();
                }
                inbox.extend(running.physics.inbox());
                let began = Instant::now();
                if let Err(e) = running.game.tick(&inbox) {
                    return Err(Stop { why: e.message, log: running.log() });
                }
                let micros = began.elapsed().as_micros() as u32;
                running.go_on(companion)?;
                let log = running.log();
                let commands = running.game.commands();
                link.send(FromHost::Ticked(Ticked {
                    tick: running.game.current_tick(),
                    micros,
                    physics: running.physics.facts().micros,
                    commands: commands.accepted().len() as u32,
                    refused: commands.refused_count() as u32,
                    refusals: commands.refused().iter().map(ToString::to_string).collect(),
                    ended: commands.ended(),
                    log,
                }));
            }
            ToHost::Save => {
                let mut checkpoint: Checkpoint = used.try_recv().unwrap_or_default();
                running.game.checkpoint(&mut checkpoint)?;
                let give_back = give_back.clone();
                link.send_saved(checkpoint.tick(), checkpoint.byte_len(), move |mut out| {
                    checkpoint.write_to(&mut out)?;
                    let _ = give_back.send(checkpoint);
                    Ok(())
                });
            }
            ToHost::Look => {
                let game = &running.game;
                link.send(FromHost::Seen(View {
                    tick: game.current_tick(),
                    digest: game.digest(),
                    tables: game.with_tables(|t| t.iter().map(|t| (t.info.name.clone(), t.rows() as u32)).collect()),
                    memory: game.memory_size() as u64,
                }));
            }
            ToHost::Rows { table, first, count } => link.send(FromHost::Rows(rows(&running.game, table, first, count))),
            ToHost::Ask { mut question } if question.first() == Some(&relay::ROOM) => {
                let room = running.room.get_or_insert_with(Room::default);
                if question.len() > 1 {
                    question.remove(0);
                    running.received = question;
                }
                link.send(FromHost::Answer { answer: room.drain() });
            }
            ToHost::Ask { question } if question.first() == Some(&relay::CLIENT) => {
                let answer =
                    running.present(companion, &question[1..]).map_err(|why| Stop { why, log: running.log() })?;
                link.send(FromHost::Answer { answer });
            }
            ToHost::Ask { question } => match companion.ask(&question) {
                Ok(answer) => link.send(FromHost::Answer { answer }),
                Err(why) => return Err(Stop { why, log: running.log() }),
            },
            ToHost::Prepared => drop(over.take()),
            ToHost::Compile { .. } | ToHost::Open { .. } | ToHost::Play { .. } => {
                return Err("this process runs a game already".into());
            }
        }
    }
    Ok(())
}

/// A page of a table, for tools.
fn rows(game: &Game, table: u32, first: u32, count: u32) -> Rows {
    game.with_tables(|tables| {
        let mut rows = Rows { tick: game.current_tick(), ..Rows::default() };
        let Some(table) = tables.iter().nth(table as usize) else { return rows };
        rows.all = table.rows() as u32;
        let page = (first as usize).min(table.rows())..table.rows();
        for place in page.take(count.min(Rows::MOST) as usize) {
            rows.ids.push(table.ids()[place].0);
            table.columns().for_each(|c| rows.values.extend_from_slice(c.values.get(place).unwrap_or_default()));
        }
        rows
    })
}

/// Knows the solid things around a game, and nothing else yet.
fn physics(scenery: Option<&Scenery>, threads: u32, authored: Option<Vec<scenery::Solid>>) -> Physics {
    let scenery = scenery.cloned();
    let solids = move || {
        if let Some(solids) = authored {
            return solids;
        }
        let Some(Scenery { name, count, seed, open }) = scenery else { return Vec::new() };
        let count = if count == 0 { scenery::USUAL_COUNT } else { count as usize };
        scenery::solids(&name, &Wish { count, seed, open })
    };
    // Whoever draws needs some, too.
    let half = std::thread::available_parallelism().map_or(1, |all| all.get().div_ceil(2));
    Physics::new(Box::new(solids), if threads == 0 { half.min(MOST_THREADS) } else { threads as usize })
}

/// Loads the code and brings the game to where it should begin. `None` if the supervisor left.
fn begin(
    link: &Link,
    companion: &mut impl Companion,
    over: &mut Option<mpsc::Sender<()>>,
    preparing: Preparing,
) -> Result<Option<(Running, Vec<String>)>, Stop> {
    let Ok(ToHost::Open { scenery, threads, wait, companion: question, level }) = link.wait() else { return Ok(None) };
    if !wait {
        *over = None;
    }
    let mut authored = None;
    if !level.is_empty() {
        let mut level = level_format::Level::read(&level).map_err(|why| Stop { why, log: Log::default() })?;
        let solids = take_solids(&mut level).map_err(|why| Stop { why, log: Log::default() })?;
        authored = Some(solids);
        companion.scenery(level);
    }
    companion.open(scenery.as_ref(), &question, preparing).map_err(|why| Stop { why, log: Log::default() })?;
    while let Ok(ToHost::Play { settings, module, code, from }) = link.wait() {
        let code = match engine(&settings)?.load(module, &code) {
            Ok(code) => code,
            Err(why) => {
                link.send(FromHost::NotUsable { why: why.to_string() });
                continue;
            }
        };
        let physics = physics(scenery.as_ref(), threads, authored.take());
        return fill(&code, from).map(|(game, notes)| {
            Some((Running { game, physics, room: None, client: None, received: Vec::new() }, notes))
        });
    }
    Ok(None)
}

fn fill(code: &Code, from: From) -> Result<(Game, Vec<String>), Stop> {
    let mut game = Game::new(code)?;
    let result = match from {
        From::Start(s) => game.start(&Start { seed: s.seed, argument: s.argument }).map(|()| Vec::new()),
        From::Checkpoint(bytes) => Checkpoint::from_bytes(&bytes).and_then(|c| game.restore(&c)).map(|()| Vec::new()),
        From::Changed { description, checkpoint } => {
            let old = Description::parse(&description).map_err(|e| Stop { why: e.to_string(), log: Log::default() })?;
            Checkpoint::from_bytes(&checkpoint).and_then(|c| game.reload(&old, &c))
        }
    };
    match result {
        Ok(notes) => Ok((game, notes.iter().map(ToString::to_string).collect())),
        Err(e) => Err(Stop { why: e.message, log: log(&mut game) }),
    }
}

fn log(game: &mut Game) -> Log {
    let (lines, dropped) = game.take_log();
    Log { lines: lines.into_iter().map(|l| (l.level, l.text)).collect(), dropped: dropped as u32 }
}

/// Split one checked level for the native and sandboxed players alike.
pub fn take_solids(level: &mut level_format::Level) -> Result<Vec<scenery::Solid>, String> {
    let mut solids = Vec::with_capacity(level.solids.len());
    use level_format::Form as F;
    use scenery::Form;
    for s in level.solids.drain(..) {
        let form = match s.form {
            F::Block => Form::Block,
            F::Wedge => Form::Wedge,
            F::Ball => Form::Ball,
            F::Cylinder => Form::Cylinder,
            F::Capsule => Form::Capsule,
            F::Cone => Form::Cone,
            F::Plane => return Err("planes need a solid proxy".into()),
        };
        solids.push(scenery::Solid {
            form,
            at: s.pose.at.into(),
            scale: s.pose.scale.into(),
            turn: glam::Quat::from_array(s.pose.rotation),
            friction: s.friction,
            bounce: s.bounce,
        });
    }
    Ok(solids)
}
