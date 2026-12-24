//! A clock in milliseconds, advanced by its caller. The same schedule can delay raw
//! UDP before QUIC or just datagrams in the faster replay tests.
use std::cmp::Reverse;
use std::collections::BinaryHeap;

pub struct Link {
    pub delay: u32,
    pub jitter: u32,
    pub loss: u32,
    seed: u64,
    order: u64,
    queue: BinaryHeap<Reverse<(u64, u64, Vec<u8>)>>,
}
impl Link {
    pub fn new(seed: u64, delay: u32, jitter: u32, loss: u32) -> Self {
        Self { delay, jitter, loss, seed, order: 0, queue: BinaryHeap::new() }
    }
    fn random(&mut self) -> u32 {
        self.seed = self.seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        (self.seed >> 32) as u32
    }
    pub fn send(&mut self, now: u64, bytes: &[u8]) {
        if self.random() % 100 < self.loss || self.queue.len() >= 1024 || bytes.len() > 65535 {
            return;
        }
        let jitter = i64::from(self.jitter);
        let dt = i64::from(self.delay) + i64::from(self.random()) % (2 * jitter + 1) - jitter;
        self.order += 1;
        self.queue.push(Reverse((now.saturating_add(dt.max(0) as u64), self.order, bytes.to_owned())));
    }
    pub fn receive(&mut self, now: u64) -> Option<Vec<u8>> {
        if self.queue.peek()?.0.0 > now {
            return None;
        }
        Some(self.queue.pop()?.0.2)
    }
}
