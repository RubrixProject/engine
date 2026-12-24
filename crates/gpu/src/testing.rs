//! Devices for tests.
//!
//! A real program has one device. When a dozen tests each open their own in one process, WARP crashes in one of its own
//! threads now and then (Windows 11, d3d10warp 10.0.26100.10248; with validation on, there is no complaint about us).
//! So tests share one device for each backend. A test that must have a device for itself waits until nobody else draws.

use std::ops::Deref;
use std::sync::{Mutex, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard};

use crate::{Backend, Gpu, Settings};

static DRAWING: RwLock<()> = RwLock::new(());

pub struct Shared {
    gpu: &'static Gpu,
    _turn: RwLockReadGuard<'static, ()>,
}

pub struct Alone {
    gpu: Gpu,
    _turn: RwLockWriteGuard<'static, ()>,
}

impl Deref for Shared {
    type Target = Gpu;
    fn deref(&self) -> &Gpu {
        self.gpu
    }
}

impl Deref for Alone {
    type Target = Gpu;
    fn deref(&self) -> &Gpu {
        &self.gpu
    }
}

fn open(settings: &Settings) -> Gpu {
    Gpu::open(settings).unwrap_or_else(|e| panic!("{e}"))
}

/// The device that all tests of this process use for a backend.
pub fn shared(backend: Backend) -> Shared {
    static OPEN: Mutex<Vec<(Backend, &Gpu)>> = Mutex::new(Vec::new());
    let turn = DRAWING.read().unwrap_or_else(PoisonError::into_inner);
    let mut open_ones = OPEN.lock().unwrap_or_else(PoisonError::into_inner);
    let known = open_ones.iter().find(|(b, _)| *b == backend).map(|(_, gpu)| *gpu);
    let gpu = known.unwrap_or_else(|| {
        // Many tests draw at once.
        let gpu = Box::leak(Box::new(open(&Settings { texture_groups: 32, ..Settings::new(backend) })));
        open_ones.push((backend, gpu));
        gpu
    });
    Shared { gpu, _turn: turn }
}

/// A new device, while nobody draws with another one. For tests that count what is on the card.
pub fn alone(settings: &Settings) -> Alone {
    let turn = DRAWING.write().unwrap_or_else(PoisonError::into_inner);
    Alone { gpu: open(settings), _turn: turn }
}
