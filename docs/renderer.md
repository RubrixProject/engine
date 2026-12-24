# Renderer

Decisions: D-0009, D-0010. Budgets: `workspace/handbook/targets.md`. **State: works.** Models from files: [import](import.md). Speed on other computers: [measurement program](graphics-check.md).

```
 CPU, small fixed cost        GPU
 changed instances ---------> instance table (cell, transform, mesh, look)
 list of views -------------> cull and pick detail level, per view
   camera, sun,                 -> indirect draws: shadow map
   editor, capture              -> lit scene (HDR) -> sky, particles
                                -> tone mapping -> UI
                                -> window, texture or image file
```

The CPU sends changes and a list of views. It never loops over all objects. A frame costs the same with a hundred thousand objects as with a million.

## How a scene lies on the card

- **Objects** are rows of 48 bytes: cell, metres in the cell, rotation, scale, mesh, material, colour. The layout is at the top of `common.wgsl`.
- **Chunks** are 64 rows with the same mesh, close to each other. The CPU remembers chunks, the card tests them first. Objects that move often have chunks of their own, and the card tests each of them in every frame.
- **Culling** runs once for all views. It writes the numbers of visible objects into one list, sorted by level of detail, mesh and place, and the arguments of all draws. The order never depends on timing, so the same scene gives the same picture.
- **Levels of detail** are chosen by the error in pixels (`Detail::error`). Objects smaller than a pixel are left out.
- **Changes** wait in a queue. Each frame takes at most 4 MB from it (`Settings::upload`). An object comes after its mesh in this queue, and becomes visible with its last byte. So nobody sees half of anything. Moving objects do not wait.
- **Moving objects** know where they come from and where they go. The card calculates the place in between, for each frame.
- **A limit against floods:** each view draws only as many objects as cover its picture 256 times, one over the other. The rest is left out and counted (`Seen::too_much`), and nobody can know which ones that will be. Without this, a game with a thousand walls behind each other would keep the card busy until Windows takes it away from everybody. The worst case takes 34 ms at 1080p on the reference PC. Real scenes cover a picture 7 to 29 times.

A resting object costs about 53 bytes on the card, and 12 bytes in the memory of the computer.

## Games in the picture

What a game marks as visible is described in `contracts/docs/game-interface.md`. The crate `stage` turns such rows into objects of a scene.

- Rows are recognised by their id, wherever they are in their table. A row that did not change costs a comparison and nothing on the card. A row that only moved costs one entry in the list of moves.
- `Stage::update` is called after every tick. If a game was faster than the frames, everything moves over all these ticks at once. `Scene::blend` says how far.
- New rows, and rows that jumped, are at their place at once.
- **A row that makes no sense is not shown**, and its author gets a note, once for each kind of mistake: unknown looks, sizes that are zero or absurd, places outside of the world. At most 131,072 rows of a game are shown.
- 5,000 units of `arena`, all of which move in every tick: 0.5 ms to compare them and 0.4 ms to draw the frame.

The renderer lives in the process of the game, inside the sandbox. `game-host` has a place for such a companion (`trait Companion`), and the program `player` puts one in. The program for servers has none, and a test looks into its list of dependencies. See [player-process.md](player-process.md).

## Light

- **Units:** a light of 1 makes a white surface that faces it as bright as 1. White paper in the midday sun is 1. A lamp is given by its light on white paper one metre away. So no formula contains pi.
- Colours of image files and colour pickers (`Srgb`) and light (`Light`) are different types. Textures say which one they hold, and the card converts.
- **Sun** (one), **lamps** (32 for each picture, those that reach closest to the eye, without shadows), **sky** (three colours: above, horizon, ground). The sky is also what smooth metal mirrors. **Fog** has the colour of the horizon.
- Surfaces reflect by GGX and Lambert. Where a normal map changes within a pixel, highlights become wider instead of flickering.
- A picture is drawn with light of any strength and four samples for each pixel. Each sample goes through the tone curve on its own, so a bright lamp has smooth edges too. The last step spreads rounding errors, or even surfaces would show rings.

**Shadow of the sun:** the sun is a list of additional views in the same culling. It takes three pictures of 2048x2048 pixels: up to 20, 63 and 200 metres from the camera, with pixels of 2, 7 and 22 cm. One picture for everything would have pixels of 22 cm in front of the camera's feet. The two additional ones cost about 0.3 ms and 17 MB (town of 105,000 objects, 1080p, reference PC). With 1024x1024 pixels, all three take 0.3 instead of 0.7 ms. The pictures move in whole pixels only, so that edges do not tremble.

## Materials

One shader for everything. It calculates the place of a pixel from its depth, because cards are not exact with numbers that they spread over a triangle: on a floor of some kilometres, shadows lay visibly beside their places. A material is a row of 64 bytes, and assets depend on this layout (`MaterialRow` in `record.rs`):

| Bytes | Content |
|---|---|
| 0 to 11, 12 | colour as light, roughness (0 is a mirror) |
| 16 to 27, 28 | light that it sends out, metal (0 or 1) |
| 32, 36, 40 | depth of the normal map (0 if there is none), strength of painted corner shadows, opacity below which there is a hole |
| 48 to 63 | numbers of four textures: colour, normals, surface, glow. 0 is plain white |

- **Colour:** sRGB, opacity in the fourth channel. **Normals:** x to the right and y up in two channels, z follows from them. **Surface:** red is open to the sky, green is roughness, blue is metal, as in glTF. **Glow:** sRGB.
- A mesh has up to 16 slots. An object names its first material, and the slots count from there.
- Holes exist only in triangles that are marked as thin. Those are seen from both sides. Everything else skips the test, which keeps the depth test of the card fast. From behind, the normal is mirrored at the triangle: grass, whose normals point up, looks the same from both sides.
- Textures repeat. A cut-out whose lower edge is full shines through at its upper edge, so leave a few rows out there.
- A scene holds 2,048 textures and 65,536 materials.

## Particles

A game says that an effect begins, where and how large. The crate `renderer` writes one row of 32 bytes for it (`particles.rs`), and the card calculates from the age of the effect where each of its 32 particles is. Nothing is remembered between two pictures, so 3,000 effects cost the processor nothing but their rows.

- Four effects: sparks, dust, smoke, glitter. Their numbers (life, speed, size, colour) stand in one table, `KINDS`, that becomes part of the shader.
- They are drawn after the sky, in a pass of their own, and fade where they touch something solid. They are not sorted: smoke in front of smoke can be in the wrong order.
- **Limits:** 100,000 particles, and together they cover a picture at most 64 times. Effects beyond that are left out and counted.
- 100,000 particles take 1.5 ms of the card at 1080p on the reference PC. Nearly all of it is the mixing of large, soft ones with four samples for each pixel: at a quarter of the pixels it is 0.6 ms. Drawing them into a smaller picture would be the next step.

## Text

`Overlay` is a list of rectangles on top of the finished picture, each filled with a part of one texture. The crate `words` fills it with letters: one font (Open Sans, `crates/words/font`, with a licence of its own that `dev graphics-check` puts into the program), one line per row, a dark rim so that it is readable in front of anything.

- A letter is drawn once, as a map of distances to its edge, when somebody needs it. All sizes share it. The texture has room for about 550 letters, which is all of Latin, Greek and Cyrillic that a game uses together. Then new ones are left out, with a note.
- A tick with the same lines costs a comparison. 4,096 letters are shown at most, and they cover a picture at most 16 times.
- **Not possible:** scripts that go from right to left, and letters that join, such as Arabic or Devanagari. Chinese, Japanese and Korean letters are not in the font. All of these show a question mark. `parley` comes with boxes of text, after Phase 4.

## Guides

What a tool shows while somebody builds a scene: outlines around things that are chosen or pointed at, and a grid on the ground (`Scene::guides`). Only for a renderer with `Settings::guides`, and only in shots with `overlay`. A player program prepares none of it.

- **Outlines** come from a mask with four samples: one channel for what is chosen, one for the part of it that nothing hides, one for what is pointed at. Then every pixel looks around itself. So a line has the same width at any distance, things that touch each other get one line together, and what lies behind something else has a weaker one.
- The mask is drawn with the depth of the finished scene, by the same steps as the surfaces. Otherwise both would not lie at the same depth.
- At most 8,192 things have an outline. The others are left out.
- **The grid** is a plane that is calculated in each pixel, with lines that fade out before they flicker. It is part of the light, so things stand in front of it.

## In the first version, because adding it later is costly

- Instance table on the GPU, updated by differences
- Several views at once: camera, shadow, editor, capture
- Detail levels inside the culling step. Without them a million objects took 24.6 ms on the GPU, with two levels 10 ms
- Positions as grid cell plus offset
- A limit for uploads per frame, because wgpu has one queue only
- Materials as data, not as one shader per material
- Offscreen output as the normal case, a window as one possible target

## Later

Static shadow caching, clustered lights, occlusion culling, custom shaders with enforced loop limits, mesh streaming, mesh shaders, transparency, animation.

Occlusion culling means to leave out what is hidden behind other things. In our scenes that is 73 to 98 percent of all drawn objects, and yet it costs only about 1 ms on the reference PC. Look at the pass `surface` on slow cards before building it.

## wgpu

- Version 31, inside one crate. Other crates see our types only.
- **`instance_index` ignores the first instance on DX12** with release settings. Pass the instance id as a vertex attribute. This bug cost a factor of 100 in the prototype and gave no error.
- **Never use `sample_mask` in a shader.** wgpu declares it wrongly for Vulkan, and AMD's driver crashes with the whole process when the pipeline is made.
- **DX12 has one table for everything that shaders can reach,** and takes memory for all of it when the card opens: 30 MB as wgpu sets it, less than 2 MB with ours. A scene takes 2,048 places for its textures, however few it has. If the table is full, wgpu gives up the whole card. So `gpu` counts such groups and refuses one too many in words (`Settings::texture_groups`).
- **Shaders for DX12 are translated in advance.** wgpu turns WGSL into HLSL, and then Microsoft's old compiler (FXC) needs 0.4 s for ours at every start. So its results are stored in `renderer/src/shaders/ready.dxbc` (96 KB) and are part of the program (`gpu::Ready`). Each one is found by the hash of everything it was made from: text, functions, layouts. Whoever changes a shader gets the slow way for this one, never a wrong picture. The test `translated` compares the file with what wgpu would translate, and says how to write it again:

      WRITE_SHADERS=1 cargo test --workspace --test translated

  The checks of bounds and loops are in the stored code, because it is exactly what wgpu would have made. Vulkan and the validation mode do not use it.
- An array in a uniform buffer and loops around texture samples made FXC four times slower. Hence `Slot::UniformRow` and the written-out samples in `light.wgsl`.
- On Vulkan, AMD's driver translates at the first start only, but keeps about 20 MB for every thread that ever did. So pipelines are made one after the other there, and at the same time on DX12 (`Gpu::both`). That saves up to 140 MB and costs the first start 0.15 s.
- **A driver that has compiled our shaders keeps the memory for it.** With AMD's on DX12 that is 35 MB. So it happens before the first start of a game, in a process that ends afterwards ([Preparing](player-process.md#supervision)).
- **Windows keeps what a start has freed,** about 5 MB in our case. One call after the first 100 pictures returns it (`sandbox::Memory::return_unused`). While things are still loading, the same call brings nothing that lasts.
- Leave bounds checks and forced loop bounds of shaders on. Games may bring shaders one day.
- **A crashed DX12 driver can stay unnoticed.** Windows then reports all work as finished, wgpu goes on, and the picture stands still without an error. `gpu` asks Windows once per frame instead.
- `Device::poll` of wgpu stops the program when the card is lost. `gpu` uses the inner function, which returns an error.
- All devices for one card in one process are the same to DX12. If one is lost, all are. With many at once, WARP crashes now and then. Tests share one (`gpu::testing`).
- **The debug layer of DX12 is silent in wgpu 31**, because it reads messages from the wrong place. `Gpu::complaints` asks Windows itself. A test draws every scene with it.
- One queue: no asynchronous compute, no separate transfers.
- Drivers keep the memory of finished uploads for up to seven seconds, so a game needs up to 20 MB more in the beginning. That is why loading goes in steps of 4 MB, and why memory is measured after eight seconds.
- What a process has on the card also counts as its private memory. `Gpu::contents` lists everything by name. Our own code holds 3 MB beside that in a scene of 100,000 objects. The rest belongs to Direct3D and the driver. AMD's driver itself needs about 55 MB on DX12. It takes blocks of 2 MB for commands that are on their way, so two sessions rarely need exactly the same.
- wgpu puts small things into blocks. With the smallest size that it allows (4 MB), 7 percent of the memory stay empty. With blocks of 8 to 16 MB it was 12 percent.
- **AMD's driver keeps all versions of all shaders that a program ever used, and loads them when the card opens.** After a day of changes that is 30 MB more. Measure memory with a program that has a new name, or in a sandbox profile that is new, as `dev render` does with games.

## Tests

- Every feature has a small scene in `scenes/src/features.rs` and an image test on DX12, Vulkan and WARP. `dev render <name>` shows it larger.
- Two scenes are large. `town` has simple shapes and is built like the scene of the prototype, for comparison. `valley` has 50 models with textures, by day and by night (`valley-night`), and is what we measure.
- Games are drawn in tests too: the people of `arena` halfway to their goals, and inside the sandbox, where the picture must be the same to the last bit. A game with a million absurd rows must not disturb the one next to it.
- Each image test also draws with deliberate mistakes in the shaders, every time, and fails if nobody would notice them.
- `WRITE_REFERENCES=1 cargo test -p pictures` replaces the stored pictures after a wanted change. Look at them before you commit.
- GPU time comes from timestamps, memory from the driver, both as JSON.

## How fast it is

Measured numbers are in `workspace/handbook/evidence.md`, "The real renderer". In short, for 105,000 objects at 1080p on the reference PC: 0.2 ms of the processor and 1.4 ms of the card as fast as possible, 2.5 ms of the card in a game that leaves it time to rest. Animation and transparency will cost more. That is what the budget is for.

## Default character

A row with the figure look and a character body becomes eleven rigid pieces. The jacket takes the row colour. A bevelled shell, lit pixel face, offset tabs, scarf and pack are shared meshes. The limbs pivot at the shoulders, elbows, hips and knees. The controller remains the upright capsule in [physics](physics.md). Looking through a character's eyes removes all its pieces.

The stage measures horizontal distance in local space for stride phase, reverses for backward motion and blends from breathing to walking to a longer running stride. Ground contact and vertical speed drive takeoff, descent and a damped landing. The lowest sole anchors a walk. Remote poses use the delayed track and the local one uses the predicted capsule. No joint crosses the network. The first 256 rows in each character table can articulate. Other figures use the compact block mesh for crowds. This is separate from future skeletal animation.
