//! Numbers that look random and are the same on every computer.

/// One number after the other (xorshift).
pub struct Random(pub u32);

impl Random {
    /// From 0 to 1, without 1.
    pub fn unit(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (self.0 >> 8) as f32 / 16_777_216.0
    }

    pub fn between(&mut self, low: f32, high: f32) -> f32 {
        low + (high - low) * self.unit()
    }

    /// One of so many, counted from 0.
    pub fn below(&mut self, count: usize) -> usize {
        (self.unit() * count as f32) as usize % count
    }
}

/// A number from 0 to 1 that is always the same for the same place.
pub fn chance(x: u32, y: u32, seed: u32) -> f32 {
    let mut n = x.wrapping_mul(0x8DA6_B343) ^ y.wrapping_mul(0xD816_3841) ^ seed.wrapping_mul(0xCB1A_B31F);
    n = (n ^ (n >> 15)).wrapping_mul(0x2C1B_3C6D);
    n = (n ^ (n >> 12)).wrapping_mul(0x297A_2D39);
    ((n ^ (n >> 15)) >> 8) as f32 / 16_777_216.0
}

/// From `a` to `b`.
pub fn lerp(a: f32, b: f32, share: f32) -> f32 {
    a + (b - a) * share
}

/// From 0 at `low` to 1 at `high`, without corners.
pub fn smooth(low: f32, high: f32, x: f32) -> f32 {
    let share = ((x - low) / (high - low)).clamp(0.0, 1.0);
    share * share * (3.0 - 2.0 * share)
}

/// Soft hills from 0 to 1, `across` and `down` of them before they repeat.
pub fn hills(x: f32, y: f32, [across, down]: [u32; 2], seed: u32) -> f32 {
    let (x, y) = (x.rem_euclid(1.0) * across as f32, y.rem_euclid(1.0) * down as f32);
    let (u, v) = (smooth(0.0, 1.0, x.fract()), smooth(0.0, 1.0, y.fract()));
    let at = |dx: u32, dy: u32| chance((x as u32 + dx) % across, (y as u32 + dy) % down, seed);
    lerp(lerp(at(0, 0), at(1, 0), u), lerp(at(0, 1), at(1, 1), u), v)
}
