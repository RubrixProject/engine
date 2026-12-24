//! The renderer brings its shaders for DX12 translated, because Microsoft's compiler is slow. They have to be the ones
//! that wgpu would make today. After a change of a shader, of a layout or of wgpu:
//!
//!     WRITE_SHADERS=1 cargo test --workspace --test translated
//!
//! This file has a process of its own, because it listens to everything that wgpu translates in one.

#![cfg(windows)]
#![allow(clippy::unwrap_used)]

use ::gpu::{Backend, Gpu, Ready, Settings as Device, record, translate};
use renderer::{Renderer, Settings};

const FILE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/src/shaders/ready.dxbc");

fn compare(backend: Backend) {
    let gpu = Gpu::open(&Device::new(backend)).unwrap();
    let all = Settings { guides: true, ..Settings::default() };
    let sources = record(|| drop(Renderer::new(&gpu, &all).unwrap()));
    assert!(sources.len() > 15, "wgpu does not say any more what it translates");
    if std::env::var_os("WRITE_SHADERS").is_some() {
        std::fs::write(FILE, translate(&sources).unwrap()).unwrap();
        return;
    }
    let ready = Ready::new(std::fs::read(FILE).unwrap().leak());
    assert!(
        ready.is_made_from(&sources),
        "the stored shaders are old: WRITE_SHADERS=1 cargo test --workspace --test translated"
    );

    let before = gpu.translated();
    drop(Renderer::new(&gpu, &all).unwrap());
    assert_eq!(gpu.translated(), before, "a start does not use the stored shaders");
}

#[test]
fn the_stored_shaders_are_what_wgpu_would_translate() {
    compare(Backend::Warp);
}

mod gpu {
    #[test]
    #[ignore = "needs a graphics card"]
    fn a_card_wants_the_same_shaders() {
        super::compare(super::Backend::Dx12);
    }
}
