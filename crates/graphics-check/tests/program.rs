//! The program as strangers get it: one file in an empty folder, on a computer where nothing else of ours is.

#![cfg(windows)]
#![allow(clippy::unwrap_used)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value;

/// A folder with nothing but the program, and a second one for temporary files.
struct Place {
    home: PathBuf,
    temporary: PathBuf,
}

impl Place {
    fn new(name: &str) -> Place {
        let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("graphics-check").join(name);
        let _ = fs::remove_dir_all(&root);
        let place = Place { home: root.join("Peculiar Folder"), temporary: root.join("temporary") };
        fs::create_dir_all(&place.home).unwrap();
        fs::create_dir_all(&place.temporary).unwrap();
        fs::copy(env!("CARGO_BIN_EXE_graphics-check"), place.home.join("graphics-check.exe")).unwrap();
        place
    }

    /// Runs it as if nothing was installed: Windows itself is all it can find.
    fn run(&self, arguments: &str) -> Output {
        let mut command = Command::new(self.home.join("graphics-check.exe"));
        command.args(arguments.split_whitespace()).current_dir(&self.home).env_clear();
        for name in ["SystemRoot", "SystemDrive", "LOCALAPPDATA", "USERPROFILE"] {
            command.env(name, std::env::var_os(name).unwrap());
        }
        command.env("TEMP", &self.temporary).env("TMP", &self.temporary).output().unwrap()
    }

    fn files(&self) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(&self.home).unwrap().map(|e| e.unwrap().file_name()).collect();
        names.sort();
        names.into_iter().map(|name| name.into_string().unwrap()).collect()
    }

    fn text(&self, file: &str) -> String {
        fs::read_to_string(self.home.join(file)).unwrap()
    }

    fn results(&self) -> Value {
        serde_json::from_str(&self.text("graphics-check.json")).unwrap()
    }
}

/// What went wrong with each scene.
fn failures(results: &Value) -> Vec<&str> {
    let all = results["measured"].as_array().unwrap();
    all.iter().map(|one| one["failed"].as_str().unwrap_or("nothing")).collect()
}

/// Criterion of Phase 2: the program runs from an empty folder.
#[test]
fn one_file_is_enough_and_tells_nothing_about_people() {
    let place = Place::new("alone");
    let said = place.run("--backend warp --size 0 --seconds 0");
    let said = (said.status.code(), String::from_utf8(said.stdout).unwrap(), String::from_utf8(said.stderr).unwrap());
    assert_eq!((said.0, said.2.as_str()), (Some(0), ""), "{}", said.1);
    assert_eq!(place.files(), ["graphics-check.exe", "graphics-check.json"]);
    assert_eq!(fs::read_dir(&place.temporary).unwrap().count(), 0, "it left something behind");

    let results = place.results();
    let one = &results["measured"][0];
    let result = &one["result"];
    assert_eq!((one["objects"].as_u64(), one["backend"].as_str()), (Some(500), Some("warp")), "{results:#}");
    assert_eq!(result["picture"]["right"], true, "{results:#}");
    assert!(result["fast"]["frames"].as_u64() >= Some(5) && result["steady"]["frames"].as_u64() >= Some(5));
    assert!(result["objects"]["drawn"].as_u64() > Some(50) && result["triangles"].as_u64() > Some(500));
    assert!(result["fast"]["gpu_ms"]["median"].as_f64() > Some(0.0) && result["picture"]["png"].is_null());
    let sandbox = &results["sandbox"][0];
    assert_eq!((&sandbox["works"], &sandbox["result"]["restricted"]), (&Value::Bool(true), &Value::Bool(true)));
    assert_eq!(result["restricted"], false);
    // It says what computer this is, on the screen and in the file.
    let computer = &results["computer"];
    let [processor, system] = ["processor", "system"].map(|name| computer[name].as_str().unwrap());
    assert!(!processor.is_empty() && system.starts_with("Windows") && system.contains("build"), "{computer}");
    assert!(computer["memory_mb"].as_u64() > Some(1000) && computer["threads"].as_u64() > Some(0), "{computer}");
    assert!(
        said.1.contains(processor) && said.1.contains(system) && said.1.contains("sandbox, warp works"),
        "{}",
        said.1
    );
    assert_eq!(results["running"], Value::Null);

    // The next computer gets its own file.
    let first = place.text("graphics-check.json");
    for private in ["USERNAME", "COMPUTERNAME", "USERPROFILE"].map(|name| std::env::var(name).unwrap()) {
        assert!(!first.contains(&private.replace('\\', "\\\\")), "the file contains {private}");
    }
    assert_eq!(place.run("--backend warp --size 0 --seconds 0 --card nothing").status.code(), Some(1));
    assert_eq!(place.files().len(), 3);
    assert_eq!(place.text("graphics-check.json"), first);
}

/// Nobody knows what an old driver does. Each scene has a process of its own, so the others do not suffer.
#[test]
fn a_driver_can_fail_in_every_way() {
    let place = Place::new("failures");
    let said = place.run("--backend warp,warp,warp,warp --size 0 --seconds 0 --pretend crash,panic,noise,wrong");
    let results = place.results();
    assert_eq!(said.status.code(), Some(1), "nothing was right: {results:#}");
    let failures = failures(&results);
    assert_eq!(failures[0], "the process ended with code 0xc0000409: it stopped itself");
    assert!(failures[1].contains("a mistake of ours") && failures[1].contains("as asked"), "{failures:#?}");
    // Folders have the names of people in them. This one does not get into the file.
    assert_eq!(failures[2..], [r"...\graphics-check.exe made noise", "nothing"]);
    // Whoever draws something else shows us what.
    let picture = &results["measured"][3]["result"]["picture"];
    assert!(picture["right"] == false && picture["png"].as_str().unwrap().starts_with("89504e47"), "{picture}");
    assert!(String::from_utf8(said.stdout).unwrap().contains("THE PICTURE IS WRONG"));
}

#[test]
fn a_driver_that_hangs_is_ended() {
    let place = Place::new("hanging");
    let said = place.run("--backend warp --size 0,0 --limit 2 --pretend hang");
    let results = place.results();
    assert_eq!(said.status.code(), Some(1), "nothing was measured: {results:#}");
    let failures = failures(&results);
    assert_eq!(failures, ["no answer within 2 s, so it was ended", "left out, because a smaller scene failed"]);
}

#[test]
fn a_place_where_nobody_can_write_is_an_error_at_once() {
    let place = Place::new("closed");
    let said = place.run("--backend warp --size 0 --out missing/folder/results.json");
    assert_eq!(said.status.code(), Some(1));
    assert!(String::from_utf8(said.stderr).unwrap().contains("cannot write the results"));
}

/// WARP needs many seconds for one picture of the large scenes, a card does not.
mod gpu {
    use super::*;

    /// Whoever changes a scene, or how it is drawn, has to renew the small pictures: see `docs/graphics-check.md`.
    fn stored_pictures_fit_the_scenes(backend: &str) {
        for size in ["1", "2", "3"] {
            let arguments = ["one", "--backend", backend, "--size", size, "--seconds", "0"];
            let said = Command::new(env!("CARGO_BIN_EXE_graphics-check")).args(arguments).output().unwrap();
            let facts: Value = serde_json::from_slice(&said.stdout).unwrap();
            // Stricter than for the cards of strangers, so that another colour in one place is noticed.
            let differs = facts["picture"]["differs"].as_f64();
            assert!(differs.is_some_and(|part| part < 0.001), "size {size}: {} {differs:?}", facts["failed"]);
        }
    }

    #[test]
    #[ignore = "needs a graphics card: dev test --suite gpu"]
    fn dx12() {
        stored_pictures_fit_the_scenes("dx12");
    }

    #[test]
    #[ignore = "needs a graphics card: dev test --suite gpu"]
    fn vulkan() {
        stored_pictures_fit_the_scenes("vulkan");
    }
}
