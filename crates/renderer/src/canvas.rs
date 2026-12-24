//! What a picture is drawn on before it is finished: light without an upper limit, and depth.

use gpu::{Bind, ColourTarget, Format, Frame, Group, Layout, Target, Texture, TextureSpec};

use crate::Error;

/// So many sizes are kept. A game has a large picture and a few small ones, such as a mirror or a map.
const KEPT: usize = 4;

pub(crate) struct Canvas {
    pub light: Texture,
    pub depth: Texture,
    /// For the pass that turns light into a picture.
    pub tone: Group,
    pub mask: Option<Mask>,
    last_used: u64,
}

/// Where marked things are, for their outlines. Only made when there are some.
pub(crate) struct Mask {
    /// With as many samples as everything else.
    pub drawn: Texture,
    /// The average of them.
    pub whole: Texture,
    pub group: Group,
}

impl Canvas {
    fn new_mask(&self, frame: &mut Frame<'_>, samples: u32, layout: &Layout) -> Result<Mask, Error> {
        let gpu = frame.gpu();
        let spec = TextureSpec::new("mask", Format::Plain, self.light.width(), self.light.height()).target();
        let drawn = gpu.texture(&TextureSpec { samples, ..spec })?;
        let whole = gpu.texture(&spec)?;
        let group = gpu.group("outline", layout, &[Bind::Texture(&whole)])?;
        // DX12 wants every new target to be cleared or filled before an average is written into it.
        let colour = ColourTarget { texture: &whole, layer: 0, clear: Some([0.0; 4]), resolve: None };
        drop(frame.draw("mask", &Target { colour: Some(colour), depth: None })?);
        Ok(Mask { drawn, whole, group })
    }
}

/// One canvas for each size that is in use.
#[derive(Default)]
pub(crate) struct Canvases {
    all: Vec<Canvas>,
    clock: u64,
}

impl Canvases {
    pub fn get(
        &mut self,
        frame: &mut Frame<'_>,
        (width, height): (u32, u32),
        samples: u32,
        tone: &Layout,
        shot: Bind<'_>,
        mask: Option<&Layout>,
    ) -> Result<&Canvas, Error> {
        self.clock += 1;
        let fits = |c: &Canvas| (c.light.width(), c.light.height()) == (width, height);
        let at = match self.all.iter().position(fits) {
            Some(at) => at,
            None => {
                if self.all.len() >= KEPT
                    && let Some(oldest) = (0..self.all.len()).min_by_key(|n| self.all[*n].last_used)
                {
                    self.all.swap_remove(oldest);
                }
                let gpu = frame.gpu();
                let spec =
                    |name, format| TextureSpec { samples, ..TextureSpec::new(name, format, width, height).target() };
                let light = gpu.texture(&spec("light", Format::Light))?;
                let depth = gpu.texture(&spec("depth", Format::Depth))?;
                let tone = gpu.group("tone", tone, &[shot, Bind::Texture(&light)])?;
                self.all.push(Canvas { light, depth, tone, mask: None, last_used: 0 });
                self.all.len() - 1
            }
        };
        let canvas = &mut self.all[at];
        canvas.last_used = self.clock;
        if let Some(layout) = mask.filter(|_| canvas.mask.is_none()) {
            canvas.mask = Some(canvas.new_mask(frame, samples, layout)?);
        }
        Ok(canvas)
    }
}
