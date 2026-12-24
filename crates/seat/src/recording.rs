//! Input in a file, so that a game can be played again exactly. People can read and write it.
//!
//! ```text
//! # Recorded input
//! seed 5
//! argument units=500
//! scenery town 1000 1 40
//! # tick, player, buttons, right, forward, angle, up
//! 1 1 - 0 1 0 0
//! 45 1 jump+run 0 1 0.25 0
//! 60 1 gone
//! ```
//!
//! A line holds from its tick on, until the next line of the same player.

use game_interface::buttons;
use std::collections::BTreeMap;
use std::fmt::Write;
use supervisor::{Inbox, Input, Scenery, Start};

/// How a game began, and what its players did in each tick.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Recording {
    pub start: Start,
    /// What each player does from a tick on. `None` if they are not there any more.
    lines: BTreeMap<(u64, u32), Option<Input>>,
}

impl Recording {
    pub fn new(start: Start) -> Recording {
        Recording { start, lines: BTreeMap::new() }
    }

    /// From this tick on, a player does this.
    pub fn add(&mut self, tick: u64, input: Input) {
        if self.at(tick, input.player) != Some(input) {
            self.lines.insert((tick, input.player), Some(input));
        }
    }

    /// From this tick on, a player is not there.
    pub fn leave(&mut self, tick: u64, player: u32) {
        self.lines.insert((tick, player), None);
    }

    /// Forgets everything that would come after this tick, because the game has gone back to it.
    pub fn go_back(&mut self, tick: u64) {
        self.lines.retain(|(t, _), _| *t <= tick);
    }

    /// What a player does in this tick. `None` if they are not there.
    pub fn at(&self, tick: u64, player: u32) -> Option<Input> {
        self.lines.iter().rev().find(|((t, p), _)| *t <= tick && *p == player).and_then(|(_, input)| *input)
    }

    /// Tells an inbox what all players do in this tick.
    pub fn fill(&self, tick: u64, inbox: &mut Inbox) {
        let mut players = BTreeMap::new();
        for ((_, player), input) in self.lines.range(..=(tick, u32::MAX)) {
            players.insert(*player, *input);
        }
        players.into_values().flatten().for_each(|input| inbox.input(input));
    }

    /// The tick of the last line.
    pub fn last_tick(&self) -> u64 {
        self.lines.last_key_value().map_or(0, |((tick, _), _)| *tick)
    }

    pub fn to_text(&self) -> String {
        let mut text = String::from("# Recorded input\n");
        let Start { seed, argument, scenery } = &self.start;
        let _ = writeln!(text, "seed {seed}");
        if !argument.is_empty() {
            let _ = writeln!(text, "argument {argument}");
        }
        if let Some(Scenery { name, count, seed, open }) = scenery {
            let _ = writeln!(text, "scenery {name} {count} {seed} {open}");
        }
        text += "# tick, player, buttons, right, forward, angle, up\n";
        for ((tick, player), input) in &self.lines {
            let _ = match input {
                None => writeln!(text, "{tick} {player} gone"),
                Some(Input { buttons, axes: [right, forward, angle, up], .. }) => {
                    writeln!(text, "{tick} {player} {} {right} {forward} {angle} {up}", names(*buttons))
                }
            };
        }
        text
    }

    /// The error names the line.
    pub fn from_text(text: &str) -> Result<Recording, String> {
        let mut recording = Recording::default();
        for (number, line) in text.lines().enumerate() {
            let line = line.trim();
            if !line.is_empty() && !line.starts_with('#') {
                recording.read(line).ok_or_else(|| format!("line {} cannot be understood: {line}", number + 1))?;
            }
        }
        Ok(recording)
    }

    fn read(&mut self, line: &str) -> Option<()> {
        let (first, rest) = line.split_once(' ')?;
        let words: Vec<&str> = rest.split_whitespace().collect();
        match (first, &words[..]) {
            ("argument", _) => self.start.argument = rest.trim().into(),
            ("seed", [seed]) => self.start.seed = seed.parse().ok()?,
            ("scenery", [name, count, seed, open]) => {
                let (count, seed, open) = (count.parse().ok()?, seed.parse().ok()?, open.parse().ok()?);
                self.start.scenery = Some(Scenery { name: (*name).into(), count, seed, open });
            }
            (tick, [player, "gone"]) => self.leave(tick.parse().ok()?, player.parse().ok()?),
            (tick, [player, held, axes @ ..]) => {
                let axes: Option<Vec<f32>> =
                    axes.iter().map(|a| a.parse().ok().filter(|v: &f32| v.is_finite())).collect();
                let (tick, player) = (tick.parse().ok()?, player.parse().ok()?);
                let input = Input { player, buttons: numbers(held)?, axes: axes?.try_into().ok()? };
                self.lines.insert((tick, player), Some(input));
            }
            _ => return None,
        }
        Some(())
    }
}

/// `jump+run`, or `-` for nothing. Buttons without a name are written as one number.
fn names(held: u32) -> String {
    let known = buttons::ALL.iter().filter(|(bit, _)| held & bit != 0);
    let rest = buttons::ALL.iter().fold(held, |rest, (bit, _)| rest & !bit);
    let mut all: Vec<String> = known.map(|(_, name)| (*name).into()).collect();
    if rest != 0 {
        all.push(rest.to_string());
    }
    if all.is_empty() { "-".into() } else { all.join("+") }
}

fn numbers(text: &str) -> Option<u32> {
    if text == "-" {
        return Some(0);
    }
    text.split('+').try_fold(0, |all, one| {
        let known = buttons::ALL.iter().find(|(_, name)| *name == one).map(|(bit, _)| *bit);
        Some(all | known.or_else(|| one.parse().ok())?)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(player: u32, held: u32, forward: f32) -> Input {
        Input { player, buttons: held, axes: [0.0, forward, 0.1 + 0.2, -1e-7] }
    }

    #[test]
    fn a_file_says_exactly_what_happened() {
        let scenery = Scenery { name: "town".into(), count: 7, seed: 2, open: 40.5 };
        let mut all = Recording::new(Start { seed: u64::MAX, argument: "a b=c".into(), scenery: Some(scenery) });
        all.add(1, input(1, 0, 0.0));
        all.add(2, input(1, 0, 0.0));
        all.add(3, input(2, buttons::JUMP | buttons::FOUR | 1 << 30, -1.0));
        all.add(9, input(1, buttons::RUN, 0.3));
        all.leave(12, 2);
        let text = all.to_text();
        // The second line says nothing new.
        assert!(text.contains("3 2 jump+four+1073741824 0 -1 ") && !text.contains("\n2 1 "), "{text}");
        assert_eq!(Recording::from_text(&text).as_ref(), Ok(&all));
        assert_eq!(all.last_tick(), 12);

        let inbox = |tick| {
            let mut inbox = Inbox::new();
            all.fill(tick, &mut inbox);
            inbox
        };
        let expected = |inputs: &[Input]| {
            let mut inbox = Inbox::new();
            inputs.iter().for_each(|i| inbox.input(*i));
            inbox
        };
        let two = input(2, buttons::JUMP | buttons::FOUR | 1 << 30, -1.0);
        assert_eq!(inbox(0).as_bytes(), expected(&[]).as_bytes());
        assert_eq!(inbox(2).as_bytes(), expected(&[input(1, 0, 0.0)]).as_bytes());
        assert_eq!(inbox(10).as_bytes(), expected(&[input(1, buttons::RUN, 0.3), two]).as_bytes());
        assert_eq!(inbox(99).as_bytes(), expected(&[input(1, buttons::RUN, 0.3)]).as_bytes());
        all.go_back(8);
        assert_eq!(all.last_tick(), 3);
    }

    #[test]
    fn mistakes_in_a_file_are_named() {
        for bad in ["1 1 fly 0 0 0 0", "1 1 - 0 0 0", "x 1 - 0 0 0 0", "1 1 - 0 0 nan 0", "seed", "scenery a 1", "1"] {
            let why = Recording::from_text(&format!("# fine\n\nseed 1\n{bad}")).unwrap_err();
            assert!(why.contains("line 4") && why.contains(bad), "{why}");
        }
    }
}
