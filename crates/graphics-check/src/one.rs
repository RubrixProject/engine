//! Everything that touches a driver. Runs in a process of its own and prints one line of JSON, because nobody knows what
//! an old driver does: it may hang, or end the process.

use std::error::Error;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use gpu::{Card, Kind};
use renderer::Detail;
use scenes::{Picture, Session, Wish, build};
use serde_json::{Map, Value, json};

use crate::options::{Job, Options};
use crate::sizes::SIZES;

/// So long the camera of a scene is on its way during each measurement. Slow computers draw fewer pictures of the same
/// way.
const WAY: f32 = 8.0;
/// Pictures that are drawn even if they take longer than planned.
const FEWEST: u32 = 5;
/// Most screens show so many pictures in a second.
const STEADY: Duration = Duration::from_nanos(1_000_000_000 / 60);

pub fn run(o: &Options) -> ExitCode {
    // Nobody can see the error output of this process.
    std::panic::set_hook(Box::new(|info| println!("{}", json!({ "failed": format!("a mistake of ours: {info}") }))));
    let result = if o.job == Job::Cards { Ok(cards(o)) } else { measure(o) };
    let (facts, code) = match result {
        Ok(facts) => (facts, ExitCode::SUCCESS),
        Err(e) => (json!({ "failed": e.to_string() }), ExitCode::FAILURE),
    };
    println!("{facts}");
    code
}

fn cards(o: &Options) -> Value {
    let kind = |card: &Card| match card.kind {
        Kind::Discrete => "own memory",
        Kind::Integrated => "part of the processor",
        Kind::Software => "software",
        Kind::Other => "unknown",
    };
    let usable = o.backends.iter().flat_map(|backend| gpu::cards(*backend));
    let usable = usable.map(|card| json!({ "name": card.name, "kind": kind(&card), "driver": card.driver }));
    let installed = gpu::installed().into_iter();
    let installed = installed
        .map(|card| json!({ "name": card.name, "driver": card.driver, "own_memory_mb": card.memory / 1_000_000 }));
    json!({ "usable": usable.collect::<Vec<_>>(), "installed": installed.collect::<Vec<_>>() })
}

fn measure(o: &Options) -> Result<Value, Box<dyn Error>> {
    let clock = Instant::now();
    let (Some(backend), Some(size)) = (o.backends.first(), o.sizes.first().and_then(|n| SIZES.get(*n))) else {
        return Err("nothing to measure".into());
    };
    let pretend = o.pretend.first().map_or("", String::as_str);
    match pretend {
        "crash" => std::process::abort(),
        "hang" => loop {
            std::thread::sleep(Duration::from_secs(60));
        },
        "panic" => panic!("as asked"),
        "noise" => {
            println!("[layer] {{ this is no JSON\nneither is this");
            return Err(format!("{} made noise", std::env::current_exe()?.display()).into());
        }
        _ => {}
    }

    let card = gpu::Settings { card: o.card.clone(), ..gpu::Settings::new(*backend) };
    let wish = Wish { count: Some(size.objects), ..Wish::default() };
    let (mut session, mut set) =
        Session::open_while(&card, size.pixels, Detail::default(), clock, || build(size.scene, &wish))?;
    session.load(&mut set.scene)?;
    session.draw(&mut set.scene, (set.camera)(0.0))?;

    let mut way = |pace: Duration| -> Result<Map<String, Value>, Box<dyn Error>> {
        session.forget_times()?;
        let (began, mut frames) = (Instant::now(), 0);
        loop {
            let begins = Instant::now();
            let gone = (begins - began).as_secs_f32();
            if gone >= o.seconds && frames >= FEWEST {
                break;
            }
            let part = if o.seconds > 0.0 { (gone / o.seconds).min(1.0) } else { 1.0 };
            session.draw(&mut set.scene, (set.camera)(part * WAY))?;
            frames += 1;
            std::thread::sleep((begins + pace).saturating_duration_since(Instant::now()));
        }
        // This waits for the card, so the last pictures count as well.
        let mut facts = session.facts(&set.scene)?;
        let each_second = f64::from(frames) / began.elapsed().as_secs_f64();
        facts.retain(|name, _| ["frames", "cpu_ms", "gpu_ms", "passes_ms"].contains(&name.as_str()));
        facts.insert("each_second".into(), ((each_second * 10.0).round() / 10.0).into());
        Ok(facts)
    };
    let (fast, steady) = (way(Duration::ZERO)?, way(STEADY)?);

    let end = if pretend == "wrong" { 0.3 * WAY } else { 0.0 };
    session.draw(&mut set.scene, (set.camera)(end))?;
    // Before the picture is read back, because that needs memory that no player needs.
    let mut facts = session.facts(&set.scene)?;
    facts.retain(|name, _| !["frames", "cpu_ms", "gpu_ms", "passes_ms", "size", "backend"].contains(&name.as_str()));
    let checked = size.check(&session.picture()?)?;
    if let Some(file) = &o.picture {
        checked.small.save(file)?;
    }
    let short = |number: f64| (number * 1e4).round() / 1e4;
    let (differs, average) = (short(checked.differs), short(checked.average));
    let mut picture = json!({ "right": checked.right, "differs": differs, "average": average });
    if !checked.right {
        // Nobody else has this card, so we want to see it.
        picture["png"] = hexadecimal(&checked.small)?.into();
    }
    facts.insert("restricted".into(), sandbox::is_restricted().into());
    facts.extend([("fast".into(), fast.into()), ("steady".into(), steady.into()), ("picture".into(), picture)]);
    Ok(facts.into())
}

fn hexadecimal(picture: &Picture) -> Result<String, String> {
    Ok(picture.to_png()?.iter().map(|byte| format!("{byte:02x}")).collect())
}
