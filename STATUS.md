# Status of engine

Update this file in the same commit as the work it describes. Keep it to one page.

## Works today

- `runtime`: checks, compiles and runs one game module, reads its tables and commands. Ticks do not allocate. It saves and restores a game bit for bit, takes tables over into changed code, and keeps machine code for the next start.
- `sandbox`: starts a program that cannot reach files, network, other programs or the clipboard. Two players of a new game may begin at the same moment. Windows only. Other systems refuse protected games.
- `supervisor` and `game-host`: one restricted process compiles, one runs the game. Whatever such a process does, the supervisor and other games go on, and the game continues from its last checkpoint. Compiled code is kept in a folder. A program can put a companion beside the game, such as the renderer, and let it prepare in a process of its own before the first start. Servers have none, and a test looks for graphics in what they consist of.
- A tool can read rows of a running game, 100 at a time, and give its pictures another size. It cannot write into a game.
- Errors of a game name file and line in development builds.
- `player`, `window`, `sound` and `seat`: `dev play <game>` opens a window inside the sandbox. Keys, mouse and gamepads become actions, which reach the game with the next tick. The camera follows the row that the game names, turns with the mouse in every picture, and stays in front of walls. Input can be recorded and played again. A key has its effect in a picture after 17 ms (median, 60 ticks and pictures per second). Up to 64 sounds at once come from their places. Tests open the window outside of every monitor, and no sound device.
- `headless`: the same game as native code, for comparison, and the programs behind `dev run`, `dev play` and `dev bench`. Sandboxed `arena` needs 1.17 times the native time and gives the same result. Numbers: `measurements/bench.json`.
- `test-games`: compiled samples of the SDK and hand-written modules, for tests only.
- `gpu`: buffers, textures, pipelines, frames and timings on DX12, Vulkan and WARP. A missing backend, a broken shader and a lost card are errors. The only crate that knows wgpu.
- `assets`: checked meshes, textures and materials in our own form, and calculated shapes with levels of detail.
- `renderer`: scenes with up to 16 million objects that live on the card. The card decides what each view sees and in which level of detail. Changes arrive in limited portions, moving objects are blended between ticks, and a scene 100 km away looks like one at the origin. Sun with shadows, lamps, sky, fog, materials with textures, thin things with holes, tone mapping, smooth edges, up to 100,000 particles.
- For tools, the renderer draws outlines around chosen things, weaker where something hides them, and a grid on the ground. A player prepares none of that. See [guides](docs/renderer.md#guides).
- `stage` and `words`: rows of a game that have a place and a look become objects of a scene, and rows with words become lines on top of the picture. Rows that make no sense are left out, with a note for the author.
- A game that sends a million bodies, or tens of thousands of questions, sounds, effects and lines in each tick, harms only itself. A test plays another game beside it, which stays the same to the last bit.
- `import` and `compress`: glTF models, PNG and JPEG images become meshes with levels of detail, materials and compressed textures. Damaged files are errors. For tools only.
- Authored levels supply both checked scenery and static collisions. The `asset-cache` reader reconstructs imported meshes, textures and materials without source parsers. `render` accepts levels and camera ids. `run-game` and `session` accept the same level with Wasm. See [authored levels](docs/README.md#authored-levels). An editor keeps the same scene and changes single things in it (`scenes::Authored`).
- `scenery`: where houses, trees and everything else stand in the large scenes, and which simple solid form each has. It knows no graphics.
- `physics`: rows with a body fall, roll, rest, move by themselves or are carried. Characters walk, climb stairs and slopes, jump and ride on what moves. Games ask what is on a way or near a point, and hear what touches what. All of it gives the same bits on 1 and 12 threads. 100 characters and 360 awake boxes among 100,000 solid things take 1.5 to 1.6 ms per tick. A recorded walk through the whole of `playground` is played again in the tests, and gives the same tables ten times, with and without a picture.
- `scenes` and `pictures`: scenes from code, PNG files and comparison. `dev render valley` draws 100,000 objects from 50 models with textures and says how long it took. `dev render arena` does the same with a game, which runs and is drawn inside the sandbox. There is a small scene for every feature, and the picture tests compare all backends with one stored picture.
- `window::Tool` and `panels`: the window of our own editor with all its keys, dialogs and clipboard, a box for bad news when there is no window, and the triangles of egui on our graphics layer. See [tools](docs/tools.md).
- `graphics-check`: one file for other computers. It draws up to a million objects on DX12 and Vulkan, compares the pictures, tries the sandbox, and writes what it found. A driver that crashes or hangs is a line in the results.

**How fast it is** (reference PC, DX12, 1920x1080, release, in the sandbox): `playground` with 1,000 bodies among 100,000 solid objects takes 1.4 ms of the processor for a frame with a tick, and 2.2 ms of the card. With a window and sound it needs 254 to 260 MB, 156 of them on the card. The first picture is there after 0.4 s, and after 1.0 s when a game is started for the very first time. All other numbers are in `workspace/handbook/evidence.md`.

[Multiplayer](docs/networking.md) uses `session` for the trusted host and clients (`--follow` prints every line of the game and the state of each connection), `transport` for QUIC and `replication` inside the restricted processes. The default [character](docs/renderer.md#default-character) animates locally from movement. The previous performance findings below remain open.

- Distribution helpers read checked level pieces, prepare a protected compiler and graphics while data arrives, and enforce operator room limits. `native-player` links trusted source to the same physics, input and rendering. Icons, panel input and fallback fonts are shared with Studio and Launcher.

## In progress

Windows Server 2025 returned a generic denial from the old child-process probe. The probe now starts a no-op copy of the same installed executable with inherited handles. The test still requires Windows error 367 inside and successful execution outside.

The first hosted Windows check reproduced a missing WASI crate on a host-only cache. The server dependency test now prepares all locked targets before its offline graph assertions. A cold-cache replay and an offline repeat cover the fix.

The first Windows developer preview includes pinned standalone builds and CI. The render CLI can record individual completion intervals for offscreen measurements. The owner reviewed the sensitive runtime paths. Run `python prepare.py --check` from a fresh clone.

The owner accepted installed content loading, preparation and session changes on 24 December 2026. See `workspace/handbook/phases/phase-7.md`. The criteria, measurements and qualifications of multiplayer are in `workspace/handbook/phases/phase-4.md`.

## Next

Manual LAN and input checks in `workspace/handbook/phases/phase-4-session.md`, including the intermittent focus problem noticed during a short Phase 3 play session.

## Known problems

- The memory of a game with a window is 4 to 10 MB above its budget of 250 MB on DX12, and 32 MB on Vulkan. Half of what lies on the card is the unfinished picture with four samples for each pixel.
- The very first start of a game takes 1.0 s on DX12 and 1.2 s on Vulkan, because the driver compiles our shaders before it.
- 100,000 particles take 1.5 ms of the card at 1080p. The goal was 1 ms. The reason is in `docs/renderer.md`.
- Once, a game with bodies stood still in a test until its deadline. The cause is not proven. A guard against the most likely one exists (`docs/physics.md`, "Watch these"), and the supervisor would start such a game again.
- Text has no scripts that go from right to left or whose letters join.
- Sound, device changes, mouse capture and focus have no completed manual checklist.
- `dev bench`: "solids ... memory" is the growth of the whole process in one tick, so it depends on what ran before. It says 14 MB, 1 MB or 16 MB for the same scene, and `dev bench bodies` by itself fails because of that.
- Measurements are from one PC and GPU. Network tests used real loopback sockets. LAN and internet play are unverified. Collisions can cause larger corrections, and delivery across a reconnect is not durable.
- Chunks of resting objects grow when their objects move, and never shrink. A scene that is rearranged for hours would get slower. The editor avoids most of it: what somebody has changed is a moving object from then on.
- No sandbox on Linux or macOS. Untrusted games are still refused. `--unprotected` works there in theory and was never tried.
- A program that is started by another thread at the same moment as a game process can inherit its pipes. Nothing hangs because of that, because every wait has a deadline.

Standalone builds preserve development line tables for game diagnostics and apply the same dependency profile to nested Cargo runs. The standalone formatter checks all local workspace members without following other repositories’ test dependencies.

A WARP player stopped with a Windows access violation once during parallel verification. Five isolated repetitions and the final full verification passed. Cause unknown.
