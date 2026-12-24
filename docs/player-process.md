# Processes around a game

Decisions: D-0005, D-0006, D-0007. **State: supervision, the Windows sandbox, the window and sound work (crates `supervisor`, `sandbox`, `game-host`, `player`, `window`, `sound`).**

```
 Launcher or server (trusted): login, downloads, cache, network connection
   |-- compile process (restricted): portable module in, machine code out
   |-- preparing process (restricted): shaders in, the driver keeps the result.
   |     Only before the first start of a game, and gone afterwards
   |-- game process (restricted, one per game)
         module + physics + renderer + audio + window
         no user files, no login token, no child processes,
         no network of its own: traffic goes through the launcher
```

## Supervision

- A library, used by launcher and server. It starts a process, passes it everything through two pipes, and watches it. The example at the top of `crates/supervisor/src/lib.rs` shows all of it.
- Deadlines for compiling and preparing (60 s each), for starting (10 s) and for a tick (2 s), all adjustable. When one passes, the process ends with everything it started.
- It keeps the last good checkpoint and hands it to the next process. It asks for one every 30 ticks and receives it while the game goes on. If a process dies before its checkpoint arrived, the one before counts.
- After four failures without 300 good ticks in between, it gives up and reports. Only new code revives that game.
- Everything a game process sends is checked like network data. Lengths have limits, text is made safe to print, and only one message at a time is held in memory. An answer to something nobody asked ends the process.

**Who may do what:**

| Process | Gets | Can harm |
|---|---|---|
| Compiling | The module | Only machine code of the same module, because it has the identity of that game |
| Preparing | The name of an interface to the card | Only what the driver has stored for the same game |
| Playing | Machine code, inputs, checkpoint | Only its own game |
| Supervisor | Messages from both | Never loads machine code and never looks into a module, except for its description |

**Companions.** A program can put something beside the game that knows its tables, such as the renderer: `game_host::run(companion)`. It hears one message before the game is even compiled (`Setup::opening`), so that a window can open at once, and it is called after every tick. The supervisor asks it (`Running::ask`), and the answer comes back through the same pipe, with a deadline and up to 64 MB. It lives in the process of the game, so nobody outside may believe what it says. If it fails, that counts as a failure of the game. `Setup::besides` gives it more memory than a game alone may have.

**What a tool may ask.** `Running::rows` reads up to 100 rows of one table as they are, by the description that the game gave. `seat::resize` gives the asked pictures another size. Both have the deadline and the limits of every other question, and an answer that does not fit the question counts as a failure of the game. Nobody can write into a game this way.

**Preparing.** When a driver meets shaders for the first time, it compiles them, and what it needs for that stays in the process for good: 35 MB on DX12 with AMD's driver. So this happens before the first start of a game, in a process of its own that ends afterwards (`Setup::prepare`, `Companion::prepare`). It draws a small empty picture. The driver keeps the compiled shaders in the profile of the game and binds them to the program, so both processes have the same profile and the same program file.

- Once for each game, program and interface. The supervisor remembers it with an empty file in the folder of compiled code.
- **The process of the game must not touch the card before that is over.** Otherwise the driver compiles everything there, too, and needs 70 MB more for as long as the game runs. So its first message says whether somebody prepares (`game_host::Preparing`), and until the end of it the game only opens its window and builds its scenery.
- It runs while the game is compiled and started, and `Supervisor::start` waits for both. That makes the very first start 0.6 s longer on DX12 and 0.8 s on Vulkan. A launcher can do it while the game is downloaded.
- If it fails, a warning is all that happens. The process of the game then compiles the shaders itself, as it does after the driver was updated.

**What it costs** (measured, reference PC): about 60 ms to start a game with cached code, 135 ms with compiling, 0.04 ms for the messages of a tick, and 8 MB of memory for the smallest game.

## Windows

- **AppContainer without capabilities:** no files of the user, no network, separate object names.
- **Job object:** memory limit, one process, no clipboard, no display or system settings. It ends with the supervisor, even if that crashes.
- **No console.** A hidden one needs a second process (`conhost`), which is forbidden, so the program starts detached.
- **Environment:** three variables that Windows needs, nothing about the user.
- **Permanent profile per game,** used for compiling too: processes with the same profile can touch each other, so nothing may share one. The graphics driver keeps its shader cache in it. Deleting it costs 0.1 to 0.3 s at every start. Version 0 of Launcher preserves these profiles when a release is removed.
- The program file must be readable for AppContainers. `Program::install` copies it into a folder of its own and grants it only there.
- Connecting to another program on the same computer times out instead of failing at once. Nothing arrives there (tested).
- Creating a profile takes about 20 ms, once. Programs that open the same profile take turns: while Windows is still creating it for one of them, the others would be told that it is there, and could not start anything with it.

**Shown in the prototype:** window with presented frames on DX12 and Vulkan, sound output, gamepad library, raw mouse registration, a round trip to the launcher in about 10 µs, and frame times equal to those outside. The window was outside every monitor and never had the focus.

**Shown in Phase 3 with automated tests:** the player program opens its window inside the sandbox and draws into it on DX12, Vulkan and WARP. After its process was ended, the game goes on in another one with another window.

**Not shown:** keyboard focus, mouse capture, full screen, several monitors, HDR, NVIDIA and Intel drivers, older Windows versions. If one of these fails, the renderer moves into its own process.

## Linux and macOS

Linux server isolation with namespaces, seccomp and Landlock remains outstanding after Phase 4. Until a system has a sandbox, its implementation refuses to run untrusted games. A development switch makes the exception visible.

## Sound

The crate `sound` mixes with `kira`. `Mixer::open` sends the result to the speakers, `Mixer::by_hand` fills a buffer for tests. Both are the same mixer.

- **At most 64 sounds at once.** What is quieter than all of them is left out. A flood of 100,000 sounds per tick costs 20 ms in a debug build, once per tick, and only in the process of that game.
- A sound is as loud as it can be up to 2 m, and gone at 80 m. The listener is where the camera is, and turns with each tick, not with each picture.
- The eight sounds are calculated at the start. Their numbers are in `contracts/docs/game-interface.md`, "Commands". An unknown number is a note for the author.
- **No device is no error.** Without one, or while another one is chosen in Windows, sounds go on in silence at their normal speed. Once a second a thread looks for a new device. `kira` has its own way to devices, but that one ends the program if a device disappears at a bad moment. So we have ours (`device.rs`).
- Many loud sounds together are pressed below the limit of the device instead of being cut off.
- Tests never open a device (`Speakers::None`). A window outside of every monitor opens it, but sends silence. `dev play --silent` does without.

**Shown:** the device opens inside the sandbox and takes silence. **Not shown:** what a person hears, and the change of a device while playing. Both are in the session with a person.

## Player program

`dev play <game>` starts it. Crate `player`, with the program of the same name.

```
 run-game or a launcher (outside)                player (in the sandbox)
   before every tick: what does the player want? --> thread of the window: keys, mouse, gamepads --> Controls
   tick with that input ---------------------------> thread of the game: tick, then Stage::update
                                                     thread that draws: waits for the monitor, reads the mouse,
                                                     places the camera, draws, shows
                                                     thread of the speakers: keeps the sound device open
```

- **The first three threads share one world under a lock** (`painter::World`). Whoever waits for the card or for the monitor does it without the lock. So a slow tick costs no picture, and dragging the window does not stop the game.
- **A game never sees keys.** The crate `window` makes actions out of them (`contracts/docs/game-interface.md`, "Input"). `Controls` knows no operating system, so tests press keys that do not exist.
- **All input goes to the outside and comes back with the next tick.** Recording (`dev play --record`), playing again (`--input`), restart and network clients use this one path. A button that was pressed only between two ticks counts in the next one.
- The mouse turns the camera in the next picture, not in the next tick. The camera is made for every picture from the blended place of the row that it follows.
- After each tick, a ball of 25 cm looks from the figure to the camera. If a wall is in between, the camera comes closer at once, and goes back slowly. Only what does not move by itself counts, so nothing that is thrown around pushes the camera. Closer than 90 cm, the figure is hidden, and its shadow with it. Whoever turns quickly next to a wall can see through it until the next tick.
- **How soon a key has an effect** (reference PC, DX12, 60 pictures per second, from the moment when it goes down to a finished picture that shows the result): 17 ms with 60 ticks per second (`playground`, 99 percent under 25 ms), 22 ms with 30 (`arena`, 45 ms). The monitor adds up to two of its own pictures. `dev play <game> --away 1280x720 --rate 60 --taps` measures it: a tool presses a key at uneven times, which then takes the usual way.
- Pictures move evenly although ticks arrive unevenly: `player::clock` follows the ticks slowly.
- A click with focus gives the mouse to the game only if locking or confining the pointer succeeds. That click is consumed. Late input after a focus loss is ignored. Escape always gives it back. Without the focus, all buttons are released. F11 or Alt+Enter: a window without a frame in the size of the monitor.
- **Commands for sounds and effects** are read after each tick, by the companion of the game. Who comes back from a checkpoint does not hear old sounds again.
- The close button is only a wish. Whoever is outside ends the game.
- The outer side knows from the crate `seat` what it can ask. It remembers where the window was and where the player looked, and tells the next process.
- **Without a window** the same program draws when somebody asks. `dev render` uses that. For tests of the window itself, `Kind::Away` opens it outside of every monitor. It never takes the focus and hears nothing. It is also disabled: when a window closes, Windows gives the focus to the next one, and once that was the one of a test.

| Key | Action |
|---|---|
| W, A, S, D, arrows, left stick | walk |
| Mouse, right stick | look |
| Space, A | jump |
| Shift, pressed sticks | run |
| E, F, X | use |
| Left and right mouse button, triggers | first and second |
| 1 to 4, Y, B, upper buttons | four free ones |

## Installed games

The launcher picks an already trusted runtime by engine line, interface and wire version. It starts run-game or session with a digest-named Wasm file, a signed list passed with --content, a seed, argument and separate cache directories for graphical and headless programs. The list is checked again. The helper assembles the exact level from verified objects in memory. Only the restricted process decodes gameplay and scenery. The preparation command --warm populates the local compiler cache from a temporary restricted process. With --prepare-for, a restricted preparation process warms the graphics profile for the eventual client.

Session accepts --capacity and --rooms. Each client, including the host player, goes through the Phase 4 handshake. The independent program in launcher, not the room, handles TCP provision and IPv4 discovery. A control record marks the first client tick with replicated rows. See `launcher/docs/design.md`.

Trusted native export uses `native-player`, the existing SDK native world, the same conversion from checked level to collision shapes, and the player's companion for display and input. Only creator-selected Rust source is linked. No .rbix parser or network invitation selects native execution. The standalone program accepts --away for 90 silent test ticks outside the desktop.
