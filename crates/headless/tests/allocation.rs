//! After it has warmed up, a tick asks the system for no memory.
#![allow(clippy::unwrap_used, unsafe_code)]

use runtime::*;
use std::{
    alloc::{GlobalAlloc, Layout, System},
    sync::atomic::{AtomicUsize, Ordering::Relaxed},
};

struct Counting;
static COUNT: AtomicUsize = AtomicUsize::new(0);

// SAFETY: every function hands its arguments unchanged to the allocator of the system.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        COUNT.fetch_add(1, Relaxed);
        // SAFETY: see above.
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, at: *mut u8, layout: Layout) {
        // SAFETY: see above.
        unsafe { System.dealloc(at, layout) }
    }
    unsafe fn realloc(&self, at: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        COUNT.fetch_add(1, Relaxed);
        // SAFETY: see above.
        unsafe { System.realloc(at, layout, size) }
    }
}
#[global_allocator]
static ALLOCATOR: Counting = Counting;

// The only test of this program, so nothing else allocates meanwhile.
#[test]
fn ticks_and_checkpoints_do_not_allocate() {
    let code = Engine::new(Settings::default()).unwrap().compile(&test_games::sample("arena")).unwrap();
    let mut game = Game::new(&code).unwrap();
    game.start(&Start { argument: "units=2000".into(), ..Start::default() }).unwrap();
    let (mut inbox, mut checkpoint) = (Inbox::new(), Checkpoint::default());
    let mut step = |game: &mut Game| {
        inbox.clear();
        inbox.input(Input { player: 1, buttons: buttons::FIRST, axes: [1.0, 0.0, 0.0, 0.0] });
        game.tick(&inbox).unwrap();
        game.checkpoint(&mut checkpoint).unwrap();
        game.with_tables(|t| t.get("Unit").unwrap().column("pos").unwrap().slice::<[f32; 3]>().unwrap().len())
    };
    (0..400).for_each(|_| {
        step(&mut game);
    });
    let before = COUNT.load(Relaxed);
    (0..200).for_each(|_| {
        step(&mut game);
    });
    assert_eq!(COUNT.load(Relaxed) - before, 0);
}
