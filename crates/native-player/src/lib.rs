//! Native distribution for the creator's own trusted Rust code only.
//! No loader for external packages, native libraries or machine code.
use game_host::{Companion, Preparing, Step};
use headless::native::NativeWorld;
use sdk::Game;
use seat::{Now, Opening, Question, Screen};
use std::{
    process::ExitCode,
    time::{Duration, Instant},
};
pub fn run<G: Game>(bytes: &[u8], argument: &str) -> ExitCode {
    let away = std::env::args().nth(1).as_deref() == Some("--away");
    match play::<G>(bytes, argument, away) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            if !away {
                window::tool::alarm("Rubrix Engine", &e)
            }
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
fn play<G: Game>(bytes: &[u8], argument: &str, away: bool) -> Result<(), String> {
    let mut level = level_format::Level::read(bytes)?;
    let solids = game_host::take_solids(&mut level)?;
    let mut companion = player::Inside::default();
    companion.scenery(level);
    let mut opening =
        Opening::new("Rubrix Engine", "dx12", if away { Screen::Away(1280, 720) } else { Screen::Window(None) });
    opening.look = [0., -0.18];
    opening.sound = !away;
    companion.open(None, &opening.to_bytes(), Preparing::over())?;
    let start = supervisor::Start { seed: 1, argument: argument.into(), scenery: None };
    let mut world = NativeWorld::<G>::with_level(&start, 1, Some(solids)).map_err(|e| e.message)?;
    let mut inbox = supervisor::Inbox::new();
    let period = Duration::from_secs(1) / G::TICKS.max(1);
    let mut next = Instant::now();
    for tick in 0u64.. {
        world.look(|tables| {
            companion.after(&Step { tables, physics: &world.physics, commands: world.game.commands().accepted() })
        })?;
        let now = Now::from_bytes(&companion.ask(&Question::Now.to_bytes())?).ok_or("Input failed")?;
        if now.closing {
            break;
        }
        if away && tick == 90 {
            let info: serde_json::Value = serde_json::from_slice(&companion.ask(&Question::Facts(false).to_bytes())?)
                .map_err(|e| e.to_string())?;
            if info["frames"].as_u64().unwrap_or_default() == 0 {
                return Err("No pictures".into());
            }
            println!("{info}");
            break;
        }
        inbox.clear();
        inbox.input(now.input());
        world.tick(&inbox).map_err(|e| e.message)?;
        next += period;
        if next + period * 4 < Instant::now() {
            next = Instant::now();
        }
        std::thread::sleep(next.saturating_duration_since(Instant::now()));
    }
    Ok(())
}
