//! Runs one game, without a window for `dev run` and with one for `dev play`. Both build everything first.
//!
//! The game runs in the sandbox, exactly as it will on the computers of players. `--watch` loads the
//! module again whenever its file changes, and the game goes on with its tables. This program itself never opens a
//! window: that happens inside the sandbox, in the program that it starts as `--host`.

mod printer;
mod viewer;

use printer::Printer;
use seat::{Opening, Recording, Screen};
use serde_json::json;
use std::{
    error::Error,
    path::PathBuf,
    process::ExitCode,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant, SystemTime},
};
use supervisor::{Event, Inbox, Protect, Scenery, Setup, Start, Supervisor};
use viewer::Viewer;

const HELP: &str = "run-game <module.wasm> [options]
  --host <file>       the program that runs the game. Default: game-host, or player with a window, next to this one
  --folder <folder>   for compiled code and a copy of game-host. Default: run, next to this program
  --argument <text>   given to the game when it starts
  --seed <number>     source of all randomness
  --ticks <number>    end after so many ticks. 0: never. Default: 300
  --fast              do not wait between ticks
  --watch             load the module again when its file changes
  --development       compile with checks that name the line of an endless loop
  --unprotected       without the sandbox. Only for your own game
  --attached          end when standard input closes, so also when the starting program ends
  --json              one JSON object for each line
  --input <file>      what the players do, and how the game begins. Written with --record
  --record <file>     write down what the players do
  --scenery <name>    what stands around the game. Default: nothing, or floor with a window
  --count <number>    how many objects it has. Default: as many as that scenery likes
  --open <metres>     how much room it leaves in the middle. Default: 60

With a window:
  --window            opens one for a person
  --away <w>x<h>      opens one outside of every monitor, for tests. It never takes the focus
  --rate <number>     at most so many pictures in a second. Default: as many as the monitor wants
  --silent            without sound
  --taps              press a key now and then, and say how soon it had an effect in a picture
  --whole             begin without a frame, in the size of the monitor
  --backend <name>    dx12, vulkan or warp. Default: dx12
  --report <file>     write down what happens to the window";

struct Options {
    content: Option<PathBuf>,
    warm: bool,
    graphics: Option<String>,
    module: PathBuf,
    level: Vec<u8>,
    host: PathBuf,
    folder: PathBuf,
    start: Start,
    ticks: u64,
    fast: bool,
    watch: bool,
    development: bool,
    protect: Protect,
    attached: bool,
    json: bool,
    input: Option<Recording>,
    record: Option<PathBuf>,
    scenery: Scenery,
    screen: Option<Screen>,
    rate: u32,
    silent: bool,
    taps: bool,
    whole: bool,
    backend: String,
    report: Option<PathBuf>,
}

fn options() -> Result<Options, Box<dyn Error>> {
    let here = std::env::current_exe()?;
    let mut o = Options {
        module: PathBuf::new(),
        content: None,
        warm: false,
        graphics: None,
        level: Vec::new(),
        host: PathBuf::new(),
        folder: here.with_file_name("run"),
        start: Start::default(),
        ticks: 300,
        fast: false,
        watch: false,
        development: false,
        protect: Protect::FullyAndLeaveNothing,
        attached: false,
        json: false,
        input: None,
        record: None,
        scenery: Scenery { open: 60.0, ..Scenery::default() },
        screen: None,
        rate: 0,
        silent: false,
        taps: false,
        whole: false,
        backend: "dx12".into(),
        report: None,
    };
    let mut args = std::env::args().skip(1);
    while let Some(name) = args.next() {
        let mut value = || args.next().ok_or(format!("{name} needs a value"));
        match name.as_str() {
            "--content" => o.content = Some(value()?.into()),
            "--prepare-for" => o.graphics = Some(value()?),
            "--warm" => o.warm = true,
            "--level" => o.level = supervisor::level_file(std::path::Path::new(&value()?))?,
            "--host" => o.host = value()?.into(),
            "--folder" => o.folder = value()?.into(),
            "--argument" => o.start.argument = value()?,
            "--seed" => o.start.seed = value()?.parse()?,
            "--ticks" => o.ticks = value()?.parse()?,
            "--fast" => o.fast = true,
            "--watch" => o.watch = true,
            "--development" => o.development = true,
            "--unprotected" => o.protect = Protect::Not,
            "--attached" => o.attached = true,
            "--json" => o.json = true,
            "--input" => {
                let path = value()?;
                let text = std::fs::read_to_string(&path).map_err(|e| format!("cannot read {path}: {e}"))?;
                o.input = Some(Recording::from_text(&text).map_err(|e| format!("{path}: {e}"))?);
            }
            "--record" => o.record = Some(value()?.into()),
            "--scenery" => o.scenery.name = value()?,
            "--count" => o.scenery.count = value()?.parse()?,
            "--open" => o.scenery.open = value()?.parse()?,
            "--window" => o.screen = Some(Screen::Window(None)),
            "--away" => {
                let size = value()?;
                let sides = size.split_once('x').and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)));
                let (width, height) = sides.ok_or(format!("'{size}' is not a size. For example: 1280x720"))?;
                o.screen = Some(Screen::Away(width, height));
            }
            "--rate" => o.rate = value()?.parse()?,
            "--silent" => o.silent = true,
            "--taps" => o.taps = true,
            "--whole" => o.whole = true,
            "--backend" => o.backend = value()?,
            "--report" => o.report = Some(value()?.into()),
            other if !other.starts_with('-') && o.module.as_os_str().is_empty() => o.module = other.into(),
            other => return Err(format!("unknown option {other}\n\n{HELP}").into()),
        }
    }
    if o.module.as_os_str().is_empty() {
        return Err(HELP.into());
    }
    if o.host.as_os_str().is_empty() {
        let host = if o.screen.is_some() { "player" } else { "game-host" };
        o.host = here.with_file_name(format!("{host}{}", std::env::consts::EXE_SUFFIX));
    }
    if o.scenery.name.is_empty() && o.screen.is_some() {
        o.scenery.name = "floor".into();
    }
    o.scenery.seed = o.start.seed as u32;
    o.start.scenery = Some(o.scenery.clone()).filter(|s| !s.name.is_empty() && s.name != "none");
    // Whoever plays something again wants the same beginning.
    if let Some(input) = &o.input {
        o.start = input.start.clone();
    }
    Ok(o)
}

/// Notices when the file of the module has changed and is complete.
struct Watch {
    path: PathBuf,
    seen: Option<SystemTime>,
    looked: Instant,
}
impl Watch {
    fn changed(&mut self) -> Option<Vec<u8>> {
        if self.looked.elapsed() < Duration::from_millis(50) {
            return None;
        }
        self.looked = Instant::now();
        // While Cargo replaces the file, it is missing or cannot be read. The next look is soon.
        let time = std::fs::metadata(&self.path).and_then(|m| m.modified()).ok()?;
        if self.seen == Some(time) {
            return None;
        }
        let module = std::fs::read(&self.path).ok()?;
        self.seen = Some(time);
        Some(module)
    }
}

/// Becomes true when standard input closes.
fn left_alone() -> Arc<AtomicBool> {
    let alone = Arc::new(AtomicBool::new(false));
    let set = alone.clone();
    std::thread::spawn(move || {
        let _ = std::io::copy(&mut std::io::stdin(), &mut std::io::sink());
        set.store(true, Ordering::Relaxed);
    });
    alone
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::from(2)
        }
    }
}

/// Exit code 0 if the game never failed, 1 if it did.
fn run() -> Result<ExitCode, Box<dyn Error>> {
    let o = options()?;
    let out = Printer { json: o.json };
    let alone = if o.attached { left_alone() } else { Arc::default() };
    let mut setup = Setup::new(&o.host, &o.folder);
    setup.protect = o.protect;
    setup.development = o.development;
    let mut watch = Watch { path: o.module.clone(), seen: None, looked: Instant::now() - Duration::from_secs(1) };
    let module = watch.changed().ok_or(format!("cannot read {}", o.module.display()))?;
    let name = if let Some(path) = &o.content {
        if o.watch || o.protect == Protect::Not {
            return Err("installed games require protection".into());
        }
        setup.protect = Protect::Fully;
        let (id, level) = supervisor::installed_level(path, &module)?;
        setup.level = level;
        id
    } else {
        setup.level = o.level.clone();
        o.module.file_stem().unwrap_or_default().to_string_lossy().into_owned()
    };
    let mut viewer = o.screen.map(|screen| {
        Viewer::new(
            Opening {
                rate: o.rate,
                sound: !o.silent,
                ..Opening::new(if o.content.is_some() { "Rubrix Engine" } else { &name }, &o.backend, screen)
            },
            o.whole,
            o.report.as_deref(),
        )
    });
    if let Some(viewer) = &viewer {
        viewer.prepare(&mut setup);
    }
    if o.graphics.is_some() {
        setup.prepare = Some(b"dx12".to_vec());
        setup.besides = 1 << 30;
        setup.protect = Protect::Fully;
    }
    let supervisor = Supervisor::new(setup)?;
    if o.warm {
        let compiled = supervisor.warm(module)?;
        if let Some(id) = &o.graphics {
            supervisor.warm_graphics(id)?;
        }
        println!("{}", json!({"compiled":compiled}));
        return Ok(ExitCode::SUCCESS);
    }

    let began = Instant::now();
    let mut game = match supervisor.start(&name, module, o.start.clone()) {
        Ok(game) => game,
        Err(why) => {
            out.failed("failed", &format!("{name} does not start"), &why);
            return Ok(ExitCode::FAILURE);
        }
    };
    out.loaded("ready", &format!("{name} is running"), game.loading(), 0, began.elapsed());

    let mut recording = Recording::new(o.start.clone());
    let mut times = Vec::new();
    let (mut failures, mut waiting) = (0u32, false);
    let mut next = Instant::now();
    while (o.ticks == 0 || times.len() < o.ticks as usize) && !alone.load(Ordering::Relaxed) {
        if o.watch
            && let Some(module) = watch.changed()
        {
            let began = Instant::now();
            match game.change(module) {
                Ok(_) => {
                    waiting = false;
                    let tick = game.current_tick();
                    out.loaded("changed", "new version is running", game.loading(), tick, began.elapsed());
                }
                Err(why) => {
                    failures += 1;
                    out.failed("refused", "the new version does not work, the old one goes on", &why);
                }
            }
        }
        if waiting {
            std::thread::sleep(Duration::from_millis(20));
            continue;
        }
        let mut inbox = Inbox::new();
        let tick = game.current_tick() + 1;
        let mut input = None;
        if let Some(viewer) = &mut viewer {
            input = viewer.now(&mut game, &out);
            if viewer.closed() {
                break;
            }
        }
        // A recording takes the place of the person.
        if let Some(played) = &o.input {
            played.fill(tick, &mut inbox);
            if let (Some(viewer), Some(input)) = (&viewer, played.at(tick, seat::PLAYER)) {
                viewer.look(&mut game, [input.axes[2], input.axes[3]]);
            }
        } else if let Some(input) = input {
            inbox.input(input);
            if o.record.is_some() {
                recording.add(tick, input);
            }
        }
        match game.tick(&inbox) {
            Ok(Event::Ticked(t)) => {
                // Indefinite player sessions only retain the first ten minutes of timing samples.
                if o.ticks != 0 || times.len() < 36000 {
                    times.push(f64::from(t.micros) / 1e3);
                }
                out.log(t.tick, &t.log);
                for why in &t.refusals {
                    out.say("command", &format!("warning a command was refused: {why}"), json!({ "tick": t.tick }));
                }
                if let Some(code) = t.ended {
                    out.say("ended", &format!("the game ended itself with code {code}"), json!({ "code": code }));
                    break;
                }
            }
            Ok(Event::Restarted { why, tick }) => {
                failures += 1;
                recording.go_back(tick);
                out.failed("restarted", &format!("the game failed and continues after tick {tick}"), &why);
            }
            Err(gave_up) => {
                failures += 1;
                out.failed("gave up", &format!("the game failed {} times in a row", gave_up.failures), &gave_up.last);
                if !o.watch {
                    break;
                }
                out.say("waiting", "waiting for a new version", json!({}));
                waiting = true;
            }
        }
        if !o.fast {
            next += Duration::from_secs(1) / game.ticks_per_second();
            match next.checked_duration_since(Instant::now()) {
                Some(rest) => {
                    // Keys do not wait for ticks.
                    let part = rest.mul_f64((tick as f64 * 0.618) % 1.0);
                    std::thread::sleep(part);
                    if let Some(viewer) = viewer.as_ref().filter(|_| o.taps && tick.is_multiple_of(10)) {
                        viewer.press(&mut game, if tick.is_multiple_of(20) { seat::FORWARD } else { 0 });
                    }
                    std::thread::sleep(next.saturating_duration_since(Instant::now()));
                }
                None => next = Instant::now(), // never hurry to catch up
            }
        }
    }
    let seen = viewer.map(|mut viewer| viewer.end(&mut game, &out));
    out.summary(&mut game, &mut times, failures, seen);
    if let Some(path) = &o.record {
        std::fs::write(path, recording.to_text()).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    }
    Ok(if failures == 0 { ExitCode::SUCCESS } else { ExitCode::FAILURE })
}
