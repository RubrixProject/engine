//! Hands the newest value from one thread to another. The reader never waits.
//!
//! `kira` sends its commands to the thread of the sound device this way, and asks for a crate with this name. That one
//! has a licence (MPL-2.0) that our policy in `workspace/deps.toml` does not allow. So this crate takes its place: our
//! own code, with the four functions that `kira` calls and nothing else. If an update of `kira` needs more, the compiler
//! says so. Nobody else should use it.

use std::sync::{Arc, Mutex, PoisonError, TryLockError};

/// What was written and not read yet.
type Slot<T> = Arc<Mutex<Option<T>>>;

/// The side that writes.
#[derive(Debug)]
pub struct Input<T: Send>(Slot<T>);

/// The side that reads.
#[derive(Debug)]
pub struct Output<T: Send> {
    slot: Slot<T>,
    /// The newest value that has arrived.
    here: T,
}

/// Both sides. The reader sees `first` until something arrives.
pub fn triple_buffer<T: Clone + Send>(first: &T) -> (Input<T>, Output<T>) {
    let slot = Slot::default();
    (Input(slot.clone()), Output { slot, here: first.clone() })
}

impl<T: Send> Input<T> {
    /// Replaces what nobody has read yet. Waits at most until the reader has moved one value.
    pub fn write(&mut self, value: T) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Some(value);
    }
}

impl<T: Send> Output<T> {
    /// Fetches the newest value, and says whether there was one. If somebody is writing at this very moment, the value
    /// comes with the next call.
    pub fn update(&mut self) -> bool {
        let new = match self.slot.try_lock() {
            Ok(mut slot) => slot.take(),
            Err(TryLockError::Poisoned(slot)) => slot.into_inner().take(),
            Err(TryLockError::WouldBlock) => None,
        };
        let any = new.is_some();
        if let Some(new) = new {
            self.here = new;
        }
        any
    }

    /// The value that [`Output::update`] fetched last.
    pub fn output_buffer_mut(&mut self) -> &mut T {
        &mut self.here
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_newest_value_arrives_and_only_once() {
        let (mut input, mut output) = triple_buffer(&0);
        assert!(!output.update());
        assert_eq!(*output.output_buffer_mut(), 0);
        input.write(1);
        input.write(2);
        assert!(output.update());
        assert_eq!(*output.output_buffer_mut(), 2);
        assert!(!output.update());
        assert_eq!(*output.output_buffer_mut(), 2);
    }

    #[test]
    fn the_last_value_always_arrives_while_both_sides_are_busy() {
        const LAST: u32 = 200_000;
        let (mut input, mut output) = triple_buffer(&0);
        let writer = std::thread::spawn(move || (1..=LAST).for_each(|value| input.write(value)));
        let mut before = 0;
        while before < LAST {
            // Whoever would lose the last value waits here for ever, so the end of the writer is the limit.
            let over = writer.is_finished();
            let any = output.update();
            let now = *output.output_buffer_mut();
            assert!(if any { now > before } else { now == before }, "{now} after {before}");
            assert!(any || !over, "the last value is lost");
            before = now;
        }
        writer.join().unwrap_or_else(|_| panic!("the writer failed"));
    }
}
