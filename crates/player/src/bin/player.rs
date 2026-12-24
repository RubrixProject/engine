//! Runs one game and shows it to a player, all inside the sandbox. Started by the engine, never by hand.

fn main() -> std::process::ExitCode {
    game_host::run(player::Inside::default())
}
