//! What the card decides on its own, compared with a slow and simple calculation on the processor.

#![allow(clippy::unwrap_used)]

use std::collections::BTreeMap;

use ::gpu::testing::{Shared, alone, shared};
use ::gpu::{Backend, Texture};
use assets::{Mesh, Srgb, shapes};
use glam::{DVec3, Quat, Vec3};
use renderer::{
    Camera, Detail, MaterialId, MeshId, Move, Object, ObjectId, Placement, Position, Renderer, Scene, Settings, Shadow,
    Shot,
};

struct Random(u32);
impl Random {
    fn unit(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (self.0 >> 8) as f32 / 16_777_216.0
    }
    fn between(&mut self, low: f32, high: f32) -> f32 {
        low + (high - low) * self.unit()
    }
    fn below(&mut self, end: usize) -> usize {
        (self.unit() * end as f32) as usize
    }
    fn placement(&mut self, middle: DVec3) -> Placement {
        let place = Vec3::new(self.between(-300.0, 300.0), self.between(-40.0, 40.0), self.between(-300.0, 300.0));
        let turn = Vec3::new(self.between(-1.0, 1.0), self.between(-1.0, 1.0), self.between(0.1, 1.0)).normalize();
        // From 5 cm to 20 m, as many small as large ones.
        let mut size = || 0.05 * 400f32.powf(self.unit());
        let scale = Vec3::new(size(), size(), size());
        Placement {
            position: Position::new(middle + place.as_dvec3()).unwrap(),
            rotation: Quat::from_axis_angle(turn, self.between(0.0, 6.0)),
            scale,
        }
    }
}

/// Everything that a scene should contain, in a form that is easy to check.
struct Copy {
    gpu: Shared,
    renderer: Renderer,
    scene: Scene,
    meshes: Vec<(MeshId, Mesh)>,
    objects: BTreeMap<usize, (ObjectId, Object)>,
    pictures: Vec<Texture>,
    next: usize,
}

const SIZES: [(u32, u32); 3] = [(160, 90), (64, 64), (90, 160)];

impl Copy {
    fn new(backend: Backend, edits: &[(&str, &str)]) -> Copy {
        let edits = edits.iter().map(|(from, to)| ((*from).to_owned(), (*to).to_owned())).collect();
        let gpu = shared(backend);
        let mut scene = Scene::new();
        let off = shapes::ball().scaled(Vec3::new(1.0, 0.3, 0.5)).moved(Vec3::new(3.0, 1.0, -2.0));
        let mut meshes = Vec::new();
        for shape in [shapes::ball(), shapes::block(), shapes::capsule(), off, shapes::cone().as_thin()] {
            let mesh = shape.pack().unwrap();
            meshes.push((scene.add_mesh(mesh.clone()).unwrap(), mesh));
        }
        let pictures = SIZES.iter().map(|(w, h)| Renderer::picture(&gpu, *w, *h).unwrap()).collect();
        let renderer = Renderer::new(&gpu, &Settings { edits, ..Settings::default() }).unwrap();
        Copy { gpu, renderer, scene, meshes, objects: BTreeMap::new(), pictures, next: 0 }
    }

    fn random_object(&self, random: &mut Random, middle: DVec3) -> Object {
        let mesh = self.meshes[random.below(self.meshes.len())].0;
        Object {
            placement: random.placement(middle),
            mesh,
            material: MaterialId::PLAIN,
            colour: Srgb::WHITE,
            moving: random.below(10) == 0,
        }
    }

    fn add(&mut self, object: Object) {
        let id = self.scene.add(&object).unwrap();
        self.objects.insert(self.next, (id, object));
        self.next += 1;
    }

    /// Draws and compares every object in every view. Returns how many were drawn at all.
    fn check(&mut self, cameras: &[Camera; 3]) -> usize {
        let detail = Detail::default();
        let shots: Vec<Shot> = cameras
            .iter()
            .zip(&self.pictures)
            .map(|(c, p)| Shot { camera: *c, detail, picture: p, overlay: true })
            .collect();
        self.renderer.load(&self.gpu, &mut self.scene).unwrap();
        self.renderer.draw(&self.gpu, &mut self.scene, &shots).unwrap();
        self.renderer.finish(&self.gpu).unwrap();
        let mut reports = Vec::new();
        while let Some(report) = self.renderer.next_report() {
            reports.push(report.clone());
        }
        let report = reports.pop().unwrap();

        let mut all = 0;
        for (view, camera) in cameras.iter().enumerate() {
            let seen = self.renderer.look_back(&self.gpu, &self.scene, view).unwrap();
            let count = seen.len();
            let levels: BTreeMap<u32, u32> = seen.iter().copied().collect();
            // Objects whose mesh has solid and thin faces would be in the list twice. There are none here.
            assert_eq!(levels.len(), count, "an object was drawn twice");
            let report = report.shots.get(view).copied().unwrap_or_default();
            assert_eq!(report.drawn() as usize, count);
            let triangles: u32 = self
                .objects
                .values()
                .filter_map(|(id, object)| {
                    let level = levels.get(&self.scene.slot(*id).unwrap())?;
                    Some(self.meshes.iter().find(|(m, _)| *m == object.mesh)?.1.triangles(*level as usize))
                })
                .sum();
            assert_eq!(report.triangles, triangles);

            let mut known = 0;
            for (id, object) in self.objects.values() {
                let slot = self.scene.slot(*id).unwrap();
                let got = levels.get(&slot).copied();
                known += usize::from(got.is_some());
                let mesh = &self.meshes.iter().find(|(m, _)| *m == object.mesh).unwrap().1;
                let wanted = expected(camera, SIZES[view], detail, object, mesh);
                assert!(wanted.contains(&got), "view {view}: level {got:?} instead of {wanted:?} for {object:?}");
            }
            assert_eq!(known, count, "something was drawn that is not in the scene");
            all += count;
        }
        all
    }
}

/// The level in which an object must be drawn, or `None`. Two answers if the numbers are too close to tell.
fn expected(
    camera: &Camera,
    (width, height): (u32, u32),
    detail: Detail,
    object: &Object,
    mesh: &Mesh,
) -> Vec<Option<u32>> {
    let Object { placement: Placement { position, rotation, scale }, .. } = object;
    let turn = rotation.as_dquat().normalize();
    let scale = scale.as_dvec3();
    let bounds = mesh.bounds();
    let back = camera.rotation.as_dquat().normalize().conjugate();
    let centre = back * (position.metres() - camera.position.metres() + turn * (bounds.centre.as_dvec3() * scale));
    let slope = (f64::from(camera.field_of_view) / 2.0).tan();
    let wide = slope * f64::from(width) / f64::from(height);

    // Outside if all corners of the box lie behind the same side of the picture.
    let sides = [
        (DVec3::new(1.0, 0.0, -wide), 0.0),
        (DVec3::new(-1.0, 0.0, -wide), 0.0),
        (DVec3::new(0.0, 1.0, -slope), 0.0),
        (DVec3::new(0.0, -1.0, -slope), 0.0),
        (DVec3::NEG_Z, -f64::from(camera.near)),
    ];
    let mut margin = f64::INFINITY;
    for (normal, shift) in sides {
        let corners = (0..8).map(|n| {
            let sign = |bit: u32| if n >> bit & 1 == 1 { 1.0 } else { -1.0 };
            let corner = bounds.half.as_dvec3() * scale * DVec3::new(sign(0), sign(1), sign(2));
            normal.normalize().dot(centre + back * turn * corner) + shift
        });
        margin = margin.min(corners.fold(f64::NEG_INFINITY, f64::max));
    }
    let doubt = 1e-4 * (1.0 + centre.length());
    if margin < -doubt {
        return vec![None];
    }

    let larger = scale.max_element();
    let radius = f64::from(bounds.radius) * larger;
    let metre = f64::from(height) / 2.0 / slope / (centre.length() - radius).max(f64::from(camera.near));
    let mut answers = Vec::new();
    for unsure in [0.999, 1.001] {
        let metre = metre * unsure;
        let level = (0..mesh.levels().len())
            .rev()
            .find(|l| *l == 0 || f64::from(mesh.levels()[*l].error) * larger * metre <= f64::from(detail.error));
        answers.push(if radius * metre < f64::from(detail.smallest) { None } else { level.map(|l| l as u32) });
    }
    if margin < doubt {
        answers.push(None);
    }
    answers
}

fn cameras(middle: DVec3, random: &mut Random) -> [Camera; 3] {
    std::array::from_fn(|n| {
        let eye = middle + Vec3::new(random.between(-200.0, 200.0), 10.0, random.between(-200.0, 200.0)).as_dvec3();
        let target = middle + Vec3::new(random.between(-50.0, 50.0), 0.0, random.between(-50.0, 50.0)).as_dvec3();
        let camera = Camera::new(Position::new(eye).unwrap()).looking_at(Position::new(target).unwrap());
        Camera { field_of_view: [1.0, 0.4, 1.6][n], near: [0.1, 5.0, 0.5][n], ..camera }
    })
}

/// Adds, changes, moves and removes objects for several rounds, near the origin and far away from it.
fn sees_what_it_should(backend: Backend, edits: &[(&str, &str)]) {
    // At the origin, 100 km away, and close to the edge of what positions can hold.
    for middle in [DVec3::ZERO, DVec3::new(100_000.0, 0.0, -31_000.7), DVec3::new(-30_000_000.0, 7000.3, 20_000_000.0)]
    {
        let mut copy = Copy::new(backend, edits);
        let mut random = Random(77);
        assert_eq!(copy.check(&cameras(middle, &mut random)), 0);
        for (round, count) in [2000, 3, 40, 900].into_iter().enumerate() {
            for _ in 0..count {
                let object = copy.random_object(&mut random, middle);
                copy.add(object);
            }
            let keys: Vec<usize> = copy.objects.keys().copied().collect();
            for _ in 0..200 {
                let key = keys[random.below(keys.len())];
                if let Some((id, _)) = copy.objects.get(&key).copied() {
                    if random.below(3) == 0 {
                        copy.scene.remove(id).unwrap();
                        copy.objects.remove(&key);
                        assert!(copy.scene.remove(id).is_err() && !copy.scene.contains(id));
                    } else {
                        // Sometimes with another mesh, or resting instead of moving.
                        let object = copy.random_object(&mut random, middle);
                        copy.scene.change(id, &object).unwrap();
                        copy.objects.insert(key, (id, object));
                    }
                }
            }
            assert_eq!(copy.scene.len(), copy.objects.len());

            // Some of the moving ones are on their way. Checked at the end of it.
            let mut moves = Vec::new();
            for (id, object) in copy.objects.values_mut().filter(|(_, o)| o.moving).step_by(2) {
                let from = object.placement;
                object.placement = random.placement(middle);
                moves.push(Move { object: *id, from, to: object.placement });
            }
            copy.scene.set_moves(&moves).unwrap();
            copy.scene.blend = 1.0;
            let drawn = copy.check(&cameras(middle, &mut random));
            assert!(drawn > 300, "round {round}: only {drawn} objects in sight, so this proves little");
        }
        // The same again gives the same list, in the same order.
        let same = cameras(middle, &mut Random(5));
        copy.check(&same);
        let lists: Vec<_> = (0..3).map(|v| copy.renderer.look_back(&copy.gpu, &copy.scene, v).unwrap()).collect();
        copy.check(&same);
        for (view, list) in lists.iter().enumerate() {
            assert_eq!(*list, copy.renderer.look_back(&copy.gpu, &copy.scene, view).unwrap());
        }
    }
}

/// A comparison that never complains proves nothing. These mistakes must be noticed, one for each step.
fn notices_mistakes() {
    let mistakes = [
        (
            "seen = seen && dot(plane.xyz, centre) + plane.w >= -chunk.radius;",
            "seen = seen && dot(plane.xyz, centre) + plane.w >= 0.0;",
        ),
        ("dot(abs(turn(back, plane.xyz)), half)", "dot(abs(plane.xyz), half)"),
        ("level * larger", "level"),
        ("for (var step = 0u; step < 8u; step++)", "for (var step = 0u; step < 3u; step++)"),
        ("sum += own;", ""),
        ("equal += length - countOneBits(marks & lower);", "equal += length - countOneBits(marks);"),
        ("row.ranks.y) - first, ", "row.ranks.y) - first + 1u, "),
        ("table[row + n] = moves[first + 10u + n];", "table[row + n] = moves[first + n];"),
        (
            "return vec3f(cell - eye_cell) * CELL + (offset - eye);",
            "return vec3f(cell) * CELL + offset - (vec3f(eye_cell) * CELL + eye);",
        ),
    ];
    for (from, to) in mistakes {
        let from = from.replace("level * larger", "(*mesh).errors[level >> 2u][level & 3u] * larger");
        let to = if to == "level" { "(*mesh).errors[level >> 2u][level & 3u]" } else { to };
        let noticed = std::panic::catch_unwind(|| sees_what_it_should(Backend::Warp, &[(&from, to)]));
        let why = noticed.expect_err(&format!("nobody noticed '{to}' instead of '{from}'"));
        // A text that is not in the shader any more would also stop the test.
        let why = why.downcast_ref::<String>().cloned().unwrap_or_default();
        assert!(!why.contains("no shader contains"), "{why}");
    }
}

/// With a tiny limit for each frame, a large object appears whole or not at all.
fn nobody_sees_half_an_object(backend: Backend) {
    let gpu = shared(backend);
    let mut renderer = Renderer::new(&gpu, &Settings { upload: 5000, ..Settings::default() }).unwrap();
    let picture = Renderer::picture(&gpu, 64, 64).unwrap();
    let mut scene = Scene::new();
    let camera = Camera::new(Position::near(Vec3::new(0.0, 0.0, 3.0)).unwrap());
    let mut draw = |scene: &mut Scene| {
        renderer
            .draw(&gpu, scene, &[Shot { camera, detail: Detail::default(), picture: &picture, overlay: true }])
            .unwrap();
        gpu.read_texture(&picture).unwrap()
    };
    let nothing = draw(&mut scene);
    let mut stages = Vec::new();
    // Two balls with meshes of their own, then one that moves and uses a mesh that is still on its way.
    for n in 0..3 {
        let mesh = scene.add_mesh(shapes::ball().pack().unwrap()).unwrap();
        let position = Position::near(Vec3::new(n as f32 - 1.0, 0.0, 0.0)).unwrap();
        scene
            .add(&Object {
                placement: Placement::at(position),
                mesh,
                material: MaterialId::PLAIN,
                colour: Srgb::hex(0xFF_00_00),
                moving: n == 2,
            })
            .unwrap();
        while scene.is_loading() {
            let seen = draw(&mut scene);
            if stages.last() != Some(&seen) {
                stages.push(seen);
            }
        }
        assert!(stages.len() < 100 && draw(&mut scene) == *stages.last().unwrap());
    }
    let ball = shapes::ball().pack().unwrap().size();
    assert!(ball > 10 * 5000, "a ball has only {ball} bytes, so it does not need many frames");
    assert_eq!(stages[0], nothing);
    assert_eq!(stages.len(), 4, "somebody saw a half-finished object");
}

/// Between two ticks, a moving object must look like one that rests where a simple calculation puts it.
fn moves_smoothly(backend: Backend, edits: &[(&str, &str)]) {
    let edits = edits.iter().map(|(from, to)| ((*from).to_owned(), (*to).to_owned())).collect();
    let gpu = shared(backend);
    let mut renderer = Renderer::new(&gpu, &Settings { edits, ..Settings::default() }).unwrap();
    let picture = Renderer::picture(&gpu, 64, 64).unwrap();
    // Two scenes that one renderer draws in turns.
    let mut scenes = [Scene::new(), Scene::new()];
    let meshes = [0, 1]
        .map(|n: usize| scenes[n].add_mesh(shapes::block().scaled(Vec3::new(1.0, 2.0, 3.0)).pack().unwrap()).unwrap());
    let object = |n: usize, placement| Object {
        placement,
        mesh: meshes[n],
        material: MaterialId::PLAIN,
        colour: Srgb::WHITE,
        moving: n == 0,
    };

    let mut random = Random(11);
    let mut seen_something = 0;
    // The second one lies where four cells meet.
    for middle in [DVec3::ZERO, DVec3::new(512.0, 0.0, -512.0), DVec3::new(100_000.0, 0.0, 300_000.0)] {
        for ticks in 0..5 {
            let mut place = || {
                let turn = Vec3::new(random.between(-1.0, 1.0), random.between(-1.0, 1.0), random.between(0.1, 1.0))
                    .normalize();
                let way = Vec3::new(random.between(-3.0, 3.0), random.between(-3.0, 3.0), random.between(-3.0, 3.0));
                Placement {
                    position: Position::new(middle + way.as_dvec3()).unwrap(),
                    rotation: Quat::from_axis_angle(turn, random.between(-6.0, 6.0)),
                    scale: Vec3::new(random.between(0.3, 1.5), 1.0, random.between(0.3, 1.5)),
                }
            };
            let (from, to, other) = (place(), place(), place());
            let ids = [0, 1].map(|n| scenes[n].add(&object(n, from)).unwrap());
            let mut tick = |from, to| scenes[0].set_moves(&[Move { object: ids[0], from, to }]).unwrap();
            // A game can be faster than the frames. Then one frame shows the way of all its ticks.
            match ticks {
                0 => tick(from, to),
                1 => {
                    tick(from, other);
                    tick(other, to);
                }
                2 => {
                    tick(from, to);
                    scenes[0].set_moves(&[]).unwrap();
                }
                3 => {
                    tick(other, to);
                    scenes[0].change(ids[0], &object(0, from)).unwrap();
                    scenes[0].set_moves(&[Move { object: ids[0], from, to }]).unwrap();
                }
                _ => {
                    // Something else moved and is gone before anybody saw it.
                    let gone = scenes[0].add(&object(0, other)).unwrap();
                    scenes[0].set_moves(&[Move { object: gone, from: other, to: from }]).unwrap();
                    scenes[0].remove(gone).unwrap();
                    scenes[0].set_moves(&[Move { object: ids[0], from, to }]).unwrap();
                }
            }
            let camera = Camera::new(Position::new(middle + DVec3::new(0.0, 0.0, 12.0)).unwrap());
            for share in [0.0, 0.2, 0.7, 1.0] {
                let between = Placement {
                    position: Position::new(from.position.metres().lerp(to.position.metres(), f64::from(share)))
                        .unwrap(),
                    rotation: from.rotation.lerp(to.rotation, share),
                    scale: from.scale.lerp(to.scale, share),
                };
                scenes[0].blend = share;
                scenes[1].change(ids[1], &object(1, between)).unwrap();
                let [moving, resting] = [0, 1].map(|n: usize| {
                    renderer
                        .draw(
                            &gpu,
                            &mut scenes[n],
                            &[Shot { camera, detail: Detail::default(), picture: &picture, overlay: true }],
                        )
                        .unwrap();
                    gpu.read_texture(&picture).unwrap()
                });
                let other = moving.iter().zip(&resting).filter(|(a, b)| a.abs_diff(**b) > 8).count();
                assert!(
                    other <= 40,
                    "{share} of the way from {from:?} to {to:?}: {other} of {} numbers differ",
                    moving.len()
                );
                seen_something += usize::from(moving.iter().any(|v| *v != moving[0]));
            }
            // Without a new way it stays where it arrived.
            scenes[0].blend = 0.5;
            scenes[0].set_moves(&[]).unwrap();
            let [moving, resting] = [0, 1].map(|n: usize| {
                renderer
                    .draw(
                        &gpu,
                        &mut scenes[n],
                        &[Shot { camera, detail: Detail::default(), picture: &picture, overlay: true }],
                    )
                    .unwrap();
                gpu.read_texture(&picture).unwrap()
            });
            assert!(
                moving.iter().zip(&resting).filter(|(a, b)| a.abs_diff(**b) > 8).count() <= 40,
                "it did not arrive"
            );
            for n in 0..2 {
                scenes[n].remove(ids[n]).unwrap();
            }
        }
    }
    assert_eq!(seen_something, 60);
}

/// Thousands of huge things would keep a card busy for so long that Windows takes it away from every program.
fn leaves_out_what_would_block_the_card(backend: Backend, edits: &[(&str, &str)]) {
    let edits = edits.iter().map(|(from, to)| ((*from).to_owned(), (*to).to_owned())).collect();
    let gpu = shared(backend);
    let shadow = Shadow { size: 128, ..Shadow::default() };
    let mut renderer = Renderer::new(&gpu, &Settings { edits, shadow, ..Settings::default() }).unwrap();
    let picture = Renderer::picture(&gpu, 128, 128).unwrap();
    let mut scene = Scene::new();
    let mesh = scene.add_mesh(shapes::block().pack().unwrap()).unwrap();
    let add = |scene: &mut Scene, place: Vec3, size: f32| {
        let placement = Placement { scale: Vec3::splat(size), ..Placement::at(Position::near(place).unwrap()) };
        let (material, colour) = (MaterialId::PLAIN, Srgb::hex(0xC0_60_20));
        scene.add(&Object { placement, mesh, material, colour, moving: false }).unwrap()
    };
    let mut draw = |scene: &mut Scene| {
        let camera = Camera::new(Position::ORIGIN);
        renderer
            .draw(&gpu, scene, &[Shot { camera, detail: Detail::default(), picture: &picture, overlay: true }])
            .unwrap();
        renderer.finish(&gpu).unwrap();
        let report = std::iter::from_fn(|| renderer.next_report().cloned()).last().unwrap();
        (gpu.read_texture(&picture).unwrap(), report)
    };

    // Small ones never count, wherever they are in the list.
    for n in 0..100 {
        add(&mut scene, Vec3::new((n % 10) as f32 - 4.5, (n / 10) as f32 - 4.5, -60.0), 0.6);
    }
    let (before, report) = draw(&mut scene);
    let seen = report.shots[0];
    assert_eq!((seen.drawn(), seen.too_much, seen.parts), (100, 0, 0));
    // Half of them are a wall behind the small ones, the others lie around the eye and the light does not reach it.
    let place = |n| if n % 2 == 0 { Vec3::ZERO } else { Vec3::new(0.0, 0.0, -600.0 - n as f32) };
    let huge: Vec<_> = (0..1000).map(|n| add(&mut scene, place(n), 900.0)).collect();
    for _ in 0..2 {
        let (picture, report) = draw(&mut scene);
        let seen = report.shots[0];
        assert_eq!((seen.drawn(), seen.too_much, seen.layers()), (356, 744, 1000.0));
        assert!(picture != before, "none of the large ones is in the picture");
        assert_eq!(report.shadows.len(), 3);
        for seen in report.shadows {
            assert!(seen.drawn() <= 356 && seen.too_much >= 244 && seen.layers() >= 500.0, "{seen:?}");
        }
    }
    // Nothing of it stays.
    huge.into_iter().for_each(|id| scene.remove(id).unwrap());
    let (after, report) = draw(&mut scene);
    assert!(after == before && report.shots[0] == seen);
}

/// The target is at most 100 bytes on the card for each resting object. Nothing from loading may stay behind, and
/// nothing at all once the scene is gone.
#[test]
fn warp_needs_little_memory() {
    let gpu = alone(&::gpu::Settings::new(Backend::Warp));
    let mut renderer = Renderer::new(&gpu, &Settings::default()).unwrap();
    let picture = Renderer::picture(&gpu, 64, 64).unwrap();
    let mut draw = |scene: &mut Scene| {
        renderer.load(&gpu, scene).unwrap();
        // Objects lie behind this camera.
        let shot =
            Shot { camera: Camera::new(Position::ORIGIN), detail: Detail::default(), picture: &picture, overlay: true };
        renderer.draw(&gpu, scene, &[shot]).unwrap();
        renderer.finish(&gpu).unwrap();
        gpu.contents().0.iter().map(|(_, size)| size).sum::<u64>()
    };
    let nothing = draw(&mut Scene::new());
    let mut with = |count: u16| {
        let mut scene = Scene::new();
        let mesh = scene.add_mesh(shapes::block().pack().unwrap()).unwrap();
        for n in 0..count {
            let position = Position::near(Vec3::new(f32::from(n % 256), 0.0, 10.0 + f32::from(n / 256))).unwrap();
            scene
                .add(&Object {
                    placement: Placement::at(position),
                    mesh,
                    material: MaterialId::PLAIN,
                    colour: Srgb::WHITE,
                    moving: false,
                })
                .unwrap();
        }
        draw(&mut scene)
    };
    // Tables with less than 64 KB count as 64 KB, so only the difference between two scenes tells something.
    let each = (with(60_000) - with(10_000)) as f32 / 50_000.0;
    assert!((40.0..70.0).contains(&each), "{each} bytes for each object: {:?}", gpu.contents().0);
    let after = draw(&mut Scene::new());
    assert!(after < nothing + 100_000, "{} bytes stay behind: {:?}", after - nothing, gpu.contents().0);
}

#[test]
fn warp() {
    sees_what_it_should(Backend::Warp, &[]);
}

#[test]
fn warp_notices_mistakes() {
    notices_mistakes();
}

#[test]
fn warp_moves_smoothly() {
    moves_smoothly(Backend::Warp, &[]);
    for mistake in
        [("dot(a.rotation, b.rotation) < 0.0", "false"), ("a.cell, a.offset) * blend.share", "a.cell, a.offset)")]
    {
        let noticed = std::panic::catch_unwind(|| moves_smoothly(Backend::Warp, &[mistake]));
        let why = noticed.expect_err(&format!("nobody noticed '{}'", mistake.1));
        assert!(why.downcast_ref::<String>().is_some_and(|w| w.contains("of the way from")), "another reason");
    }
}

#[test]
fn warp_loads_in_pieces() {
    nobody_sees_half_an_object(Backend::Warp);
}

#[test]
fn warp_leaves_out_what_would_block_the_card() {
    leaves_out_what_would_block_the_card(Backend::Warp, &[]);
    for (from, to) in [("share) >= MOST", "share) >= 0xffffffffu"), ("if rank == 0u {", "if rank == 0xffffffffu {")] {
        let noticed = std::panic::catch_unwind(|| leaves_out_what_would_block_the_card(Backend::Warp, &[(from, to)]));
        let why = noticed.expect_err(&format!("nobody noticed '{to}'"));
        assert!(why.downcast_ref::<String>().is_some_and(|w| w.contains("left == right")), "another reason");
    }
}

mod gpu {
    use super::*;

    #[test]
    #[ignore = "needs a graphics card: dev test --suite gpu"]
    fn dx12() {
        sees_what_it_should(Backend::Dx12, &[]);
        nobody_sees_half_an_object(Backend::Dx12);
        leaves_out_what_would_block_the_card(Backend::Dx12, &[]);
        moves_smoothly(Backend::Dx12, &[]);
    }

    #[test]
    #[ignore = "needs a graphics card: dev test --suite gpu"]
    fn vulkan() {
        sees_what_it_should(Backend::Vulkan, &[]);
        nobody_sees_half_an_object(Backend::Vulkan);
        leaves_out_what_would_block_the_card(Backend::Vulkan, &[]);
        moves_smoothly(Backend::Vulkan, &[]);
    }
}
