//! The envelope on the local pipe. The supervisor may route a game payload but never parses it.
use super::Input;

pub const ROOM: u8 = 240;
pub const CLIENT: u8 = 241;
pub const PRESENT: u8 = 242;
pub const JOIN: u8 = 243;
pub const DATAGRAM: u8 = 244;
pub const STREAM: u8 = 245;
pub const REJECT: u8 = 246;
pub const METRICS: u8 = 247;
pub const MAX_BATCH: usize = 4 << 20;

/// A player number, an instruction for the relay and a bounded opaque payload.
pub fn push(out: &mut Vec<u8>, player: u32, lane: u8, body: &[u8]) {
    let Ok(size) = u16::try_from(body.len()) else { return };
    out.extend_from_slice(&player.to_le_bytes());
    out.push(lane);
    out.extend_from_slice(&size.to_le_bytes());
    out.extend_from_slice(body);
}

pub fn read<'a>(mut bytes: &'a [u8], mut visit: impl FnMut(u32, u8, &'a [u8])) -> Result<(), &'static str> {
    if bytes.len() > MAX_BATCH {
        return Err("too much traffic in one tick");
    }
    while !bytes.is_empty() {
        let Some((&[a, b, c, d, kind, x, y], rest)) = bytes.split_first_chunk() else {
            return Err("missing relay header");
        };
        let Some((frame, rest)) = rest.split_at_checked(u16::from_le_bytes([x, y]) as usize) else {
            return Err("short relay frame");
        };
        visit(u32::from_le_bytes([a, b, c, d]), kind, frame);
        bytes = rest;
    }
    Ok(())
}

/// The only action that comes from the keyboard, a recording or a simulated player.
pub fn client(input: Input) -> Vec<u8> {
    let mut out = vec![CLIENT];
    out.extend_from_slice(&input.player.to_le_bytes());
    out.extend_from_slice(&input.buttons.to_le_bytes());
    for a in input.axes {
        out.extend_from_slice(&a.to_le_bytes())
    }
    out
}
