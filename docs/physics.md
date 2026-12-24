# Physics

Bodies, characters and questions about what is where. Decision: D-0011. What a game says and hears: `contracts/docs/game-interface.md`, "Bodies". Measurements: `workspace/handbook/evidence.md#physics`. **State: works** (crate `physics`).

```
 rows of a game --> follow --> steps --> write back --> the inbox of the next tick
 (after its tick)   bodies     60 a      places,        and the picture of this one
                    made,      second    touches,
                    changed,             answers
                    removed
```

- **Where it lives:** in the engine, beside the game and outside of its module. `game-host` calls it after every tick. Servers have it too, so it knows nothing about pictures.
- **Rapier stays inside.** Nobody outside of the crate sees one of its types, so that something else can replace it.
- **Rows decide.** The crate remembers what each row said after the last steps, and only what the game changed since then reaches a body. No game can hold a handle to a body.
- **Steps:** 60 in a second, whatever the ticks of the game are. With 30 ticks each has two. If the rates do not fit, some ticks have one step more than others.
- **Pictures** show the rows with the places after the steps, before the game itself sees them. So a key that is pressed is in the picture of the same tick.
- **Scenery is solid** in simple forms: a tree is its trunk. The crate `scenery` says where they are. Neighbours are put together in cubes of 32 m, because single ones would need several times the memory. All of it is made with the first body or question. A game without them pays nothing.
- **Nothing is trusted.** A row that makes no sense has no body, and the author reads why. Limits: 16,384 bodies, 4,096 of them free or characters, 1,024 answers and 4,096 touches in a tick, balls of 50 m in questions. Speeds are cut at 400 m/s, and whatever leaves the world at 16 km loses its body.

## Characters

A capsule that never tips over, 35 cm above the ground. Rays carry it: one down from the middle and one a little ahead of it, before every step. Then its speed is set so that the feet come to the height that the rays found.

| Point | How it is |
|---|---|
| Stairs | Up to 35 cm, or a quarter of its height. Smaller edges are not felt |
| Slopes | Up to 50 degrees. On steeper ones it slides down |
| Floors that move | It gets the speed of what it stands on, and keeps it when it jumps |
| Walls | It wants nothing that goes into a wall. Otherwise its round end would climb every edge |
| Light things | It pushes them, and stands on them with its weight |
| Jumps | Whoever gives it another speed upwards lets it jump. The game knows from `ground` whether that is allowed |

Moving balls instead of rays would look better at narrow gaps, but one costs as much as ten rays.

## The same every time

The same rows in the same order give the same places, bit for bit, on one thread or twelve. Tests compare it. It holds for one build of the engine on one kind of processor.

**Not promised:** the same after an update of the engine. A game that needs unchanged physics for years can carry its own copy of Rapier in its module, at about 1.3 times the native cost. **After a restart** from a checkpoint, bodies are made again from their rows. They go on with their places and speeds, but not bit for bit as they would have without it, and answers that were on their way are lost.

## Watch these

| Point | Why |
|---|---|
| Moving balls | About ten times as slow as rays. A game with 1,000 of them in every tick notices it |
| Exact copies of the state | 2.2 ms for 300 bodies. Too slow for frequent rollback. Nothing uses them yet |
| Correction of predicted movement | [Prediction](networking.md) reuses the controller and rewinds the local capsule and moving floors. Static scenery stays in place. Pushes from others can cause larger corrections |
| Threads | Two are as fast as six with 400 awake bodies. We take half of the processor, at most four |
| A step that never ends | In every step, Rapier 0.36 gives a part to another thread of its pool and waits for it without helping. rayon does not promise that somebody wakes up for it. So whoever waits for a step wakes the pool again after 10 ms (`pool.rs`). Once, a game stood still in a test, before this guard existed. Whether this was the reason is not known: more than two million further steps in the same test did not show it again |

## Replace Rapier when

physics takes more than a third of the tick in a real game. Jolt was 1.7 to 1.9 times faster in the tested scenes and saves state about nine times faster, but needs bindings of our own.
