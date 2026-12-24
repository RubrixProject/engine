# For our own tools

What an editor needs beside a renderer. Crates `window` (its part `Tool`), `panels` and `scenes` (its part `Authored`). **State: works on Windows.** Games never get any of this, and servers do not contain it.

```
 Studio (trusted, outside of every sandbox)
   |-- window::Tool ----- every key, letter and step of the mouse. Clipboard, file dialogs, colours of the title bar
   |-- panels::Painter -- triangles of egui, drawn with our own graphics layer (D-0015)
   |-- scenes::Authored - a level as a scene that stays, and takes over single changes
   |-- supervisor ------- the game, in its own process: pictures, rows, lines
```

## The window

- `Tool` has a thread of its own, like the window of a player. So nothing stops while somebody moves or stretches it.
- The tool waits with `Tool::events` for as long as nothing happens, and draws when there is a reason. `Tool::waker` wakes it from any other thread. An idle editor costs nothing.
- It says what happened, and does not interpret it. `Press` has the key by its place on the keyboard and by its letter.
- Dialogs for files run in a thread of their own. `Tool::ask` returns at once with something to wait for.
- `Kind::Away` opens it outside of every monitor, without the focus and without the clipboard of the person, for tests.

## The panels

- egui lays out the panels and says which triangles it wants. `Painter` draws them into any texture with `Format::Plain`. The renderer draws its picture of the world into a texture of the same device, and that becomes an ordinary image in a panel (`Painter::add_picture`).
- egui mixes finished colours, not light. Therefore the target must not be one that converts (`Srgb`). A picture test on all backends notices the difference.
- egui has no other home here: nobody but tools depends on `panels`, and a game has its own way to show text.

## A level that changes

- `scenes::authored` turns a whole level into a scene, for a game. `Authored` is the same translation, kept: `put` one thing, `paint` one material, replace one `asset`, change the `surroundings`. Cost follows the change.
- One material may be used by meshes with several materials. It then exists once for each number of them, and all are changed together.
- Things that change often should be `moving`. Resting ones belong to chunks, which only grow (see "Known problems" in `STATUS.md`).

Outlines and the grid: [renderer](renderer.md#guides). Rows and pictures of a running game: [processes](player-process.md#supervision).
