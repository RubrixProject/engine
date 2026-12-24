use super::*;
use std::io::Write;
use supervisor::{Input, buttons};
use transport::Secret;

/// Walk a loop, jump, throw and ask for a different colour. Each sample
/// enters by exactly the same route as the action from a window.
fn bot(player: u32, tick: u64, hz: u32) -> Input {
    let t = tick as f32 / hz as f32;
    let a = t * 1.35 + (player % 4) as f32 * 0.19;
    let phase = tick + u64::from(player) * 31;
    let mut keys = 0;
    if phase % 180 < 3 {
        keys |= buttons::JUMP;
    }
    if phase % 360 < 100 {
        keys |= buttons::RUN;
    }
    if phase.is_multiple_of(150) {
        keys |= buttons::FIRST;
    }
    if phase % 210 == 90 {
        keys |= buttons::TWO;
    }
    Input { player, axes: [0., 0.72, a, -0.05], buttons: keys }
}

#[derive(Default)]
struct Measures {
    rows: u32,
    events: u32,
    frames: u64,
    gap: u64,
    last: Option<[f32; 3]>,
    max_delay: f32,
    late: u64,
    errors: Vec<f32>,
    costs: Vec<u32>,
    last_tick: u32,
    row: u64,
    colour: u32,
}
impl Measures {
    fn take(&mut self, bytes: &[u8], hz: u32, server: u32) {
        let Some((fields, _)) = bytes.as_chunks::<4>().0.split_first_chunk::<14>() else { return };
        let u = fields.map(u32::from_le_bytes);
        self.last_tick = u[0];
        if let Some(extra) = bytes.get(56..68) {
            self.row = u64::from_le_bytes(extra[..8].try_into().unwrap_or_default());
            self.colour = u32::from_le_bytes(extra[8..].try_into().unwrap_or_default());
        }
        self.rows = u[6];
        self.events += u[7];
        if u[2] > 0 && self.errors.len() < 36000 {
            self.errors.push(f32::from_bits(u[4]));
            self.costs.push(u[3]);
        }
        let point = [u[11], u[12], u[13]].map(f32::from_bits);
        if point.iter().all(|n| n.is_finite()) {
            if let Some(last) = self.last {
                let d = std::iter::zip(point, last).map(|(x, y)| (x - y).powi(2)).sum::<f32>().sqrt();
                // For the continuously walking bots. Count every stopped frame
                // and every displacement faster than a 12 m/s sprint.
                self.frames += 1;
                self.gap += u64::from(d < 0.0001 || d > 12. / hz as f32);
                // Include one-way transport and the visual smoothing time constant.
                let lag = f32::from_bits(u[5]) + (server.saturating_sub(u[0]) as f32 + 0.725) / hz as f32;
                self.max_delay = self.max_delay.max(lag);
                self.late += u64::from(lag > 0.2);
            }
            self.last = Some(point);
        }
    }
}

pub(super) fn play(s: &Session, invite: &str, room: u16, index: usize) -> Result<()> {
    let screen = if index == 0 { s.screen } else { None };
    let mut game = s.game(screen, &format!("visitor-{index}"))?;
    let hz = game.ticks_per_second();
    let path = proxy::Proxy::new([s.lag, s.jitter, s.loss], invite, s.start.seed.wrapping_add(index as u64))?;
    let connect = |secret| s.net.join(&path.invite, room, s.hash, secret);
    let mut peer = connect(Secret::default())?;
    let id = peer.player;
    let mut pace = Pace::new(hz);
    let mut facts = Measures::default();
    let mut tick = 0;
    let mut rejoins = 0;
    let mut resuming = None;
    let mut recording = if index == 0 { s.capture.as_ref().map(std::fs::File::create).transpose()? } else { None };
    let mut reported = false;
    println!("{}", json!({"joined":id,"room":room,"pid":game.process_id()}));
    while s.running() && (index > 0 || s.ticks == 0 || tick < s.ticks) {
        tick += 1;
        if s.pause > 0 && tick == 120 && index <= 1 {
            peer.close();
            std::thread::sleep(Duration::from_secs(s.pause));
        }
        let mut reset = false;
        if peer.closed() {
            let began = Instant::now();
            let token = peer.secret;
            while s.running() {
                match connect(token) {
                    Ok(back) if back.player == id => {
                        peer = back;
                        break;
                    }
                    Ok(_) => return Err("a different player was returned".into()),
                    Err(e) if began.elapsed() > Duration::from_secs(12) => return Err(e),
                    Err(_) => std::thread::sleep(Duration::from_millis(100)),
                }
            }
            if !s.running() {
                break;
            }
            reset = true;
            resuming = Some((began, facts.row, facts.colour));
            rejoins += 1;
            pace = Pace::new(hz);
            println!("{}", json!({"resumed":id,"ms":began.elapsed().as_millis()}));
        }
        let from_window = match screen {
            Some(Screen::Window(_) | Screen::Away(..)) => {
                let now = seat::now(&mut game)?;
                if now.closing {
                    break;
                }
                Some(now.input())
            }
            _ => None,
        };
        let mut action = if let Some(source) = s.recording.as_ref().filter(|_| index == 0) {
            source.at(tick, 1).unwrap_or_default()
        } else {
            from_window.unwrap_or_else(|| bot(id, tick, hz))
        };
        action.player = id;
        let mut batch = relay::client(action);
        if reset {
            relay::push(&mut batch, id, relay::STREAM, &[network::RESET]);
        }
        incoming(&mut peer, &mut batch, false);
        let answer = game.ask(batch, LIMIT)?;
        relay::read(&answer, |_, lane, data| {
            if lane == relay::METRICS {
                facts.take(data, hz, s.server_ticks[room as usize - 1].load(Ordering::Relaxed));
            } else {
                route(&peer, lane, data)
            }
        })?;
        if s.identity.is_some() && !reported && facts.last_tick > 0 && facts.rows > 0 {
            reported = true;
            println!("{}", json!({"control":id,"tick":facts.last_tick,"rows":facts.rows}));
        }
        if facts.row != 0
            && let Some((began, old, colour)) = resuming.take()
        {
            println!(
                "{}",
                json!({"state_restored":id,"row_retained":old==facts.row,"colour_retained":colour==facts.colour,"state_ms":began.elapsed().as_millis()})
            );
        }
        if s.taps && screen.is_some() && tick >= 60 && tick.is_multiple_of(10) {
            let interval = pace.period.mul_f64(((tick * 17 / 10) % 19) as f64 / 20.);
            std::thread::sleep(interval);
            seat::press(&mut game, if tick.is_multiple_of(20) { seat::FORWARD } else { 0 })?;
        }
        if let Some(out) = &mut recording
            && tick.is_multiple_of(2)
        {
            seat::draw(&mut game, 1., [action.axes[2], action.axes[3]])?;
            out.write_all(&seat::picture(&mut game, (1280, 720))?)?;
        }
        if s.follow && tick.is_multiple_of(u64::from(hz)) {
            println!(
                "{}",
                json!({"now":{"client":id,"room":room,"tick":facts.last_tick,"rows":facts.rows,"corrections":facts.costs.len(),
                "delay_ms":(facts.max_delay*1e3).round(),"rejoins":rejoins}})
            );
        }
        pace.wait();
    }
    facts.errors.sort_unstable_by(f32::total_cmp);
    facts.costs.sort_unstable();
    let n = facts.costs.len();
    let wire = peer.traffic();
    let display = if screen.is_some() { Some(seat::facts(&mut game, false)?) } else { None };
    println!(
        "{}",
        json!({"client":id,"room":room,"ticks":tick,"last_state":facts.last_tick,"rows":facts.rows,"events":facts.events,"rejoins":rejoins,
        "corrections":n,"p99_m":facts.errors.get(n*99/100),"replay_us":[facts.costs.get(n/2),facts.costs.get(n*99/100),facts.costs.last()],
        "remote_frames":facts.frames,"gaps":facts.gap,"late":facts.late,"max_delay_s":facts.max_delay,"simulated_wire_kbit_s":path.kbit_s(),"quic_bytes":wire.0,"packets":wire.1,"display":display})
    );
    if tick > u64::from(hz) * 3 && facts.last_tick == 0 {
        return Err("no server states received".into());
    }
    Ok(())
}
