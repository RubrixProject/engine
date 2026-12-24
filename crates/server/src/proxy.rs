//! A loopback-only impairment link between two real UDP sockets. QUIC sees the
//! losses too, including its handshake, acknowledgements and stream retransmissions.
use super::*;
use std::{net::UdpSocket, sync::atomic::AtomicU64};
use supervisor::simulator::Link;

pub(super) struct Proxy {
    stop: Arc<AtomicBool>,
    worker: Option<std::thread::JoinHandle<()>>,
    pub invite: String,
    bytes: Arc<AtomicU64>,
    began: Instant,
}
impl Proxy {
    /// Count both ways before loss, including Initial packets and retransmits.
    pub fn kbit_s(&self) -> Option<f64> {
        self.worker.as_ref()?;
        Some(self.bytes.load(Ordering::Relaxed) as f64 * 0.008 / self.began.elapsed().as_secs_f64())
    }
    pub fn new([lag, jitter, loss]: [u32; 3], address: &str, seed: u64) -> Result<Self> {
        let mut path = Proxy {
            stop: Arc::new(AtomicBool::new(false)),
            worker: None,
            invite: address.to_owned(),
            bytes: Arc::new(AtomicU64::new(0)),
            began: Instant::now(),
        };
        if lag == 0 && jitter == 0 && loss == 0 {
            return Ok(path);
        }
        let (addr, pin) = address.split_once('#').ok_or("missing fingerprint")?;
        let server = addr.parse::<SocketAddr>()?;
        if !server.ip().is_loopback() {
            return Err("only loopback sessions support simulated conditions".into());
        }
        let socket = UdpSocket::bind("127.0.0.1:0")?;
        socket.set_nonblocking(true)?;
        path.invite = format!("{}#{pin}", socket.local_addr()?);
        let mut up = Link::new(seed, lag / 2, jitter, loss);
        let mut down = Link::new(seed.wrapping_add(101), lag / 2, jitter, loss);
        let stop = path.stop.clone();
        let count = path.bytes.clone();
        path.worker = Some(std::thread::spawn(move || {
            let mut client = None;
            let mut buf = [0; 65535];
            let start = Instant::now();
            while !stop.load(Ordering::Relaxed) {
                let now = start.elapsed().as_millis() as u64;
                for _ in 0..64 {
                    let Ok((n, from)) = socket.recv_from(&mut buf) else { break };
                    count.fetch_add(n as u64 + 28, Ordering::Relaxed);
                    if from == server {
                        down.send(now, &buf[..n]);
                    } else if from.ip().is_loopback() {
                        client = Some(from);
                        up.send(now, &buf[..n]);
                    }
                }
                while let Some(bytes) = up.receive(now) {
                    let _ = socket.send_to(&bytes, server);
                }
                if let Some(to) = client {
                    while let Some(bytes) = down.receive(now) {
                        let _ = socket.send_to(&bytes, to);
                    }
                }
                std::thread::sleep(Duration::from_millis(1));
            }
        }));
        Ok(path)
    }
}
impl Drop for Proxy {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use transport::Secret;

    fn until<T>(mut ready: impl FnMut() -> Option<T>) -> T {
        let deadline = Instant::now() + Duration::from_secs(12);
        loop {
            if let Some(v) = ready() {
                return v;
            }
            assert!(Instant::now() < deadline, "no delivery before deadline");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn both_stream_directions_are_ordered_despite_loss() {
        let net = Network::new().unwrap();
        let (host, mut rooms) = net.listen("127.0.0.1:0".parse().unwrap(), [1; 32], 2).unwrap();
        let invite = format!("{}#{}", host.address, host.fingerprint);
        let wrong = format!("{}#{}", host.address, "00".repeat(32));
        assert!(net.join(&wrong, 2, [1; 32], Secret::default()).is_err());
        assert!(net.join(&invite, 2, [2; 32], Secret::default()).is_err());
        let proxy = Proxy::new([40, 10, 20], &invite, 73).unwrap();
        let (mut client, mut server) = std::thread::scope(|scope| {
            let join = scope.spawn(|| net.join(&proxy.invite, 2, [1; 32], Secret::default()));
            let server = until(|| rooms[1].next_join()).welcome(&net, 7).unwrap();
            (join.join().unwrap().unwrap(), server)
        });
        assert!(rooms[0].next_join().is_none());
        assert_eq!(client.player, 7);
        let body = |kind, n: u16| {
            let mut data = [9; 35];
            data[0] = kind;
            data[1..3].copy_from_slice(&1u16.to_le_bytes());
            data[3..5].copy_from_slice(&n.to_le_bytes());
            data
        };
        for n in 0..192 {
            assert!(client.send(true, &body(network::REQUEST, n)));
        }
        for n in 0..192 {
            let request = until(|| server.receive());
            assert!(request.reliable);
            assert_eq!(request.data, body(network::REQUEST, n));
            assert!(server.send(true, &body(network::EVENT, n)));
        }
        for n in 0..192 {
            assert_eq!(until(|| client.receive()).data, body(network::EVENT, n));
        }
        assert!(client.receive().is_none() && server.receive().is_none());
        assert!(!server.send(true, &vec![0; network::FRAME + 1]));
    }
}
