//! What somebody would hear, in numbers. Nothing here comes out of a speaker.

use std::time::{Duration, Instant};

use game_interface::sounds;
use glam::{Quat, Vec3};
use sound::{Ear, FAR, MOST, Mixer, Play, RATE, Speakers};

fn play(sound: u64, place: Vec3) -> Play {
    Play { sound, place, volume: 1.0 }
}

fn by_hand() -> Mixer {
    Mixer::by_hand().expect("a mixer needs nothing")
}

/// How loud it is on the left and on the right during this time.
fn hear(mixer: &mut Mixer, seconds: f32) -> (f32, f32) {
    let mut buffer = vec![0.0; (seconds * RATE as f32) as usize * 2];
    mixer.fill(&mut buffer);
    assert!(buffer.iter().all(|v| v.is_finite() && v.abs() <= 1.0), "a speaker cannot play this");
    let side = |n: usize| {
        let all = buffer.iter().skip(n).step_by(2);
        (all.map(|v| v * v).sum::<f32>() / (buffer.len() / 2) as f32).sqrt()
    };
    (side(0), side(1))
}

fn alone(sound: Play, ear: Ear) -> (f32, f32) {
    let mut mixer = by_hand();
    mixer.listen(ear, Duration::ZERO);
    assert_eq!(mixer.play([sound]), None);
    hear(&mut mixer, 0.3)
}

const HERE: Ear = Ear { place: Vec3::ZERO, turn: Quat::IDENTITY };

#[test]
fn a_sound_comes_from_its_side() {
    let (left, right) = alone(play(sounds::COIN, Vec3::new(5.0, 0.0, 0.0)), HERE);
    assert!(right > 1.5 * left && right > 0.01, "right: {left} {right}");
    let (left, right) = alone(play(sounds::COIN, Vec3::new(-5.0, 0.0, 0.0)), HERE);
    assert!(left > 1.5 * right && left > 0.01, "left: {left} {right}");
    let (left, right) = alone(play(sounds::COIN, Vec3::new(0.0, 0.0, -5.0)), HERE);
    assert!((left / right - 1.0).abs() < 0.02, "ahead: {left} {right}");

    // Whoever turns to the left hears on the right what was ahead.
    let turned = Ear { place: Vec3::ZERO, turn: Quat::from_rotation_y(std::f32::consts::FRAC_PI_2) };
    let (left, right) = alone(play(sounds::COIN, Vec3::new(0.0, 0.0, -5.0)), turned);
    assert!(right > 1.5 * left, "turned: {left} {right}");
    // And what counts is where somebody stands, not where the world begins.
    let moved = Ear { place: Vec3::new(100.0, 0.0, 0.0), turn: Quat::IDENTITY };
    let (left, right) = alone(play(sounds::COIN, Vec3::new(95.0, 0.0, 0.0)), moved);
    assert!(left > 1.5 * right, "moved: {left} {right}");
}

#[test]
fn a_sound_far_away_is_quieter() {
    let at = |far: f32| alone(play(sounds::THUD, Vec3::new(0.0, 0.0, -far)), HERE).0;
    let all = [1.0, 5.0, 15.0, 40.0, 70.0].map(at);
    assert!(all.windows(2).all(|two| two[0] > two[1] && two[1] > 0.0), "{all:?}");
    assert_eq!(at(FAR + 1.0), 0.0);
    let volume = |volume| alone(Play { volume, ..play(sounds::THUD, Vec3::new(0.0, 0.0, -5.0)) }, HERE).0;
    let half = volume(0.5) / volume(1.0);
    assert!((half - 0.5).abs() < 0.03, "half as loud: {half}");
    assert_eq!(volume(0.0), 0.0);
}

#[test]
fn every_sound_is_heard_and_ends() {
    let mut mixer = by_hand();
    for (sound, name) in sounds::ALL {
        assert_eq!(mixer.play([play(sound, Vec3::new(0.0, 0.0, -3.0))]), None);
        let (loud, _) = hear(&mut mixer, 0.05);
        assert!(loud > 0.02, "{name}: {loud}");
        assert_eq!(mixer.playing(), 1);
        hear(&mut mixer, 2.0);
        assert_eq!(mixer.playing(), 0, "{name} does not end");
        assert_eq!(hear(&mut mixer, 0.05), (0.0, 0.0));
    }
    assert_eq!(mixer.left_out(), 0);
}

#[test]
fn only_the_loudest_are_heard() {
    let mut mixer = by_hand();
    // All of them are far away.
    mixer.play((0..200).map(|n| play(sounds::WIN, Vec3::new(n as f32 * 0.01, 0.0, -75.0))));
    let (before, _) = hear(&mut mixer, 0.05);
    assert_eq!((mixer.playing(), mixer.left_out()), (MOST, 200 - MOST as u64));

    // One nearby pushes out one of them. One that is quieter than all of them does not.
    mixer.play([play(sounds::WIN, Vec3::new(0.0, 0.0, -3.0))]);
    let (after, _) = hear(&mut mixer, 0.05);
    assert!(after > 2.0 * before, "{before} {after}");
    assert_eq!((mixer.playing(), mixer.left_out()), (MOST, 201 - MOST as u64));
    mixer.play([play(sounds::WIN, Vec3::new(0.0, 0.0, -79.0))]);
    assert_eq!((mixer.playing(), mixer.left_out()), (MOST, 202 - MOST as u64));
}

/// A game that asks for a million sounds in every tick gets what everybody gets, and nobody waits long.
#[test]
fn a_flood_of_sounds_is_harmless() {
    let mut mixer = by_hand();
    let mut slowest = Duration::ZERO;
    for tick in 0..30u32 {
        let flood = (0..100_000u32).map(|n| {
            let place = Vec3::new((n % 97) as f32 - 48.0, (n % 7) as f32, ((n * 7 + tick) % 89) as f32 - 44.0);
            play(u64::from(n % 8) + 1, place)
        });
        let began = Instant::now();
        assert_eq!(mixer.play(flood), None);
        slowest = slowest.max(began.elapsed());
        hear(&mut mixer, 1.0 / 30.0);
        assert!(mixer.playing() <= MOST);
    }
    // About a millisecond with optimisations. This only notices when it grows with something else.
    assert!(slowest < Duration::from_millis(250), "{slowest:?}");
    println!("100,000 sounds in a tick: {slowest:?}");
}

#[test]
fn nonsense_is_not_played() {
    let mut mixer = by_hand();
    let nowhere = [f32::NAN, f32::INFINITY, f32::MAX].map(|v| play(sounds::TAP, Vec3::new(v, 0.0, 0.0)));
    assert_eq!(mixer.play(nowhere), None);
    assert_eq!(mixer.play([Play { volume: f32::NAN, ..play(sounds::TAP, Vec3::ZERO) }]), None);
    assert_eq!(mixer.playing(), 0);
    assert_eq!(mixer.play([0, 9, u64::MAX].map(|sound| play(sound, Vec3::ZERO))), Some(u64::MAX));
    assert_eq!(mixer.playing(), 0);
    mixer.listen(Ear { place: Vec3::NAN, turn: Quat::IDENTITY }, Duration::ZERO);
    // At the ear itself, a sound has no direction.
    assert_eq!(mixer.play([play(sounds::TAP, Vec3::ZERO)]), None);
    let (left, right) = hear(&mut mixer, 0.05);
    assert!(left > 0.01 && right > 0.01, "{left} {right}");
}

/// Without speakers, sounds take the time that they would take with some.
#[test]
fn sounds_end_although_nobody_hears_them() {
    let mut mixer = Mixer::open(Speakers::None).unwrap();
    mixer.play([play(sounds::TAP, Vec3::ZERO)]);
    assert_eq!((mixer.playing(), mixer.device()), (1, None));
    let began = Instant::now();
    while mixer.playing() > 0 {
        assert!(began.elapsed() < Duration::from_secs(5), "it never ends");
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(mixer.take_note(), None);
}
