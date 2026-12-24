//! The sounds that every engine has, calculated instead of read from files.

use std::f32::consts::TAU;

use game_interface::sounds;

use crate::RATE;

/// Even noise from -1 to 1, the same every time.
struct Noise(u32);

impl Noise {
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0 as f32 / u32::MAX as f32 * 2.0 - 1.0
    }
}

/// Lets only low or only high parts through.
#[derive(Default)]
struct Filter(f32);

impl Filter {
    fn low(&mut self, v: f32, hertz: f32) -> f32 {
        self.0 += (v - self.0) * (1.0 - (-TAU * hertz / RATE as f32).exp());
        self.0
    }
    fn high(&mut self, v: f32, hertz: f32) -> f32 {
        v - self.low(v, hertz)
    }
}

/// Fades from 1 by this factor in this time.
fn fade(t: f32, seconds: f32) -> f32 {
    (-t / seconds).exp()
}

/// Calls `wave` with the time of each sample. Beginning and end are silent, and the loudest sample is 0.8.
fn make(seconds: f32, mut wave: impl FnMut(f32) -> f32) -> Vec<f32> {
    let step = 1.0 / RATE as f32;
    let count = (seconds * RATE as f32) as usize;
    let mut all: Vec<f32> = (0..count)
        .map(|n| {
            let t = n as f32 * step;
            wave(t) * (t / 0.002).min(1.0) * ((seconds - t) / 0.01).min(1.0)
        })
        .collect();
    let loudest = all.iter().fold(0.0f32, |most, v| most.max(v.abs())).max(1e-6);
    all.iter_mut().for_each(|v| *v *= 0.8 / loudest);
    all
}

/// A tone whose height goes from one to another. Its phase is the sum of all heights so far.
fn slide(from: f32, to: f32, seconds: f32) -> impl FnMut(f32) -> f32 {
    let mut phase = 0.0f32;
    move |t| {
        phase = (phase + (from + (to - from) * (t / seconds).min(1.0)) / RATE as f32).fract();
        (phase * TAU).sin()
    }
}

/// A bell: a tone with a few higher ones that are gone sooner.
fn bell(t: f32, hertz: f32, seconds: f32) -> f32 {
    if t < 0.0 {
        return 0.0;
    }
    let parts = [(1.0, 1.0, 1.0), (2.0, 0.5, 0.6), (3.01, 0.25, 0.4), (4.2, 0.12, 0.2)];
    parts.iter().map(|(high, loud, long)| loud * (TAU * hertz * high * t).sin() * fade(t, seconds * long)).sum()
}

/// In the order of their numbers, which begin with 1.
pub fn all() -> [Vec<f32>; 8] {
    const { assert!(sounds::TAP == 1 && sounds::WIN == 8) };
    let noise = || Noise(0x9E37_79B9);
    let tap = {
        let (mut noise, mut low, mut tone) = (noise(), Filter::default(), slide(210.0, 140.0, 0.05));
        make(0.08, move |t| low.low(noise.next(), 1800.0) * fade(t, 0.008) + 0.5 * tone(t) * fade(t, 0.015))
    };
    let thud = {
        let (mut noise, mut low, mut tone) = (noise(), Filter::default(), slide(150.0, 55.0, 0.12));
        make(0.3, move |t| tone(t) * fade(t, 0.06) + 0.7 * low.low(noise.next(), 900.0) * fade(t, 0.02))
    };
    let jump = {
        let mut tone = slide(240.0, 560.0, 0.16);
        make(0.2, move |t| tone(t) * (t / 0.02).min(1.0) * fade(t, 0.09))
    };
    let land = {
        let (mut noise, mut low, mut tone) = (noise(), Filter::default(), slide(110.0, 48.0, 0.1));
        make(0.26, move |t| tone(t) * fade(t, 0.05) + 1.2 * low.low(noise.next(), 500.0) * fade(t, 0.04))
    };
    let coin = make(0.55, |t| bell(t, 987.8, 0.05) * fade(t, 0.03) + bell(t - 0.07, 1318.5, 0.16));
    let throw = {
        let (mut noise, mut low, mut high) = (noise(), Filter::default(), Filter::default());
        make(0.26, move |t| {
            let part = t / 0.26;
            let height = 500.0 + 2500.0 * (part * std::f32::consts::PI).sin();
            low.low(high.high(noise.next(), height * 0.5), height) * (part * std::f32::consts::PI).sin().powi(2)
        })
    };
    let crash = {
        let (mut noise, mut low) = (noise(), Filter::default());
        make(0.9, move |t| {
            let shards: f32 =
                [523.0, 1187.0, 1733.0, 2411.0, 3307.0].iter().map(|h| (TAU * h * t).sin() * fade(t, 90.0 / h)).sum();
            low.low(noise.next(), 5000.0 * fade(t, 0.4)) * 2.0 * fade(t, 0.16) + 0.15 * shards
        })
    };
    let win = make(1.6, |t| {
        let notes = [(0.0, 523.25), (0.13, 659.26), (0.26, 783.99), (0.39, 1046.5)];
        notes.iter().map(|(at, hertz)| bell(t - at, *hertz, if *at > 0.3 { 0.45 } else { 0.2 })).sum()
    });
    [tap, thud, jump, land, coin, throw, crash, win]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sounds_begin_and_end_in_silence() {
        for (n, sound) in all().iter().enumerate() {
            let seconds = sound.len() as f32 / RATE as f32;
            assert!((0.05..2.0).contains(&seconds), "{n}: {seconds} s");
            assert!(sound[0].abs() < 0.01 && sound[sound.len() - 1].abs() < 0.01, "{n} clicks");
            let loudest = sound.iter().fold(0.0f32, |most, v| most.max(v.abs()));
            assert!((loudest - 0.8).abs() < 1e-3, "{n}: {loudest}");
            // Most of it is over long before the end, or the end would be cut off.
            let energy = |part: &[f32]| part.iter().map(|v| v * v).sum::<f32>();
            assert!(energy(&sound[sound.len() * 9 / 10..]) < 0.02 * energy(sound), "{n} is cut off");
        }
        assert_eq!(all(), all());
    }
}
