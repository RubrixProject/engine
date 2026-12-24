//! Pictures that appear in a window. Whoever owns the window hands it over, and nothing here knows how it was made.

use std::time::{Duration, Instant};

use crate::resource::{Format, Texture};
use crate::{Error, Gpu};

/// So many finished pictures may wait for the monitor. More would keep a slow computer busy without a break, but each
/// one delays what a player sees by a whole picture and takes 8 MB at 1920x1080.
const WAITING: u32 = 1;

/// The inside of a window. It follows the size of the window when somebody says so.
pub struct Screen {
    surface: wgpu::Surface<'static>,
    settings: wgpu::SurfaceConfiguration,
    pixels: Format,
    /// Has to be told to the driver before the next picture.
    outdated: bool,
    waited: Duration,
}

/// The next picture of a window. It appears with [`Next::show`]. Without that, the window keeps the last one.
pub struct Next {
    raw: wgpu::SurfaceTexture,
    texture: Texture,
}

impl Screen {
    /// Uses the inside of this window. `size` is its size in pixels. A window without any, for example because it is
    /// minimised, gets no pictures.
    pub fn new<W>(gpu: &Gpu, window: W, size: (u32, u32)) -> Result<Screen, Error>
    where
        W: Into<wgpu::SurfaceTarget<'static>>,
    {
        Screen::with(gpu, window, size, Format::ColourSrgb)
    }

    /// The same with [`Format::Plain`] for a program that mixes finished colours, such as the panels of a tool.
    pub fn with<W>(gpu: &Gpu, window: W, size: (u32, u32), pixels: Format) -> Result<Screen, Error>
    where
        W: Into<wgpu::SurfaceTarget<'static>>,
    {
        let refused = |why: &str| Error::Missing(format!("{} cannot draw into this window: {why}", gpu.card().name));
        let surface = gpu.instance.create_surface(window).map_err(|e| refused(&e.to_string()))?;
        let can = surface.get_capabilities(&gpu.adapter);
        let format = pixels.native();
        if !can.formats.contains(&format) {
            return Err(refused("it does not offer our kind of pixels"));
        }
        let settings = wgpu::SurfaceConfiguration {
            // Copying out of it is for tests that look at what a window would show.
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | (can.usages & wgpu::TextureUsages::COPY_SRC),
            format,
            color_space: Default::default(),
            width: size.0,
            height: size.1,
            present_mode: wgpu::PresentMode::AutoVsync,
            desired_maximum_frame_latency: WAITING,
            alpha_mode: wgpu::CompositeAlphaMode::Auto,
            view_formats: Vec::new(),
        };
        Ok(Screen { surface, settings, pixels, outdated: true, waited: Duration::ZERO })
    }

    /// Call it when the window has another size.
    pub fn resize(&mut self, (width, height): (u32, u32)) {
        self.outdated |= (self.settings.width, self.settings.height) != (width, height);
        (self.settings.width, self.settings.height) = (width, height);
    }

    /// Pictures without waiting for the monitor. For measuring how fast they could be.
    pub fn without_waiting(&mut self) {
        self.settings.present_mode = wgpu::PresentMode::AutoNoVsync;
        self.outdated = true;
    }

    /// Waits until the monitor wants another picture. `None` if the window cannot show one at the moment. Try again a
    /// little later then.
    pub fn next(&mut self, gpu: &Gpu) -> Result<Option<Next>, Error> {
        let most = gpu.max_texture_side();
        if self.settings.width == 0 || self.settings.height == 0 {
            return Ok(None);
        }
        (self.settings.width, self.settings.height) = (self.settings.width.min(most), self.settings.height.min(most));
        let began = Instant::now();
        // A second time, if the window has changed since it was looked at.
        for _ in 0..2 {
            if std::mem::take(&mut self.outdated) {
                gpu.make("window", |device| self.surface.configure(device, &self.settings))?;
            }
            let next = gpu.make("window", |_| self.surface.get_current_texture())?;
            use wgpu::CurrentSurfaceTexture::*;
            self.outdated = matches!(next, Suboptimal(_) | Outdated);
            match next {
                Success(raw) | Suboptimal(raw) => {
                    self.waited = began.elapsed();
                    return Ok(Some(Next { texture: Texture::of_window(raw.texture.clone(), self.pixels), raw }));
                }
                Timeout | Occluded => return Ok(None),
                Outdated => {}
                Lost | Validation => {
                    gpu.check()?;
                    return Err(Error::invalid("window", "the card can no longer draw into it"));
                }
            }
        }
        Ok(None)
    }

    /// How long the last call of [`Screen::next`] took, which is time that nobody needed.
    pub fn waited(&self) -> Duration {
        self.waited
    }
}

impl Next {
    /// Draw into this.
    pub fn texture(&self) -> &Texture {
        &self.texture
    }

    /// Shows what was sent to the card for this picture until now.
    pub fn show(self, gpu: &Gpu) -> Result<(), Error> {
        gpu.queue.present(self.raw);
        gpu.check()
    }
}
