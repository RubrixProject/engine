//! Every feature of the renderer as a small picture, on every backend. Each test also draws once with a mistake in
//! a shader and expects the comparison to notice, so a test that sees nothing cannot survive.
//!
//! After a wanted change, `WRITE_REFERENCES=1` replaces the stored pictures. Look at them before you commit.

#![allow(clippy::unwrap_used)]

use std::path::{Path, PathBuf};

use ::gpu::testing::shared;
use ::gpu::{Backend, Gpu};
use glam::{DVec3, vec3};
use renderer::{Camera, Detail, Position, Renderer, Settings, Shot};
use scenes::{Picture, Set, Wish};

/// Text in a shader and what replaces it.
type Mistake = (&'static str, &'static str);

struct Case {
    name: &'static str,
    size: (u32, u32),
    /// Part of the pixels that may differ from the stored picture, because cards are not all the same.
    may_differ: f64,
    /// Each of these must be seen in this picture.
    mistakes: &'static [Mistake],
    set: fn() -> Set,
}

fn folder(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(name)
}

impl Case {
    fn draw(&self, gpu: &Gpu, edits: Vec<(String, String)>) -> Picture {
        let settings = Settings { edits, guides: true, ..Settings::default() };
        let mut renderer = Renderer::new(gpu, &settings).unwrap();
        let texture = Renderer::picture(gpu, self.size.0, self.size.1).unwrap();
        let Set { mut scene, camera } = (self.set)();
        renderer.load(gpu, &mut scene).unwrap();
        renderer
            .draw(
                gpu,
                &mut scene,
                &[Shot { camera: camera(0.0), detail: Detail::default(), picture: &texture, overlay: true }],
            )
            .unwrap();
        renderer.finish(gpu).unwrap();
        Picture::read(gpu, &texture).unwrap()
    }

    fn check(&self, backend: Backend) {
        let Case { name, mistakes, may_differ, .. } = self;
        let gpu = shared(backend);
        let got = self.draw(&gpu, Vec::new());
        let stored = folder("tests/references").join(format!("{name}.png"));
        // Only one backend writes, the others have to agree with it.
        if std::env::var_os("WRITE_REFERENCES").is_some() && backend == Backend::Warp {
            got.save(&stored).unwrap();
            let size = std::fs::metadata(&stored).unwrap().len();
            assert!(size <= 100_000, "{name}: the picture has {size} bytes, more than 100 KB");
        }
        let wanted = Picture::load(&stored).unwrap();
        let result = got.compare(&wanted).unwrap();
        if !result.is_same(*may_differ) {
            let failed = folder("../../../build/pictures/failed");
            got.save(&failed.join(format!("{name}-{backend}.png"))).unwrap();
            result.difference.save(&failed.join(format!("{name}-{backend}-difference.png"))).unwrap();
            let (clearly, average) = (result.clearly * 100.0, result.average);
            panic!(
                "{name} on {backend}: {clearly:.2} % of the pixels differ, {average:.2} steps on average. See build/pictures/failed"
            );
        }

        for (text, wrong) in *mistakes {
            let edits = vec![((*text).to_owned(), (*wrong).to_owned())];
            let broken = self.draw(&gpu, edits);
            let noticed = !broken.compare(&wanted).unwrap().is_same(*may_differ);
            assert!(noticed, "{name} on {backend}: nobody noticed '{wrong}' instead of '{text}'");
        }
    }
}

/// Makes the tests of all cases: WARP always, the graphics card with `dev test --suite gpu`.
macro_rules! cases {
    ($($name:ident: $size:expr, $may_differ:expr, $set:expr, $mistakes:expr;)+) => {
        $(
            fn $name(backend: Backend) {
                let (name, mistakes) = (stringify!($name), &$mistakes);
                Case { name, size: $size, may_differ: $may_differ, mistakes, set: $set }.check(backend);
            }
        )+
        mod warp {
            $(#[test]
            fn $name() {
                super::$name(super::Backend::Warp);
            })+
        }
        mod gpu {
            mod dx12 {
                $(#[test]
                #[ignore = "needs a graphics card: dev test --suite gpu"]
                fn $name() {
                    super::super::$name(super::super::Backend::Dx12);
                })+
            }
            mod vulkan {
                $(#[test]
                #[ignore = "needs a graphics card: dev test --suite gpu"]
                fn $name() {
                    super::super::$name(super::super::Backend::Vulkan);
                })+
            }
        }
    };
}

fn scene(name: &str) -> Set {
    pictures::build(name, &Wish::default()).unwrap()
}

/// About 100 km away from the origin, where ordinary numbers have steps of 8 mm, and across the borders of four cells.
fn shapes_far_away() -> Set {
    scenes::build("shapes", &Wish { origin: DVec3::new(99_840.0, -30.0, -99_835.0), ..Wish::default() }).unwrap()
}

/// A real game between two looks at it. 45 ticks lie between them, so that everybody has a long way to go.
fn a_real_game() -> Set {
    let mut set = scenes::build("floor", &Wish::default()).unwrap();
    let mut stage = stage::Stage::new(stage::Looks::new(&mut set.scene).unwrap());
    let engine = runtime::Engine::new(runtime::Settings::default()).unwrap();
    let mut game = runtime::Game::new(&engine.compile(&test_games::sample("arena")).unwrap()).unwrap();
    game.start(&runtime::Start { seed: 3, argument: "units=24".into() }).unwrap();
    for _ in 0..2 {
        (0..45).for_each(|_| game.tick(&runtime::Inbox::new()).unwrap());
        game.with_tables(|tables| stage.update(tables, &mut set.scene)).unwrap();
    }
    assert_eq!(stage.take_notes(), Vec::<String>::new());
    set.scene.blend = 0.5;
    let [eye, target] = [vec3(2.0, 5.5, 13.0), vec3(0.0, 0.5, 0.0)].map(|p| Position::near(p).unwrap());
    set.camera = Box::new(move |_| Camera::new(eye).looking_at(target));
    set
}

// A cooked placement goes through the same loader as a client opening a project.
fn from_project() -> Set {
    use level_format::{Camera, Draw, Form, Lamp, Level, Paint, Pose};
    let draw = |object, at, scale, form, material, colour| Draw {
        object,
        instance: 0,
        pose: Pose { at, rotation: [0., 0., 0., 1.], scale },
        form,
        mesh: 0,
        material,
        colour,
    };
    let level = Level {
        direction: [1., 1., 0.4],
        sun: [0.9, 0.7, 0.4],
        zenith: [0.1, 0.3, 0.6],
        horizon: [0.4, 0.6, 0.8],
        ground: [0.1; 3],
        fog: 0.001,
        exposure: 1.,
        solids: vec![],
        assets: vec![],
        cameras: vec![Camera { id: 8, eye: [3., 2.4, 5.], target: [0., 0.65, 0.], fov: 48. }],
        lamps: vec![Lamp { at: [-1., 1., 1.], light: [0.1, 1.3, 2.1], reach: 4. }],
        materials: vec![Paint { id: 5, colour: 0xf9a128, roughness: 0.6, metal: 0., glow: [0.; 3], texture: 0 }],
        objects: vec![
            draw(1, [0., -0.1, 0.], [8., 0.2, 6.], Form::Block, 0, 0x297992),
            draw(2, [0., 0.75, 0.], [1.5, 1.5, 1.5], Form::Cylinder, 5, 0xffffff),
            draw(3, [0., 1.92, 0.], [2., 0.86, 2.], Form::Cone, 0, 0xe34927),
        ],
    };
    let bytes = level.bytes().unwrap();
    scenes::authored(Level::read(&bytes).unwrap(), Some(8)).unwrap()
}

cases! {
    authored: (224, 144), 0.006, from_project, [
        ("(*material).base * point.colour", "(*material).base"),
        ("light += reflected(look, to_eye, shot.sun, shot.sun_light) * sunlight(look);", ""),
    ];
    cube: (128, 128), 0.004, || scene("cube"), [
        ("light += reflected(look, to_eye, shot.sun, shot.sun_light) * sunlight(look);", ""),
        ("let nl = dot(look.normal, to_light);", "let nl = 0.5;"),
    ];
    // Levels of detail that are far too coarse.
    shapes: (256, 144), 0.004, || scene("shapes"), [("> views[view].detail", "> 40.0")];
    // Without cells, everything is somewhere else.
    far_away: (256, 144), 0.004, shapes_far_away, [("vec3f(cell - eye_cell) * CELL", "vec3f(0.0)")];
    materials: (256, 144), 0.004, || scene("materials"), [
        ("clamp(surface.y, 0.06, 1.0)", "0.4"),
        ("mix(vec3f(0.04), base, surface.z)", "vec3f(0.04)"),
        ("base * (1.0 - surface.z)", "base"),
        ("mix(sky(direction.y), sky_light(direction.y), square(look.roughness))", "vec3f(0.0)"),
        ("lit(look) + glow", "lit(look)"),
    ];
    shadows: (256, 144), 0.004, || scene("shadows"), [
        ("* sunlight(look)", ""),
        // Only the first shadow map.
        ("step < shot.steps", "step < 1u"),
        // Surfaces lie in their own shadow.
        ("(0.7 + 2.0 * slope)", "-1.0"),
        // The sun moves things that it sees.
        ("(shot.shadows[step] * vec4f(lifted, 1.0)).xyz", "(shot.shadows[step] * vec4f(lifted, 1.0)).xyz + 0.01"),
    ];
    textures: (256, 144), 0.01, || scene("textures"), [
        ("textures[(*material).textures.x]", "textures[0u]"),
        ("corner.uv * (65535.0", "corner.uv.yx * (65535.0"),
        ("if (*material).textures.z != 0u", "if false"),
        ("mix(1.0, surface.x, (*material).occlusion_strength)", "1.0"),
        ("if (*material).textures.w != 0u", "if false"),
    ];
    // Every card blurs textures at an angle in its own way.
    tiles: (256, 144), 0.05, || scene("tiles"), [
        ("let dy = dpdy(point.uv);", "let dy = vec2f(0.0);"),
        ("corner.uv * (65535.0", "corner.uv * (32767.0"),
    ];
    bumps: (256, 144), 0.004, || scene("bumps"), [
        ("up * bent.y", "up * -bent.y"),
        ("* point.along.w", ""),
        ("along * bent.x", "along * -bent.x"),
        ("stored * (*material).normal_strength", "stored"),
    ];
    leaves: (256, 144), 0.01, || scene("leaves"), [
        ("base.a < materials[point.material].cut_off", "false"),
        (".a < (*material).cut_off", ".a < 0.0"),
        ("select(from_behind(normal, place_at(point.at)), normal, front)", "normal"),
        ("return normal - across * (2.0 * dot(normal, across));", "return -normal;"),
    ];
    lamps: (256, 144), 0.004, || scene("lamps"), [
        ("n < shot.lamps", "n < 3u"),
        ("(end / (far + 0.05))", "end"),
    ];
    sky: (256, 144), 0.004, || scene("sky"), [
        ("let clear = exp(-shot.fog * distance);", "let clear = 1.0;"),
        ("let clear = smoothstep(0.0, 0.25, direction.y);", "let clear = 1.0;"),
        ("light += shot.sun_light * (30.0", "light += shot.sun_light * 0.0 * (30.0"),
    ];
    edges: (256, 144), 0.004, || scene("edges"), [
        // Every sample is the first one, so edges look like stairs.
        ("textureLoad(samples, vec2i(at.xy), n)", "textureLoad(samples, vec2i(at.xy), 0)"),
    ];
    brightness: (256, 144), 0.004, || scene("brightness"), [
        ("return saturate((c * (2.51 * c + 0.03)) / (c * (2.43 * c + 0.59) + 0.14));", "return saturate(c);"),
        ("light * shot.exposure", "light"),
    ];
    moving: (256, 144), 0.004, || scene("moving"), [
        ("* blend.share;", "* 0.0;"),
        ("blend.share >= 1.0", "blend.share >= 0.0"),
    ];
    // Every kind of effect soon after its beginning and shortly before its end, half hidden by things.
    effects: (256, 144), 0.004, || scene("effects"), [
        // Another time, no fall, no drag of the air.
        ("let part = burst.age / life;", "let part = 0.3;"),
        ("vec3f(0.0, -kind.gravity / kind.drag, 0.0)", "vec3f(0.0)"),
        ("exp(-kind.drag * burst.age)", "1.0"),
        ("let long = length(flight);", "let long = 0.4;"),
        ("fogged(colour * light_around(centre), centre)", "colour"),
        ("point.opacity) * soft", "0.0) * soft"),
    ];
    words: (256, 144), 0.004, || scene("words"), [
        ("mark.anchor * 2.0 - 1.0", "mark.anchor * 1.9 - 0.95"),
        ("mix(mark.ink_low, mark.ink_high, corner)", "mix(mark.ink_low, mark.ink_high, corner.yx)"),
        ("light(unpack4x8unorm(mark.colour).rgb)", "vec3f(1.0)"),
        ("max(shape, rim * 0.75 * saturate(bright * 8.0))", "shape"),
    ];
    // One thing chosen and half hidden, one with holes, one that is only pointed at, on a grid.
    guides: (256, 144), 0.004, || scene("guides"), [
        // The part that is hidden, the rim, holes, and the one that is pointed at.
        ("mix(lines.chosen_rim.w, 1.0,", "mix(1.0, 1.0,"),
        ("let outer = wide", "let outer = 0.0 * wide"),
        ("corner.uv).a < (*material).cut_off", "corner.uv).a < 0.0"),
        ("around.b * saturate", "0.0 * saturate"),
        // The grid: its place, its coarse lines, the lines through the middle, and what stands in front of it.
        ("let place = grid.eye + at;", "let place = grid.eye * 1.2 + at;"),
        ("(grid.side * 10.0), wide", "(grid.side * 7.0), wide"),
        ("max(axes.x, axes.y) *", "0.0 *"),
        ("shot.near / (way * 0.9995)", "1.0"),
    ];
    // The people of a game, halfway to where they are going, in the colours of their teams.
    arena: (256, 144), 0.004, a_real_game, [
        ("* blend.share;", "* 0.0;"),
        ("(*material).base * point.colour", "(*material).base"),
    ];
    // What can go wrong between a file and the card: textures upside down, mirrored copies, normal maps.
    imported: (256, 144), 0.01, || scene("imported"), [
        ("corner.uv * (65535.0", "vec2f(corner.uv.x, 1.0 - corner.uv.y) * (65535.0"),
        ("* point.along.w", ""),
        ("up * bent.y", "up * -bent.y"),
        ("if (*material).textures.z != 0u", "if false"),
        ("lit(look) + glow", "lit(look)"),
    ];
}

/// Criterion of Phase 2: a scene far away looks exactly like the same scene at the origin.
#[test]
fn distance_from_the_origin_changes_nothing() {
    let [near, far] =
        ["shapes", "far_away"].map(|n| Picture::load(&folder("tests/references").join(format!("{n}.png"))).unwrap());
    let result = near.compare(&far).unwrap();
    assert!(result.is_same(0.001), "{:.2} % of the pixels differ", result.clearly * 100.0);
}
