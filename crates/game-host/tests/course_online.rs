//! The Phase 3 walk with two separate restricted games and a hand-driven network.
#![cfg(windows)]
#![allow(clippy::unwrap_used)]
use std::time::Duration;
use supervisor::simulator::Link;
use supervisor::{Event, Inbox, Setup, Supervisor, relay};

mod slow {
    use super::*;
    #[test]
    #[ignore = "slow: the complete walk in two sandboxed processes"]
    fn recorded_course() {
        let recording = seat::Recording::from_text(test_games::COURSE).unwrap();
        let mut setup = Setup::new(env!("CARGO_BIN_EXE_game-host"), env!("CARGO_TARGET_TMPDIR"));
        setup.threads = 1;
        let host = Supervisor::new(setup).unwrap();
        let start = || host.start("course-online", test_games::sample("playground"), recording.start.clone()).unwrap();
        let (mut server, mut client) = (start(), start());
        let (mut up, mut down) = (Link::new(73, 50, 20, 2), Link::new(97, 50, 20, 2));
        let mut ordered = Link::new(11, 50, 0, 0);
        let limit = Duration::from_secs(2);
        let mut corrections = Vec::new();
        let mut costs = Vec::new();
        let mut moved = 0;
        let mut origin = f32::NAN;
        for tick in 1..=recording.last_tick() + 90 {
            let now = tick * 1000 / 60;
            let mut batch = relay::client(recording.at(tick, 1).unwrap());
            for path in [&mut ordered, &mut down] {
                while let Some(bytes) = path.receive(now) {
                    batch.extend(bytes);
                }
            }
            let answer = client.ask(batch, limit).unwrap();
            relay::read(&answer, |id, lane, data| {
                if lane == relay::METRICS {
                    let u = |i: usize| u32::from_le_bytes(data[i * 4..i * 4 + 4].try_into().unwrap());
                    if u(2) > 0 && tick > 24 {
                        corrections.push(f32::from_bits(u(4)));
                        costs.push(u(3));
                    }
                    let z = f32::from_bits(u(10));
                    if tick == 31 {
                        origin = z;
                    }
                    if tick >= 32 && z < origin - 0.001 && moved == 0 {
                        moved = tick;
                    }
                } else {
                    let mut packet = Vec::new();
                    relay::push(&mut packet, id, lane, data);
                    up.send(now, &packet);
                }
            })
            .unwrap();
            // Buffer the first six samples before starting the server's clock.
            if tick <= 10 {
                continue;
            }
            let mut request = vec![relay::ROOM];
            relay::push(&mut request, 1, relay::PRESENT, &[]);
            while let Some(packet) = up.receive(now) {
                request.extend(packet);
            }
            let answer = server.ask(request, limit).unwrap();
            relay::read(&answer, |id, lane, data| {
                let mut packet = Vec::new();
                relay::push(&mut packet, id, lane, data);
                if lane == relay::STREAM { ordered.send(now, &packet) } else { down.send(now, &packet) }
            })
            .unwrap();
            assert!(matches!(server.tick(&Inbox::new()).unwrap(), Event::Ticked(_)));
        }
        let tables = server.look().unwrap().tables;
        corrections.sort_by(f32::total_cmp);
        costs.sort_unstable();
        let n = costs.len();
        println!(
            "{tables:?}, first movement {moved}, {n} corrections p50/p99/max {:?} m, {:?} us",
            [n / 2, n * 99 / 100, n - 1].map(|i| corrections[i]),
            [n / 2, n * 99 / 100, n - 1].map(|i| costs[i])
        );
        assert!(n > 900 && (32..=34).contains(&moved));
        assert_eq!(tables.iter().find(|(t, _)| t == "Coin").unwrap().1, 0);
        assert!(corrections[n * 99 / 100] < 0.05);
    }
}
