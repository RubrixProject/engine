//! The window of a game, seen from outside. It is opened inside the sandbox, and everything known about it comes from
//! there.

use std::{io::Write, path::Path, time::Instant};

use seat::{Now, Opening, Place, Screen};
use serde_json::{Map, Value, json};
use supervisor::{Input, Running, Setup};

use crate::printer::Printer;

pub struct Viewer {
    opening: Opening,
    last: Option<Now>,
    /// Notes that were printed already.
    told: usize,
    looked: Instant,
    began: Instant,
    process: Option<u32>,
    /// The last answer of the process that runs the game.
    heard: Instant,
    /// Another process has begun, and nobody saw a picture of it yet: the last answer of the one before.
    dark: Option<Instant>,
    report: Option<std::fs::File>,
}

impl Viewer {
    pub fn new(mut opening: Opening, whole: bool, report: Option<&Path>) -> Viewer {
        if whole && opening.screen == Screen::Window(None) {
            opening.screen =
                Screen::Window(Some(Place { x: 100, y: 100, width: 1280, height: 720, large: false, whole }));
        }
        let report = report.and_then(|path| std::fs::File::create(path).ok());
        let now = Instant::now();
        let (last, process, dark) = Default::default();
        Viewer { opening, last, told: 0, looked: now, began: now, process, heard: now, dark, report }
    }

    /// What a program with a window needs.
    pub fn prepare(&self, setup: &mut Setup) {
        setup.opening = self.opening.to_bytes();
        setup.besides = 1 << 30;
        // WARP forgets what it has compiled.
        setup.prepare = (self.opening.backend != "warp").then(|| self.opening.backend.clone().into_bytes());
    }

    /// What the player wants in the next tick. `None` if the game does not answer, which the next tick finds out too.
    pub fn now(&mut self, game: &mut Running, out: &Printer) -> Option<Input> {
        let now = seat::now(game).ok()?;
        if self.process.is_some_and(|old| game.process_id() != Some(old)) {
            self.dark = Some(self.heard);
            // Everything about its window is news.
            self.last = None;
            self.line("another process runs the game");
        }
        (self.process, self.heard) = (game.process_id(), Instant::now());
        if let Some(last) = self.dark
            && seat::facts(game, false).is_ok_and(|facts| facts.get("frames").is_some_and(|n| *n != json!(0)))
        {
            self.dark = None;
            self.line(&format!(
                "pictures again, {} ms after the last answer of the old process",
                last.elapsed().as_millis()
            ));
        }
        let old = self.last.replace(now);
        self.write(old, now);
        // The next process shall begin where this one ends.
        let look = [now.axes[2], now.axes[3]];
        if let (Screen::Window(_), Some(place)) = (self.opening.screen, now.place)
            && (self.opening.screen != Screen::Window(Some(place)) || self.opening.look != look)
        {
            (self.opening.screen, self.opening.look) = (Screen::Window(Some(place)), look);
            game.set_opening(self.opening.to_bytes());
        }
        if self.looked.elapsed().as_secs() >= 2 {
            self.looked = Instant::now();
            self.notes(game, out);
        }
        Some(now.input())
    }

    pub fn closed(&self) -> bool {
        self.last.is_some_and(|now| now.closing)
    }

    pub fn look(&self, game: &mut Running, look: [f32; 2]) {
        // If the game does not answer, the next tick deals with it.
        let _ = seat::look(game, look);
    }

    /// Lets the player hold these keys, and no others.
    pub fn press(&self, game: &mut Running, keys: u32) {
        let _ = seat::press(game, keys);
    }

    /// Says what the author of the game should know, and returns everything that was measured.
    fn notes(&mut self, game: &mut Running, out: &Printer) -> Map<String, Value> {
        let facts = seat::facts(game, false).unwrap_or_default();
        let notes = facts.get("notes").and_then(Value::as_array).cloned().unwrap_or_default();
        for note in notes.iter().skip(self.told).filter_map(Value::as_str) {
            out.say("note", &format!("note    {note}"), json!({ "note": note }));
        }
        self.told = notes.len();
        facts
    }

    /// Call it before the game ends.
    pub fn end(&mut self, game: &mut Running, out: &Printer) -> Map<String, Value> {
        let facts = self.notes(game, out);
        self.line(&format!("ended after {} pictures", facts.get("frames").unwrap_or(&Value::Null)));
        facts
    }

    /// Writes down what has changed.
    fn write(&mut self, old: Option<Now>, now: Now) {
        let old = old.unwrap_or_default();
        let mut say = |changed: bool, text: String| {
            if changed {
                self.line(&text);
            }
        };
        let place = |now: &Now| now.place.map(|p| (p.x, p.y, p.width, p.height));
        let is = |mark: fn(&Place) -> bool, now: &Now| now.place.as_ref().is_some_and(mark);
        say(old.place.is_none() && now.place.is_some(), "the window is open".into());
        say(old.focus != now.focus, format!("focus: {}", now.focus));
        say(old.mouse != now.mouse, format!("the game holds the mouse: {}", now.mouse));
        say(old.size != now.size, format!("inside: {} x {} pixels", now.size.0, now.size.1));
        say(is(|p| p.whole, &old) != is(|p| p.whole, &now), format!("whole screen: {}", is(|p| p.whole, &now)));
        say(is(|p| p.large, &old) != is(|p| p.large, &now), format!("maximised: {}", is(|p| p.large, &now)));
        say(place(&old) != place(&now), format!("place: {:?}", place(&now).unwrap_or_default()));
        say(old.buttons != now.buttons, format!("buttons: {:#b}", now.buttons));
        say(old.axes[..2] != now.axes[..2], format!("walks: {:.2} {:.2}", now.axes[0], now.axes[1]));
        say(now.closing, "the player wants to leave".into());
    }

    fn line(&mut self, text: &str) {
        if let Some(report) = &mut self.report {
            let _ = writeln!(report, "{:8.2} s  {text}", self.began.elapsed().as_secs_f64());
        }
    }
}
