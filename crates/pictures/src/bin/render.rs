//! Draws a scene or a game into files and says how long it took. Started by `dev render`, which builds it first.
//! Never opens a window.

use std::error::Error;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};

use glam::Vec3;
use gpu::Backend;
use import::{Model, Part};
use pictures::imported;
use player::{MOST_PIXELS, Show};
use renderer::{Camera, Detail};
use scenes::{Picture, Pixels, Session, Set, Times, Wish};
use seat::{Opening, PLAYER, Recording, Screen};
use serde_json::{Map, Value, json};
use supervisor::{Inbox, Scenery, Start, Supervisor};

const HELP: &str = "render <scene, model.glb or game.wasm> [options]
  --backend <name>   dx12, vulkan or warp. Default: dx12
  --size <w>x<h>     pixels of the picture. Default: 1280x720
  --count <n>        number of objects, for scenes that can have more or fewer
  --seed <n>         source of all randomness. Default: 1
  --frames <n>       frames to draw and to measure. Default: 120, with warp 3
  --pace <ms>        a new frame begins every so many milliseconds, as in a game. Default: as fast as possible
  --series <n>       keep so many frames, spread over the whole time, as <out>-01.png and so on. Default: the last one
  --from <seconds>   where the camera is on its way when the first frame is drawn. Default: 0
  --eye <x,y,z>      a camera that stands still here, in metres
  --look <x,y,z>     and looks there. Default: the middle
  --detail <pixels>  how wrong a distant level of detail may look. Default: 1
  --turn <degrees>   for models: from which side. Default: 30
  --out <file.png>   where the picture goes. Default: <scene>.png
  --json             one JSON object instead of text
  --intervals        include frame completion intervals in JSON (single final picture only)

Only for games:
  --argument <text>  given to the game when it starts
  --input <file>     what the players do, and how the game begins. Written by `dev play --record`
  --ticks <n>        ticks before the first frame. Default: 60
  --every <n>        a tick before every n-th frame. Default: 2, so 30 ticks for 60 frames
  --scenery <scene>  what stands around the game, or none. Default: floor
  --open <metres>    how much room it leaves in the middle. Default: 60
  --again            start it twice and measure the second time, as on a computer that has played it before
  --host <file>      the program player. Default: next to this program
  --folder <folder>  for compiled code and a copy of player. Default: run-pictures, next to this program";

struct Options {
    /// A scene, a model or a game.
    what: String,
    level: Vec<u8>,
    camera: Option<u64>,
    backend: Backend,
    size: Pixels,
    wish: Wish,
    frames: Option<usize>,
    pace: f64,
    series: Option<usize>,
    from: f32,
    eye: Option<Vec3>,
    look: Vec3,
    detail: Detail,
    turn: f32,
    out: PathBuf,
    json: bool,
    intervals: bool,
    argument: String,
    input: Recording,
    ticks: u64,
    every: usize,
    scenery: String,
    again: bool,
    host: PathBuf,
    folder: PathBuf,
}

fn options() -> Result<Options, Box<dyn Error>> {
    let here = std::env::current_exe()?;
    let mut o = Options {
        what: String::new(),
        level: Vec::new(),
        camera: None,
        backend: Backend::Dx12,
        size: (1280, 720),
        wish: Wish { open: 60.0, ..Wish::default() },
        frames: None,
        pace: 0.0,
        series: None,
        from: 0.0,
        eye: None,
        look: Vec3::ZERO,
        detail: Detail::default(),
        turn: 30.0,
        out: PathBuf::new(),
        json: false,
        intervals: false,
        argument: String::new(),
        input: Recording::default(),
        ticks: 60,
        every: 2,
        scenery: "floor".into(),
        again: false,
        host: here.with_file_name(format!("player{}", std::env::consts::EXE_SUFFIX)),
        folder: here.with_file_name("run-pictures"),
    };
    let mut args = std::env::args().skip(1);
    while let Some(name) = args.next() {
        let mut value = || args.next().ok_or(format!("{name} needs a value"));
        match name.as_str() {
            "--backend" => o.backend = value()?.parse()?,
            "--size" => o.size = size(&value()?)?,
            "--count" => o.wish.count = Some(value()?.parse()?),
            "--seed" => o.wish.seed = value()?.parse()?,
            "--frames" => o.frames = Some(value()?.parse()?),
            "--pace" => o.pace = value()?.parse()?,
            "--series" => o.series = Some(value()?.parse()?),
            "--from" => o.from = value()?.parse()?,
            "--eye" => o.eye = Some(place(&value()?)?),
            "--look" => o.look = place(&value()?)?,
            "--detail" => o.detail.error = value()?.parse()?,
            "--turn" => o.turn = value()?.parse()?,
            "--out" => o.out = value()?.into(),
            "--json" => o.json = true,
            "--intervals" => o.intervals = true,
            "--argument" => o.argument = value()?,
            "--open" => o.wish.open = value()?.parse()?,
            "--input" => {
                let path = value()?;
                let text = std::fs::read_to_string(&path).map_err(|e| format!("cannot read {path}: {e}"))?;
                o.input = Recording::from_text(&text).map_err(|e| format!("{path}: {e}"))?;
                let Start { seed, argument, scenery } = o.input.start.clone();
                (o.wish.seed, o.argument) = (seed as u32, argument);
                if let Some(Scenery { name, count, seed, open }) = scenery {
                    (o.scenery, o.wish.seed, o.wish.open) = (name, seed, open);
                    o.wish.count = (count != 0).then_some(count as usize);
                }
            }
            "--ticks" => o.ticks = value()?.parse()?,
            "--every" => o.every = value()?.parse()?,
            "--scenery" => o.scenery = value()?,
            "--again" => o.again = true,
            "--level" => o.level = supervisor::level_file(Path::new(&value()?))?,
            "--camera" => o.camera = Some(value()?.parse()?),
            "--host" => o.host = value()?.into(),
            "--folder" => o.folder = value()?.into(),
            other if !other.starts_with('-') && o.what.is_empty() => o.what = other.into(),
            other => return Err(format!("unknown option {other}\n\n{HELP}").into()),
        }
    }
    let known = |scene: &str| pictures::names().any(|(name, _)| name == scene);
    let all = || pictures::names().map(|(name, what)| format!("\n  {name:12} {what}")).collect::<String>();
    if !o.is(&["level"]) && !o.is_model() && !o.is_game() && !known(&o.what) {
        return Err(format!("{HELP}\n\nThere is no scene '{}'. There are:{}", o.what, all()).into());
    }
    if o.scenery != "none" && !known(&o.scenery) {
        return Err(format!("There is no scene '{}'. There are:{}", o.scenery, all()).into());
    }
    if o.intervals && (!o.json || o.series.is_some() || o.frames() > 100_000) {
        return Err("use --intervals with --json, no --series and at most 100000 frames".into());
    }
    if o.every == 0 || !(1..=o.frames()).contains(&o.series.unwrap_or(1)) {
        return Err(
            format!("impossible: a tick every {} frames, or {:?} of {} frames", o.every, o.series, o.frames()).into()
        );
    }
    if o.is_game() && o.size.0 * o.size.1 > MOST_PIXELS {
        return Err(format!("a picture of a game can have {} million pixels at most", MOST_PIXELS >> 20).into());
    }
    if o.out.as_os_str().is_empty() {
        o.out = format!("{}.png", o.name()).into();
    }
    Ok(o)
}

impl Options {
    fn is(&self, kinds: &[&str]) -> bool {
        let kind = Path::new(&self.what).extension().unwrap_or_default();
        kinds.iter().any(|k| kind.eq_ignore_ascii_case(k))
    }
    /// A file instead of a scene of ours.
    fn is_model(&self) -> bool {
        self.is(&["glb", "gltf"])
    }
    fn is_game(&self) -> bool {
        self.is(&["wasm"])
    }

    /// Its name, without the folders of this computer.
    fn name(&self) -> String {
        let stem = Path::new(&self.what).file_stem().filter(|_| self.is_model() || self.is_game());
        stem.map_or(self.what.clone(), |n| n.to_string_lossy().into())
    }

    /// Source of randomness for a game. A recording knows it exactly.
    fn seed(&self) -> u64 {
        if self.input == Recording::default() { self.wish.seed.into() } else { self.input.start.seed }
    }

    fn frames(&self) -> usize {
        self.frames.unwrap_or(if self.backend == Backend::Warp { 3 } else { 120 }).max(1)
    }

    /// Where the picture after this frame goes, if it is one of those to keep.
    fn file(&self, frame: usize) -> Option<PathBuf> {
        let Some(series) = self.series else { return (frame + 1 == self.frames()).then(|| self.out.clone()) };
        let kept = |frames: usize| frames * series / self.frames();
        let stem = self.out.file_stem().unwrap_or_default().to_string_lossy();
        (kept(frame + 1) > kept(frame)).then(|| self.out.with_file_name(format!("{stem}-{:02}.png", kept(frame + 1))))
    }
}

/// Everything that was measured, and lines for people that say more about it.
type Facts = (Map<String, Value>, Vec<String>);

/// Something that can be drawn again and again.
trait Subject {
    fn frame(&mut self, number: usize) -> Result<(), Box<dyn Error>>;
    fn picture(&mut self) -> Result<Picture, Box<dyn Error>>;
    fn facts(&mut self) -> Result<Facts, Box<dyn Error>>;
}

/// A scene or a model, in this process.
struct Scene<'a> {
    o: &'a Options,
    session: Session,
    set: Set,
    model: Option<Model>,
}

impl Scene<'_> {
    fn open(o: &Options, clock: Instant) -> Result<Scene<'_>, Box<dyn Error>> {
        let card = gpu::Settings::new(o.backend);
        let (mut session, (mut set, model)) = Session::open_while(&card, o.size, o.detail, clock, || {
            if o.is(&["level"]) {
                let data =
                    supervisor::level_file(Path::new(&o.what)).map_err(|e| renderer::Error::Refused(e.to_string()))?;
                let level = level_format::Level::read(&data).map_err(renderer::Error::Refused)?;
                scenes::authored(level, o.camera).map(|set| (set, None))
            } else if o.is_model() {
                imported::model(Path::new(&o.what), o.turn, &o.wish).map(|(set, model)| (set, Some(model)))
            } else {
                pictures::build(&o.what, &o.wish).map(|set| (set, None))
            }
        })?;
        session.load(&mut set.scene)?;
        Ok(Scene { o, session, set, model })
    }
}

impl Subject for Scene<'_> {
    fn frame(&mut self, number: usize) -> Result<(), Box<dyn Error>> {
        let camera = match self.o.eye {
            Some(eye) => {
                let [eye, look] = [eye, self.o.look].map(|p| self.o.wish.at(p.x, p.y, p.z));
                Camera::new(eye).looking_at(look)
            }
            None => (self.set.camera)(self.o.from + number as f32 / 60.0),
        };
        self.session.draw(&mut self.set.scene, camera)?;
        Ok(())
    }
    fn picture(&mut self) -> Result<Picture, Box<dyn Error>> {
        Ok(self.session.picture()?)
    }
    fn facts(&mut self) -> Result<Facts, Box<dyn Error>> {
        let mut facts = self.session.facts(&self.set.scene)?;
        let (model, lines) = self.model.as_ref().map(about).unwrap_or_default();
        facts.insert("model".into(), model);
        Ok((facts, lines))
    }
}

/// A game in the sandbox, drawn in there.
struct Game<'a> {
    o: &'a Options,
    show: Show,
    /// Everything a frame needs from the processor: a tick if it is time for one, messages, and drawing.
    on_cpu: Times,
    /// The part of it inside the game.
    on_tick: Times,
}

impl Game<'_> {
    fn open(o: &Options, clock: Instant) -> Result<Game<'_>, Box<dyn Error>> {
        let module = std::fs::read(&o.what).map_err(|e| format!("cannot read {}: {e}", o.what))?;
        let opening = Opening {
            rate: 0,
            detail: [o.detail.error, o.detail.smallest],
            camera: o.eye.map(|eye| [eye.x, eye.y, eye.z, o.look.x, o.look.y, o.look.z]),
            ..Opening::new(o.name(), o.backend.name(), Screen::Asked(o.size.0, o.size.1))
        };
        let mut setup = player::setup(&o.host, &o.folder, &opening);
        setup.level = o.level.clone();
        let supervisor = Supervisor::new(setup)?;
        let around = Scenery {
            name: o.scenery.clone(),
            count: o.wish.count.unwrap_or(0) as u32,
            seed: o.wish.seed,
            open: o.wish.open,
        };
        let scenery = Some(around).filter(|s| s.name != "none");
        let start = Start { seed: o.seed(), argument: o.argument.clone(), scenery };
        let show = Show::open(&supervisor, &o.name(), module.clone(), start, &opening, clock)?;
        let mut game = Game { o, show, on_cpu: Times::default(), on_tick: Times::default() };
        for _ in 0..o.ticks {
            game.tick()?;
        }
        if o.again {
            // The driver of the card keeps what it compiled for each game. After this frame it has seen everything.
            game.show.draw(1.0)?;
            game.show.start_again(module)?;
        }
        Ok(game)
    }

    /// One tick with what the players do in it. Returns how long it took inside the game.
    fn tick(&mut self) -> Result<Duration, Box<dyn Error>> {
        let tick = self.show.running().current_tick() + 1;
        let mut inbox = Inbox::new();
        self.o.input.fill(tick, &mut inbox);
        if let Some(input) = self.o.input.at(tick, PLAYER) {
            self.show.look([input.axes[2], input.axes[3]]);
        }
        let ticked = self.show.tick(&inbox)?;
        going_on(&ticked)?;
        Ok(Duration::from_micros(ticked.micros.into()))
    }
}

/// A game that is over cannot be drawn any more.
fn going_on(ticked: &supervisor::Ticked) -> Result<(), String> {
    match ticked.ended {
        Some(code) => Err(format!("the game ended itself in tick {} with code {code}", ticked.tick)),
        None => Ok(()),
    }
}

impl Subject for Game<'_> {
    fn frame(&mut self, number: usize) -> Result<(), Box<dyn Error>> {
        let began = Instant::now();
        let every = self.o.every;
        if number.is_multiple_of(every) {
            let took = self.tick()?;
            self.on_tick.add(took);
        }
        let waited = self.show.draw((number % every + 1) as f32 / every as f32)?;
        self.on_cpu.add(began.elapsed().saturating_sub(waited));
        Ok(())
    }
    fn picture(&mut self) -> Result<Picture, Box<dyn Error>> {
        Ok(self.show.picture()?)
    }
    fn facts(&mut self) -> Result<Facts, Box<dyn Error>> {
        let mut facts = self.show.facts(false)?;
        facts.insert("cpu_ms".into(), self.on_cpu.facts());
        facts.insert("scenery".into(), self.o.scenery.as_str().into());
        let running = self.show.running();
        let loading = running.loading();
        let whole = |time: Duration| (time.as_secs_f64() * 1e3).round();
        let (compiled, prepared) = (loading.compiled.map(whole), loading.prepared.clone().transpose());
        if let Some(Value::Object(game)) = facts.get_mut("game") {
            game.insert("argument".into(), self.o.argument.as_str().into());
            game.insert("ticks".into(), running.current_tick().into());
            game.insert("tick_ms".into(), self.on_tick.facts());
            game.insert("compile_ms".into(), json!(compiled));
            game.insert("prepare_ms".into(), json!(prepared.clone().ok().flatten().map(whole)));
        }
        let game = &facts["game"];
        let number = |v: &Value| v.as_f64().unwrap_or(0.0);
        let mut lines = vec![
            format!("{} rows of the game are shown after {} ticks", game["shown"], game["ticks"]),
            format!(
                "Of the CPU time, {:.2} ms are a tick in the game, and {:.2} ms are drawing it",
                number(&game["tick_ms"]["median"]),
                number(&game["stage_ms"]["median"]) + number(&game["draw_ms"]["median"]),
            ),
        ];
        match prepared {
            Ok(Some(time)) => {
                lines.push(format!("Before the first start, shaders were prepared for {} ms", whole(time)))
            }
            Ok(None) => {}
            Err(why) => lines.push(format!("warning: nothing could be prepared before the first start: {why}")),
        }
        Ok((facts, lines))
    }
}

/// What a model became, as facts for a program or as lines for a person.
fn about(model: &Model) -> (Value, Vec<String>) {
    let megabytes = model.textures.iter().map(|t| t.size()).sum::<usize>() as f64 / 1e6;
    let mut lines = Vec::new();
    let mut parts = Vec::new();
    for Part { mesh, materials } in &model.parts {
        let levels = || mesh.levels().iter().enumerate().map(|(n, level)| (mesh.triangles(n), level.error));
        let text: Vec<String> = levels().map(|(triangles, error)| format!("{triangles} ({error:.4} m)")).collect();
        let (vertices, used) = (mesh.places().len(), materials.len());
        lines.push(format!("{vertices} vertices, {used} materials, triangles of each level: {}", text.join(", ")));
        let levels: Vec<Value> = levels().map(|(n, error)| json!({ "triangles": n, "error_m": error })).collect();
        parts.push(json!({ "vertices": vertices, "materials": used, "levels": levels }));
    }
    lines.push(format!("{} textures with {megabytes:.1} MB", model.textures.len()));
    lines.extend(model.notes.iter().map(|note| format!("note: {note}")));
    let textures = json!({ "number": model.textures.len(), "megabytes": megabytes });
    (json!({ "parts": parts, "textures": textures, "notes": model.notes }), lines)
}

fn place(text: &str) -> Result<Vec3, String> {
    let numbers: Vec<f32> = text.split(',').filter_map(|n| n.trim().parse().ok()).collect();
    match numbers[..] {
        [x, y, z] => Ok(Vec3::new(x, y, z)),
        _ => Err(format!("'{text}' is not a place. For example: 3,1.7,-20")),
    }
}

fn size(text: &str) -> Result<(u32, u32), String> {
    let sides = text.split_once('x').and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)));
    sides
        .filter(|(w, h)| (1..=16384).contains(w) && (1..=16384).contains(h))
        .ok_or_else(|| format!("'{text}' is not a size. For example: 1280x720"))
}

/// The facts as text for people.
fn tell(facts: &Map<String, Value>, lines: &[String]) {
    let all = Value::Object(facts.clone());
    let number = |v: &Value| v.as_f64().unwrap_or(0.0);
    let text = |v: &Value| v.as_str().unwrap_or_default().to_owned();
    let (size, objects, cpu, card) = (&all["size"], &all["objects"], &all["cpu_ms"], &all["gpu_ms"]);
    println!("{} on {} ({}), {}x{}", text(&all["scene"]), text(&all["backend"]), text(&all["card"]), size[0], size[1]);
    lines.iter().for_each(|line| println!("{line}"));
    println!(
        "{} objects, {} drawn, {} too small to see, {} triangles",
        objects["all"], objects["drawn"], objects["too_small"], all["triangles"]
    );
    if objects["too_much"] != 0 {
        println!(
            "warning: {} large objects were left out. All together would cover the picture {:.0} times",
            objects["too_much"],
            number(&all["layers"])
        );
    }
    println!(
        "{:.2} ms CPU and {:.2} ms GPU for a frame (99 percent under {:.2} and {:.2} ms)",
        number(&cpu["median"]),
        number(&card["median"]),
        number(&cpu["p99"]),
        number(&card["p99"])
    );
    let passes = all["passes_ms"].as_object().into_iter().flatten();
    let passes: Vec<String> = passes.map(|(name, v)| format!("{name} {:.2}", number(&v["median"]))).collect();
    println!("GPU: {}", passes.join(", "));
    let shadows = all["shadows"].as_array().into_iter().flatten();
    let shadows: Vec<String> = shadows.map(|s| format!("{} ({})", s["drawn"], s["triangles"])).collect();
    println!("Objects and triangles in each shadow map: {}", shadows.join(", "));
    println!(
        "{} MB private, {} MB on the card, first picture after {:.0} ms",
        all["memory_mb"]["private"],
        all["memory_mb"]["on_card"],
        number(&all["start_ms"]["first_picture"])
    );
    all["notes"].as_array().into_iter().flatten().for_each(|note| println!("note: {}", text(note)));
    all["pictures"].as_array().into_iter().flatten().for_each(|path| println!("{}", text(path)));
}

fn run(o: &Options, clock: Instant) -> Result<(), Box<dyn Error>> {
    let mut subject: Box<dyn Subject + '_> =
        if o.is_game() { Box::new(Game::open(o, clock)?) } else { Box::new(Scene::open(o, clock)?) };
    let mut pictures = Vec::new();
    let mut facts = None;
    let mut next = Instant::now();
    let mut previous = next;
    let mut intervals = Vec::with_capacity(if o.intervals { o.frames() } else { 0 });
    for number in 0..o.frames() {
        std::thread::sleep(next.saturating_duration_since(Instant::now()));
        next = Instant::now() + Duration::from_secs_f64(o.pace.clamp(0.0, 1000.0) / 1e3);
        subject.frame(number)?;
        if o.intervals {
            let completed = Instant::now();
            if number > 0 {
                intervals.push(completed.duration_since(previous).as_secs_f64() * 1e3);
            }
            previous = completed;
        }
        if number + 1 == o.frames() {
            // Before the last picture, because reading it back needs memory that no player needs.
            facts = Some(subject.facts()?);
        }
        if let Some(file) = o.file(number) {
            subject.picture()?.save(&file)?;
            pictures.push(file.display().to_string());
        }
    }
    let (mut facts, lines) = facts.ok_or("nothing was drawn")?;
    if o.intervals {
        facts.insert("intervals_ms".into(), json!(intervals));
    }
    facts.insert("scene".into(), o.name().into());
    facts.insert("seed".into(), o.wish.seed.into());
    facts.insert("pictures".into(), pictures.into());
    if o.json {
        println!("{}", Value::Object(facts))
    } else {
        tell(&facts, &lines)
    }
    Ok(())
}

/// Exit code 0 if there is a picture, 1 if it failed, 2 if nobody can know what to draw.
fn main() -> ExitCode {
    let clock = Instant::now();
    let failed = |code: u8| {
        move |e: Box<dyn Error>| {
            eprintln!("{e}");
            ExitCode::from(code)
        }
    };
    match options().map_err(failed(2)).and_then(|o| run(&o, clock).map_err(failed(1))) {
        Ok(()) => ExitCode::SUCCESS,
        Err(code) => code,
    }
}
