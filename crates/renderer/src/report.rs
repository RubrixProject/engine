use gpu::Finished;

/// What one view saw.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Seen {
    /// Objects in each level of detail, the finest first.
    pub levels: [u32; assets::MAX_LEVELS],
    /// Objects in sight that would not cover a pixel, so they were left out.
    pub too_small: u32,
    pub triangles: u32,
    /// See [`Seen::layers`].
    pub parts: u32,
    /// Objects that were left out because everything together would have covered the picture too often.
    pub too_much: u32,
}

impl Seen {
    /// Objects that were drawn. Others may hide them.
    pub fn drawn(&self) -> u32 {
        self.levels.iter().sum()
    }

    /// How often all objects together would cover the whole picture, if each one was as large as the circle around it.
    /// Objects that cover less than a thousandth of the picture do not count. The card only draws the first 256 layers.
    pub fn layers(&self) -> f32 {
        self.parts as f32 / 1024.0
    }
}

/// What the card did for one frame.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Report {
    /// Number of the frame, counted from 1.
    pub number: u64,
    /// Milliseconds for each kind of pass.
    pub passes: Vec<(&'static str, f64)>,
    /// Milliseconds from the first pass to the end of the last one.
    pub total: f64,
    /// What each camera saw. Empty as long as there is nothing in the scene.
    pub shots: Vec<Seen>,
    /// What the sun saw, in each of its pictures for each of the shots.
    pub shadows: Vec<Seen>,
}

impl Report {
    /// `stats` numbers for each view, and `each` views for each shot: the camera, then the sun.
    pub(crate) fn read(&mut self, done: &Finished, stats: usize, each: usize) {
        self.number = done.number;
        self.total = done.total;
        self.passes.clear();
        for (name, ms) in &done.passes {
            match self.passes.iter_mut().find(|(n, _)| n == name) {
                Some((_, sum)) => *sum += ms,
                None => self.passes.push((name, *ms)),
            }
        }
        self.shots.clear();
        self.shadows.clear();
        for (n, view) in done.read(0).chunks_exact(stats * 4).enumerate() {
            let number = |n: usize| view.get(n * 4..n * 4 + 4).map_or(0, bytemuck::pod_read_unaligned::<u32>);
            let seen = Seen {
                levels: std::array::from_fn(number),
                too_small: number(assets::MAX_LEVELS),
                triangles: number(assets::MAX_LEVELS + 1),
                parts: number(assets::MAX_LEVELS + 2),
                too_much: number(assets::MAX_LEVELS + 3),
            };
            if n % each == 0 { self.shots.push(seen) } else { self.shadows.push(seen) }
        }
    }
}
