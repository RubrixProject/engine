# Runtime

Runs one game module. Decisions: D-0002 to D-0008, D-0027. Interface: `contracts/docs/game-interface.md`. **State: works** (crate `runtime`). The example at the top of `crates/runtime/src/lib.rs` shows how to use it. "Several cores" is design.

## One tick

```
 1  engine writes inputs, moved bodies and query results into the game's inbox
 2  engine calls tick() once
 3  did it return normally?
       no  -> throw its commands away, restore the last checkpoint
       yes -> engine reads tables and commands and checks every value
 4  engine applies the commands: physics, sounds, spawns
 5  engine derives network updates, render instances and saves
 6  every second or so: copy the game's whole memory (checkpoint)
```

Built so far: 1 to 3 and 6, in 4 bodies and questions ([physics.md](physics.md)), and in 5 the visible rows ([renderer.md](renderer.md)) and [replication](networking.md).

The game runs alone in step 2, the engine alone in all others. There is no moment at which both touch the same memory.

## What Wasmtime allows

| Topic | What its documentation or our tests say | Our rule |
|---|---|---|
| Reading and writing game memory | `Memory::data` and `data_mut` borrow the store, so Rust forbids access while the game runs | The only way in |
| Custom memory (`MemoryCreator`) | Changing it from outside is "unsafe and may lead to corruption" | Do not use it |
| Read-only pages | Not supported. A bulk copy by the game killed the host process | Never rely on page permissions |
| Growth | Can move the memory | Read addresses again after every tick |
| New memory | Is zero | Restoring overwrites or zeroes everything |
| Address space | Reserves 4 GB per memory, only touched pages cost memory | Limit growth per game |
| Threads | Second-class support without security fixes for old releases | Off. Use worker instances |
| Host functions | Could call back into the game | Forbidden by our interface |
| Traps | Partial writes stay in memory | Use results only after a complete tick, else restore |
| Machine code | Loading crafted bytes can execute anything | Only from the local cache |
| Version check | Compares only the major version by default | Our cache key contains the full version |

## Checking what a game says

All numbers from a game are claims. In this order, and before the first use: is the address inside memory, does address plus length overflow, is it aligned, is the count within limits, do output areas overlap, are values allowed (finite positions, known ids, known command types)? After that, the engine works on checked slices only.

A wrong value is an error of the game, reported with table, field and row. It must never become a panic.

## State

- One owner means one copy of memory is the entire state. A checkpoint of 7.7 MB takes 0.25 ms, restoring it 1.2 ms. Large games checkpoint less often, or save registered tables only.
- Physics lives in the engine. After a failure it is rebuilt from the positions and speeds in the checkpoint. Exact physics snapshots are only for tests and replays (untested).

| Situation | What happens |
|---|---|
| Trap in a tick | Commands dropped, checkpoint restored into a fresh instance, error reported |
| Endless loop | The supervisor ends the process and restarts from the checkpoint. Development builds show the line instead |
| Reload, same module | Memory copied |
| Reload, any other module | Tables moved by field number, defaults for new fields, `migrate` for the rest. Also if no table changed, because the memory of new code can look different |
| Old save | Same as reload with changed tables |

## Compile and cache

- A separate restricted process compiles. The result goes into a local cache, whose key is module hash, full Wasmtime version, engine build, compiler settings and processor features.
- Cached code is used only for the module it was made from. A hole in the compiler therefore gains nothing beyond that game's own sandbox.
- Loading `arena` from the cache takes 0.17 ms, compiling it 15 ms.
- The compile process writes the key as text and a checksum in front of the code. The game process compares both before it uses anything, and says what differs. An entry that does not fit is compiled again.

## Several cores

Extra instances of the same module receive copied inputs and return results. In the prototype four of them cut a 20,000-unit tick from 2.84 to 1.77 ms. Not in Phase 1, but the interface must not prevent it.

## Same result every time

The engine gives time, random seed and inputs. Threads and relaxed SIMD are off. Replays then match bit for bit on one computer. The same game compiled into a normal program gives the same bits too: `crates/headless/tests/same_result.rs`.

**Not promised:** the bits of a NaN ("not a number"). WebAssembly leaves them open, and different processors choose differently. Making them equal cost 55 percent of speed in `arena` (0.63 to 0.98 ms per tick), so it is off. Positions and rotations can never be NaN, because we refuse them. A game that stores a NaN in a plain number still repeats exactly on the same kind of processor. Across different processors nothing is shown yet.
