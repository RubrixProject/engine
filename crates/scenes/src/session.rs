//! Draws frames, measures them, and says what happened. The same for scenes and for games.

use std::time::{Duration, Instant};

use gpu::{Gpu, Texture};
use renderer::{Camera, Detail, Error, Renderer, Scene, Seen, Settings, Shot};
use serde_json::{Map, Value, json};

use crate::{Picture, Pixels};

/// Milliseconds with four digits after the point. More only makes files longer.
pub fn ms(time: f64) -> f64 {
    (time * 1e4).round() / 1e4
}

/// Megabytes with one digit after the point.
pub fn mb(bytes: u64) -> f64 {
    (bytes as f64 / 1e5).round() / 10.0
}

/// So many times are remembered, which are nine minutes at 60 frames per second. Then new ones replace the oldest.
const REMEMBERED: usize = 1 << 15;

/// How long something took in many frames, in milliseconds.
#[derive(Clone, Debug, Default)]
pub struct Times(Vec<f64>, usize);

impl Times {
    pub fn add(&mut self, time: Duration) {
        self.add_ms(time.as_secs_f64() * 1e3);
    }

    pub fn add_ms(&mut self, ms: f64) {
        if self.0.len() < REMEMBERED {
            self.0.push(ms);
        } else {
            self.0[self.1 % REMEMBERED] = ms;
        }
        self.1 += 1;
    }

    /// Median and 99th percentile. Nothing for cards that cannot tell the time.
    pub fn facts(&self) -> Value {
        let mut all = self.0.clone();
        all.sort_by(f64::total_cmp);
        let at = |percent: usize| all.get(all.len().saturating_sub(1) * percent / 100).copied().map(ms);
        json!({ "median": at(50), "p99": at(99) })
    }
}

/// After so many pictures, everything exists that the next ones need. What the start left behind can go.
const SETTLED: u64 = 100;

/// A card, somebody who draws with it, and a picture that is drawn again and again.
pub struct Session {
    gpu: Gpu,
    renderer: Renderer,
    /// Its own picture. Whoever draws into a window needs none.
    texture: Option<Texture>,
    /// Of the last picture.
    size: Pixels,
    detail: Detail,
    clock: Instant,
    /// When something was finished for the first time, in milliseconds.
    reached: Vec<(&'static str, f64)>,
    drawn: u64,
    /// Since the times were forgotten.
    frames: u64,
    on_cpu: Times,
    on_card: Times,
    passes: Vec<(&'static str, Times)>,
    seen: Seen,
    shadows: Vec<Seen>,
}

impl Session {
    /// Opens the card while something else is built, because both take a while. The clock began together with the work
    /// that shall be measured.
    pub fn open_while<T>(
        card: &gpu::Settings,
        size: Pixels,
        detail: Detail,
        clock: Instant,
        build: impl FnOnce() -> Result<T, Error>,
    ) -> Result<(Session, T), Error> {
        std::thread::scope(|scope| {
            let session = scope.spawn(|| Session::open(card, Some(size), detail, clock));
            let built = build();
            Ok((session.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic))?, built?))
        })
    }

    /// Without a size, it can only draw into textures of others, see [`Session::draw_into`].
    pub fn open(card: &gpu::Settings, size: Option<Pixels>, detail: Detail, clock: Instant) -> Result<Session, Error> {
        let gpu = Gpu::open(card)?;
        let renderer = Renderer::new(&gpu, &Settings::default())?;
        let texture = size.map(|(width, height)| Renderer::picture(&gpu, width, height)).transpose()?;
        let mut session = Session {
            gpu,
            renderer,
            texture,
            size: size.unwrap_or_default(),
            detail,
            clock,
            reached: Vec::new(),
            drawn: 0,
            frames: 0,
            on_cpu: Times::default(),
            on_card: Times::default(),
            passes: Vec::new(),
            seen: Seen::default(),
            shadows: Vec::new(),
        };
        session.reach("renderer");
        Ok(session)
    }

    pub fn gpu(&self) -> &Gpu {
        &self.gpu
    }

    /// Writes down that something has happened for the first time.
    pub fn reach(&mut self, what: &'static str) {
        self.reached_after(what, self.clock.elapsed());
    }

    /// The same for something that happened before there was a session.
    pub fn reached_after(&mut self, what: &'static str, time: Duration) {
        self.reached.push((what, time.as_secs_f64() * 1e3));
    }

    /// Brings a finished scene to the card, all of it at once.
    pub fn load(&mut self, scene: &mut Scene) -> Result<(), Error> {
        self.reach("scene_built");
        self.renderer.load(&self.gpu, scene)?;
        // What the card did until now is no frame.
        while self.renderer.next_report().is_some() {}
        self.reach("scene_loaded");
        Ok(())
    }

    /// Draws one frame. Returns how long the processor only waited for the card.
    pub fn draw(&mut self, scene: &mut Scene, camera: Camera) -> Result<Duration, Error> {
        let Some(texture) = self.texture.take() else {
            return Err(Error::Refused("this session has no picture of its own".into()));
        };
        let result = self.draw_into(scene, camera, &texture);
        self.texture = Some(texture);
        result
    }

    /// Its own picture gets another size.
    pub fn resize(&mut self, (width, height): Pixels) -> Result<(), Error> {
        if self.texture.as_ref().is_some_and(|t| (t.width(), t.height()) != (width, height)) {
            self.renderer.finish(&self.gpu)?;
            self.texture = None;
            self.texture = Some(Renderer::picture(&self.gpu, width, height)?);
        }
        Ok(())
    }

    /// Waits until the card can take another frame. Then the next one does not wait, and nobody has to hold on to the
    /// scene for that long.
    pub fn wait(&mut self) -> Result<(), Error> {
        self.renderer.wait(&self.gpu)
    }

    /// Waits until the card has finished everything.
    pub fn finish(&mut self) -> Result<(), Error> {
        self.renderer.finish(&self.gpu)
    }

    /// Draws one frame into the picture of somebody else.
    pub fn draw_into(&mut self, scene: &mut Scene, camera: Camera, picture: &Texture) -> Result<Duration, Error> {
        let began = Instant::now();
        self.size = (picture.width(), picture.height());
        self.renderer.draw(&self.gpu, scene, &[Shot { camera, detail: self.detail, picture, overlay: true }])?;
        let took = began.elapsed();
        let mut waited = self.renderer.waited();
        self.on_cpu.add(took.saturating_sub(waited));
        self.drawn += 1;
        if self.drawn == 1 {
            self.renderer.finish(&self.gpu)?;
            self.reach("first_picture");
            waited += began.elapsed() - took;
        }
        if self.drawn == SETTLED {
            sandbox::Memory::return_unused();
        }
        self.frames += 1;
        self.collect();
        Ok(waited)
    }

    fn collect(&mut self) {
        while let Some(done) = self.renderer.next_report() {
            self.on_card.add_ms(done.total);
            for (name, ms) in &done.passes {
                match self.passes.iter_mut().find(|(n, _)| n == name) {
                    Some((_, all)) => all.add_ms(*ms),
                    None => {
                        let mut all = Times::default();
                        all.add_ms(*ms);
                        self.passes.push((name, all));
                    }
                }
            }
            self.seen = done.shots.first().copied().unwrap_or_default();
            self.shadows.clone_from(&done.shadows);
        }
    }

    /// Forgets all times of frames, so that the next ones are measured alone.
    pub fn forget_times(&mut self) -> Result<(), Error> {
        self.renderer.finish(&self.gpu)?;
        self.collect();
        (self.frames, self.on_cpu, self.on_card) = (0, Times::default(), Times::default());
        self.passes.clear();
        Ok(())
    }

    /// Everything that was measured. What was seen is from the last frame.
    pub fn facts(&mut self, scene: &Scene) -> Result<Map<String, Value>, Error> {
        self.renderer.finish(&self.gpu)?;
        self.collect();
        let (card, seen, memory) = (self.gpu.card(), &self.seen, self.gpu.memory().unwrap_or_default());
        let private = sandbox::Memory::of_this_program().map_or(0, |m| m.private);
        let start: Map<_, _> = self.reached.iter().map(|(what, at)| ((*what).to_owned(), ms(*at).into())).collect();
        let passes: Map<_, _> = self.passes.iter().map(|(name, all)| ((*name).to_owned(), all.facts())).collect();
        let shadow = |s: &Seen| json!({ "drawn": s.drawn(), "triangles": s.triangles, "too_much": s.too_much, "layers": s.layers() });
        let facts = json!({
            "backend": card.backend.name(),
            "card": card.name,
            "driver": card.driver,
            "optimised": !cfg!(debug_assertions),
            "size": [self.size.0, self.size.1],
            "frames": self.frames,
            "start_ms": start,
            "cpu_ms": self.on_cpu.facts(),
            "gpu_ms": self.on_card.facts(),
            "passes_ms": passes,
            "objects": {
                "all": scene.len(),
                "drawn": seen.drawn(),
                "too_small": seen.too_small,
                "too_much": seen.too_much,
                "levels": seen.levels,
            },
            "particles": { "drawn": scene.particles.drawn(), "effects_left_out": scene.particles.left_out() },
            "triangles": seen.triangles,
            "layers": seen.layers(),
            "shadows": self.shadows.iter().map(shadow).collect::<Vec<_>>(),
            "memory_mb": { "private": mb(private), "on_card": mb(memory.on_card), "shared": mb(memory.shared) },
        });
        Ok(match facts {
            Value::Object(facts) => facts,
            _ => Map::new(),
        })
    }

    /// The last frame.
    pub fn picture(&self) -> Result<Picture, Error> {
        let texture = self.texture.as_ref();
        let texture = texture.ok_or_else(|| Error::Refused("this session has no picture of its own".into()))?;
        Ok(Picture::read(&self.gpu, texture)?)
    }
}
