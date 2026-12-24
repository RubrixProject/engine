//! A driver that crashes takes our device with it. That must be an error at every place, and never stop the program.
//!
//! In a file of its own, because Windows gives one process one device for each card: whoever loses it, loses it for
//! all tests that run at the same time.

#![allow(clippy::unwrap_used)]

use ::gpu::{Backend, Error, Frames, Gpu, Settings, Uses};

fn open(backend: Backend) -> Gpu {
    Gpu::open(&Settings::new(backend)).unwrap_or_else(|e| panic!("{backend}: {e}"))
}

fn is_lost<T>(result: Result<T, Error>) -> bool {
    matches!(result, Err(Error::Lost(_)))
}

fn survives(backend: Backend) {
    let gpu = open(backend);
    let table = gpu.buffer("table", 1 << 20, Uses::TABLE).unwrap();
    let mut frames = Frames::new(&gpu).unwrap();
    for _ in 0..3 {
        let mut frame = frames.begin(&gpu).unwrap();
        frame.upload(&table, 0, &[1; 4096]).unwrap();
        frame.submit().unwrap();
    }
    let mut frame = frames.begin(&gpu).unwrap();
    frame.upload(&table, 0, &[1; 4096]).unwrap();
    gpu.lose();
    let seen = is_lost(frame.submit()) || is_lost(frames.begin(&gpu));
    assert!(seen, "{backend}: nobody noticed");
    assert!(is_lost(gpu.buffer("more", 16, Uses::TABLE)));
    assert!(is_lost(gpu.read_buffer(&table, 0..16)));
    assert!(is_lost(gpu.shader("late", &[("late.wgsl", "const A = 1;")])));
    assert!(is_lost(frames.finish(&gpu)));

    // When everything of the old device is gone, the card can be opened again.
    drop((frames, table, gpu));
    let gpu = open(backend);
    let table = gpu.buffer("new", 16, Uses::TABLE).unwrap();
    let mut frames = Frames::new(&gpu).unwrap();
    let mut frame = frames.begin(&gpu).unwrap();
    frame.upload(&table, 0, &[9; 16]).unwrap();
    frame.submit().unwrap();
    assert_eq!(gpu.read_buffer(&table, 0..16).unwrap(), [9; 16]);
}

#[test]
fn warp() {
    survives(Backend::Warp);
}

mod gpu {
    use super::*;

    #[test]
    #[ignore = "needs a graphics card"]
    fn cards() {
        survives(Backend::Dx12);
        survives(Backend::Vulkan);
    }
}
