//! Panels as a picture, on every backend: the places and colours of shapes, letters, parts of images, and pictures of
//! the renderer.

#![allow(clippy::unwrap_used)]

use ::gpu::testing::shared;
use ::gpu::{Backend, ColourTarget, Format, Frames, Gpu, Target, Texture, TextureSpec};
use egui::{Color32, Pos2, Rect, Shape, TextureId, Vec2, pos2, vec2};
use panels::Painter;

const SIZE: (u32, u32) = (320, 200);
/// Pixels in each unit of egui.
const POINTS: f32 = 2.0;
const GROUND: Color32 = Color32::from_rgb(28, 26, 25);
const RED: Color32 = Color32::from_rgb(226, 69, 43);

struct Panel {
    painter: Painter,
    target: Texture,
    context: egui::Context,
}

impl Panel {
    fn new(gpu: &Gpu) -> Panel {
        let spec = TextureSpec::new("target", Format::Plain, SIZE.0, SIZE.1).target();
        let context = egui::Context::default();
        Panel { painter: Painter::new(gpu).unwrap(), target: gpu.texture(&spec).unwrap(), context }
    }

    /// Paints what `work` draws, and returns the colours of all pixels.
    fn paint(&mut self, gpu: &Gpu, mut work: impl FnMut(&egui::Painter)) -> Vec<[u8; 4]> {
        let size = vec2(SIZE.0 as f32, SIZE.1 as f32) / POINTS;
        let mut input =
            egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)), ..Default::default() };
        input.viewports.entry(input.viewport_id).or_default().native_pixels_per_point = Some(POINTS);
        let full = self.context.run_ui(input, |ui| work(ui.painter()));
        let shapes = self.context.tessellate(full.shapes, full.pixels_per_point);
        let done = self.painter.paint(gpu, &self.target, POINTS, GROUND, &shapes, full.textures_delta).unwrap();
        assert!(done.draws > 0 && done.triangles > 0, "{done:?}");
        gpu.read_texture(&self.target).unwrap().as_chunks::<4>().0.to_vec()
    }
}

fn at(pixels: &[[u8; 4]], x: u32, y: u32) -> [u8; 3] {
    let [r, g, b, _] = pixels[(y * SIZE.0 + x) as usize];
    [r, g, b]
}

fn rgb(colour: Color32) -> [u8; 3] {
    [colour.r(), colour.g(), colour.b()]
}

fn paints(backend: Backend) {
    let gpu = shared(backend);
    let mut panel = Panel::new(&gpu);

    // A picture of the renderer: light in, the same colour out as if it were on a screen.
    let spec = TextureSpec::new("picture", Format::ColourSrgb, 8, 8).target();
    let picture = gpu.texture(&spec).unwrap();
    let mut frames = Frames::new(&gpu).unwrap();
    let mut frame = frames.begin(&gpu).unwrap();
    let light = Some([0.2140411, 0.0331048, 1.0, 1.0]);
    let colour = ColourTarget { texture: &picture, layer: 0, clear: light, resolve: None };
    drop(frame.draw("light", &Target { colour: Some(colour), depth: None }).unwrap());
    frame.submit().unwrap();
    let id = panel.painter.add_picture(&gpu, &picture).unwrap();

    let area = |x: f32, y: f32, w: f32, h: f32| Rect::from_min_size(pos2(x, y), Vec2::new(w, h));
    let pixels = panel.paint(&gpu, |painter| {
        painter.rect_filled(area(10.0, 10.0, 20.0, 20.0), 0.0, RED);
        // Half of a finished colour lies over another one: the average of the codes, not of light.
        painter.rect_filled(area(40.0, 10.0, 20.0, 20.0), 0.0, Color32::from_black_alpha(128));
        // Only the left half of this one may be seen.
        painter.with_clip_rect(area(70.0, 10.0, 10.0, 20.0)).rect_filled(area(70.0, 10.0, 20.0, 20.0), 0.0, RED);
        let whole = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
        painter.add(Shape::image(id, area(100.0, 10.0, 20.0, 20.0), whole, Color32::WHITE));
        // Something nobody has announced is left out, without an error.
        painter.add(Shape::image(TextureId::User(77), area(130.0, 10.0, 20.0, 20.0), whole, Color32::WHITE));
    });
    assert_eq!(at(&pixels, 2, 2), rgb(GROUND));
    // In points this begins at 10, so in pixels at 20.
    assert_eq!([at(&pixels, 18, 40), at(&pixels, 21, 40), at(&pixels, 58, 58)], [rgb(GROUND), rgb(RED), rgb(RED)]);
    let half = at(&pixels, 100, 40);
    assert!(half.iter().zip([14, 13, 12]).all(|(got, wanted)| got.abs_diff(wanted) <= 1), "{half:?}");
    assert_eq!([at(&pixels, 158, 40), at(&pixels, 162, 40)], [rgb(RED), rgb(GROUND)]);
    let shown = at(&pixels, 220, 40);
    assert!(shown.iter().zip([127, 51, 255]).all(|(got, wanted)| got.abs_diff(wanted) <= 1), "{shown:?}");
    assert_eq!(at(&pixels, 280, 40), rgb(GROUND));

    // An image that changes in the middle only.
    let mut image = panel.context.load_texture(
        "image",
        egui::ColorImage::filled([4, 4], Color32::WHITE),
        egui::TextureOptions::NEAREST,
    );
    let draw = |painter: &egui::Painter, id| {
        let whole = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
        painter.add(Shape::image(id, area(10.0, 50.0, 40.0, 40.0), whole, Color32::WHITE));
    };
    let id = image.id();
    let before = panel.paint(&gpu, |painter| draw(painter, id));
    image.set_partial([1, 1], egui::ColorImage::filled([2, 2], RED), egui::TextureOptions::NEAREST);
    let after = panel.paint(&gpu, |painter| draw(painter, id));
    assert_eq!([at(&before, 60, 140), at(&before, 24, 104)], [[255; 3], [255; 3]]);
    assert_eq!([at(&after, 60, 140), at(&after, 24, 104)], [rgb(RED), [255; 3]]);
}

#[test]
fn warp() {
    paints(Backend::Warp);
}

mod gpu {
    use super::{Backend, paints};

    #[test]
    #[ignore = "needs a graphics card: dev test --suite gpu"]
    fn dx12() {
        paints(Backend::Dx12);
    }

    #[test]
    #[ignore = "needs a graphics card: dev test --suite gpu"]
    fn vulkan() {
        paints(Backend::Vulkan);
    }
}
