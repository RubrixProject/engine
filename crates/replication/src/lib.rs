//! The room and the local view run inside restricted processes. Both consume one batch per tick.
//! Nothing here opens a connection, reads a file or waits for the network.
mod client;
mod codec;
mod room;

mod timeline;

pub use client::{Client, Report};
use game_interface::command::Message;
use network as net;
pub use room::Room;
use supervisor::relay;

fn message(player: u32, mut bytes: &[u8]) -> Option<Message> {
    let kind = u16::from_le_bytes(net::take(&mut bytes)?);
    if kind == 0 || bytes.len() > 32 {
        return None;
    }
    let mut m = Message { kind, player, bytes: bytes.len() as u16, ..Default::default() };
    m.data[..bytes.len()].copy_from_slice(bytes);
    Some(m)
}
fn send(out: &mut Vec<u8>, player: u32, kind: u8, m: &Message) {
    let mut buffer = [0; 35];
    buffer[0] = kind;
    buffer[1..3].copy_from_slice(&m.kind.to_le_bytes());
    buffer[3..].copy_from_slice(&m.data);
    relay::push(out, player, relay::STREAM, &buffer[..3 + m.bytes as usize]);
}
