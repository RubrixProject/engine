//! Compiles or runs one game. Started by the crate `supervisor` inside the sandbox, never by hand.
//!
//! This is the program for servers and tools: nobody lives here besides the game.

fn main() -> std::process::ExitCode {
    game_host::run(game_host::Nobody)
}
