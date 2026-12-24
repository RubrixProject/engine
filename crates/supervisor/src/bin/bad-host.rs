//! A game host that behaves as badly as it can. Only for the tests of this crate.
//!
//! The argument of the game says what it does: `<what> at start`, `<what> at 5` for a tick.
//! Until then it answers like a good one.

use std::{
    io::{Write, stdin, stdout},
    process::exit,
    time::Duration,
};
use supervisor::protocol::{From, FromHost, Link, Log, Rows, Ticked, ToHost, View};

fn main() {
    let link: Link<FromHost, ToHost> = Link::new(stdin(), stdout(), 1 << 28);
    let (mut what, mut when, mut tick) = (String::new(), 0, 0u64);
    while let Ok(message) = link.wait() {
        match message {
            ToHost::Open { .. } | ToHost::Prepared => {}
            ToHost::Compile { module, .. } => link.send(FromHost::Compiled { code: module }),
            ToHost::Play { from, .. } => {
                match from {
                    // The plan survives in the checkpoint, as the state of a real game does.
                    From::Checkpoint(c) | From::Changed { checkpoint: c, .. } => {
                        let text = String::from_utf8(c).unwrap_or_default();
                        let mut parts = text.split(':');
                        what = parts.next().unwrap_or_default().into();
                        when = parts.next().and_then(|n| n.parse().ok()).unwrap_or(0);
                        tick = parts.next().and_then(|n| n.parse().ok()).unwrap_or(0);
                    }
                    From::Start(start) => {
                        let (name, time) = start.argument.split_once(" at ").unwrap_or(("", ""));
                        what = name.into();
                        when = time.parse().unwrap_or(0);
                        if time == "start" {
                            misbehave(&what, &link);
                        }
                    }
                }
                link.send(FromHost::Ready { notes: Vec::new(), log: Log::default(), ended: None });
            }
            ToHost::Tick { .. } => {
                tick += 1;
                if tick == when {
                    misbehave(&what, &link);
                }
                link.send(FromHost::Ticked(Ticked { tick, ..Ticked::default() }));
            }
            ToHost::Look => link.send(FromHost::Seen(View { tick, ..View::default() })),
            // One more than somebody asked for.
            ToHost::Rows { count, .. } => {
                link.send(FromHost::Rows(Rows { tick, ids: vec![7; count as usize + 1], ..Rows::default() }));
            }
            ToHost::Ask { question } => {
                let question = String::from_utf8(question).unwrap_or_default();
                if !["hello", "stay"].contains(&question.as_str()) {
                    misbehave(&question, &link);
                }
                link.send(FromHost::Answer { answer: b"hello, too".to_vec() });
                if question == "stay" {
                    misbehave("silence", &link);
                }
            }
            ToHost::Save => {
                let checkpoint = format!("{what}:{when}:{tick}").into_bytes();
                link.send(FromHost::Saved { tick, checkpoint });
            }
        }
    }
}

fn misbehave(what: &str, link: &Link<FromHost, ToHost>) {
    let raw = |bytes: &[u8]| {
        let mut out = stdout();
        let _ = out.write_all(bytes).and_then(|()| out.flush());
    };
    match what {
        "exit" => exit(3),
        "abort" => std::process::abort(),
        "silence" => loop {
            std::thread::sleep(Duration::from_secs(60));
        },
        "noise" => {
            let noise: Vec<u8> = (0..10_000u32).map(|n| (n.wrapping_mul(2_654_435_761) >> 24) as u8).collect();
            raw(&noise);
        }
        // A usual kind of message that claims four billion bytes.
        "large" => raw(&[4, 0, 0, 0, 0xff, 0xff, 0xff, 0xff]),
        // The first half of a message, then nothing.
        "half" => {
            raw(&[4, 0, 0, 0, 100, 0, 0, 0, 1, 2, 3]);
            misbehave("silence", link);
        }
        "text" => raw(b"thread 'main' panicked at src/main.rs:1:1\n"),
        "early checkpoint" => link.send(FromHost::Saved { tick: 1 << 60, checkpoint: vec![0; 1000] }),
        "wrong tick" => link.send(FromHost::Ticked(Ticked { tick: 1 << 60, ..Ticked::default() })),
        "wrong answer" => link.send(FromHost::Compiled { code: vec![0; 1000] }),
        "flood" => loop {
            link.send(FromHost::Ticked(Ticked::default()));
            std::thread::sleep(Duration::from_micros(10));
        },
        other => panic!("nobody taught me to do \"{other}\""),
    }
}
