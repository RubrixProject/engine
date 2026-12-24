//! Alone in its program, because other tests would change the memory that this one looks at.

#![allow(clippy::unwrap_used)]

use sandbox::Memory;

#[test]
#[cfg(windows)]
fn unused_memory_goes_back() {
    let private = || Memory::of_this_program().unwrap().private;
    // Windows keeps some free memory for each size of block, and more if several threads ask for it.
    for size in (100..16_000).step_by(700) {
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| std::hint::black_box(vec![vec![1u8; size]; 5_000_000 / size]));
            }
        });
    }
    let before = private();
    Memory::return_unused();
    let after = private();
    println!("{before} bytes became {after}");
    assert!(after + 1_000_000 < before, "{before} bytes became {after}");
}
