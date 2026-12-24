//! What a restricted program cannot do, and that the same program can do it without the sandbox.
#![cfg(windows)]
#![allow(clippy::unwrap_used)]

use sandbox::*;
use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader, Read},
    net::TcpListener,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

fn folder() -> PathBuf {
    Path::new(env!("CARGO_TARGET_TMPDIR")).join("restricted")
}
fn probe() -> Program {
    Program::install(Path::new(env!("CARGO_BIN_EXE_sandbox-probe")), &folder()).unwrap()
}
fn options<'a>(arguments: &'a [&'a str], protection: Protection<'a>) -> Options<'a> {
    Options { arguments, protection, memory: 200 << 20 }
}

/// Runs all attempts and returns the result of each.
fn attempts(protection: Protection<'_>) -> BTreeMap<String, String> {
    // In the temporary folder of the user, which stands for all files of the user.
    let place = std::env::temp_dir().join(format!("sandbox-test-{}", std::process::id()));
    std::fs::create_dir_all(&place).unwrap();
    let file = place.join("private.txt");
    std::fs::write(&file, "private").unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port().to_string();
    let (path, me) = (file.to_str().unwrap(), std::process::id().to_string());
    let mut child = probe().start(&options(&[path, &port, &me], protection)).unwrap();

    let input = child.take_input();
    let mut text = String::new();
    let mut output = BufReader::new(child.take_output().unwrap());
    while !text.contains("read the program") {
        assert_ne!(output.read_line(&mut text).unwrap(), 0, "the probe ended early: {text}");
    }
    let memory = child.memory().unwrap();
    assert!(memory.resident > 1 << 20 && memory.resident < 50 << 20, "{memory:?}");
    assert_eq!(child.wait(Duration::ZERO).unwrap(), None);
    drop(input);
    assert_eq!(child.wait(Duration::from_secs(10)).unwrap(), Some(0));
    assert_eq!(file.with_extension("written").exists(), matches!(protection, Protection::None));
    std::fs::remove_dir_all(&place).unwrap();
    listener.set_nonblocking(true).unwrap();
    assert_eq!(listener.accept().is_ok(), matches!(protection, Protection::None), "did somebody arrive?");
    text.lines().filter_map(|l| l.split_once(": ")).map(|(a, b)| (a.into(), b.into())).collect()
}

#[test]
fn everything_dangerous_fails_inside_and_works_outside() {
    let profile = Profile::temporary().unwrap();
    let inside = attempts(Protection::Full(&profile));
    let outside = attempts(Protection::None);
    println!("inside: {inside:#?}\noutside: {outside:#?}");
    for (name, error) in [
        ("read a file", "PermissionDenied 5"),
        ("list a folder", "PermissionDenied 5"),
        ("write a file", "PermissionDenied 5"),
        ("connect to this computer", "TimedOut 0"), // Windows drops the packets without a word
        ("start a program", "Uncategorized 367"),   // "the process creation has been blocked"
        ("open the parent process", "PermissionDenied 5"),
    ] {
        assert_eq!(outside[name], "ok", "{name}: the control proves nothing");
        assert_eq!(inside[name], error, "{name}");
    }
    // Outside, an attempt to reach this address can only time out.
    assert_eq!(inside["connect to the internet"], "PermissionDenied 10013");
    // Tests never change the clipboard. After a restart of the computer there is nothing on it.
    match [&inside, &outside].map(|attempts| attempts["take the clipboard"].as_str()) {
        ["PermissionDenied 5", "ok"] => {}
        ["PermissionDenied 5" | "NotFound 0", "NotFound 0"] => println!("NOT SHOWN: the clipboard is empty"),
        other => panic!("take the clipboard: {other:?}"),
    }
    assert_eq!((inside["restricted"].as_str(), outside["restricted"].as_str()), ("true", "false"));
    assert_eq!(inside["read the program"], "ok");
    assert!(!inside["environment"].contains("USER"), "{}", inside["environment"]);
}

#[test]
fn memory_is_limited() {
    let profile = Profile::temporary().unwrap();
    let mut child = probe().start(&options(&["eat"], Protection::Full(&profile))).unwrap();
    let mut text = String::new();
    child.take_output().unwrap().read_to_string(&mut text).unwrap();
    let got: u32 = text.lines().last().unwrap().trim_end_matches(" MB").parse().unwrap();
    assert!((100..200).contains(&got), "{got} MB of 200");
    assert_ne!(child.wait(Duration::from_secs(10)).unwrap(), Some(0));
}

#[test]
fn a_crash_ends_quickly_and_without_a_dialog() {
    let profile = Profile::temporary().unwrap();
    let began = Instant::now();
    let child = probe().start(&options(&["crash"], Protection::Full(&profile))).unwrap();
    assert_eq!(child.wait(Duration::from_secs(20)).unwrap(), Some(0xc000_0005));
    assert!(began.elapsed() < Duration::from_secs(5), "{:?}", began.elapsed());
}

#[test]
fn a_dropped_child_is_gone_and_so_is_a_temporary_profile() {
    let home = PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap()).join("Packages");
    let mine = |prefix: &str| {
        let entries = std::fs::read_dir(&home).unwrap().flatten();
        entries.filter(|e| e.file_name().to_string_lossy().starts_with(prefix)).count()
    };
    let name = "sandbox-test-permanent";
    let profile = Profile::open(name).unwrap();
    assert_eq!(mine(name), 1);
    let mut child = probe().start(&options(&["x", "1"], Protection::Full(&profile))).unwrap();
    let mut output = child.take_output().unwrap();
    assert_eq!(child.wait(Duration::ZERO).unwrap(), None);
    drop(child);
    output.read_to_string(&mut String::new()).unwrap(); // ends, because the process did
    drop(profile);
    assert_eq!(mine(name), 1, "a permanent profile stays");
    Profile::open(name).unwrap().remove().unwrap();
    assert_eq!(mine(name), 0);
}

#[test]
fn strange_names_and_arguments_are_refused() {
    for name in ["", "a b", "..\\x", &"n".repeat(65)] {
        assert!(Profile::open(name).is_err(), "{name}");
    }
    let error = |argument| probe().start(&options(&[argument], Protection::None)).err().unwrap().to_string();
    assert!(error("a\"b").contains("not supported") && error("a\\").contains("not supported"));
}

#[test]
fn only_a_few_versions_of_a_program_stay() {
    let place = folder().join("versions");
    let source = place.join("tool.exe");
    std::fs::create_dir_all(&place).unwrap();
    let mut hashes = Vec::new();
    for version in 0..8 {
        std::fs::write(&source, format!("version {version}")).unwrap();
        let program = Program::install(&source, &place.join("installed")).unwrap();
        assert_eq!(std::fs::read_to_string(program.path()).unwrap(), format!("version {version}"));
        hashes.push(program.hash().to_owned());
    }
    hashes.dedup();
    assert_eq!(hashes.len(), 8);
    assert_eq!(std::fs::read_dir(place.join("installed/tool")).unwrap().count(), 4);
    std::fs::remove_dir_all(&place).unwrap();
}

/// Two players of a new game begin at the same moment, and both prepare the same folder and the same identity.
#[test]
fn several_can_begin_at_the_same_moment() {
    for round in 0..4 {
        let folder = folder().with_file_name(format!("at-once-{}-{round}", std::process::id()));
        let name = format!("at-once-{}-{round}", std::process::id());
        let start = std::sync::Barrier::new(4);
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    start.wait();
                    let program = Program::install(Path::new(env!("CARGO_BIN_EXE_sandbox-probe")), &folder).unwrap();
                    let profile = Profile::open(&name).unwrap();
                    drop(program.start(&options(&["eat"], Protection::Full(&profile))).unwrap());
                });
            }
        });
        Profile::open(&name).unwrap().remove().unwrap();
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
