//! Names the computer, measures every scene on every card, tries the sandbox, and writes a file about all of it. Never
//! touches a driver itself.

use std::error::Error;
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use sandbox::{Profile, Program, Protection};
use serde_json::{Map, Value, json};

use crate::computer::{Computer, has_own_console};
use crate::options::Options;
use crate::sizes::SIZES;

/// Three minutes, with some time for a process that does not want to end.
const LONGEST: Duration = Duration::from_secs(170);
/// Nothing begins with less than this.
const SHORTEST: Duration = Duration::from_secs(5);
/// More than any scene needs. A driver that takes more is broken.
const MEMORY: u64 = 6 << 30;
/// Longest answer of a process.
const ANSWER: u64 = 4 << 20;

type Facts = Map<String, Value>;

/// How long the next process may take, so that everything together ends in time. `None` if it should not begin.
fn allowed(gone: Duration, limit: Duration) -> Option<Duration> {
    let left = LONGEST.saturating_sub(gone);
    (left >= SHORTEST).then(|| left.min(limit))
}

/// One card, and one way to talk to it.
struct Line {
    backend: String,
    card: String,
    /// A smaller scene failed, so nobody should try a larger one.
    failed: bool,
    /// At least one scene was drawn as it should be.
    works: bool,
}

struct Check<'a> {
    o: &'a Options,
    program: Program,
    began: Instant,
    /// Everything we know. Written after each step, because a driver can also take the whole computer down.
    facts: Facts,
    file: PathBuf,
    /// Folders of this computer. Their names say something about people.
    private: Vec<String>,
}

pub fn run(o: &Options) -> Result<ExitCode, Box<dyn Error>> {
    let me = std::env::current_exe()?;
    let here = me.parent().unwrap_or(Path::new(".")).to_owned();
    let file = match &o.out {
        Some(file) => file.clone(),
        None => free_name(&here)?,
    };
    let private = [Some(here), Some(std::env::temp_dir()), std::env::home_dir()];
    let private =
        private.into_iter().flatten().map(|p| p.display().to_string().trim_end_matches(['\\', '/']).to_owned());
    let mut check = Check {
        o,
        program: Program::in_place(&me)?,
        began: Instant::now(),
        facts: Map::new(),
        file,
        private: private.filter(|p| !p.is_empty()).collect(),
    };
    println!("Measures how fast this computer draws. That takes about a minute, and three at most.");
    println!("No window opens, nothing is installed, and nothing is sent. Please do nothing else meanwhile.\n");
    let good = check.everything()?;
    println!("\nThe results are in {}.", check.file.display());
    println!("They name the parts of this computer, and nothing about you.");
    if has_own_console() {
        println!("\nPress Enter to close this window.");
        let _ = std::io::stdin().read_line(&mut String::new());
    }
    Ok(if good { ExitCode::SUCCESS } else { ExitCode::FAILURE })
}

/// The first name that is not taken, so that somebody can carry this program from one computer to the next.
fn free_name(folder: &Path) -> Result<PathBuf, String> {
    let mut number = 1;
    loop {
        let more = if number > 1 { format!("-{number}") } else { String::new() };
        let file = folder.join(format!("graphics-check{more}.json"));
        match File::create_new(&file) {
            Ok(_) => return Ok(file),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => number += 1,
            Err(e) => {
                return Err(format!(
                    "Cannot write into the folder of this program: {e}\nPut it into another one, for example on the desktop."
                ));
            }
        }
    }
}

impl Check<'_> {
    /// Returns whether anything could be measured, and was right.
    fn everything(&mut self) -> Result<bool, Box<dyn Error>> {
        let computer = Computer::look();
        let gigabytes = (computer.memory as f64 / f64::from(1 << 30)).round();
        println!("{}, {} threads, {gigabytes} GB, {}", computer.processor, computer.threads, computer.system);
        self.facts.insert("format".into(), 1.into());
        self.facts.insert("source".into(), option_env!("SOURCE_REVISION").unwrap_or("unknown").into());
        self.facts.insert("program".into(), self.program.hash()[..16].into());
        self.facts.insert("computer".into(), computer.facts());

        let mut lines = self.cards()?;
        if computer.on_battery {
            println!("It runs on battery, which makes it slower. Better numbers need a cable.");
        }
        println!("\n  objects  pixels     with    pictures/s  processor       card");
        let o = self.o;
        let mut words = o.pretend.iter();
        for size in &o.sizes {
            for line in &mut lines {
                self.measure(*size, line, words.next().map_or("", String::as_str))?;
            }
        }
        self.sandbox(&lines)?;
        self.facts.insert("seconds".into(), self.began.elapsed().as_secs().into());
        self.facts.remove("running");
        self.write()?;
        Ok(lines.iter().any(|line| line.works))
    }

    fn cards(&mut self) -> Result<Vec<Line>, Box<dyn Error>> {
        let mut lines: Vec<Line> = Vec::new();
        for backend in self.o.backends.iter().map(|b| b.name()) {
            let answer =
                self.ask(Protection::None, &format!("cards on {backend}"), &["cards", "--backend", backend])?;
            let facts = match answer {
                Ok(mut facts) => {
                    if let Some(installed) = facts.remove("installed") {
                        self.facts.insert("installed".into(), installed);
                    }
                    let names = facts["usable"].as_array().into_iter().flatten().filter_map(|c| c["name"].as_str());
                    let wanted = |name: &&str| self.o.card.as_ref().is_none_or(|part| name.contains(part.as_str()));
                    let mut names: Vec<&str> = names.filter(wanted).collect();
                    // Two of the same kind are equally fast.
                    names.dedup();
                    lines.extend(names.into_iter().map(|card| Line {
                        backend: backend.to_owned(),
                        card: card.to_owned(),
                        failed: false,
                        works: false,
                    }));
                    facts.remove("usable").unwrap_or_default()
                }
                Err(why) => {
                    println!("{backend}: {why}");
                    json!({ "failed": why })
                }
            };
            let all = self.facts.entry("interfaces").or_insert_with(|| json!({}));
            all[backend] = facts;
        }
        for card in self.facts.get("installed").and_then(Value::as_array).into_iter().flatten() {
            let [name, driver] = ["name", "driver"].map(|part| card[part].as_str().unwrap_or_default());
            println!("{name}, driver {driver}");
        }
        if lines.is_empty() {
            println!("No graphics card of this computer offers what we need.");
        }
        Ok(lines)
    }

    fn measure(&mut self, size: usize, line: &mut Line, pretend: &str) -> Result<(), Box<dyn Error>> {
        let what = &SIZES[size];
        let (width, height) = what.pixels;
        let mut facts = json!({
            "scene": what.scene, "objects": what.objects, "pixels": [width, height], "backend": line.backend, "card": line.card,
        });
        print!("{:>9}  {:9}  {:6}  ", grouped(what.objects), format!("{width}x{height}"), line.backend);
        std::io::stdout().flush()?;
        let answer = if line.failed {
            Err("left out, because a smaller scene failed".to_owned())
        } else {
            // The first one only has to show that it works.
            let seconds = if size == 0 { self.o.seconds.min(0.5) } else { self.o.seconds };
            let (seconds, size) = (seconds.to_string(), size.to_string());
            let arguments = ["one", "--backend", &line.backend, "--card", &line.card, "--size", &size];
            let arguments = [&arguments[..], &["--seconds", &seconds, "--pretend", pretend]].concat();
            self.ask(Protection::None, &format!("{} objects on {}", what.objects, line.backend), &arguments)?
        };
        match answer {
            Ok(answer) => {
                line.works |= is_right(&answer);
                println!("{}", told(&answer));
                facts["result"] = answer.into();
            }
            Err(why) => {
                line.failed = true;
                println!("{why}");
                facts["failed"] = why.into();
            }
        }
        self.add("measured", facts)
    }

    /// Players will draw inside the sandbox, where a game cannot reach their files. Does the driver work in there?
    fn sandbox(&mut self, lines: &[Line]) -> Result<(), Box<dyn Error>> {
        let (size, seconds) = (self.o.sizes.first().copied().unwrap_or(0), self.o.seconds.min(1.0));
        let (size, seconds) = (size.to_string(), seconds.to_string());
        // For a copy that restricted processes may read. Removed again below.
        let folder = std::env::temp_dir().join(format!("graphics-check-{}", std::process::id()));
        let ready = std::env::current_exe().and_then(|me| Ok((Program::install(&me, &folder)?, Profile::temporary()?)));
        for line in lines.iter().filter(|line| line.works) {
            let answer = match &ready {
                Ok((program, profile)) => {
                    let arguments = [
                        "one",
                        "--backend",
                        &line.backend,
                        "--card",
                        &line.card,
                        "--size",
                        &size,
                        "--seconds",
                        &seconds,
                    ];
                    let own = std::mem::replace(&mut self.program, program.clone());
                    let answer =
                        self.ask(Protection::Full(profile), &format!("the sandbox with {}", line.backend), &arguments);
                    self.program = own;
                    answer?
                }
                Err(e) => Err(format!("there is no sandbox: {e}")),
            };
            // The process asked Windows whether it is restricted. Without that, this would prove nothing.
            let works = answer.as_ref().is_ok_and(|facts| is_right(facts) && facts["restricted"] == true);
            print!("In the sandbox, {} ", line.backend);
            let mut facts = json!({ "backend": line.backend, "card": line.card, "works": works });
            match answer {
                Ok(answer) => {
                    println!("{}", if works { "works" } else { "draws something wrong" });
                    facts["result"] = answer.into();
                }
                Err(why) => {
                    println!("fails: {why}");
                    facts["failed"] = why.into();
                }
            }
            self.add("sandbox", facts)?;
        }
        drop(ready);
        let _ = std::fs::remove_dir_all(folder);
        Ok(())
    }

    /// Starts a process of this program and waits for its answer. The inner error is what went wrong in there.
    fn ask(
        &mut self,
        protection: Protection<'_>,
        what: &str,
        arguments: &[&str],
    ) -> Result<Result<Facts, String>, Box<dyn Error>> {
        self.facts.insert("running".into(), what.into());
        self.write()?;
        let Some(limit) = allowed(self.began.elapsed(), self.o.limit) else {
            return Ok(Err("left out, because the time was over".into()));
        };
        Ok(ask(&self.program, protection, arguments, limit).and_then(|mut facts| match facts.remove("failed") {
            Some(why) => Err(why.as_str().unwrap_or("nobody knows why").to_owned()),
            None => Ok(facts),
        }))
    }

    /// Without the folders of this computer. They can be in the text of any error.
    fn neutral(&self, value: Value) -> Value {
        match value {
            Value::String(text) => {
                self.private.iter().fold(text, |text, folder| text.replace(folder.as_str(), "...")).into()
            }
            Value::Array(all) => all.into_iter().map(|v| self.neutral(v)).collect(),
            Value::Object(all) => all.into_iter().map(|(name, v)| (name, self.neutral(v))).collect::<Facts>().into(),
            other => other,
        }
    }

    fn add(&mut self, list: &str, facts: Value) -> Result<(), Box<dyn Error>> {
        let all = self.facts.entry(list).or_insert_with(|| json!([]));
        if let Some(all) = all.as_array_mut() {
            all.push(facts);
        }
        self.write()
    }

    fn write(&self) -> Result<(), Box<dyn Error>> {
        let mut file = File::create(&self.file).map_err(|e| format!("cannot write the results: {e}"))?;
        file.write_all(serde_json::to_string_pretty(&self.neutral(self.facts.clone().into()))?.as_bytes())?;
        // On the disk, not in a cache of Windows: the next step may be the one that ends everything.
        Ok(file.sync_all()?)
    }
}

/// What a process says, or what became of it.
fn ask(program: &Program, protection: Protection<'_>, arguments: &[&str], limit: Duration) -> Result<Facts, String> {
    let options = sandbox::Options { arguments, protection, memory: MEMORY };
    let mut child = program.start(&options).map_err(|e| e.to_string())?;
    let output = child.take_output().ok_or("no connection to the process")?;
    let (send, answer) = mpsc::channel();
    // Not joined: a driver can keep a process alive that nobody wants any more.
    std::thread::spawn(move || {
        let mut all = Vec::new();
        let _ = output.take(ANSWER).read_to_end(&mut all);
        let _ = send.send(all);
    });
    let ended = child.wait(limit).map_err(|e| e.to_string())?;
    child.end();
    let Some(code) = ended else {
        return Err(format!("no answer within {} s, so it was ended", limit.as_secs()));
    };
    let answer = answer.recv_timeout(Duration::from_secs(1)).unwrap_or_default();
    // Drivers and their helpers write into the output of programs, too.
    let answer = String::from_utf8_lossy(&answer);
    let facts = answer.lines().rev().find_map(|line| serde_json::from_str::<Facts>(line).ok());
    facts.ok_or_else(|| format!("the process ended {}", sandbox::explain(code)))
}

/// 1000000 as 1,000,000.
fn grouped(number: usize) -> String {
    let digits = number.to_string();
    let ends = |n: usize| n > 0 && (digits.len() - n).is_multiple_of(3);
    digits.chars().enumerate().flat_map(|(n, digit)| [ends(n).then_some(','), Some(digit)]).flatten().collect()
}

/// Did the card draw what it should?
fn is_right(facts: &Facts) -> bool {
    facts["picture"]["right"] == true
}

/// The most important numbers of a scene.
fn told(facts: &Facts) -> String {
    let fast = &facts["fast"];
    let time = |v: &Value| v["median"].as_f64().map_or("unknown".to_owned(), |ms| format!("{ms:.2} ms"));
    let warning = if is_right(facts) { "" } else { "  THE PICTURE IS WRONG" };
    let pictures = fast["each_second"].as_f64().unwrap_or(0.0);
    format!("{pictures:>10.0}  {:>9}  {:>9}{warning}", time(&fast["cpu_ms"]), time(&fast["gpu_ms"]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_numbers_are_easy_to_read() {
        assert_eq!([0, 500, 1000, 123_456, 1_000_000].map(grouped), ["0", "500", "1,000", "123,456", "1,000,000"]);
    }

    /// Even if every process has to be ended, and takes five seconds to disappear.
    #[test]
    fn nobody_waits_longer_than_three_minutes() {
        for limit in [1, 40, 60].map(Duration::from_secs) {
            let (mut gone, mut begun) = (Duration::ZERO, 0);
            while let Some(time) = allowed(gone, limit) {
                gone += time + Duration::from_secs(5);
                begun += 1;
            }
            assert!(gone <= Duration::from_secs(180) && begun >= 3, "{begun} processes took {gone:?}");
        }
    }
}
