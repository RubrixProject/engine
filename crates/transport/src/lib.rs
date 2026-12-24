//! One QUIC endpoint shared by all rooms. Only opaque, size-limited frames cross
//! the local pipe. The game process never gets a certificate or a return secret.
mod pin;
use network::{DATAGRAM, FRAME, Join};
use quinn::{Connection, Endpoint, RecvStream, SendStream, TransportConfig};
use std::{net::SocketAddr, sync::Arc, time::Duration};
use tokio::{
    runtime::Runtime,
    sync::{Semaphore, mpsc},
    time::timeout,
};
type Error = Box<dyn std::error::Error + Send + Sync>;
const DEADLINE: Duration = Duration::from_secs(8);
const QUEUE: usize = 256;

fn config() -> Arc<TransportConfig> {
    let mut c = TransportConfig::default();
    c.max_concurrent_uni_streams(0u8.into())
        .max_concurrent_bidi_streams(1u8.into())
        .receive_window(131072u32.into())
        .stream_receive_window(65536u32.into())
        .send_window(131072)
        .datagram_receive_buffer_size(Some(65536))
        .datagram_send_buffer_size(8192)
        .max_idle_timeout(Some(quinn::VarInt::from(5000u32).into()))
        .keep_alive_interval(Some(Duration::from_secs(1)));
    Arc::new(c)
}

/// An opaque credential. Never display or persist it.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub struct Secret([u8; 16]);
pub struct Network(Runtime);
impl Network {
    pub fn new() -> Result<Self, Error> {
        Ok(Self(tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?))
    }
    pub fn listen(&self, bind: SocketAddr, game: [u8; 32], rooms: u16) -> Result<(Host, Vec<Door>), Error> {
        let _entered = self.0.enter();
        let generated = rcgen::generate_simple_self_signed(vec!["localhost".to_owned()])?;
        let cert = quinn::rustls::pki_types::CertificateDer::from(generated.cert);
        let fingerprint = blake3::hash(cert.as_ref()).to_hex().to_string();
        let key = quinn::rustls::pki_types::PrivatePkcs8KeyDer::from(generated.signing_key.serialize_der());
        let mut settings = quinn::ServerConfig::with_single_cert(vec![cert], key.into())?;
        settings
            .transport_config(config())
            .max_incoming(128)
            .incoming_buffer_size(8192)
            .incoming_buffer_size_total(1 << 20);
        let endpoint = Endpoint::server(settings, bind)?;
        let host = Host { address: endpoint.local_addr()?, fingerprint, endpoint: endpoint.clone() };
        let (send, doors): (Vec<_>, Vec<_>) = (0..rooms)
            .map(|_| {
                let (tx, rx) = mpsc::channel(64);
                (tx, Door(rx))
            })
            .unzip();
        let room = Arc::new(send);
        let permits = Arc::new(Semaphore::new(128));
        self.0.spawn(async move {
            while let Some(incoming) = endpoint.accept().await {
                // Require a return path before allocating handshake and stream state.
                if !incoming.remote_address_validated() && incoming.may_retry() {
                    let _ = incoming.retry();
                    continue;
                }
                let Ok(permit) = permits.clone().try_acquire_owned() else {
                    incoming.refuse();
                    continue;
                };
                let room = room.clone();
                tokio::spawn(async move {
                    let _permit = permit;
                    let _ = timeout(DEADLINE, async {
                        let conn = incoming.await.ok()?;
                        let (send, mut recv) = conn.accept_bi().await.ok()?;
                        let mut bytes = [0; 51];
                        recv.read_exact(&mut bytes).await.ok()?;
                        let join = Join::read(&bytes)?;
                        if join.game != game {
                            return None;
                        }
                        let queue = room.get(join.room.checked_sub(1)? as usize)?;
                        queue.try_send(Pending { conn, send, recv, secret: Secret(join.secret) }).ok()
                    })
                    .await;
                });
            }
        });
        Ok((host, doors))
    }
    pub fn join(&self, invite: &str, room: u16, game: [u8; 32], secret: Secret) -> Result<Peer, Error> {
        let (addr, pin) = invite.split_once('#').ok_or("expected address:port#fingerprint")?;
        let addr = addr.parse::<SocketAddr>()?;
        let pin = blake3::Hash::from_hex(pin).map_err(|_| "invalid certificate fingerprint")?;
        self.0.block_on(timeout_in(async move {
            let bind = if addr.is_ipv4() && addr.ip().is_loopback() {
                "127.0.0.1:0"
            } else if addr.ip().is_loopback() {
                "[::1]:0"
            } else if addr.is_ipv6() {
                "[::]:0"
            } else {
                "0.0.0.0:0"
            };
            let mut endpoint = Endpoint::client(bind.parse()?)?;
            let mut settings = pin::client(pin)?;
            settings.transport_config(config());
            endpoint.set_default_client_config(settings);
            let conn = endpoint.connect(addr, "localhost")?.await?;
            let (mut send, mut recv) = conn.open_bi().await?;
            send.write_all(&Join { room, game, secret: secret.0 }.bytes()).await?;
            let mut reply = [0; 20];
            recv.read_exact(&mut reply).await?;
            let player = u32::from_le_bytes(reply[..4].try_into()?);
            if player == 0 {
                return Err("server refused this player".into());
            }
            let token = Secret(reply[4..].try_into()?);
            Ok(Peer::start(conn, send, recv, player, token, None))
        }))
    }
}
async fn timeout_in<T>(work: impl Future<Output = Result<T, Error>>) -> Result<T, Error> {
    timeout(DEADLINE, work).await.map_err(|_| "no answer during the join deadline")?
}

pub struct Host {
    pub address: SocketAddr,
    pub fingerprint: String,
    endpoint: Endpoint,
}
impl Drop for Host {
    fn drop(&mut self) {
        self.endpoint.close(0u8.into(), b"server closed");
    }
}
pub struct Door(mpsc::Receiver<Pending>);
impl Door {
    pub fn next_join(&mut self) -> Option<Pending> {
        self.0.try_recv().ok()
    }
}
pub struct Pending {
    conn: Connection,
    send: SendStream,
    recv: RecvStream,
    pub secret: Secret,
}
impl Pending {
    pub fn welcome(self, net: &Network, player: u32) -> Result<Peer, Error> {
        let _entered = net.0.enter();
        let mut token = self.secret;
        if token == Secret::default() {
            getrandom::fill(&mut token.0).map_err(|_| "no randomness for joining")?;
        }
        let mut hello = [0; 20];
        hello[..4].copy_from_slice(&player.to_le_bytes());
        hello[4..].copy_from_slice(&token.0);
        Ok(Peer::start(self.conn, self.send, self.recv, player, token, Some(hello)))
    }
}
pub struct Packet {
    pub reliable: bool,
    pub data: Vec<u8>,
}
pub struct Peer {
    pub player: u32,
    pub secret: Secret,
    conn: Connection,
    input: mpsc::Receiver<Packet>,
    output: mpsc::Sender<Vec<u8>>,
}
impl Peer {
    fn start(
        conn: Connection,
        mut send: SendStream,
        mut recv: RecvStream,
        player: u32,
        secret: Secret,
        hello: Option<[u8; 20]>,
    ) -> Self {
        let (to, input) = mpsc::channel(QUEUE);
        let (output, mut from) = mpsc::channel::<Vec<u8>>(QUEUE);
        let reader = conn.clone();
        let reliable = to.clone();
        tokio::spawn(async move {
            loop {
                let mut len = [0; 2];
                if recv.read_exact(&mut len).await.is_err() {
                    break;
                }
                let n = u16::from_le_bytes(len) as usize;
                if !(1..=FRAME).contains(&n) {
                    break;
                }
                let mut data = vec![0; n];
                if recv.read_exact(&mut data).await.is_err()
                    || reliable.try_send(Packet { reliable: true, data }).is_err()
                {
                    break;
                }
            }
            reader.close(1u8.into(), b"stream closed or full");
        });
        let reader = conn.clone();
        tokio::spawn(async move {
            while let Ok(bytes) = reader.read_datagram().await {
                if bytes.len() > DATAGRAM || to.try_send(Packet { reliable: false, data: bytes.to_vec() }).is_err() {
                    reader.close(1u8.into(), b"excess datagrams");
                    break;
                }
            }
        });
        let writer = conn.clone();
        tokio::spawn(async move {
            let run = async {
                if let Some(reply) = hello {
                    send.write_all(&reply).await.ok()?;
                }
                let mut group = Vec::new();
                while let Some(first) = from.recv().await {
                    group.clear();
                    group.extend(first);
                    while group.len() < 16384 {
                        let Ok(more) = from.try_recv() else { break };
                        group.extend(more);
                    }
                    timeout(DEADLINE, send.write_all(&group)).await.ok()?.ok()?;
                }
                Some(())
            };
            if run.await.is_none() {
                writer.close(1u8.into(), b"write failed");
            }
        });
        Self { conn, player, secret, input, output }
    }
    pub fn receive(&mut self) -> Option<Packet> {
        self.input.try_recv().ok()
    }
    pub fn send(&self, reliable: bool, bytes: &[u8]) -> bool {
        if reliable {
            if bytes.is_empty() || bytes.len() > FRAME {
                return false;
            }
            let mut out = Vec::with_capacity(bytes.len() + 2);
            out.extend_from_slice(&(bytes.len() as u16).to_le_bytes());
            out.extend_from_slice(bytes);
            if self.output.try_send(out).is_err() {
                self.close();
                return false;
            }
            true
        } else {
            bytes.len() <= DATAGRAM && self.conn.send_datagram(bytes.to_vec().into()).is_ok()
        }
    }
    pub fn close(&self) {
        self.conn.close(0u8.into(), b"left");
    }
    pub fn closed(&self) -> bool {
        self.conn.close_reason().is_some()
    }
    /// QUIC traffic at the socket, including loss recovery, acknowledgements and handshake.
    pub fn traffic(&self) -> (u64, u64) {
        let s = self.conn.stats();
        (s.udp_tx.bytes + s.udp_rx.bytes, s.udp_tx.datagrams + s.udp_rx.datagrams)
    }
}
impl Drop for Peer {
    fn drop(&mut self) {
        self.close();
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn half_open_connections_do_not_displace_an_established_player() {
        let net = Network::new().unwrap();
        let (host, mut rooms) = net.listen("127.0.0.1:0".parse().unwrap(), [1; 32], 1).unwrap();
        let invite = format!("{}#{}", host.address, host.fingerprint);
        let (mut client, server) = std::thread::scope(|scope| {
            let connect = scope.spawn(|| net.join(&invite, 1, [1; 32], Secret::default()));
            let deadline = std::time::Instant::now() + DEADLINE;
            let pending = loop {
                if let Some(p) = rooms[0].next_join() {
                    break p;
                }
                assert!(std::time::Instant::now() < deadline);
                std::thread::yield_now();
            };
            let server = pending.welcome(&net, 1).unwrap();
            (connect.join().unwrap().unwrap(), server)
        });
        net.0.block_on(async {
            let mut attempts = Endpoint::client("127.0.0.1:0".parse().unwrap()).unwrap();
            attempts
                .set_default_client_config(pin::client(blake3::Hash::from_hex(&host.fingerprint).unwrap()).unwrap());
            // These futures initiate handshakes but send no room or game header.
            let incomplete: Vec<_> = (0..1000).map(|_| attempts.connect(host.address, "localhost").unwrap()).collect();
            timeout(DEADLINE, async {
                while attempts.stats().outgoing_handshakes < 1000 {
                    tokio::task::yield_now().await;
                }
                for row in 0..16 {
                    assert!(server.send(true, &[row]));
                    loop {
                        if let Some(p) = client.receive() {
                            assert_eq!(p.data, [row]);
                            break;
                        }
                        tokio::time::sleep(Duration::from_millis(5)).await;
                    }
                }
            })
            .await
            .unwrap();
            assert!(rooms[0].next_join().is_none());
            drop(incomplete);
        });
    }
}
