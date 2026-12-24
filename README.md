<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/mark-dark.svg">
  <img src="docs/mark.svg" alt="Rubrix Engine" height="66">
</picture>

# Rubrix Engine

[![Verify](https://github.com/RubrixProject/engine/actions/workflows/verify.yml/badge.svg)](https://github.com/RubrixProject/engine/actions/workflows/verify.yml)

[Rubrix](https://github.com/RubrixProject/rubrix) · [Engine](https://github.com/RubrixProject/engine) · [Studio](https://github.com/RubrixProject/studio) · [Launcher](https://github.com/RubrixProject/launcher) · [SDK](https://github.com/RubrixProject/sdk) · [Contracts](https://github.com/RubrixProject/contracts) · [Games](https://github.com/RubrixProject/games)

Run portable WebAssembly games in restricted processes, simulate physics, render scenes and host authoritative multiplayer rooms. Work here on the player, renderer, runtime, replication or server. The engine reads contracts directly and uses SDK games for tests, benchmarks and trusted native builds.

![The Rubrix character on the Tideball pitch](docs/tideball.png)

The dedicated authority has no graphics stack. A client predicts its own movement and renders replicated rows. The game cannot select a native executable. Windows is the only implemented process isolation target. Do not run untrusted content on other systems.

[Architecture](docs/README.md) · [Runtime](docs/runtime.md) · [Processes](docs/player-process.md) · [Networking](docs/networking.md) · [Rendering](docs/renderer.md) · [Physics](docs/physics.md)

In a prepared checkout, `cargo run --locked -p pictures --bin render -- cube --out target/cube.png` draws a headless test scene. Run `cargo test --locked --workspace --test scene` for the scene suite. For integrated play, run `dev serve playground --players 3 --ticks 600` from the parent directory.

## Build and test independently

From an empty directory with Git, Python 3.11+, [rustup](https://rustup.rs) and a C++ toolchain, run the commands below. On Windows use the Visual Studio C++ build tools and Windows SDK.

    git clone https://github.com/RubrixProject/engine.git
    cd engine
    python prepare.py --check

The helper fetches pinned source dependencies beside the clone and installs the pinned Rust 1.100.0 toolchain with the Wasm target. It refuses to overwrite an existing checkout. For subsequent changes run `cargo build --locked --workspace` and `cargo test --locked --workspace`. Use `--local NAME` to opt into a local dependency or follow the [integrated guide](https://github.com/RubrixProject/rubrix/blob/main/handbook/engineering/develop.md).

The server dependency check inspects all supported targets. On its first run it fetches the locked crates for other platforms too. To prepare for offline work run `cargo fetch --locked` in the engine folder before disconnecting.

Windows 11 x64 is the tested system. Game interface 0.4 and v0 formats may change. [Status and limitations](STATUS.md) · [Contributing](https://github.com/RubrixProject/.github/blob/main/CONTRIBUTING.md) · [Private security reports](https://github.com/RubrixProject/.github/blob/main/SECURITY.md) · [Licensing including AGPL-3.0-only](LICENSING.md)
