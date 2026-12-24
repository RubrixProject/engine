use super::*;
use std::collections::BTreeMap;
use supervisor::{Event, Inbox, Level, Log};
use transport::{Door, Secret};

struct Seat {
    peer: Peer,
    fresh: bool,
    last: Instant,
    baseline: u64,
    began: Instant,
}
fn bytes(p: &Peer) -> u64 {
    let (payload, packets) = p.traffic();
    payload + 28 * packets
}
fn say(room: usize, tick: u64, log: &Log) {
    for (level, text) in &log.lines {
        let level = match level {
            Level::Error => "error",
            Level::Warning => "warning",
            Level::Info => "game",
            Level::Debug => "debug",
        };
        println!("{}", json!({"log":text,"level":level,"room":room,"tick":tick}));
    }
    if log.dropped > 0 {
        let text = format!("{} more lines of the game were dropped, because there were too many", log.dropped);
        println!("{}", json!({"log":text,"level":"warning","room":room,"tick":tick}));
    }
}
pub(super) fn serve(s: &Session, mut game: Running, mut door: Door, number: usize) -> Result<()> {
    let mut seats = BTreeMap::<u32, Seat>::new();
    let mut next = 0u32;
    let hz = game.ticks_per_second();
    let mut pace = Pace::new(hz);
    let mut samples = Vec::new();
    let mut peak = 0;
    let mut restarts = 0;
    let mut returns = 0;
    let mut elapsed = 0;
    let mut tick = 0;
    let mut physics = 0u64;
    let start = Instant::now();
    let mut measured = start;
    let mut seen = 0;
    let mut lost = 0;
    println!("{}", json!({"room":number,"pid":game.process_id(),"hz":hz}));
    if s.follow {
        say(number, 0, &game.loading().log);
    }
    while s.running() && (s.ticks == 0 || tick < s.ticks) {
        let now = Instant::now();
        seats.retain(|_, seat| now.duration_since(seat.last) < Duration::from_secs(20));
        for _ in 0..16 {
            let Some(join) = door.next_join() else { break };
            let id = if join.secret != Secret::default() {
                let Some((&id, _)) = seats.iter().find(|(_, seat)| seat.peer.secret == join.secret) else { continue };
                returns += 1;
                id
            } else {
                if seats.len() >= s.capacity {
                    continue;
                }
                next = next.checked_add(1).ok_or("player id limit")?;
                next
            };
            let peer = join.welcome(&s.net, id)?;
            seats.insert(id, Seat { peer, fresh: true, last: now, baseline: 0, began: now });
        }
        let mut request = vec![relay::ROOM];
        let mut live = 0;
        for (&id, seat) in &mut seats {
            let online = !seat.peer.closed();
            if online {
                seat.last = now;
                live += 1;
            }
            let lane = if std::mem::take(&mut seat.fresh) { relay::JOIN } else { relay::PRESENT };
            relay::push(&mut request, id, lane, &[online.into()]);
            if online {
                incoming(&mut seat.peer, &mut request, true);
            }
        }
        if seen != live {
            if live < seen {
                lost += seen - live;
            }
            seen = live;
            peak = peak.max(live);
            if live == peak {
                measured = now;
                samples.clear();
                physics = 0;
                for seat in seats.values_mut() {
                    seat.baseline = bytes(&seat.peer);
                    seat.began = now;
                }
            }
        }
        let began = Instant::now();
        let reply = game.ask(request, LIMIT);
        if let Ok(bytes) = reply {
            relay::read(&bytes, |id, lane, data| {
                if let Some(seat) = seats.get(&id) {
                    route(&seat.peer, lane, data);
                }
            })?;
        }
        match game.tick(&Inbox::new())? {
            Event::Ticked(done) => {
                if done.ended.is_some() {
                    break;
                }
                s.server_ticks[number - 1].store(done.tick as u32, Ordering::Relaxed);
                physics += u64::from(done.physics);
                if s.follow {
                    say(number, done.tick, &done.log);
                }
            }
            Event::Restarted { why, tick } => {
                restarts += 1;
                // The old baseline and all wire numbers died with the room. Keep
                // the roster and force a new authenticated connection for each.
                for seat in seats.values() {
                    seat.peer.close();
                }
                if s.follow {
                    say(number, tick, &why.log);
                }
                println!(
                    "{}",
                    json!({"room":number,"restored":tick,"restart_ms":began.elapsed().as_millis(),"pid":game.process_id(),"reason":why.to_string()})
                );
            }
        }
        elapsed += began.elapsed().as_micros() as u64;
        if samples.len() < 36000 {
            samples.push(began.elapsed().as_micros() as u64);
        }
        tick += 1;
        if s.follow && tick.is_multiple_of(u64::from(hz)) {
            let ms = began.elapsed().as_secs_f64() * 1e3;
            println!(
                "{}",
                json!({"now":{"room":number,"tick":tick,"online":seen,"ms":(ms*100.).round()/100.,"restarts":restarts}})
            );
        }
        pace.wait();
    }
    let duration = start.elapsed().as_secs_f64();
    let memory = game.memory().ok_or("room ended without memory counters")?;
    samples.sort_unstable();
    let n = samples.len();
    let rates: Vec<_> = seats
        .values()
        .map(|seat| {
            let total = bytes(&seat.peer).saturating_sub(seat.baseline);
            ((total as f64 * 0.008 / seat.began.elapsed().as_secs_f64()) * 10.).round() / 10.
        })
        .collect();
    let tables = game.look()?.tables;
    println!(
        "{}",
        json!({"room":number,"players":peak,"last_live":seen,"departures":lost,"rejoins":returns,"restarts":restarts,"ticks":tick,"seconds":duration,
        "measured_s":measured.elapsed().as_secs_f64(),"tick_us":[samples.get(n/2),samples.get(n*99/100)],"physics_mean_us":physics/(n.max(1)as u64),
        "busy_ms":elapsed/1000,"resident":memory.resident,"private":memory.private,"kbit_s":rates,"tables":tables})
    );
    Ok(())
}
