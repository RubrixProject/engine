//! Small things that fly for a moment: sparks, dust, smoke, glitter.
//!
//! The processor only knows that an effect began, where and when. The card calculates from the age of the effect where
//! each of its particles is, so nothing has to be remembered between two pictures.

use glam::Vec3;

use crate::record::{Burst, Kind, array};
use crate::{Camera, Position};

/// Every effect has so many particles. The shaders know this number, too.
pub(crate) const EACH: u32 = 32;
/// Particles in one frame.
pub const MAX_PARTICLES: u32 = 100_000;
/// Effects that can run at the same time.
pub(crate) const MAX_BURSTS: usize = (MAX_PARTICLES / EACH) as usize;
/// All particles together cover a picture at most so many times. The rest is left out. Without this, a game could keep
/// the card busy with smoke that is as large as a mountain.
const LAYERS: f32 = 64.0;

/// What an effect looks like.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    /// Hot metal that flies apart and falls down.
    Sparks,
    /// Whirls up from the ground and settles again.
    Dust,
    /// Rises slowly and spreads.
    Smoke,
    /// Golden points that twinkle.
    Glitter,
}

/// In the order of [`Effect`]. All lengths are for a scale of 1.
pub(crate) const KINDS: [Kind; 4] = [
    Kind {
        life: [0.25, 0.65],
        speed: [2.0, 6.5],
        rise: [1.0, 0.5],
        gravity: 9.8,
        drag: 1.6,
        size: [0.022, 0.006],
        start: 0.05,
        streak: 0.03,
        colour: [5.0, 2.0, 0.4],
        opacity: 0.0,
        late_colour: [3.0, 0.5, 0.04],
        twinkle: 0.0,
    },
    Kind {
        life: [0.45, 0.95],
        speed: [0.8, 2.4],
        rise: [0.25, 0.12],
        gravity: -0.3,
        drag: 3.5,
        size: [0.1, 0.36],
        start: 0.15,
        streak: 0.0,
        colour: [0.52, 0.45, 0.34],
        opacity: 0.3,
        late_colour: [0.55, 0.49, 0.4],
        twinkle: 0.0,
    },
    Kind {
        life: [1.1, 2.4],
        speed: [0.3, 1.1],
        rise: [0.8, 0.8],
        gravity: -1.1,
        drag: 1.4,
        size: [0.18, 0.75],
        start: 0.2,
        streak: 0.0,
        colour: [0.2, 0.2, 0.21],
        opacity: 0.38,
        late_colour: [0.38, 0.39, 0.41],
        twinkle: 0.0,
    },
    Kind {
        life: [0.5, 1.2],
        speed: [0.8, 2.6],
        rise: [1.0, 0.6],
        gravity: 1.6,
        drag: 2.2,
        size: [0.045, 0.02],
        start: 0.2,
        streak: 0.0,
        colour: [3.2, 1.9, 0.25],
        opacity: 0.0,
        late_colour: [3.6, 2.8, 0.9],
        twinkle: 1.0,
    },
];

/// One effect that runs.
#[derive(Clone, Copy, Debug)]
struct Running {
    kind: u32,
    place: Position,
    scale: f32,
    seed: u32,
    /// In the time of [`Particles::time`].
    began: f64,
}

/// All effects that run in a scene.
#[derive(Default)]
pub struct Particles {
    running: Vec<Running>,
    /// Seconds from the beginning to the newest state of the game, and to that from the one before.
    time: f64,
    step: f32,
    seed: u32,
    /// Particles in the last frame.
    drawn: u32,
    left_out: u64,
}

impl Particles {
    /// An effect begins here, in the newest state of the game. `scale` makes everything larger. If too many run
    /// already, or if this one is far too large, nothing happens.
    pub fn begin(&mut self, effect: Effect, place: Position, scale: f32) {
        if self.running.len() >= MAX_BURSTS || !(1e-3..=1e3).contains(&scale) {
            self.left_out += 1;
            return;
        }
        // Neighbouring numbers give completely different particles.
        self.seed = self.seed.wrapping_add(1);
        self.running.push(Running { kind: effect as u32, place, scale, seed: self.seed, began: self.time });
    }

    /// The game has made a step of this length. Belongs before everything that begins in it.
    pub fn advance(&mut self, seconds: f32) {
        self.step = if seconds.is_finite() { seconds.max(0.0) } else { 0.0 };
        // Pictures still show the time between the last two states.
        let shown = self.time;
        self.time += f64::from(self.step);
        self.running.retain(|r| shown - r.began < f64::from(KINDS[r.kind as usize].life[1]));
    }

    /// Effects that run.
    pub fn len(&self) -> usize {
        self.running.len()
    }

    pub fn is_empty(&self) -> bool {
        self.running.is_empty()
    }

    /// Particles in the last frame.
    pub fn drawn(&self) -> u32 {
        self.drawn
    }

    /// Effects that nobody saw, because there were too many or because they were too large.
    pub fn left_out(&self) -> u64 {
        self.left_out
    }

    pub(crate) fn begin_frame(&mut self) {
        self.drawn = 0;
    }

    /// Adds a row for every effect that a camera could see, the furthest first. `blend` is the one of the scene, and
    /// `pixels` how many of them a metre covers, one metre away.
    pub(crate) fn collect(
        &mut self,
        camera: &Camera,
        blend: f32,
        pixels: f32,
        picture: f32,
        rows: &mut Vec<Burst>,
        order: &mut Vec<(f32, usize)>,
    ) {
        if self.running.is_empty() {
            return;
        }
        let now = self.time - f64::from(self.step * (1.0 - blend.clamp(0.0, 1.0)));
        let forward = camera.rotation * Vec3::NEG_Z;
        order.clear();
        order.extend(self.running.iter().enumerate().filter_map(|(n, r)| {
            let age = now - r.began;
            let kind = &KINDS[r.kind as usize];
            let way = r.place.from(camera.position);
            let reach = (kind.speed[1] * kind.life[1] + kind.start + kind.size[1]) * r.scale;
            let seen = age >= 0.0 && age < f64::from(kind.life[1]) && way.dot(forward) > -reach;
            seen.then(|| (way.length(), n))
        }));
        order.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        // Whatever is close matters most, so it is counted first.
        let mut left = LAYERS * picture;
        order.retain(|(distance, n)| {
            let r = &self.running[*n];
            let [begin, end] = KINDS[r.kind as usize].size;
            let radius = begin.max(end) * r.scale * pixels / distance.max(0.3);
            let covered = EACH as f32 * (std::f32::consts::PI * radius * radius).min(picture);
            let fits = covered <= left;
            left -= if fits { covered } else { 0.0 };
            fits
        });
        let room = MAX_BURSTS.saturating_sub(rows.len());
        order.truncate(room);
        self.drawn += order.len() as u32 * EACH;
        rows.extend(order.iter().rev().map(|(_, n)| {
            let Running { kind, place, scale, seed, began } = self.running[*n];
            let age = (now - began) as f32;
            Burst { place: array(place.from(camera.position)), age, scale, kind, seed, unused: 0 }
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn collect(particles: &mut Particles, blend: f32) -> Vec<Burst> {
        let (mut rows, camera) = (Vec::new(), Camera::new(Position::ORIGIN));
        particles.begin_frame();
        particles.collect(&camera, blend, 1000.0, 1920.0 * 1080.0, &mut rows, &mut Vec::new());
        rows
    }

    fn at(z: f32) -> Position {
        Position::near(Vec3::new(0.0, 0.0, z)).unwrap()
    }

    #[test]
    fn an_effect_begins_and_ends_with_the_picture_of_the_game() {
        let mut particles = Particles::default();
        particles.advance(0.1);
        particles.begin(Effect::Sparks, at(-5.0), 1.0);
        // The picture has not arrived at the state of the game in which it begins.
        assert_eq!(collect(&mut particles, 0.5), []);
        assert_eq!(collect(&mut particles, 1.0)[0].age, 0.0);
        particles.advance(0.1);
        assert!((collect(&mut particles, 0.25)[0].age - 0.025).abs() < 1e-6);
        assert_eq!(particles.drawn(), EACH);
        for _ in 0..10 {
            particles.advance(0.1);
        }
        assert!(particles.is_empty());
        assert_eq!((collect(&mut particles, 1.0).len(), particles.drawn()), (0, 0));
    }

    #[test]
    fn the_furthest_effect_is_drawn_first() {
        let mut particles = Particles::default();
        for z in [-3.0, -9.0, -5.0, 200.0] {
            particles.begin(Effect::Dust, at(z), 1.0);
        }
        let rows = collect(&mut particles, 1.0);
        assert_eq!(rows.iter().map(|r| r.place[2]).collect::<Vec<_>>(), [-9.0, -5.0, -3.0]);
        assert!(rows[0].seed != rows[1].seed);
    }

    #[test]
    fn floods_have_an_end() {
        let mut particles = Particles::default();
        for n in 0..10_000 {
            particles.begin(Effect::Glitter, at(-10.0 - n as f32 * 0.01), 1.0);
        }
        assert_eq!((particles.len(), particles.left_out()), (MAX_BURSTS, 10_000 - MAX_BURSTS as u64));
        assert_eq!(collect(&mut particles, 1.0).len(), MAX_BURSTS);

        // Each of these clouds would fill the picture with all of its particles.
        let mut particles = Particles::default();
        for scale in [f32::NAN, 0.0, -1.0, f32::INFINITY, 1e9] {
            particles.begin(Effect::Smoke, at(-10.0), scale);
        }
        assert!(particles.is_empty());
        for _ in 0..1000 {
            particles.begin(Effect::Smoke, at(-10.0), 900.0);
        }
        particles.begin(Effect::Sparks, at(-20.0), 1.0);
        let rows = collect(&mut particles, 1.0);
        assert_eq!(rows.iter().filter(|r| r.kind == Effect::Smoke as u32).count(), (LAYERS / EACH as f32) as usize);
    }
}
