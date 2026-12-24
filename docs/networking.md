# Multiplayer in Rubrix Engine

The same headless authority serves a developer, the player who is hosting and a separate operator. It needs a local copy of the game, no account and no platform service. The [session instructions](../README.md) start a local game. A full walk-through and measured results are in `workspace/handbook/phases/phase-4.md` and `phase-4-session.md`.

## Where the code runs

    seat input -> restricted client -> trusted relay -> QUIC -> trusted server -> restricted room
                   local movement                                                Wasm + physics
                   remote timeline <- opaque batches on the same path <--------- replicated rows

- `server` builds the `session` program. On the host, one endpoint accepts connections for all rooms. Each room has a thread and its own [supervised process](player-process.md). A slow room can block only its own thread. The endpoint and relay have no graphics dependencies.
- The host player joins by address like everyone else. A standalone client uses the same program in join mode. Each player gets a restricted `player` process, or `game-host` for a simulated player. Only the trusted side links `transport` and Quinn. The supervisor routes bounded envelopes. It never interprets game payloads.
- `replication` accepts batches and tick numbers without sockets. The room parses intent before the module sees it and reads public rows after [physics](physics.md). The client reads state into a separate column store, validates it with the runtime's table checks, and gives a view to the ordinary stage. Remote data never enters the machine code cache.
- Exact messages, quantisation, limits and examples live in `contracts/docs/network.md`. Decisions are D-0006, D-0012, D-0013, D-0017 and D-0031.

## Connection and lifetime

An invitation pins a temporary self-signed certificate. The client checks its fingerprint, name, validity and TLS 1.3 signature. Copy invitations through a trusted channel. This authenticates the server. It does not identify a person or restrict a LAN to friends. The independent Launcher supplies missing files before connecting. Both sides start with the same Wasm module and agree on it by hash. For authored levels the compatibility hash also covers the cooked bytes, seed and argument. Built-in procedural scenery settings must match manually.

There are at most 64 players per room. The endpoint requires a return path before accepting a handshake, bounds outstanding admissions and gives them eight seconds. Connections have one bidirectional stream, finite flow-control windows and bounded queues. Inputs and state use datagrams. Spawns, removals, requests and events use ordered streams. Overlarge messages, floods and stalled writers can close their own connection. Reliable delivery lasts for a live connection. There is no durable journal across failures.

The server supplies player numbers and random 128-bit return secrets. Only the trusted programs hold secrets in memory. A disconnect releases controls after a short hold. For 20 seconds the player remains in the game and can take over the same seat. Then its input disappears and ordinary leave logic runs. Reconnection rebuilds the replica from fresh spawns. If a room process dies, its supervisor restores the last checkpoint and the trusted program keeps the roster. Clients reconnect to discard obsolete baselines. Up to one checkpoint interval of state can be lost. There is no persistence after the server program exits.

## Sending less

At 60 ticks per second the client sends 20 datagrams per second, each with up to six recent actions. The room starts with a small buffer, checks the sequence window, accepts one sample per tick and repeats missing intent at most three times. Input cannot set a transform or choose a sender. The game declares request type, exact length and rate every tick and remains responsible for permissions and meaning.

The room publishes every fourth tick at 60 Hz. It scans replicated columns once for all players, quantises and timestamps fields, and indexes positions in 64 m cells. It does not index static scenery. Row discovery still costs one scan of public tables per publication because the module interface provides no dirty list. Per-client work covers nearby and global rows, plus departures. The first positioned row for a player supplies the interest centre. Without one it is the origin.

The ordinary radius is 128 m, or 32 m for `near`. The `owner` mark additionally requires the recipient's number. A session number replaces a row id after creation. For every visible row, receipts advance the baseline only for full sets of changed fields actually sent and received. Changes carry absolute values. A remote character can have two short pose updates between complete changes. The scheduler prefers the player's rows, important tables and nearby objects, then increases priority with age. Large updates travel on the stream. Creations have a separate allowance. The closest two transient sounds or effects per publication survive a crowd. Reliable game events have a separate path.

The datagram target starts at 455 bytes of state per publication. It grows by 13 bytes per additional tracked player above 16, up to 1100. This is a soft bandwidth budget. Joining, game events, large rows and retransmission can exceed it. The room tracks up to 65,536 public rows and 16,384 per recipient. The client limits decoded columns to 8 MiB. IPC, transport and row creation still allocate. These are prototype limits.

## Movement

The controller is the same on both sides. A client reinstalls visible rows with the existing migration layout, rewinds the character and moving floors, and replays up to 24 unconfirmed inputs. Collision scenery is reused. Only the player's own character is kept from prediction. Small corrections fade out. Loose objects, other players and game results come from the server. Pushing and moving platforms can produce larger errors than a solo walk. A game's `predict` routine should handle partial visibility and avoid depending on private state.

Other characters have up to eight samples. The clock follows successive arrivals, the interpolation delay follows jitter, and a short extrapolation stops after 120 ms. Teleports clear the track. Position, rotation, vertical velocity and ground contact drive [the character](renderer.md#default-character). Joints stay local.

## Watching a session

`session --follow` prints more while it runs, one JSON record per line: every line of the game with its level, room and tick, and once a second how each room and each client is doing (`now`: tick, players and time of a tick, or rows, corrections, delay and rejoins). A tool that started the program shows them. They are text about a game, never something to act on.

## Reproducing the tests

Use `dev serve playground --players 16 --ticks 1800 --count 100000 --seed 73 --lag 100 --jitter 20 --loss 2`. Each automated client uses a separate restricted game process. A loopback proxy delays and drops UDP before QUIC sees it. Its seeded schedule is deterministic for the same arrival order. Real thread scheduling can change that order. The recorded course uses the same simulator with its own clock and two isolated processes.

The program prints JSON records with room and client counters. Room tick time includes the supervisor exchange. Server traffic is measured from the latest peak roster, both directions, including QUIC plus 28 bytes per IPv4 datagram. In the impairment tests the client also reports total simulated wire traffic before drops, including initial connection setup. Remote samples count the first other tracked character each client sees. A gap is a stopped pose or a displacement faster than 12 m/s for the walking workload. Combined local tests compare the presentation clock to the actual room tick. The display filter contributes an estimated 0.725 tick at 60 Hz. A headless sample represents one pose update, not a monitor refresh.
