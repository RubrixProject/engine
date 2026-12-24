//! Says what happens, to a person or to a program.

use std::time::Duration;

use serde_json::{Map, Value, json};
use supervisor::{Failure, Level, Loading, Log, Running};

pub struct Printer {
    pub json: bool,
}
impl Printer {
    pub fn say(&self, event: &str, text: &str, facts: Value) {
        if self.json {
            let mut line = json!({ "event": event, "text": text });
            if let (Value::Object(line), Value::Object(facts)) = (&mut line, facts) {
                line.extend(facts);
            }
            println!("{line}");
        } else {
            println!("{text}");
        }
    }
    pub fn log(&self, tick: u64, log: &Log) {
        for (level, text) in &log.lines {
            let name = match level {
                Level::Error => "error",
                Level::Warning => "warning",
                Level::Info => "game",
                Level::Debug => "debug",
            };
            self.say("log", &format!("{name:7} {text}"), json!({ "tick": tick, "level": name }));
        }
        if log.dropped > 0 {
            let text =
                format!("warning {} more lines of the game were dropped, because there were too many", log.dropped);
            self.say("dropped", &text, json!({ "tick": tick, "lines": log.dropped }));
        }
    }
    pub fn loaded(&self, event: &str, what: &str, loading: &Loading, tick: u64, total: Duration) {
        let ms = |d: Duration| (d.as_secs_f64() * 1e3).round();
        let compiled = loading.compiled.map(ms);
        let from = compiled.map_or("compiled code from the cache".into(), |ms| format!("compiled in {ms} ms"));
        let text = format!("{what} after {} ms ({from})", ms(total));
        self.say(
            event,
            &text,
            json!({ "tick": tick, "ms": ms(total), "compile_ms": compiled, "notes": loading.notes }),
        );
        if !self.json {
            loading.notes.iter().for_each(|note| println!("        {note}"));
        }
        self.log(tick, &loading.log);
    }
    pub fn failed(&self, event: &str, what: &str, why: &Failure) {
        self.log(0, &why.log);
        self.say(event, &format!("{what}: {why}"), json!({ "cause": format!("{:?}", why.cause) }));
    }

    /// The last words. `seen` is what was measured about pictures.
    pub fn summary(&self, game: &mut Running, times: &mut [f64], failures: u32, seen: Option<Map<String, Value>>) {
        times.sort_by(f64::total_cmp);
        let at = |percent: usize| times.get(times.len().saturating_sub(1) * percent / 100).copied().unwrap_or(0.0);
        let memory = game.memory().map(|m| m.resident as f64 / 1e6);
        let tables = game.look().map(|v| v.tables).unwrap_or_default();
        let rows = tables.iter().map(|(name, rows)| format!("{name} {rows}")).collect::<Vec<_>>().join(", ");
        let mut text = format!("{} ticks, {:.3} ms each (99 percent under {:.3} ms)", times.len(), at(50), at(99));
        if let Some(memory) = memory {
            text += &format!(", {memory:.0} MB resident");
        }
        if !rows.is_empty() {
            text += &format!("\nrows: {rows}");
        }
        if let Some(seen) = &seen {
            let number = |v: &Value| v.as_f64().unwrap_or(0.0);
            text += &format!(
                "\n{} pictures, one every {:.1} ms (99 percent under {:.1} ms), {:.2} ms CPU and {:.2} ms GPU each",
                seen["frames"],
                number(&seen["between_ms"]["median"]),
                number(&seen["between_ms"]["p99"]),
                number(&seen["cpu_ms"]["median"]),
                number(&seen["gpu_ms"]["median"]),
            );
            if let Some(ms) = seen["key_ms"]["median"].as_f64() {
                let p99 = number(&seen["key_ms"]["p99"]);
                text += &format!("\na key had its effect in a picture after {ms:.1} ms (99 percent under {p99:.1} ms)");
            }
        }
        let facts = json!({
            "ticks": times.len(), "tick_ms": at(50), "tick_ms_p99": at(99), "failures": failures,
            "resident_mb": memory.map(f64::round), "pictures": seen,
            "tables": tables.into_iter().map(|(n, r)| (n, Value::from(r))).collect::<Map<_, _>>(),
        });
        self.say("summary", &text, facts);
    }
}
