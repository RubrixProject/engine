# Parts of the engine

```
 WITHOUT graphics (server, tests, tools)     OPTIONAL
 game module <-> simulation core ----------> renderer --> window or picture
                  | physics, queries          audio
                  | tables: network, saves    input
                  | scene slots               in-game UI
```

| Part | Job | Page | Built in |
|---|---|---|---|
| Runtime | Check, compile, run, checkpoint and reload a game module | [runtime.md](runtime.md) | Phase 1, works |
| Sandbox and supervisor | Restricted processes, deadlines, restart | [player-process.md](player-process.md) | Phase 1, works on Windows |
| Renderer | Draw scenes and the tables of a game on the GPU, offscreen or to a window | [renderer.md](renderer.md) | Phase 2, works |
| Import | Models and images from files into our own form. For tools | [import.md](import.md) | Phase 2, works |
| Measurement program | One file that says how fast another computer draws | [graphics-check.md](graphics-check.md) | Phase 2, works |
| Physics | Bodies, characters, queries | [physics.md](physics.md) | Phase 3, works |
| Player | Window, input, sound in the restricted process | [player-process.md](player-process.md) | Phase 3, works |
| Networking and server | Connections, replication, prediction | [networking.md](networking.md) | Phase 4, Windows |
| Tools | Window, panels and changing scenes for our own editor | [tools.md](tools.md) | Phase 6, works on Windows |
| In-game UI | Styled layouts from data (`taffy`, `parley`), drawn by our renderer | none yet | after Phase 4 |
| Native export | The same game as an ordinary program | none yet | Phase 7 |

**Crates of today:**

```
 session (dedicated rooms, join) --> transport --> quinn
     |--> supervisor --> sealed messages to replication inside game-host or player
 headless (dev run, dev play, dev bench) --> seat --> supervisor --> sandbox
                                                             |  pipes
 game-host (inside the sandbox, for servers) ----------------+
     |--> runtime --> Wasmtime                               |
     |--> physics --> Rapier                                 |
     |       |--> scenery (where solid things stand)         |
 player (inside the sandbox, for people) --------------------+
     |--> game-host, as a library
     |--> window --> winit, gilrs
     |--> sound --> kira, cpal
     |--> stage (rows of a game --> objects of a scene, lines of text) --> runtime, renderer, words
     |--> scenes, renderer

 pictures (dev render, image tests)              graphics-check (one file for other computers)
     |--> scenes (what we draw to test and measure) <--|--> sandbox
     |       |--> renderer --> gpu --> wgpu
     |       |       |--> assets
     |       |--> words (letters on top of a picture) --> ab_glyph
     |       |--> compress (images into textures, C++)
     |       |--> scenery
     |--> import (files, C++) --> compress, assets
     |--> player, for pictures of games

 Rubrix Studio (another repository) --> window, scenes, renderer, seat
     |--> panels (triangles of egui) --> gpu
```

`headless` also uses `runtime` directly, for measurements without a process. `supervisor` does not know Wasmtime, so launcher and server stay small and never load machine code. `game-host` is the only program that does both. `test-games` gives compiled samples and hand-written modules to all tests. `renderer` knows neither games nor files, only `gpu` knows wgpu, only `window` knows winit, only `physics` knows Rapier, only `sound` knows kira and cpal, only `words` knows ab_glyph, only `panels` knows egui, and only tools contain `import` and `compress`. `supervisor`, `runtime`, `game-host`, `sandbox` and `headless` contain no graphics and no sound, and a test checks it.

**Three ways to run, one engine:** as a server without graphics, as an offscreen renderer, or with a window.

**Static world.** Scenery does not live in the game's tables. A build step groups it, the engine loads it into scene slots, and the game refers to it by id. Only what games change is a table row.

**Large worlds.** Positions are stored as grid cell plus offset, because adding this later would touch everything. A cell is 1,024 m wide. In it, numbers with 32 bits have steps of at most 0.03 mm, which nobody sees. A power of two makes the way from one cell to the next exact. Smaller cells would only cost range: 16 bits for each axis reach 33,000 km. Cells are centred, so a game within 512 m of the origin never leaves the first one.

Pages about parts that are not built describe the design. When code and page disagree, correct the page in the same commit.

## Authored levels

The Studio build produces a local `.level` using `contracts/docs/projects.md`. `render FILE.level --camera ID` opens one authored camera. `render GAME.wasm --level FILE.level` renders a game. `run-game` and `session` accept `--level` too. Only the trusted host reads the file. The supervisor passes bounded bytes in the open message on start and restart. The restricted process decodes them. No additional permission is given to a game.

At startup `game-host` builds solid forms for physics from the compiled placements. The graphics companion builds separate meshes, material runs, sky, lights and textures. Instances share meshes. Static meshes have no run-time hierarchy. A box, wedge, sphere, cylinder, cone or capsule can serve as the collision proxy for any model. Static scenery groups nearby shapes by cell **and** contact properties, preserving individual friction and restitution. Game tables retain ownership of moving bodies.

The editor calls existing import code on source files. The engine cache retains quantised mesh grids, index ranges, materials and texture mip levels. Loading rechecks mesh indices, texture dimensions, references, and material limits. An editor keeps the same translation and brings single changes to it ([tools](tools.md#a-level-that-changes)). A server has no source parsers or graphics. The local session fingerprint for a custom level covers the module, level, seed and argument. It does not distribute assets. This cache is local to one build line and can be discarded.
