//! What supervisor and game process say to each other through two pipes.
//!
//! A message is a kind, a length, and a payload. Nobody waits for a pipe: sending and receiving
//! happen on threads of their own, so a deadline works even if the other side stands still.
//!
//! The supervisor expects everything from the other side, because a game may have taken over its
//! process. So every length has a limit, text is made safe to show, and a message that cannot be
//! read is an error of that process.

use game_interface::{Level, plain};
use std::{
    io::{self, Read, Write},
    sync::mpsc::{self, Receiver, RecvTimeoutError, Sender},
    thread::JoinHandle,
    time::Duration,
};

/// How the game process runs a game. The same as `runtime::Settings`, which this crate does not know.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    /// Compiled with checks that end an endless loop and name its line.
    pub development: bool,
    /// Names the exact program. Part of the key of cached code.
    pub build: String,
    pub limits: Limits,
}

/// What one game may use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// Size of a module in bytes.
    pub module: u64,
    /// Memory of the game in bytes.
    pub memory: u64,
    /// Stack of the game in bytes.
    pub stack: u64,
    /// Rows of one table.
    pub rows: u64,
    /// Log text of one call in bytes.
    pub log: u64,
    /// Time for one call in development builds, in milliseconds.
    pub call: u64,
}

/// How a new game begins. See `runtime::Start`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Start {
    pub seed: u64,
    /// Free text for the game, for example the name of a map.
    pub argument: String,
    /// What is around the game. Nothing, if this is `None`.
    pub scenery: Option<Scenery>,
}

/// Something solid that can be seen around a game and does not belong to it. Made by code, from these numbers alone.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Scenery {
    pub name: String,
    /// Number of objects. 0 leaves that to the scenery.
    pub count: u32,
    pub seed: u32,
    /// The middle stays empty up to this distance in metres.
    pub open: f32,
}

/// Where a game process begins.
#[derive(Clone, Debug, PartialEq)]
pub enum From {
    Start(Start),
    /// A checkpoint of the same code.
    Checkpoint(Vec<u8>),
    /// A checkpoint of other code, with the description of its tables.
    Changed {
        description: Vec<u8>,
        checkpoint: Vec<u8>,
    },
}

/// From the supervisor to the game process.
#[derive(Clone, Debug, PartialEq)]
pub enum ToHost {
    /// Compile this module. Answer: `Compiled` or `Failed`.
    Compile { settings: Settings, module: Vec<u8> },
    /// The first message to a process that will run a game. It can prepare its surroundings while the code of the game
    /// is still compiled. No answer.
    Open {
        scenery: Option<Scenery>,
        /// For the bodies of the game. 0 leaves that to the process.
        threads: u32,
        /// Another process prepares something for the companion. `Prepared` tells when it is over.
        wait: bool,
        companion: Vec<u8>,
        level: Vec<u8>,
    },
    /// Nobody prepares anything any more. No answer.
    Prepared,
    /// Load this code and begin. Answer: `Ready`, `NotUsable` or `Failed`.
    Play { settings: Settings, module: [u8; 32], code: Vec<u8>, from: From },
    /// One step with these inputs. Answer: `Ticked` or `Failed`.
    Tick { inbox: Vec<u8> },
    /// Answer: `Seen`.
    Look,
    /// Some rows of one table, at most [`Rows::MOST`]. Answer: `Rows`.
    Rows { table: u32, first: u32, count: u32 },
    /// Answer: `Saved`, some time later.
    Save,
    /// Something for the companion of the game. Answer: `Answer` or `Failed`.
    Ask { question: Vec<u8> },
}

/// From the game process to the supervisor.
#[derive(Clone, Debug, PartialEq)]
pub enum FromHost {
    Compiled {
        code: Vec<u8>,
    },
    /// The cached code does not fit. Compile again, then send `Play` again.
    NotUsable {
        why: String,
    },
    Ready {
        notes: Vec<String>,
        log: Log,
        /// The game ended itself already, with this code.
        ended: Option<u32>,
    },
    Ticked(Ticked),
    Seen(View),
    Rows(Rows),
    /// See [`Outgoing::stream`] for how the game process sends it.
    Saved {
        tick: u64,
        checkpoint: Vec<u8>,
    },
    /// The game made a mistake. The process ends after this.
    Failed {
        why: String,
        log: Log,
    },
    /// What the companion of the game says. Only the one who asked knows what it means.
    Answer {
        answer: Vec<u8>,
    },
}

/// Lines the game wrote for its author.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Log {
    pub lines: Vec<(Level, String)>,
    /// So many more were dropped because of the limit.
    pub dropped: u32,
}

/// One completed tick.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Ticked {
    pub tick: u64,
    /// Time that the game took, in microseconds.
    pub micros: u32,
    /// The same for its bodies.
    pub physics: u32,
    /// Commands the engine accepted.
    pub commands: u32,
    /// How many it refused, and why it refused the first ones.
    pub refused: u32,
    pub refusals: Vec<String>,
    /// The game ended itself with this code.
    pub ended: Option<u32>,
    pub log: Log,
}

/// A look at a game from outside, for tools and tests.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct View {
    pub tick: u64,
    /// Equal numbers mean equal tables and commands.
    pub digest: [u8; 32],
    /// Name and rows of every table.
    pub tables: Vec<(String, u32)>,
    /// Memory of the game in bytes.
    pub memory: u64,
}

/// Some rows of one table as they are right now, for tools. Reading them changes nothing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Rows {
    pub tick: u64,
    /// How many rows the table has.
    pub all: u32,
    /// The ids of the rows that were asked for, as far as they exist.
    pub ids: Vec<u64>,
    /// Their values, row after row, and in each row the columns in the order of the description, without gaps.
    pub values: Vec<u8>,
}
impl Rows {
    /// So many come at once. Enough for a page, and never more than two megabytes.
    pub const MOST: u32 = 100;
}

// ---- Reading and writing ----

/// Kind and length before every payload.
const HEAD: usize = 8;
/// Longest usual message. Code and checkpoints may be longer, see [`Message::limit`].
const USUAL: usize = 4 << 20;
/// Longest answer of a companion. Room for a picture.
const ANSWER: usize = 64 << 20;
/// Longest line of text.
const TEXT: usize = 8 << 10;

struct Bad(&'static str);
type Got<T> = Result<T, Bad>;

struct Out<'a>(&'a mut Vec<u8>);
impl Out<'_> {
    fn u32(&mut self, v: u32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn u64(&mut self, v: u64) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn bytes(&mut self, v: &[u8]) {
        self.u64(v.len() as u64);
        self.0.extend_from_slice(v);
    }
    fn scenery(&mut self, scenery: &Option<Scenery>) {
        self.u32(scenery.is_some().into());
        if let Some(Scenery { name, count, seed, open }) = scenery {
            self.bytes(name.as_bytes());
            [*count, *seed, open.to_bits()].into_iter().for_each(|v| self.u32(v));
        }
    }
    fn option(&mut self, v: Option<u32>) {
        self.u32(v.is_some().into());
        self.u32(v.unwrap_or(0));
    }
    fn list<T>(&mut self, all: &[T], mut one: impl FnMut(&mut Self, &T)) {
        self.u32(all.len() as u32);
        all.iter().for_each(|v| one(self, v));
    }
    fn settings(&mut self, s: &Settings) {
        self.u32(s.development.into());
        self.bytes(s.build.as_bytes());
        let l = s.limits;
        [l.module, l.memory, l.stack, l.rows, l.log, l.call].into_iter().for_each(|v| self.u64(v));
    }
    fn log(&mut self, log: &Log) {
        self.u32(log.dropped);
        self.list(&log.lines, |out, (level, text)| {
            out.u32(*level as u32);
            out.bytes(text.as_bytes());
        });
    }
}

struct In<'a>(&'a [u8]);
impl In<'_> {
    fn take(&mut self, bytes: usize) -> Got<&[u8]> {
        let (first, rest) = self.0.split_at_checked(bytes).ok_or(Bad("it is cut off"))?;
        self.0 = rest;
        Ok(first)
    }
    fn array<const N: usize>(&mut self) -> Got<[u8; N]> {
        let mut all = [0; N];
        all.copy_from_slice(self.take(N)?);
        Ok(all)
    }
    fn u32(&mut self) -> Got<u32> {
        self.array().map(u32::from_le_bytes)
    }
    fn u64(&mut self) -> Got<u64> {
        self.array().map(u64::from_le_bytes)
    }
    fn bytes(&mut self) -> Got<Vec<u8>> {
        let bytes = usize::try_from(self.u64()?).map_err(|_| Bad("a length is too large"))?;
        self.take(bytes).map(<[u8]>::to_vec)
    }
    fn text(&mut self) -> Got<String> {
        self.bytes().map(|b| plain(&b, TEXT))
    }
    fn scenery(&mut self) -> Got<Option<Scenery>> {
        if self.u32()? == 0 {
            return Ok(None);
        }
        let name = self.text()?;
        Ok(Some(Scenery { name, count: self.u32()?, seed: self.u32()?, open: f32::from_bits(self.u32()?) }))
    }
    fn option(&mut self) -> Got<Option<u32>> {
        let (there, value) = (self.u32()? != 0, self.u32()?);
        Ok(there.then_some(value))
    }
    /// The count is not trusted: a list grows only as far as there is content.
    fn list<T>(&mut self, mut one: impl FnMut(&mut Self) -> Got<T>) -> Got<Vec<T>> {
        (0..self.u32()?).map(|_| one(self)).collect()
    }
    fn settings(&mut self) -> Got<Settings> {
        let (development, build) = (self.u32()? != 0, self.text()?);
        let mut next = || self.u64();
        let limits =
            Limits { module: next()?, memory: next()?, stack: next()?, rows: next()?, log: next()?, call: next()? };
        Ok(Settings { development, build, limits })
    }
    fn log(&mut self) -> Got<Log> {
        let dropped = self.u32()?;
        Ok(Log { dropped, lines: self.list(|i| Ok((Level::from_number(i.u32()?), i.text()?)))? })
    }
}

/// Something that can be sent.
pub trait Message: Sized + Send + 'static {
    /// The kind, and the payload added to `out`.
    #[doc(hidden)]
    fn write(&self, out: &mut Vec<u8>) -> u32;
    #[doc(hidden)]
    fn read(kind: u32, payload: Vec<u8>) -> Result<Self, &'static str>;
    /// Longest payload of this kind, where `large` is the limit for code and checkpoints.
    #[doc(hidden)]
    fn limit(kind: u32, large: usize) -> Option<usize>;
}

impl Message for ToHost {
    fn write(&self, out: &mut Vec<u8>) -> u32 {
        let mut o = Out(out);
        match self {
            ToHost::Compile { settings, module } => {
                o.settings(settings);
                o.bytes(module);
                1
            }
            ToHost::Play { settings, module, code, from } => {
                o.settings(settings);
                o.0.extend_from_slice(module);
                o.bytes(code);
                match from {
                    From::Start(s) => {
                        o.u32(0);
                        o.u64(s.seed);
                        o.bytes(s.argument.as_bytes());
                        o.scenery(&s.scenery);
                    }
                    From::Checkpoint(checkpoint) => {
                        o.u32(1);
                        o.bytes(checkpoint);
                    }
                    From::Changed { description, checkpoint } => {
                        o.u32(2);
                        o.bytes(description);
                        o.bytes(checkpoint);
                    }
                }
                2
            }
            ToHost::Tick { inbox } => {
                o.0.extend_from_slice(inbox);
                3
            }
            ToHost::Look => 4,
            ToHost::Save => 5,
            ToHost::Ask { question } => {
                o.0.extend_from_slice(question);
                6
            }
            ToHost::Open { scenery, threads, wait, companion, level } => {
                o.scenery(scenery);
                o.u32(*threads);
                o.u32(u32::from(*wait));
                o.bytes(companion);
                o.bytes(level);
                7
            }
            ToHost::Prepared => 8,
            ToHost::Rows { table, first, count } => {
                [*table, *first, *count].into_iter().for_each(|v| o.u32(v));
                9
            }
        }
    }
    fn read(kind: u32, payload: Vec<u8>) -> Result<ToHost, &'static str> {
        let mut i = In(&payload);
        let message = (|| {
            Ok(match kind {
                1 => ToHost::Compile { settings: i.settings()?, module: i.bytes()? },
                2 => ToHost::Play {
                    settings: i.settings()?,
                    module: i.array()?,
                    code: i.bytes()?,
                    from: match i.u32()? {
                        0 => {
                            let seed = i.u64()?;
                            let argument =
                                String::from_utf8(i.bytes()?).map_err(|_| Bad("the argument is not text"))?;
                            From::Start(Start { seed, argument, scenery: i.scenery()? })
                        }
                        1 => From::Checkpoint(i.bytes()?),
                        2 => From::Changed { description: i.bytes()?, checkpoint: i.bytes()? },
                        _ => return Err(Bad("it begins in an unknown way")),
                    },
                },
                4 => ToHost::Look,
                5 => ToHost::Save,
                7 => ToHost::Open {
                    scenery: i.scenery()?,
                    threads: i.u32()?,
                    wait: i.u32()? != 0,
                    companion: i.bytes()?,
                    level: i.bytes()?,
                },
                8 => ToHost::Prepared,
                9 => ToHost::Rows { table: i.u32()?, first: i.u32()?, count: i.u32()? },
                _ => return Err(Bad("its kind is unknown")),
            })
        })();
        match message {
            _ if kind == 3 => Ok(ToHost::Tick { inbox: payload }),
            _ if kind == 6 => Ok(ToHost::Ask { question: payload }),
            Ok(_) if !i.0.is_empty() => Err("something is left at its end"),
            Ok(message) => Ok(message),
            Err(Bad(why)) => Err(why),
        }
    }
    /// This side is trusted. The limits only stop a mistake of ours.
    fn limit(kind: u32, large: usize) -> Option<usize> {
        match kind {
            1..=3 | 6 | 7 => Some(large),
            4 | 5 | 8 => Some(0),
            9 => Some(12),
            _ => None,
        }
    }
}

impl FromHost {
    pub(crate) fn name(&self) -> &'static str {
        match self {
            FromHost::Compiled { .. } => "Compiled",
            FromHost::NotUsable { .. } => "NotUsable",
            FromHost::Ready { .. } => "Ready",
            FromHost::Ticked(_) => "Ticked",
            FromHost::Seen(_) => "Seen",
            FromHost::Rows(_) => "Rows",
            FromHost::Saved { .. } => "Saved",
            FromHost::Failed { .. } => "Failed",
            FromHost::Answer { .. } => "Answer",
        }
    }
}

const SAVED: u32 = 6;

impl Message for FromHost {
    fn write(&self, out: &mut Vec<u8>) -> u32 {
        let mut o = Out(out);
        match self {
            FromHost::Compiled { code } => {
                o.0.extend_from_slice(code);
                1
            }
            FromHost::NotUsable { why } => {
                o.bytes(why.as_bytes());
                2
            }
            FromHost::Ready { notes, log, ended } => {
                o.list(notes, |o, n| o.bytes(n.as_bytes()));
                o.log(log);
                o.option(*ended);
                3
            }
            FromHost::Ticked(t) => {
                o.u64(t.tick);
                [t.micros, t.physics, t.commands, t.refused].into_iter().for_each(|v| o.u32(v));
                o.list(&t.refusals, |o, r| o.bytes(r.as_bytes()));
                o.option(t.ended);
                o.log(&t.log);
                4
            }
            FromHost::Seen(v) => {
                o.u64(v.tick);
                o.0.extend_from_slice(&v.digest);
                o.u64(v.memory);
                o.list(&v.tables, |o, (name, rows)| {
                    o.bytes(name.as_bytes());
                    o.u32(*rows);
                });
                5
            }
            FromHost::Saved { tick, checkpoint } => {
                o.u64(*tick);
                o.0.extend_from_slice(checkpoint);
                SAVED
            }
            FromHost::Failed { why, log } => {
                o.bytes(why.as_bytes());
                o.log(log);
                7
            }
            FromHost::Answer { answer } => {
                o.0.extend_from_slice(answer);
                8
            }
            FromHost::Rows(r) => {
                o.u64(r.tick);
                o.u32(r.all);
                o.list(&r.ids, |o, id| o.u64(*id));
                o.bytes(&r.values);
                9
            }
        }
    }
    fn read(kind: u32, mut payload: Vec<u8>) -> Result<FromHost, &'static str> {
        match kind {
            1 => return Ok(FromHost::Compiled { code: payload }),
            8 => return Ok(FromHost::Answer { answer: payload }),
            _ => {}
        }
        let mut i = In(&payload);
        let message = (|| {
            Ok(match kind {
                2 => FromHost::NotUsable { why: i.text()? },
                3 => FromHost::Ready { notes: i.list(In::text)?, log: i.log()?, ended: i.option()? },
                4 => FromHost::Ticked(Ticked {
                    tick: i.u64()?,
                    micros: i.u32()?,
                    physics: i.u32()?,
                    commands: i.u32()?,
                    refused: i.u32()?,
                    refusals: i.list(In::text)?,
                    ended: i.option()?,
                    log: i.log()?,
                }),
                5 => FromHost::Seen(View {
                    tick: i.u64()?,
                    digest: i.array()?,
                    memory: i.u64()?,
                    tables: i.list(|i| Ok((i.text()?, i.u32()?)))?,
                }),
                SAVED => FromHost::Saved { tick: i.u64()?, checkpoint: Vec::new() },
                7 => FromHost::Failed { why: i.text()?, log: i.log()? },
                9 => FromHost::Rows(Rows { tick: i.u64()?, all: i.u32()?, ids: i.list(In::u64)?, values: i.bytes()? }),
                _ => return Err(Bad("its kind is unknown")),
            })
        })();
        match message {
            Ok(FromHost::Saved { tick, .. }) => {
                payload.drain(..8);
                Ok(FromHost::Saved { tick, checkpoint: payload })
            }
            Ok(_) if !i.0.is_empty() => Err("something is left at its end"),
            Ok(message) => Ok(message),
            Err(Bad(why)) => Err(why),
        }
    }
    fn limit(kind: u32, large: usize) -> Option<usize> {
        match kind {
            1 | SAVED => Some(large),
            2..=5 | 7 | 9 => Some(USUAL),
            8 => Some(ANSWER),
            _ => None,
        }
    }
}

// ---- Sending and receiving ----

/// Why nothing more comes from the other side.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Broken {
    /// Nothing came within the limit.
    Silent,
    /// The other side closed its end, usually because it has ended.
    Closed,
    /// Something came that is not a message.
    Garbage(String),
}

/// Writes a checkpoint piece by piece, so that it is never copied as a whole.
type WriteInto = Box<dyn FnOnce(&mut dyn Write) -> io::Result<()> + Send>;

enum Outgoing<O> {
    Message(O),
    Stream(u32, usize, WriteInto),
}

/// One end of the connection. Sends `O` and receives `I`.
pub struct Link<O, I> {
    out: Option<Sender<Outgoing<O>>>,
    input: Receiver<Result<I, Broken>>,
    threads: Vec<JoinHandle<()>>,
}

impl<O: Message, I: Message> Link<O, I> {
    /// `large` is the limit for code and checkpoints that arrive here.
    pub fn new(input: impl Read + Send + 'static, output: impl Write + Send + 'static, large: usize) -> Link<O, I> {
        let (out, to_send) = mpsc::channel();
        // Without room: until somebody takes a message, the next one is not read. So the other side
        // can never fill our memory with more than one.
        let (arrived, from_other) = mpsc::sync_channel(0);
        let thread = |name: &str, work: Box<dyn FnOnce() + Send>| {
            std::thread::Builder::new().name(name.into()).spawn(work).expect("the system can start a thread")
        };
        let threads = vec![
            thread("send", Box::new(move || send_all(output, &to_send))),
            thread(
                "receive",
                Box::new(move || {
                    let mut input = input;
                    loop {
                        let message = receive(&mut input, large);
                        let last = message.is_err();
                        if arrived.send(message).is_err() || last {
                            return;
                        }
                    }
                }),
            ),
        ];
        Link { out: Some(out), input: from_other, threads }
    }

    /// Hands a message over and returns at once. Problems show up when receiving.
    pub fn send(&self, message: O) {
        self.put(Outgoing::Message(message));
    }
    fn put(&self, outgoing: Outgoing<O>) {
        if let Some(out) = &self.out {
            let _ = out.send(outgoing); // fails only if the other side is gone
        }
    }
    /// The next message, if it comes within the limit.
    pub fn receive(&self, limit: Duration) -> Result<I, Broken> {
        match self.input.recv_timeout(limit) {
            Ok(message) => message,
            Err(RecvTimeoutError::Timeout) => Err(Broken::Silent),
            Err(RecvTimeoutError::Disconnected) => Err(Broken::Closed),
        }
    }
    /// Waits as long as it takes.
    pub fn wait(&self) -> Result<I, Broken> {
        self.input.recv().unwrap_or(Err(Broken::Closed))
    }
    /// Sends what is still waiting, then closes this side.
    pub fn finish(mut self) {
        self.out = None;
        let _ = self.threads.remove(0).join();
    }
    /// Whether both threads have ended. They do soon after the other side is gone.
    pub fn is_over(&self) -> bool {
        self.threads.iter().all(JoinHandle::is_finished)
    }
    /// Closes this side without waiting for anything.
    pub fn close(&mut self) {
        self.out = None;
        let (_, nothing) = mpsc::sync_channel(0);
        self.input = nothing; // a thread that waits to deliver something gives up
    }
}

impl<I: Message> Link<FromHost, I> {
    /// Sends a `Saved` whose checkpoint is written by `write`, exactly `bytes` long. That happens
    /// on the sending thread, so the game can go on.
    pub fn send_saved(
        &self,
        tick: u64,
        bytes: usize,
        write: impl FnOnce(&mut dyn Write) -> io::Result<()> + Send + 'static,
    ) {
        let all = move |out: &mut dyn Write| {
            out.write_all(&tick.to_le_bytes())?;
            write(out)
        };
        self.put(Outgoing::Stream(SAVED, bytes + 8, Box::new(all)));
    }
}

fn send_all<O: Message>(mut output: impl Write, to_send: &Receiver<Outgoing<O>>) {
    let mut buffer = Vec::new();
    let mut send = |outgoing: Outgoing<O>| -> io::Result<()> {
        let head = |kind: u32, bytes: usize| {
            let bytes = u32::try_from(bytes).map_err(|_| io::ErrorKind::InvalidInput)?;
            Ok::<_, io::Error>([kind.to_le_bytes(), bytes.to_le_bytes()].concat())
        };
        match outgoing {
            Outgoing::Message(message) => {
                buffer.clear();
                buffer.resize(HEAD, 0);
                let kind = message.write(&mut buffer);
                let head = head(kind, buffer.len() - HEAD)?;
                buffer[..HEAD].copy_from_slice(&head);
                output.write_all(&buffer)?;
                buffer.shrink_to(USUAL); // code was here, and may never come again
            }
            Outgoing::Stream(kind, bytes, write) => {
                output.write_all(&head(kind, bytes)?)?;
                write(&mut output)?;
            }
        }
        output.flush()
    };
    while let Ok(outgoing) = to_send.recv() {
        if send(outgoing).is_err() {
            return;
        }
    }
}

fn receive<I: Message>(input: &mut impl Read, large: usize) -> Result<I, Broken> {
    let mut head = [0; HEAD];
    input.read_exact(&mut head).map_err(|_| Broken::Closed)?;
    let [a, b, c, d, e, f, g, h] = head;
    let (kind, bytes) = (u32::from_le_bytes([a, b, c, d]), u32::from_le_bytes([e, f, g, h]) as usize);
    let limit = I::limit(kind, large).ok_or_else(|| Broken::Garbage(format!("a message of unknown kind {kind}")))?;
    if bytes > limit {
        return Err(Broken::Garbage(format!("a message of kind {kind} with {bytes} bytes, more than {limit}")));
    }
    // Space grows with what really arrives, so a wrong length costs nothing. It ends at this length, because somebody may
    // keep a checkpoint for a long time.
    let mut payload = Vec::new();
    while payload.len() < bytes {
        let more = payload.len().max(64 << 10).min(bytes - payload.len());
        payload.reserve_exact(more);
        let came = input.by_ref().take(more as u64).read_to_end(&mut payload).map_err(|_| Broken::Closed)?;
        if came < more {
            return Err(Broken::Closed);
        }
    }
    I::read(kind, payload)
        .map_err(|why| Broken::Garbage(format!("a message of kind {kind} that cannot be read: {why}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn examples() -> (Vec<ToHost>, Vec<FromHost>) {
        let limits = Limits { module: 1, memory: 2, stack: 3, rows: 4, log: 5, call: 6 };
        let settings = Settings { development: true, build: "b".into(), limits };
        let scenery = Some(Scenery { name: "town".into(), count: 9, seed: 8, open: 7.5 });
        let play = |from| ToHost::Play { settings: settings.clone(), module: [7; 32], code: vec![1, 2, 3], from };
        let log = Log { lines: vec![(Level::Warning, "careful".into()), (Level::Info, String::new())], dropped: 3 };
        let ticked = Ticked {
            tick: 1 << 40,
            micros: 12,
            physics: 13,
            commands: 3,
            refused: 9,
            refusals: vec!["no".into()],
            ended: Some(0),
            log: log.clone(),
        };
        (
            vec![
                ToHost::Compile { settings: settings.clone(), module: vec![0; 300] },
                play(From::Start(Start { seed: 5, argument: "a\nb".into(), scenery: None })),
                play(From::Start(Start { scenery: scenery.clone(), ..Start::default() })),
                play(From::Checkpoint(vec![9; 9])),
                play(From::Changed { description: vec![1], checkpoint: vec![2, 3] }),
                ToHost::Tick { inbox: vec![4; 24] },
                ToHost::Look,
                ToHost::Save,
                ToHost::Ask { question: b"who?".to_vec() },
                ToHost::Open { scenery, threads: 6, wait: true, companion: vec![1, 2], level: vec![4, 5, 6] },
                ToHost::Prepared,
                ToHost::Rows { table: 1, first: 2, count: 3 },
            ],
            vec![
                FromHost::Compiled { code: vec![5; 70_000] },
                FromHost::NotUsable { why: "old".into() },
                FromHost::Ready { notes: vec!["one".into(), "two".into()], log: log.clone(), ended: Some(1) },
                FromHost::Ticked(ticked),
                FromHost::Seen(View { tick: 4, digest: [3; 32], tables: vec![("Unit".into(), 5)], memory: 1 << 20 }),
                FromHost::Saved { tick: 77, checkpoint: vec![1; 100_000] },
                FromHost::Failed { why: "tick 3: broken".into(), log },
                FromHost::Answer { answer: vec![6; 5 << 20] },
                FromHost::Rows(Rows { tick: 9, all: 7, ids: vec![1 << 40, 3], values: vec![8; 34] }),
            ],
        )
    }
    fn payload(message: &impl Message) -> (u32, Vec<u8>) {
        let mut out = Vec::new();
        (message.write(&mut out), out)
    }

    #[test]
    fn every_message_arrives_as_it_was_sent() {
        let ((to_game, from_supervisor), (to_supervisor, from_game)) = (io::pipe().unwrap(), io::pipe().unwrap());
        let outside: Link<ToHost, FromHost> = Link::new(to_supervisor, from_supervisor, 1 << 20);
        let inside: Link<FromHost, ToHost> = Link::new(to_game, from_game, 1 << 20);
        let (questions, answers) = examples();
        for (question, answer) in questions.into_iter().zip(answers) {
            outside.send(question.clone());
            assert_eq!(inside.wait().unwrap(), question);
            inside.send(answer.clone());
            assert_eq!(outside.receive(Duration::from_secs(10)).unwrap(), answer);
        }
        inside.send_saved(8, 3, |out| out.write_all(b"abc"));
        let saved = FromHost::Saved { tick: 8, checkpoint: b"abc".to_vec() };
        assert_eq!(outside.receive(Duration::from_secs(10)).unwrap(), saved);
        inside.send(FromHost::Saved { tick: 9, checkpoint: vec![1; 700_000] });
        let Ok(FromHost::Saved { checkpoint, .. }) = outside.receive(Duration::from_secs(10)) else { panic!("lost") };
        assert!(checkpoint.capacity() < 700_100, "{} bytes for 700,000", checkpoint.capacity());
        assert_eq!(outside.receive(Duration::from_millis(1)), Err(Broken::Silent));
        inside.finish();
        assert_eq!(outside.receive(Duration::from_secs(10)), Err(Broken::Closed));
    }

    #[test]
    fn damaged_messages_are_errors() {
        for message in examples().1 {
            let (kind, good) = payload(&message);
            assert_eq!(FromHost::read(kind, good.clone()).as_ref(), Ok(&message));
            if matches!(message, FromHost::Compiled { .. } | FromHost::Saved { .. } | FromHost::Answer { .. }) {
                continue; // any bytes are fine here, whoever uses them checks them
            }
            for cut in 0..good.len() {
                assert!(FromHost::read(kind, good[..cut].to_vec()).is_err(), "{message:?} cut after {cut}");
                let mut changed = good.clone();
                changed[cut] = 0xff;
                let _ = FromHost::read(kind, changed);
            }
            assert!(FromHost::read(kind, [good.as_slice(), &[0]].concat()).is_err());
        }
    }

    #[test]
    fn only_one_message_at_a_time_takes_up_memory() {
        let (from_game, mut to_supervisor) = io::pipe().unwrap();
        let link: Link<ToHost, FromHost> = Link::new(from_game, io::sink(), 100 << 20);
        let (sent, sizes) = mpsc::channel();
        let flood = std::thread::spawn(move || {
            let head = [SAVED.to_le_bytes(), (10u32 << 20).to_le_bytes()].concat();
            while to_supervisor.write_all(&head).and_then(|()| to_supervisor.write_all(&vec![0; 10 << 20])).is_ok() {
                let _ = sent.send(());
            }
        });
        std::thread::sleep(Duration::from_millis(300));
        assert!(sizes.try_iter().count() <= 1);
        assert!(link.receive(Duration::from_secs(10)).is_ok());
        drop(link);
        flood.join().unwrap();
    }

    #[test]
    fn unknown_and_oversized_messages_are_garbage() {
        let get = |kind: u32, bytes: u32| {
            let input = [kind.to_le_bytes(), bytes.to_le_bytes()].concat();
            receive::<FromHost>(&mut input.as_slice(), 1000)
        };
        assert!(matches!(get(99, 0), Err(Broken::Garbage(_))));
        assert!(matches!(get(4, u32::MAX), Err(Broken::Garbage(_))));
        assert!(matches!(get(SAVED, 1001), Err(Broken::Garbage(_))));
        assert_eq!(get(SAVED, 1000), Err(Broken::Closed), "allowed, but nothing followed");
    }
}
