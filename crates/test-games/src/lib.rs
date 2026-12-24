//! Modules for the tests of the engine.
//!
//! [`sample`] compiles the samples of the SDK. [`Raw`] writes modules as WebAssembly text, which
//! can do everything the SDK prevents. Only for tests: problems end in a panic.
#![allow(clippy::unwrap_used)]

mod raw;

pub use raw::{Raw, describe, unit_table};

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    process::Command,
    sync::OnceLock,
};

/// Somebody plays the sample `playground` from beginning to end: `seat::Recording` as text. The test `playground` of
/// the crate `headless` wrote it.
pub const COURSE: &str = include_str!("../recordings/playground.txt");
pub const COURSE_FILE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/recordings/playground.txt");

/// How a sample is compiled.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Build {
    Release,
    /// With line numbers, as an author has it while working.
    Development,
}

/// A sample of the SDK, or one of its examples, as an optimised module.
pub fn sample(name: &str) -> Vec<u8> {
    sample_as(name, Build::Release)
}

pub fn sample_as(name: &str, build: Build) -> Vec<u8> {
    let path = sample_path(name, build);
    std::fs::read(&path).unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()))
}

pub fn sample_path(name: &str, build: Build) -> PathBuf {
    static RELEASE: OnceLock<HashMap<String, PathBuf>> = OnceLock::new();
    static DEVELOPMENT: OnceLock<HashMap<String, PathBuf>> = OnceLock::new();
    let all = match build {
        Build::Release => RELEASE.get_or_init(|| compile(&["--release"])),
        Build::Development => DEVELOPMENT.get_or_init(|| compile(&[])),
    };
    all.get(name).unwrap_or_else(|| panic!("the SDK has no sample {name}, only {:?}", all.keys())).clone()
}

/// A program of another crate of the engine, as it is now. Cargo only builds those of the crate that is tested.
pub fn program(name: &str) -> PathBuf {
    let engine = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    build(&["--workspace", "--bin", name], &engine, "a program of the engine")
        .iter()
        .find_map(|message| message["executable"].as_str().map(PathBuf::from))
        .unwrap_or_else(|| panic!("Cargo built no program {name}"))
}

/// Compiles all samples once for each test program. When nothing changed, this takes a moment.
/// Not in a build script: Cargo would wait for itself, because all repositories share a folder.
fn compile(options: &[&str]) -> HashMap<String, PathBuf> {
    let sdk = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../sdk");
    let usual = ["--workspace", "--lib", "--examples", "--target", "wasm32-unknown-unknown"];
    let mut found = HashMap::new();
    for message in build(&[&usual, options].concat(), &sdk, "a sample of the SDK") {
        for file in message["filenames"].as_array().into_iter().flatten().filter_map(|f| f.as_str()) {
            let path = PathBuf::from(file);
            if path.extension().is_some_and(|e| e == "wasm") {
                found.insert(message["target"]["name"].as_str().unwrap().to_owned(), path);
            }
        }
    }
    found
}

/// Runs Cargo in a repository and returns what it says about each file that it made.
fn build(options: &[&str], repository: &Path, what: &str) -> Vec<serde_json::Value> {
    let mut cargo = Command::new("cargo");
    cargo.args(["build", "--message-format=json"]).args(options).current_dir(repository);
    // What the outer Cargo set for this test must not change how other things are built.
    for (name, _) in std::env::vars_os().filter(|(n, _)| n.to_string_lossy().starts_with("CARGO_PKG_")) {
        cargo.env_remove(name);
    }
    let done = cargo.output().expect("cargo can be started");
    assert!(done.status.success(), "{what} does not compile:\n{}", String::from_utf8_lossy(&done.stderr));
    String::from_utf8_lossy(&done.stdout).lines().map(|line| serde_json::from_str(line).unwrap()).collect()
}
