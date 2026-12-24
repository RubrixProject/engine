# The measurement program

Says how fast a computer draws our scenes, and whether its driver works in the sandbox. For computers that are not ours, above all with old and integrated graphics. Crate `graphics-check`.

    dev graphics-check        builds build/graphics-check/graphics-check.exe, 11 MB

**One file is all you give away.** It runs on Windows 10 and 11 without any installation. It opens no window, sends nothing, takes about a minute and three at most, and puts `graphics-check.json` next to itself. Ask for that file. It names processor, card, driver, memory and version of Windows, and nothing about people: the names of their folders are cut out of everything that it writes.

Tell people beforehand:

- Windows warns about programs that it has never seen: "More information", then "Run anyway". Our programs are not signed yet.
- After a double click, the results appear as text in a console window. It waits for Enter at the end.
- Other programs should be closed, and a notebook needs its cable.
- Our own code has no licence yet (D-0018), so nobody should pass the file on. `graphics-check.exe licences` shows the licences of the libraries inside.

## What it does

1. Names the computer and its cards, also those that are too old for us.
2. Draws four scenes on DX12 and on Vulkan, for each card: 500 objects at 320x180 to see if anything works, then 10,000 at 1600x900, 100,000 and a million at 1920x1080. The scenes are `town` and `valley`, with the camera on its way.
3. Measures each scene twice: as fast as possible, and with 60 pictures per second, as in a game. A card with little to do lowers its clock, so the second number is higher.
4. Compares the first picture of each scene with a small stored one. **A card that draws something wrong is not fast.** Then the file contains what it drew instead.
5. Draws the smallest scene in the sandbox, where players will draw. The process asks Windows itself if it is restricted.

**Every step has a process of its own**, because nobody knows what an old driver does. If one crashes or hangs, the file says so in words, larger scenes on this driver are left out, and the rest goes on. The file is written after every step: if the whole computer goes down, `running` names the step that did it.

Results are kept in `measurements/graphics-check/`, one file for each card. Ask people before you add theirs.

## How to read the file

| Field | Meaning |
|---|---|
| `computer`, `installed`, `interfaces` | What this computer is, which cards it has, and which of them DX12 and Vulkan offer us |
| `measured[]` | One entry for each scene, card and interface: `result`, or `failed` with the reason |
| `result.picture.right` | **Look here first.** `differs` is the part of the small picture that differs clearly, 0.01 at most |
| `result.fast`, `result.steady` | Pictures per second, time of the processor (`cpu_ms`) and of the card (`gpu_ms`) with parts (`passes_ms`) |
| `result.start_ms` | From the start of the process to the first picture. The very first start on a computer is slower |
| `result.objects` | All objects, those that were drawn, and how many in each level of detail, finest first |
| `result.layers` | How many times the objects cover the picture |
| `result.memory_mb` | `private` memory of the process, and what it has `on_card` |
| `sandbox[]` | `works` is true if the picture is right and Windows says that the process is restricted |
| `source`, `program` | Revision of `engine` it was built from, and the beginning of the program's BLAKE3 |

## For developers

- `graphics-check --help` shows the options, for example one interface or one scene only. `--pretend hang,crash` is how the tests get broken drivers.
- **After a change of a scene, or of how it is drawn, renew the stored pictures** in `crates/graphics-check/pictures/`. A test in `dev test engine --suite gpu` notices when they are out of date. WARP draws them, so they do not depend on a card. For each size 0 to 3:

      graphics-check one --backend warp --size 1 --seconds 0 --picture crates/graphics-check/pictures/1.png

- `dev graphics-check` links the C runtime into the file and removes folder names of this computer. It refuses a program that needs a library which not every Windows has, or that contains such a name. `cargo build` alone does neither.
