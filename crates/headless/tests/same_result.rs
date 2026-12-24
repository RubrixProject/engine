//! The same game with the same inputs gives the same result, as a module and as native code.
#![allow(clippy::unwrap_used)]

use arena::Arena;
use headless::native::NativeGame;
use runtime::*;
use sdk::glue::number_of;

/// Players come, walk, shoot and leave, and the engine moves some units.
fn inbox(tick: u64, rows: &[RowId], inbox: &mut Inbox) {
    inbox.clear();
    for player in 1..=5u32 {
        if tick > u64::from(player) * 20 && tick < 250 + u64::from(player) * 10 {
            let turn = tick as f32 * 0.1 + player as f32;
            let buttons = buttons::FIRST * u32::from((tick + u64::from(player)).is_multiple_of(7));
            inbox.input(Input { player, buttons, axes: [turn.sin(), turn.cos(), 0.0, f32::NAN] });
        }
    }
    if tick.is_multiple_of(10) {
        // One of these rows does not exist.
        let ids = [rows[3], RowId(rows[4].0 + (1 << 32)), rows[tick as usize % rows.len()]];
        let places = [[1.0f32, 0.0, 1.0], [2.0, 0.0, 2.0], [-3.0, 0.5, 3.0]];
        inbox.changes(number_of("Unit"), number_of("pos"), Kind::Vec3, &ids, bytemuck::cast_slice(&places));
        inbox.changes(number_of("Nobody"), number_of("pos"), Kind::Vec3, &ids, bytemuck::cast_slice(&places));
        inbox.changes(number_of("Unit"), number_of("pos"), Kind::Vec2, &ids, &[0; 24]);
    }
}

#[test]
fn a_module_and_native_code_give_the_same_game() {
    let start = Start { seed: 11, argument: "units=1000".into() };
    let module = test_games::sample("arena");
    let play = |mode: Mode| {
        let engine = Engine::new(Settings { mode, ..Settings::default() }).unwrap();
        let mut game = Game::new(&engine.compile(&module).unwrap()).unwrap();
        game.start(&start).unwrap();
        game
    };
    let mut native = NativeGame::<Arena>::start(start.clone()).unwrap();
    let mut games = [play(Mode::Release), play(Mode::Development)];
    let (mut input, mut commands, mut players) = (Inbox::new(), 0, 0);
    for tick in 1..=400 {
        let rows = native.with_tables(|t| t.get("Unit").unwrap().ids().to_vec());
        inbox(tick, &rows, &mut input);
        native.tick(&input).unwrap();
        for game in &mut games {
            game.tick(&input).unwrap();
            assert!(game.digest() == native.digest(), "different after tick {tick}");
            assert_eq!(game.commands().accepted(), native.commands().accepted());
            assert_eq!(game.commands().refused_count(), 0);
        }
        commands += native.commands().accepted().len();
        players = players.max(native.with_tables(|t| t.get("Unit").unwrap().rows()));
    }
    // The test would prove little if nothing had happened.
    assert!(commands > 1000 && players == 1005, "{commands} commands, {players} units");
}
