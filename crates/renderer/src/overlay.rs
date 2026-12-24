//! Flat marks on top of a finished picture, such as letters. They know nothing of light, and nothing hides them.

use std::ops::Range;

use gpu::{Bind, Buffer, Format, Frame, Group, Layout, Sampler, Texture, TextureSpec, Uses};

use crate::Error;
pub use crate::record::Mark;

/// Everything that lies on top of the pictures of a scene.
#[derive(Default)]
pub struct Overlay {
    marks: Vec<Mark>,
    changed: bool,
    /// Rows of the texture from above, as far as somebody has drawn into them.
    ink: Vec<u8>,
    /// Rows that the card does not know yet.
    new_ink: Range<u32>,
    card: Option<Card>,
}

struct Card {
    marks: Buffer,
    ink: Texture,
    group: Group,
}

impl Overlay {
    /// So many marks can be seen at once.
    pub const MOST: usize = 4096;
    /// Width and height of the texture that all marks share.
    pub const INK: u32 = 1024;

    /// Replaces all marks. Those that are too many are left out.
    pub fn set(&mut self, marks: &[Mark]) {
        self.marks.clear();
        self.marks.extend_from_slice(&marks[..marks.len().min(Overlay::MOST)]);
        self.changed = true;
    }

    pub fn marks(&self) -> &[Mark] {
        &self.marks
    }

    /// Draws a part of the texture: how far each place is inside of a shape, where 128 is the edge. Whatever lies
    /// outside of the texture is left out.
    pub fn draw_ink(&mut self, [x, y]: [u32; 2], width: u32, distances: &[u8]) {
        let side = Overlay::INK as usize;
        if width == 0 || x + width > Overlay::INK {
            return;
        }
        for (row, line) in (y..Overlay::INK).zip(distances.chunks_exact(width as usize)) {
            let start = row as usize * side;
            if self.ink.len() < start + side {
                self.ink.resize(start + side, 0);
            }
            self.ink[start + x as usize..][..width as usize].copy_from_slice(line);
            let new = &mut self.new_ink;
            *new = if new.start >= new.end { row..row + 1 } else { new.start.min(row)..new.end.max(row + 1) };
        }
    }

    /// Brings everything new to the card.
    pub(crate) fn sync(
        &mut self,
        frame: &mut Frame<'_>,
        layout: &Layout,
        shot: Bind<'_>,
        smooth: &Sampler,
    ) -> Result<(), Error> {
        if self.marks.is_empty() {
            return Ok(());
        }
        let card = match &mut self.card {
            Some(card) => card,
            None => {
                let gpu = frame.gpu();
                let marks = gpu.buffer("marks", (Overlay::MOST * size_of::<Mark>()) as u64, Uses::TABLE)?;
                let ink = gpu.texture(&TextureSpec::new("ink", Format::One, Overlay::INK, Overlay::INK))?;
                let binds = [shot, Bind::Buffer(&marks), Bind::Texture(&ink), Bind::Sampler(smooth)];
                let group = gpu.group("marks", layout, &binds)?;
                self.card.insert(Card { marks, ink, group })
            }
        };
        if std::mem::take(&mut self.changed) {
            frame.upload(&card.marks, 0, bytemuck::cast_slice(&self.marks))?;
        }
        let new = std::mem::take(&mut self.new_ink);
        if !new.is_empty() {
            let side = Overlay::INK as usize;
            let bytes = &self.ink[new.start as usize * side..new.end as usize * side];
            frame.upload_rows(&card.ink, 0, new, bytes)?;
        }
        Ok(())
    }

    /// What a pass needs to draw them, if there are any.
    pub(crate) fn on_card(&self) -> Option<(&Group, u32)> {
        let card = self.card.as_ref().filter(|_| !self.marks.is_empty())?;
        Some((&card.group, self.marks.len() as u32))
    }
}
