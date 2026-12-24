//! Machine code from the local cache is used only when everything about it fits.
#![allow(clippy::unwrap_used)]

use runtime::*;
use std::time::Instant;
use test_games::sample;

fn engine(change: impl FnOnce(&mut Settings)) -> Engine {
    let mut settings = Settings { build: "engine build 1".into(), ..Settings::default() };
    change(&mut settings);
    Engine::new(settings).unwrap()
}
fn refused(engine: &Engine, module: [u8; 32], entry: &[u8]) -> NotUsable {
    engine.load(module, entry).err().expect("the entry must not be used")
}
fn other(line: &str) -> NotUsable {
    NotUsable::Other(vec![line.into()])
}

#[test]
fn cached_code_runs_like_new_code() {
    let engine = engine(|_| {});
    let code = engine.compile(&sample("arena")).unwrap();
    let entry = code.to_entry().unwrap();
    let mut times: Vec<_> = (0..20)
        .map(|_| {
            let began = Instant::now();
            engine.load(code.hash(), &entry).unwrap();
            began.elapsed()
        })
        .collect();
    times.sort();
    assert!(times[10].as_millis() < 5, "loading took {:?}", times[10]);

    let cached = engine.load(code.hash(), &entry).unwrap();
    assert_eq!(cached.description(), code.description());
    let play = |code: &Code| {
        let mut game = Game::new(code).unwrap();
        game.start(&Start { argument: "units=300".into(), ..Start::default() }).unwrap();
        (0..50).for_each(|_| game.tick(&Inbox::new()).unwrap());
        game.digest()
    };
    assert!(play(&cached) == play(&code));
}

/// Every line of the key, changed through the setting it stands for.
#[test]
fn an_entry_for_something_else_is_refused_and_says_what_differs() {
    let first = engine(|_| {});
    let code = first.compile(&sample("counter")).unwrap();
    let (module, entry) = (code.hash(), code.to_entry().unwrap());
    first.load(module, &entry).unwrap();

    assert_eq!(refused(&first, [1; 32], &entry), other("module"));
    assert_eq!(refused(&engine(|s| s.build = "engine build 2".into()), module, &entry), other("engine"));
    assert_eq!(refused(&engine(|s| s.mode = Mode::Development), module, &entry), other("compiler"));
    assert_eq!(refused(&engine(|s| s.limits.stack /= 2), module, &entry), other("compiler"));
    let text = other("engine").to_string();
    assert_eq!(text, "the cached code was made for another engine");
}

/// The version of Wasmtime and the processor cannot be changed here. So the entry is.
#[test]
fn an_entry_of_another_wasmtime_or_processor_is_refused() {
    let engine = engine(|_| {});
    let code = engine.compile(&sample("counter")).unwrap();
    let (module, key) = (code.hash(), engine.key(code.hash()));
    let entry = code.to_entry().unwrap();
    let change = |from: &str, to: &str| {
        assert_eq!(from.len(), to.len());
        let at = entry.windows(from.len()).position(|w| w == from.as_bytes()).unwrap();
        let mut changed = entry.clone();
        changed[at..at + to.len()].copy_from_slice(to.as_bytes());
        // With a correct checksum, as another version of this program would have written it.
        let body: Vec<u8> = [&changed[8..32], &changed[64..]].concat();
        changed[32..64].copy_from_slice(blake3::hash(&body).as_bytes());
        changed
    };
    engine.load(module, &change("wasmtime", "wasmtime")).unwrap();
    let older =
        change(&format!("wasmtime {}", key.wasmtime), &format!("wasmtime {}", key.wasmtime.replace("12", "11")));
    assert_eq!(refused(&engine, module, &older), other("wasmtime"));
    let weaker = key.processor.replacen("sse3", "xxxx", 1);
    assert_eq!(refused(&engine, module, &change(&key.processor, &weaker)), other("processor"));
}

#[test]
fn a_changed_or_incomplete_entry_is_refused() {
    let engine = engine(|_| {});
    let code = engine.compile(&sample("counter")).unwrap();
    let (module, entry) = (code.hash(), code.to_entry().unwrap());
    for at in (0..entry.len()).step_by(entry.len() / 150) {
        let mut changed = entry.clone();
        changed[at] ^= 1;
        assert_eq!(refused(&engine, module, &changed), NotUsable::Damaged, "byte {at}");
        assert_eq!(refused(&engine, module, &entry[..at]), NotUsable::Damaged, "first {at} bytes");
    }
    assert_eq!(refused(&engine, module, &[entry.as_slice(), b"x"].concat()), NotUsable::Damaged);
}
