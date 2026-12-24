//! Dedicated host and trusted relay for clients. Neither opens a window itself.
//! Each room and each client runs in a separate restricted process.
mod authority;
mod proxy;
mod visitor;

use seat::{Opening, Recording, Screen};
use serde_json::json;
use std::{
    net::SocketAddr,
    path::PathBuf,
    process::ExitCode,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
    time::{Duration, Instant},
};
use supervisor::{Running, Scenery, Setup, Start, Supervisor, relay};
use transport::{Network, Peer};
type Error = Box<dyn std::error::Error + Send + Sync>;
type Result<T> = std::result::Result<T, Error>;
const LIMIT: Duration = Duration::from_secs(2);

struct Session {
    net: Network,
    module: Vec<u8>,
    level: Vec<u8>,
    hash: [u8; 32],
    start: Start,
    folder: PathBuf,
    host: PathBuf,
    player: PathBuf,
    listen: SocketAddr,
    join: Option<String>,
    room: u16,
    rooms: u16,
    players: usize,
    capacity: usize,
    identity: Option<String>,
    ticks: u64,
    screen: Option<Screen>,
    backend: String,
    silent: bool,
    rate: u32,
    taps: bool,
    capture: Option<PathBuf>,
    recording: Option<Recording>,
    lag: u32,
    jitter: u32,
    loss: u32,
    pause: u64,
    stop: Arc<AtomicBool>,
    ready: Option<PathBuf>,
    /// Say every line of the game, and once a second how things are. For an editor that shows them.
    follow: bool,
    // Measurement only. Protocol clocks do not read this array.
    server_ticks: [AtomicU32; 64],
}
impl Session {
    fn parse() -> Result<Self> {
        let mut args = std::env::args().skip(1);
        let file = args.next().ok_or("session <game.wasm> [--listen IP:port | --join IP:port#fingerprint]")?;
        let module = std::fs::read(file)?;
        let here = std::env::current_exe()?;
        let exe = |name: &str| here.with_file_name(format!("{name}{}", std::env::consts::EXE_SUFFIX));
        let mut s = Self {
            net: Network::new()?,
            hash: *blake3::hash(&module).as_bytes(),
            module,
            level: Vec::new(),
            start: Start::default(),
            folder: here.with_file_name("run"),
            host: exe("game-host"),
            player: exe("player"),
            listen: "127.0.0.1:0".parse()?,
            join: None,
            room: 1,
            rooms: 1,
            players: 0,
            capacity: network::PLAYERS,
            identity: None,
            ticks: 0,
            screen: None,
            backend: "dx12".into(),
            silent: false,
            rate: 0,
            taps: false,
            capture: None,
            recording: None,
            lag: 0,
            jitter: 0,
            loss: 0,
            pause: 0,
            stop: Arc::new(AtomicBool::new(false)),
            ready: None,
            follow: false,
            server_ticks: std::array::from_fn(|_| AtomicU32::new(0)),
        };
        let mut scenery = Scenery { open: 60., ..Scenery::default() };
        while let Some(flag) = args.next() {
            let mut value = || args.next().ok_or_else(|| format!("{flag} needs a value"));
            match flag.as_str() {
                "--capacity" => s.capacity = value()?.parse()?,
                "--content" => {
                    let (id, level) = supervisor::installed_level(std::path::Path::new(&value()?), &s.module)?;
                    s.level = level;
                    s.identity = Some(id);
                }
                "--level" => s.level = supervisor::level_file(std::path::Path::new(&value()?))?,
                "--folder" => s.folder = value()?.into(),
                "--host" => s.host = value()?.into(),
                "--player" => s.player = value()?.into(),
                "--listen" => s.listen = value()?.parse()?,
                "--join" => s.join = Some(value()?),
                "--room" => s.room = value()?.parse()?,
                "--rooms" => s.rooms = value()?.parse()?,
                "--players" => s.players = value()?.parse()?,
                "--ticks" => s.ticks = value()?.parse()?,
                "--seed" => s.start.seed = value()?.parse()?,
                "--argument" => s.start.argument = value()?,
                "--scenery" => scenery.name = value()?,
                "--count" => scenery.count = value()?.parse()?,
                "--open" => scenery.open = value()?.parse()?,
                "--window" => s.screen = Some(Screen::Window(None)),
                "--away" => {
                    let v = value()?;
                    let (w, h) = v.split_once('x').ok_or("expected WxH")?;
                    s.screen = Some(Screen::Away(w.parse()?, h.parse()?));
                }
                "--backend" => s.backend = value()?,
                "--rate" => s.rate = value()?.parse()?,
                "--silent" => s.silent = true,
                "--taps" => s.taps = true,
                "--follow" => s.follow = true,
                "--capture" => {
                    s.capture = Some(value()?.into());
                    s.screen = Some(Screen::Asked(1280, 720));
                }
                "--input" => s.recording = Some(Recording::from_text(&std::fs::read_to_string(value()?)?)?),
                "--ready" => s.ready = Some(value()?.into()),
                "--lag" => s.lag = value()?.parse()?,
                "--jitter" => s.jitter = value()?.parse()?,
                "--loss" => s.loss = value()?.parse()?,
                "--pause" => s.pause = value()?.parse()?,
                "--attached" => {
                    let stop = s.stop.clone();
                    std::thread::spawn(move || {
                        let _ = std::io::copy(&mut std::io::stdin(), &mut std::io::sink());
                        stop.store(true, Ordering::Relaxed);
                    });
                }
                _ => return Err(format!("unknown option {flag}").into()),
            }
        }
        if !(1..=64).contains(&s.rooms)
            || !(1..=64).contains(&s.room)
            || !(1..=network::PLAYERS).contains(&s.capacity)
            || s.players > network::PLAYERS
            || s.loss > 90
            || s.lag > 1000
            || s.jitter > 500
        {
            return Err("expected 1..64 rooms, at most 64 simulated players, loss 0..90%, RTT up to 1000 ms, jitter up to 500 ms".into());
        }
        if s.taps && (!matches!(s.screen, Some(Screen::Away(..))) || s.recording.is_some()) {
            return Err("key timing requires --away without a recording".into());
        }
        if s.pause > 30 {
            return Err("disconnection test must be at most 30 s".into());
        }
        if s.capture.is_some() && (s.ticks == 0 || !matches!(s.screen, Some(Screen::Asked(..)))) {
            return Err("capture needs --ticks and no window".into());
        }
        if !s.level.is_empty() {
            let mut identity = blake3::Hasher::new();
            identity
                .update(&s.hash)
                .update(blake3::hash(&s.level).as_bytes())
                .update(&s.start.seed.to_le_bytes())
                .update(s.start.argument.as_bytes());
            s.hash = *identity.finalize().as_bytes();
        }
        scenery.seed = s.start.seed as u32;
        s.start.scenery = Some(scenery).filter(|sc| !sc.name.is_empty() && sc.name != "none");
        Ok(s)
    }
    fn running(&self) -> bool {
        !self.stop.load(Ordering::Relaxed)
    }
    fn game(&self, screen: Option<Screen>, tag: &str) -> Result<Running> {
        let mut setup = Setup::new(if screen.is_some() { &self.player } else { &self.host }, &self.folder);
        setup.threads = 1;
        setup.level = self.level.clone();
        if let Some(screen) = screen {
            let mut opening = Opening::new("Rubrix Engine", self.backend.clone(), screen);
            opening.sound = !self.silent && matches!(screen, Screen::Window(_));
            opening.rate = self.rate;
            opening.look = [0., -0.18];
            setup.opening = opening.to_bytes();
            setup.prepare = (self.backend != "warp").then(|| self.backend.as_bytes().to_vec());
            setup.besides = 1 << 30;
        }
        let name = match &self.identity {
            Some(id) => format!("{id}-{tag}"),
            None => format!("{}-{tag}", blake3::hash(&self.module).to_hex()),
        };
        Ok(Supervisor::new(setup)?.start(&name, self.module.clone(), self.start.clone())?)
    }
    fn run(&self) -> Result<()> {
        if let Some(invite) = &self.join {
            return visitor::play(self, invite, self.room, 0);
        }
        let (host, doors) = self.net.listen(self.listen, self.hash, self.rooms)?;
        let mut address = host.address;
        if address.ip().is_unspecified() {
            address.set_ip("127.0.0.1".parse()?);
        }
        let invite = format!("{}#{}", address, host.fingerprint);
        let mut rooms = Vec::new();
        for (i, door) in doors.into_iter().enumerate() {
            rooms.push((door, self.game(None, &format!("room-{}", i + 1))?));
        }
        if let Some(path) = &self.ready {
            std::fs::write(path, &invite)?;
        }
        println!("{}", json!({"invite":invite,"rooms":self.rooms,"ticks":self.ticks}));
        std::thread::scope(|scope| {
            let mut hosts = Vec::new();
            for (i, (door, game)) in rooms.into_iter().enumerate() {
                hosts.push(scope.spawn(move || {
                    let result = authority::serve(self, game, door, i + 1);
                    if self.rooms == 1 {
                        self.stop.store(true, Ordering::Relaxed);
                    }
                    result
                }));
            }
            let mut clients = Vec::new();
            let local = &invite;
            for i in 1..=self.players {
                let room = ((i - 1) % usize::from(self.rooms) + 1) as u16;
                clients.push(scope.spawn(move || visitor::play(self, local, room, i)));
            }
            let mut result = Ok(());
            if self.screen.is_some() {
                result = visitor::play(self, local, self.room, 0);
                self.stop.store(true, Ordering::Relaxed);
            }
            for thread in hosts {
                if let Err(e) = thread.join().map_err(|_| "room thread failed")? {
                    result = Err(e);
                }
            }
            self.stop.store(true, Ordering::Relaxed);
            for thread in clients {
                if let Err(e) = thread.join().map_err(|_| "client thread failed")? {
                    result = Err(e);
                }
            }
            result
        })
    }
}

/// A late tick never causes an unlimited catch-up loop.
struct Pace {
    next: Instant,
    period: Duration,
}
impl Pace {
    fn new(hz: u32) -> Self {
        Self { next: Instant::now(), period: Duration::from_secs(1) / hz }
    }
    fn wait(&mut self) {
        self.next += self.period;
        let now = Instant::now();
        if self.next + 4 * self.period < now {
            self.next = now;
        }
        if self.next > now {
            std::thread::sleep(self.next - now);
        }
    }
}
fn incoming(peer: &mut Peer, out: &mut Vec<u8>, server: bool) {
    let limit = if server { 16 } else { 256 };
    let mut budget = if server { 4096 } else { 262144 };
    for _ in 0..limit {
        let Some(p) = peer.receive() else { break };
        if p.data.len() > budget || (server && p.data.len() > 128) {
            peer.close();
            break;
        }
        budget -= p.data.len();
        relay::push(out, peer.player, if p.reliable { relay::STREAM } else { relay::DATAGRAM }, &p.data);
    }
}
fn route(peer: &Peer, lane: u8, data: &[u8]) {
    if lane == relay::REJECT {
        peer.close();
    } else if matches!(lane, relay::STREAM | relay::DATAGRAM) {
        peer.send(lane == relay::STREAM, data);
    }
}
fn main() -> ExitCode {
    match Session::parse().and_then(|s| s.run()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("multiplayer: {e}");
            ExitCode::FAILURE
        }
    }
}
