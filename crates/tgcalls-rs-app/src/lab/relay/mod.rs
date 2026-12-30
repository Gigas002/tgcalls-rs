//! A relay on this device, in place of Telegram's.

use std::collections::HashMap;
use std::io;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use tgcalls_rs_core::reflector::{PEER_TAG_LEN, Switchboard, Transport};
use tgcalls_rs_core::server::{Server, ServerKind};
use tokio::io::{AsyncReadExt, BufReader};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{TcpListener, UdpSocket};
use tokio::sync::mpsc;
use tokio::task::{JoinHandle, JoinSet};

use crate::network::{MAX_DATAGRAM, frames};

#[cfg(test)]
mod tests;

/// The most packets that wait until the relay passes them on.
const QUEUE: usize = 64;

/// It runs until it is dropped.
#[derive(Debug)]
pub(super) struct LocalRelay {
    server: Server,
    passed: Arc<AtomicU64>,
    task: JoinHandle<()>,
}

impl LocalRelay {
    /// Starts one that is reached by `transport`.
    pub(super) async fn start(transport: Transport) -> io::Result<Self> {
        let passed = Arc::new(AtomicU64::new(0));
        let anywhere = (Ipv4Addr::LOCALHOST, 0);
        let (address, task) = match transport {
            Transport::Udp => {
                let socket = UdpSocket::bind(anywhere).await?;
                let address = socket.local_addr()?;
                (address, tokio::spawn(by_udp(socket, Arc::clone(&passed))))
            }
            Transport::Tcp => {
                let listener = TcpListener::bind(anywhere).await?;
                let address = listener.local_addr()?;
                (address, tokio::spawn(by_tcp(listener, Arc::clone(&passed))))
            }
        };
        let server = Server {
            id: 1,
            ipv4: Some(Ipv4Addr::LOCALHOST),
            ipv6: None,
            port: address.port(),
            // Nobody else is there who shouldn't know it.
            kind: ServerKind::Reflector {
                peer_tag: [1; PEER_TAG_LEN],
                tcp: transport == Transport::Tcp,
            },
        };
        Ok(Self {
            server,
            passed,
            task,
        })
    }

    /// What Telegram would say of it.
    pub(super) fn server(&self) -> &Server {
        &self.server
    }

    /// How many packets it has passed on.
    pub(super) fn passed(&self) -> u64 {
        self.passed.load(Ordering::Relaxed)
    }
}

impl Drop for LocalRelay {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn by_udp(socket: UdpSocket, passed: Arc<AtomicU64>) {
    let mut switchboard = Switchboard::default();
    let mut buffer = vec![0; MAX_DATAGRAM];
    loop {
        let sent = match socket.recv_from(&mut buffer).await {
            Ok((len, source)) => match switchboard.receive(source, &buffer[..len]) {
                Some((destination, packet)) => {
                    passed.fetch_add(u64::from(destination != source), Ordering::Relaxed);
                    socket.send_to(&packet, destination).await.map(drop)
                }
                None => Ok(()),
            },
            // About a packet sent before, to a side that is gone (on Windows).
            Err(e) => Err(e),
        };
        if let Err(e) = sent {
            tracing::debug!("the relay lost a packet: {e}");
        }
    }
}

async fn by_tcp(listener: TcpListener, passed: Arc<AtomicU64>) {
    let mut switchboard = Switchboard::default();
    let mut writers: HashMap<SocketAddr, OwnedWriteHalf> = HashMap::new();
    let mut readers = JoinSet::new();
    let (queue, mut packets) = mpsc::channel(QUEUE);
    loop {
        tokio::select! {
            Ok((stream, side)) = listener.accept() => {
                let (reader, writer) = stream.into_split();
                writers.insert(side, writer);
                readers.spawn(listen(side, reader, queue.clone()));
            }
            Some((side, packet)) = packets.recv() => {
                let Some((to, packet)) = switchboard.receive(side, &packet) else {
                    continue;
                };
                let Some(writer) = writers.get_mut(&to) else {
                    continue;
                };
                passed.fetch_add(1, Ordering::Relaxed);
                if let Err(e) = frames::write(writer, &packet).await {
                    tracing::debug!("the relay lost a side: {e}");
                    writers.remove(&to);
                }
            }
            Some(_) = readers.join_next() => {}
        }
    }
}

/// Reads what a side sends until it leaves.
async fn listen(
    side: SocketAddr,
    reader: OwnedReadHalf,
    queue: mpsc::Sender<(SocketAddr, Vec<u8>)>,
) {
    let mut reader = BufReader::new(reader);
    let mut prologue = [0; frames::PROLOGUE.len()];
    let greeted = reader.read_exact(&mut prologue).await.is_ok() && prologue == frames::PROLOGUE;
    while greeted && let Ok(packet) = frames::read(&mut reader).await {
        if queue.send((side, packet)).await.is_err() {
            return;
        }
    }
}
