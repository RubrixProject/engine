//! Frames: everything that is recorded, sent to the card together, and measured.
//!
//! [`Frames`] keeps what a frame needs again and again: memory for uploads, for answers and for timings. After the
//! first few frames nothing is created any more.

use std::collections::VecDeque;
use std::ops::Range;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use bytemuck::Pod;

use crate::pipeline::{ComputePipeline, DrawPipeline};
use crate::resource::{Bind, Buffer, Format, Group, Texture};
use crate::{Error, Gpu};

/// Frames that the card may still be working on when the next one is recorded. More would only add delay.
const UNDER_WAY: usize = 2;
/// Passes that can be timed in one frame.
const PASSES: u32 = 32;
/// Size of a time stamp.
const STAMP: u64 = 8;
/// Bytes of one piece of memory for uploads. Larger uploads get a piece of their own.
const PIECE: u64 = 1 << 20;
/// Rows of a texture begin at multiples of this in a buffer.
const ROW: u64 = 256;

/// Memory of the computer that the card can copy from.
struct Piece {
    buffer: wgpu::Buffer,
    view: Option<wgpu::BufferViewMut>,
    used: u64,
}

/// Memory of the computer that the card has copied to.
struct Answer {
    number: u64,
    buffer: wgpu::Buffer,
    /// 0 while the card works, 1 when it can be read, 2 if it never will be.
    state: Arc<AtomicU8>,
    passes: Vec<&'static str>,
    parts: Vec<Range<u64>>,
}

/// What one frame did, known a little later.
#[derive(Debug, Default)]
pub struct Finished {
    /// Number of the frame, counted from 1.
    pub number: u64,
    /// Milliseconds of the card for each pass, in the order they were recorded.
    pub passes: Vec<(&'static str, f64)>,
    /// From the beginning of the first pass to the end of the last one, in milliseconds.
    pub total: f64,
    data: Vec<u8>,
    parts: Vec<Range<usize>>,
}

impl Finished {
    /// What was asked for with the n-th [`Frame::read`].
    pub fn read(&self, n: usize) -> &[u8] {
        self.parts.get(n).and_then(|p| self.data.get(p.clone())).unwrap_or_default()
    }
}

pub struct Frames {
    free: Vec<Piece>,
    open: Vec<Piece>,
    /// Pieces that the card has read, ready to be written again.
    back: Arc<Mutex<Vec<Piece>>>,
    under_way: VecDeque<u64>,
    answers: VecDeque<Answer>,
    spare: Vec<Answer>,
    finished: VecDeque<Finished>,
    last: Finished,
    stamps: Option<(wgpu::QuerySet, wgpu::Buffer)>,
    number: u64,
    waited: Duration,
    upload_memory: u64,
}

impl Frames {
    pub fn new(gpu: &Gpu) -> Result<Frames, Error> {
        let slots = UNDER_WAY as u32 + 1;
        let stamps = if gpu.has_timestamps() {
            let count = slots * PASSES * 2;
            let set = wgpu::QuerySetDescriptor { label: Some("times"), ty: wgpu::QueryType::Timestamp, count };
            let resolved = wgpu::BufferDescriptor {
                label: Some("times"),
                size: u64::from(count) * STAMP,
                usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            };
            Some(gpu.make("times", |d| (d.create_query_set(&set), d.create_buffer(&resolved)))?)
        } else {
            None
        };
        Ok(Frames {
            free: Vec::new(),
            open: Vec::new(),
            back: Arc::default(),
            under_way: VecDeque::new(),
            answers: VecDeque::new(),
            spare: Vec::new(),
            finished: VecDeque::new(),
            last: Finished::default(),
            stamps,
            number: 0,
            waited: Duration::ZERO,
            upload_memory: 0,
        })
    }

    /// Waits until the card is not too far behind for another frame.
    pub fn wait(&mut self, gpu: &Gpu) -> Result<(), Error> {
        while self.under_way.len() >= UNDER_WAY {
            if let Some(oldest) = self.under_way.pop_front() {
                gpu.wait(oldest)?;
            }
        }
        Ok(())
    }

    /// Begins a frame. Waits first if the card is too far behind.
    pub fn begin<'a>(&'a mut self, gpu: &'a Gpu) -> Result<Frame<'a>, Error> {
        gpu.poll()?;
        let start = Instant::now();
        self.wait(gpu)?;
        self.waited = start.elapsed();
        self.collect(gpu)?;
        self.number += 1;
        let encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("frame") });
        let mut answer = match self.spare.pop() {
            Some(answer) => answer,
            None => self.new_answer(gpu, u64::from(PASSES) * 2 * STAMP + 4096)?,
        };
        answer.number = self.number;
        answer.passes.clear();
        answer.parts.clear();
        Ok(Frame { gpu, frames: self, encoder, answer, answered: u64::from(PASSES) * 2 * STAMP })
    }

    /// How long the last [`Frames::begin`] waited for the card. This time is free for other work.
    pub fn waited(&self) -> Duration {
        self.waited
    }

    /// Number of the frame that was begun last.
    pub fn number(&self) -> u64 {
        self.number
    }

    /// The oldest finished frame that was not looked at yet. Only the last few are kept.
    pub fn next_finished(&mut self) -> Option<&Finished> {
        self.last = self.finished.pop_front()?;
        Some(&self.last)
    }

    /// Waits for all frames, so that [`Frames::next_finished`] knows them.
    pub fn finish(&mut self, gpu: &Gpu) -> Result<(), Error> {
        gpu.wait_until_idle()?;
        self.under_way.clear();
        self.collect(gpu)
    }

    fn new_answer(&self, gpu: &Gpu, size: u64) -> Result<Answer, Error> {
        let usage = wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ;
        let description = wgpu::BufferDescriptor { label: Some("answers"), size, usage, mapped_at_creation: false };
        let buffer = gpu.make("answers", |d| d.create_buffer(&description))?;
        Ok(Answer { number: 0, buffer, state: Arc::default(), passes: Vec::new(), parts: Vec::new() })
    }

    /// Reads the answers that arrived.
    fn collect(&mut self, gpu: &Gpu) -> Result<(), Error> {
        self.free.append(&mut self.back.lock().unwrap_or_else(PoisonError::into_inner));
        while let Some(front) = self.answers.front() {
            match front.state.load(Ordering::Acquire) {
                0 => break,
                1 => {}
                _ => {
                    self.answers.pop_front();
                    gpu.check()?;
                    continue;
                }
            }
            let Some(answer) = self.answers.pop_front() else { break };
            let mut done = if self.finished.len() >= 8 {
                self.finished.pop_front().unwrap_or_default()
            } else {
                Finished::default()
            };
            done.number = answer.number;
            let view =
                answer.buffer.slice(..).get_mapped_range().map_err(|e| Error::invalid("answers", e.to_string()))?;
            done.data.clear();
            done.data.extend_from_slice(&view);
            drop(view);
            answer.buffer.unmap();
            done.parts.clear();
            done.parts.extend(answer.parts.iter().map(|p| p.start as usize..p.end as usize));
            done.passes.clear();
            let tick = f64::from(gpu.queue.get_timestamp_period()) / 1e6;
            let stamp = |n: usize| {
                let at = n * STAMP as usize;
                done.data.get(at..at + 8).map_or(0, bytemuck::pod_read_unaligned::<u64>)
            };
            for (n, name) in answer.passes.iter().enumerate() {
                done.passes.push((name, stamp(2 * n + 1).saturating_sub(stamp(2 * n)) as f64 * tick));
            }
            let first = (0..answer.passes.len()).map(|n| stamp(2 * n)).min().unwrap_or(0);
            let end = (0..answer.passes.len()).map(|n| stamp(2 * n + 1)).max().unwrap_or(0);
            done.total = end.saturating_sub(first) as f64 * tick;
            self.finished.push_back(done);
            self.spare.push(answer);
        }
        Ok(())
    }

    /// Room for an upload: a piece of memory and the place in it.
    fn reserve(&mut self, gpu: &Gpu, size: u64, step: u64) -> Result<(usize, u64), Error> {
        let fits = |p: &Piece| p.used.next_multiple_of(step) + size <= p.buffer.size();
        let at = match self.open.iter().position(fits) {
            Some(at) => at,
            None => {
                let piece = match self.free.iter().position(fits) {
                    Some(n) => self.free.swap_remove(n),
                    None => {
                        let usage = wgpu::BufferUsages::MAP_WRITE | wgpu::BufferUsages::COPY_SRC;
                        let size = size.max(PIECE).next_multiple_of(4);
                        let description =
                            wgpu::BufferDescriptor { label: Some("uploads"), size, usage, mapped_at_creation: true };
                        let buffer = gpu.make("uploads", |d| d.create_buffer(&description))?;
                        self.upload_memory += size;
                        Piece { buffer, view: None, used: 0 }
                    }
                };
                self.open.push(piece);
                self.open.len() - 1
            }
        };
        let piece = &mut self.open[at];
        if piece.view.is_none() {
            let view = piece.buffer.slice(..).get_mapped_range_mut();
            piece.view = Some(view.map_err(|e| Error::invalid("uploads", e.to_string()))?);
        }
        let offset = piece.used.next_multiple_of(step);
        piece.used = offset + size;
        Ok((at, offset))
    }

    /// Bytes of the computer's memory that are kept for uploads.
    pub fn upload_memory(&self) -> u64 {
        self.upload_memory
    }

    /// Gives back memory for uploads that is not in use at the moment. After loading a large scene, for example.
    pub fn trim(&mut self) {
        self.free.append(&mut self.back.lock().unwrap_or_else(PoisonError::into_inner));
        for piece in self.free.drain(..) {
            self.upload_memory -= piece.buffer.size();
        }
    }
}

/// Where a pass draws to.
#[derive(Clone, Copy)]
pub struct ColourTarget<'a> {
    pub texture: &'a Texture,
    pub layer: usize,
    /// Fill it with this first. Otherwise what is there stays.
    pub clear: Option<[f64; 4]>,
    /// For a texture with several samples: the ordinary texture that receives the average.
    pub resolve: Option<&'a Texture>,
}

#[derive(Clone, Copy)]
pub struct DepthTarget<'a> {
    pub texture: &'a Texture,
    pub layer: usize,
    pub clear: Option<f32>,
    /// Will anybody read it after the pass?
    pub keep: bool,
}

#[derive(Clone, Copy, Default)]
pub struct Target<'a> {
    pub colour: Option<ColourTarget<'a>>,
    pub depth: Option<DepthTarget<'a>>,
}

/// One frame that is being recorded. Dropping it throws the commands away.
pub struct Frame<'a> {
    gpu: &'a Gpu,
    frames: &'a mut Frames,
    encoder: wgpu::CommandEncoder,
    answer: Answer,
    answered: u64,
}

impl Frame<'_> {
    pub fn gpu(&self) -> &Gpu {
        self.gpu
    }

    /// Copies bytes into a buffer before the passes that are recorded next. Length and place in steps of 4.
    pub fn upload(&mut self, to: &Buffer, offset: u64, bytes: &[u8]) -> Result<(), Error> {
        self.upload_parts(to, offset, &[bytes])
    }

    /// Like [`Frame::upload`], for bytes that lie in several places and shall end up behind each other.
    pub fn upload_parts(&mut self, to: &Buffer, offset: u64, parts: &[&[u8]]) -> Result<(), Error> {
        let size = parts.iter().map(|p| p.len() as u64).sum::<u64>();
        if size == 0 {
            return Ok(());
        }
        to.part(&(offset..offset + size))?;
        let (piece, start) = self.frames.reserve(self.gpu, size, 8)?;
        let piece = &mut self.frames.open[piece];
        let mut at = start as usize;
        if let Some(view) = &mut piece.view {
            for part in parts {
                view.slice(at..at + part.len()).copy_from_slice(part);
                at += part.len();
            }
        }
        self.encoder.copy_buffer_to_buffer(&piece.buffer, start, &to.raw, offset, size);
        Ok(())
    }

    /// Copies some rows of blocks into one of the versions of a texture. `bytes` holds these rows without gaps.
    pub fn upload_rows(&mut self, to: &Texture, level: u32, rows: Range<u32>, bytes: &[u8]) -> Result<(), Error> {
        let across = 0..to.level_size(level).0.div_ceil(to.format().block_side());
        self.upload_part(to, level, across, rows, bytes)
    }

    /// The same for a rectangle: these blocks of each of these rows.
    pub fn upload_part(
        &mut self,
        to: &Texture,
        level: u32,
        across: Range<u32>,
        rows: Range<u32>,
        bytes: &[u8],
    ) -> Result<(), Error> {
        let format = to.format();
        let (width, height) = to.level_size(level);
        let (wide, all) = (width.div_ceil(format.block_side()), format.rows(width, height).1);
        let count = rows.end.saturating_sub(rows.start);
        let row = across.end.saturating_sub(across.start) * format.block_bytes();
        if level >= to.levels()
            || rows.end > all
            || across.end > wide
            || count == 0
            || row == 0
            || bytes.len() as u64 != u64::from(row) * u64::from(count)
        {
            let what = format!("rows {rows:?} of {all} in version {level}, {} bytes", bytes.len());
            return Err(Error::invalid("texture", what));
        }
        let pitch = u64::from(row).next_multiple_of(ROW);
        let (piece, start) = self.frames.reserve(self.gpu, pitch * u64::from(count), ROW)?;
        let piece = &mut self.frames.open[piece];
        if let Some(view) = &mut piece.view {
            for (n, part) in bytes.chunks_exact(row as usize).enumerate() {
                let at = (start + n as u64 * pitch) as usize;
                view.slice(at..at + part.len()).copy_from_slice(part);
            }
        }
        let side = format.block_side();
        // Small versions are smaller than a block. The card still counts whole blocks.
        let full = |pixels: u32| pixels.next_multiple_of(side);
        let end = (rows.end * side).min(full(height));
        let right = (across.end * side).min(full(width));
        self.encoder.copy_buffer_to_texture(
            wgpu::TexelCopyBufferInfo {
                buffer: &piece.buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: start,
                    bytes_per_row: Some(pitch as u32),
                    rows_per_image: None,
                },
            },
            wgpu::TexelCopyTextureInfo {
                texture: &to.raw,
                mip_level: level,
                origin: wgpu::Origin3d { x: across.start * side, y: rows.start * side, z: 0 },
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::Extent3d {
                width: right - across.start * side,
                height: end - rows.start * side,
                depth_or_array_layers: 1,
            },
        );
        Ok(())
    }

    pub fn copy(&mut self, from: &Buffer, start: u64, to: &Buffer, offset: u64, size: u64) -> Result<(), Error> {
        if size > 0 {
            from.part(&(start..start + size))?;
            to.part(&(offset..offset + size))?;
            self.encoder.copy_buffer_to_buffer(&from.raw, start, &to.raw, offset, size);
        }
        Ok(())
    }

    /// Fills a part of a buffer with zeros.
    pub fn clear(&mut self, buffer: &Buffer, range: Range<u64>) -> Result<(), Error> {
        buffer.part(&range)?;
        self.encoder.clear_buffer(&buffer.raw, range.start, Some(range.end - range.start));
        Ok(())
    }

    /// Asks for a small part of a buffer as it is at this point. [`Finished::read`] has it when the frame is done.
    pub fn read(&mut self, from: &Buffer, range: Range<u64>) -> Result<(), Error> {
        from.part(&range)?;
        let size = range.end - range.start;
        let start = self.answered.next_multiple_of(8);
        if start + size > self.answer.buffer.size() {
            // Parts that were copied already have to come along.
            let larger = self.frames.new_answer(self.gpu, (start + size).next_multiple_of(4096) * 2)?;
            if self.answered > 0 {
                self.encoder.copy_buffer_to_buffer(
                    &self.answer.buffer,
                    0,
                    &larger.buffer,
                    0,
                    self.answer.buffer.size(),
                );
            }
            self.answer.buffer = larger.buffer;
        }
        self.encoder.copy_buffer_to_buffer(&from.raw, range.start, &self.answer.buffer, start, size);
        self.answered = start + size;
        self.answer.parts.push(start..start + size);
        Ok(())
    }

    /// Two places for time stamps, if there is room.
    fn time(&mut self, name: &'static str) -> Option<(u32, u32)> {
        let n = self.answer.passes.len() as u32;
        if n >= PASSES || self.frames.stamps.is_none() {
            return None;
        }
        self.answer.passes.push(name);
        let slot = (self.frames.number % (UNDER_WAY as u64 + 1)) as u32;
        let first = (slot * PASSES + n) * 2;
        Some((first, first + 1))
    }

    /// A pass that computes. It ends when the returned value is dropped.
    pub fn compute(&mut self, name: &'static str) -> ComputePass<'_> {
        let time = self.time(name);
        let timestamp_writes =
            self.frames.stamps.as_ref().zip(time).map(|((set, _), (begin, end))| wgpu::ComputePassTimestampWrites {
                query_set: set,
                beginning_of_pass_write_index: Some(begin),
                end_of_pass_write_index: Some(end),
            });
        let description = wgpu::ComputePassDescriptor { label: Some(name), timestamp_writes };
        ComputePass(self.encoder.begin_compute_pass(&description))
    }

    /// A pass that draws. It ends when the returned value is dropped.
    pub fn draw(&mut self, name: &'static str, target: &Target<'_>) -> Result<DrawPass<'_>, Error> {
        let time = self.time(name);
        let missing = || Error::invalid(name, "the target has no such layer to draw into");
        let colour = match &target.colour {
            None => None,
            Some(c) => Some(wgpu::RenderPassColorAttachment {
                view: c.texture.layers.get(c.layer).ok_or_else(missing)?,
                depth_slice: None,
                resolve_target: match c.resolve {
                    Some(into) => Some(into.layers.first().ok_or_else(missing)?),
                    None => None,
                },
                ops: wgpu::Operations {
                    load: c
                        .clear
                        .map_or(wgpu::LoadOp::Load, |[r, g, b, a]| wgpu::LoadOp::Clear(wgpu::Color { r, g, b, a })),
                    store: if c.resolve.is_some() { wgpu::StoreOp::Discard } else { wgpu::StoreOp::Store },
                },
            }),
        };
        let depth_stencil_attachment = match &target.depth {
            None => None,
            Some(d) => Some(wgpu::RenderPassDepthStencilAttachment {
                view: d.texture.layers.get(d.layer).ok_or_else(missing)?,
                depth_ops: Some(wgpu::Operations {
                    load: d.clear.map_or(wgpu::LoadOp::Load, wgpu::LoadOp::Clear),
                    store: if d.keep { wgpu::StoreOp::Store } else { wgpu::StoreOp::Discard },
                }),
                stencil_ops: None,
            }),
        };
        let timestamp_writes =
            self.frames.stamps.as_ref().zip(time).map(|((set, _), (begin, end))| wgpu::RenderPassTimestampWrites {
                query_set: set,
                beginning_of_pass_write_index: Some(begin),
                end_of_pass_write_index: Some(end),
            });
        let list = [colour];
        let description = wgpu::RenderPassDescriptor {
            label: Some(name),
            color_attachments: if list[0].is_some() { &list } else { &[] },
            depth_stencil_attachment,
            timestamp_writes,
            occlusion_query_set: None,
            multiview_mask: None,
        };
        Ok(DrawPass(self.encoder.begin_render_pass(&description)))
    }

    /// Sends the frame to the card. Returns at once, the card works on its own from here.
    pub fn submit(mut self) -> Result<(), Error> {
        let passes = self.answer.passes.len() as u32;
        if let Some((set, resolved)) = &self.frames.stamps
            && passes > 0
        {
            let slot = (self.frames.number % (UNDER_WAY as u64 + 1)) as u32;
            let first = slot * PASSES * 2;
            let offset = u64::from(first) * STAMP;
            self.encoder.resolve_query_set(set, first..first + passes * 2, resolved, offset);
            self.encoder.copy_buffer_to_buffer(resolved, offset, &self.answer.buffer, 0, u64::from(passes) * 2 * STAMP);
        }
        for piece in &mut self.frames.open {
            piece.view = None;
            piece.buffer.unmap();
        }
        let number = self.gpu.submit(self.encoder.finish())?;
        self.frames.under_way.push_back(number);

        for mut piece in self.frames.open.drain(..) {
            let back = self.frames.back.clone();
            let buffer = piece.buffer.clone();
            piece.used = 0;
            buffer.slice(..).map_async(wgpu::MapMode::Write, move |done| {
                if done.is_ok() {
                    back.lock().unwrap_or_else(PoisonError::into_inner).push(piece);
                }
            });
        }
        if passes > 0 || !self.answer.parts.is_empty() {
            let state = self.answer.state.clone();
            state.store(0, Ordering::Release);
            self.answer.buffer.slice(..).map_async(wgpu::MapMode::Read, move |done| {
                state.store(if done.is_ok() { 1 } else { 2 }, Ordering::Release);
            });
            self.frames.answers.push_back(self.answer);
        } else {
            self.frames.spare.push(self.answer);
        }
        self.gpu.check()
    }
}

pub struct ComputePass<'a>(wgpu::ComputePass<'a>);

impl ComputePass<'_> {
    pub fn pipeline(&mut self, pipeline: &ComputePipeline) {
        self.0.set_pipeline(&pipeline.0);
    }

    pub fn group(&mut self, at: u32, group: &Group) {
        self.0.set_bind_group(at, &group.raw, &[]);
    }

    /// Sets the few numbers that a pipeline may take directly.
    pub fn immediates(&mut self, numbers: &impl Pod) {
        self.0.set_immediates(0, bytemuck::bytes_of(numbers));
    }

    pub fn run(&mut self, x: u32, y: u32, z: u32) {
        self.0.dispatch_workgroups(x, y, z);
    }

    /// Runs as often as three numbers in a buffer say.
    pub fn run_from(&mut self, arguments: &Buffer, offset: u64) {
        self.0.dispatch_workgroups_indirect(&arguments.raw, offset);
    }
}

pub struct DrawPass<'a>(wgpu::RenderPass<'a>);

impl DrawPass<'_> {
    pub fn pipeline(&mut self, pipeline: &DrawPipeline) {
        self.0.set_pipeline(&pipeline.0);
    }

    pub fn group(&mut self, at: u32, group: &Group) {
        self.0.set_bind_group(at, &group.raw, &[]);
    }

    /// A group with one [`Slot::UniformRow`](crate::Slot::UniformRow), which begins at this byte of its buffer. Has to
    /// be a multiple of 256.
    pub fn group_at(&mut self, at: u32, group: &Group, start: u32) {
        self.0.set_bind_group(at, &group.raw, &[start]);
    }

    pub fn immediates(&mut self, numbers: &impl Pod) {
        self.0.set_immediates(0, bytemuck::bytes_of(numbers));
    }

    pub fn vertices(&mut self, slot: u32, buffer: &Buffer) {
        self.0.set_vertex_buffer(slot, buffer.raw.slice(..));
    }

    /// Indices with 16 bits.
    pub fn indices(&mut self, buffer: &Buffer) {
        self.0.set_index_buffer(buffer.raw.slice(..), wgpu::IndexFormat::Uint16);
    }

    /// Indices with 32 bits.
    pub fn wide_indices(&mut self, buffer: &Buffer) {
        self.0.set_index_buffer(buffer.raw.slice(..), wgpu::IndexFormat::Uint32);
    }

    /// Only pixels in this rectangle are touched from now on. It has to lie within the target.
    pub fn within(&mut self, x: u32, y: u32, width: u32, height: u32) {
        self.0.set_scissor_rect(x, y, width, height);
    }

    pub fn draw(&mut self, vertices: Range<u32>, objects: Range<u32>) {
        self.0.draw(vertices, objects);
    }

    pub fn draw_indexed(&mut self, indices: Range<u32>, base_vertex: i32, objects: Range<u32>) {
        self.0.draw_indexed(indices, base_vertex, objects);
    }

    /// Many draws at once, described by the card itself: five numbers for each.
    pub fn draw_many(&mut self, arguments: &Buffer, offset: u64, count: u32) {
        if count > 0 {
            self.0.multi_draw_indexed_indirect(&arguments.raw, offset, count);
        }
    }
}

impl Gpu {
    /// A whole texture, row by row without gaps. Waits for the card, so it is for tests and pictures.
    pub fn read_texture(&self, texture: &Texture) -> Result<Vec<u8>, Error> {
        let (width, height) = (texture.width(), texture.height());
        let (row, rows) = texture.format().rows(width, height);
        let pitch = row.next_multiple_of(ROW as u32);
        let bytes = self.read_with("picture", u64::from(pitch) * u64::from(rows), |encoder, buffer| {
            let mut from = texture.raw.as_image_copy();
            if matches!(texture.format(), Format::Depth | Format::ShadowDepth) {
                from.aspect = wgpu::TextureAspect::DepthOnly;
            }
            let layout = wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(pitch), rows_per_image: None };
            let size = wgpu::Extent3d { width, height, depth_or_array_layers: 1 };
            encoder.copy_texture_to_buffer(from, wgpu::TexelCopyBufferInfo { buffer, layout }, size);
        })?;
        Ok(bytes.chunks_exact(pitch as usize).flat_map(|r| &r[..row as usize]).copied().collect())
    }

    /// A part of a buffer. Waits for the card.
    pub fn read_buffer(&self, from: &Buffer, range: Range<u64>) -> Result<Vec<u8>, Error> {
        from.part(&range)?;
        let size = range.end - range.start;
        self.read_with("table", size, |encoder, to| encoder.copy_buffer_to_buffer(&from.raw, range.start, to, 0, size))
    }

    fn read_with(
        &self,
        name: &str,
        size: u64,
        copy: impl FnOnce(&mut wgpu::CommandEncoder, &wgpu::Buffer),
    ) -> Result<Vec<u8>, Error> {
        let usage = wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ;
        let description = wgpu::BufferDescriptor { label: Some(name), size, usage, mapped_at_creation: false };
        let buffer = self.make(name, |d| d.create_buffer(&description))?;
        let mut encoder = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some(name) });
        copy(&mut encoder, &buffer);
        let number = self.submit(encoder.finish())?;
        buffer.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        self.wait(number)?;
        let view = buffer.slice(..).get_mapped_range().map_err(|e| Error::invalid(name, e.to_string()))?;
        Ok(view.to_vec())
    }
}

impl<'a> From<&'a Buffer> for Bind<'a> {
    fn from(buffer: &'a Buffer) -> Bind<'a> {
        Bind::Buffer(buffer)
    }
}
