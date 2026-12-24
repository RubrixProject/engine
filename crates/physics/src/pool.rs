//! Lets work run in a pool of threads, and does not trust that they wake up.
//!
//! In every step, Rapier gives a part to another thread of its pool with `rayon::spawn`, and later waits for it without
//! doing anything else. But rayon does not promise that somebody wakes up for such a part: "in that case the existing
//! thread should eventually pop the job" (`rayon-core` 1.13, `sleep/mod.rs`). That thread is the one that waits, so
//! the game would stand still until its supervisor ends it. Hence whoever waits for a step looks after some time, and
//! wakes the pool again.

use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::Thread;
use std::time::Duration;

use rapier3d::rayon::ThreadPool;

/// Longer than an ordinary step.
const PATIENCE: Duration = Duration::from_millis(10);

/// Runs `work` on a thread of the pool, and waits for it.
pub fn run(pool: &ThreadPool, work: impl FnOnce() + Send) {
    // A new job from outside always wakes a sleeping thread. It looks for more to do afterwards.
    run_and_wake(pool, work, || pool.spawn(|| {}));
}

fn run_and_wake(pool: &ThreadPool, work: impl FnOnce() + Send, wake: impl Fn()) {
    /// Tells it even if the work ends with a panic, which the scope then passes on.
    struct Done<'a>(&'a AtomicBool, Thread);
    impl Drop for Done<'_> {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Release);
            self.1.unpark();
        }
    }
    let over = AtomicBool::new(false);
    pool.in_place_scope(|scope| {
        let done = Done(&over, std::thread::current());
        scope.spawn(move |_| {
            let _done = done;
            work();
        });
        while !over.load(Ordering::Acquire) {
            std::thread::park_timeout(PATIENCE);
            if !over.load(Ordering::Acquire) {
                wake();
            }
        }
    });
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::sync::mpsc;

    use rapier3d::rayon::ThreadPoolBuilder;

    use super::*;

    #[test]
    fn whoever_waits_wakes_the_pool_again() {
        let pool = ThreadPoolBuilder::new().num_threads(2).build().unwrap();
        let (tell, told) = mpsc::channel();
        let (told, mut heard) = (std::sync::Mutex::new(told), false);
        // Stands for a part that nobody takes until somebody wakes up.
        run_and_wake(
            &pool,
            || heard = told.lock().unwrap().recv_timeout(Duration::from_secs(20)).is_ok(),
            || _ = tell.send(()),
        );
        assert!(heard);
    }

    #[test]
    fn a_mistake_in_the_work_arrives() {
        let pool = ThreadPoolBuilder::new().num_threads(2).build().unwrap();
        let mut count = 0;
        run(&pool, || count += 1);
        assert_eq!(count, 1);
        let work = std::panic::AssertUnwindSafe(|| run(&pool, || panic!("on purpose")));
        assert!(std::panic::catch_unwind(work).is_err());
        run(&pool, || count += 1);
        assert_eq!(count, 2);
    }
}
