//! Server time in ticks. Keep a small adjustable cushion, with a bounded coast
//! when a publication is late. New generations and teleports start a fresh track.
use glam::{Quat, Vec3};
use std::collections::VecDeque;

#[derive(Default)]
pub(super) struct Clock {
    current: f32,
    last_arrival: u32,
    last_tick: u32,
    jitter: f32,
    pub view: f32,
}
impl Clock {
    pub fn hear(&mut self, local: u32, tick: u32) {
        if tick <= self.last_tick {
            return;
        }
        if self.last_tick == 0 {
            self.current = tick as f32;
            self.view = self.current - 6.;
        } else {
            let error = (local - self.last_arrival).abs_diff(tick - self.last_tick) as f32;
            self.jitter += (error.min(8.) - self.jitter) * 0.12;
        }
        self.last_tick = tick;
        self.last_arrival = local;
    }
    pub fn step(&mut self, local: u32, hz: u32) {
        let now = self.last_tick as f32 + local.saturating_sub(self.last_arrival) as f32;
        self.current += 1.;
        self.current += (now - self.current).clamp(-0.15, 0.15);
        // Reacquire after a long scheduling pause instead of drifting
        // toward an obsolete time for seconds.
        if (now - self.current).abs() > hz as f32 * 0.25 {
            self.current = now;
            self.view = now - hz as f32 * 0.09;
        }
        let target = self.current - (hz as f32 * 0.07 + self.jitter).min(hz as f32 * 0.105);
        self.view += 1. + (target - self.view - 1.).clamp(-0.08, 0.08);
        if (self.view - target).abs() > hz as f32 {
            self.view = target;
        }
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct Sample {
    pub tick: u32,
    pub point: Vec3,
    pub ground: u8,
    pub speed: Vec3,
    pub turn: Quat,
    pub jump: u64,
}
#[derive(Default)]
pub(super) struct Track {
    history: VecDeque<Sample>,
    displayed: Option<Vec3>,
}
impl Track {
    pub fn motion(&self, at: f32) -> Option<(u8, Vec3)> {
        let pose = self.history.iter().rev().find(|p| p.tick as f32 <= at).or_else(|| self.history.front())?;
        Some((pose.ground, pose.speed))
    }
    pub fn add(&mut self, value: Sample) {
        if let Some(last) = self.history.back() {
            if value.tick <= last.tick {
                return;
            }
            if last.jump != value.jump || last.point.distance_squared(value.point) > 100. {
                self.history.clear();
                self.displayed = None;
            }
        }
        if self.history.len() >= 8 {
            self.history.pop_front();
        }
        self.history.push_back(value);
    }
    pub fn show(&mut self, at: f32, hz: u32) -> Option<(Vec3, Quat)> {
        let (target, turn) = self.sample(at, hz)?;
        // Ease the seam where a missing update is replaced after coasting.
        // At 60 Hz this filter adds less than one tick to the presentation delay.
        let prior = self.displayed.unwrap_or(target);
        let point = if prior.distance_squared(target) > 1. {
            target
        } else {
            prior.lerp(target, 1. - 0.42f32.powf(60. / hz as f32))
        };
        self.displayed = Some(point);
        Some((point, turn))
    }
    fn sample(&self, at: f32, hz: u32) -> Option<(Vec3, Quat)> {
        let first = *self.history.front()?;
        if self.history.len() == 1 || at <= first.tick as f32 {
            return Some((first.point, first.turn));
        }
        let mut a = first;
        for &b in self.history.iter().skip(1) {
            if b.tick as f32 >= at || b.tick == self.history.back()?.tick {
                let span = (b.tick - a.tick) as f32;
                let t = (at - a.tick as f32).min(span + 0.12 * hz as f32) / span;
                return Some((a.point.lerp(b.point, t), a.turn.slerp(b.turn, t.min(1.))));
            }
            a = b;
        }
        None
    }
}
