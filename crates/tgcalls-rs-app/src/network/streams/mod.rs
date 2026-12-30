//! Connections by TCP to the servers that packets go to: made when the first one does.

use std::io;
use std::net::SocketAddr;
use std::time::Duration;

use tgcalls_rs_core::call::Packet;
use tgcalls_rs_core::reflector::Transport;
use tokio::io::{AsyncWriteExt, BufReader};
use tokio::net::{TcpSocket, TcpStream};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use super::{Arrival, frames};

#[cfg(test)]
mod tests;

/// The most packets that wait for a connection. More would only arrive too late, so the newest
/// are dropped.
const QUEUE: usize = 8;
/// The most that wait for the call to take them. After that the server waits.
const ARRIVALS: usize = 64;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// The connections of a call.
#[derive(Debug)]
pub(super) struct Streams {
    open: Vec<Stream>,
    sender: mpsc::Sender<Arrival>,
    arrivals: mpsc::Receiver<Arrival>,
}

#[derive(Debug)]
struct Stream {
    /// The address of this device, as the call knows it: the port is that of its datagrams.
    local: SocketAddr,
    server: SocketAddr,
    queue: mpsc::Sender<Vec<u8>>,
    task: JoinHandle<()>,
}

impl Drop for Stream {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Streams {
    pub(super) fn new() -> Self {
        let (sender, arrivals) = mpsc::channel(ARRIVALS);
        Self {
            open: Vec::new(),
            sender,
            arrivals,
        }
    }

    /// Sends a packet, on a new connection if there is none. Must be called in a tokio
    /// runtime.
    pub(super) fn send(&mut self, packet: &Packet) {
        let ends = (packet.source, packet.destination);
        let known = self.open.iter().find(|s| (s.local, s.server) == ends);
        let sent = match known {
            Some(stream) => stream.queue.try_send(packet.data.clone()),
            None => {
                let stream = Stream::open(ends, self.sender.clone());
                let sent = stream.queue.try_send(packet.data.clone());
                self.open.push(stream);
                sent
            }
        };
        if sent.is_err() {
            tracing::debug!("a packet is dropped: the connection can't take it");
        }
    }

    /// Ends the connections from an address this device doesn't have any more.
    pub(super) fn close(&mut self, local: SocketAddr) {
        self.open.retain(|stream| stream.local != local);
    }

    /// What came next, if anything did.
    pub(super) fn poll_receive(
        &mut self,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Arrival> {
        self.arrivals.poll_recv(cx).map(|arrival| {
            let arrival = arrival.expect("this side has a sender, too");
            if let Arrival::Disconnected { local, server } = arrival {
                let ends = (local, server);
                self.open.retain(|s| (s.local, s.server) != ends);
            }
            arrival
        })
    }
}

impl Stream {
    fn open((local, server): (SocketAddr, SocketAddr), arrivals: mpsc::Sender<Arrival>) -> Self {
        let (queue, packets) = mpsc::channel(QUEUE);
        let task = tokio::spawn(async move {
            let Err(e) = carry(local, server, packets, &arrivals).await;
            tracing::info!("a connection to a server ended: {e}");
            // Nobody listens any more if the call is over.
            let _ = arrivals.send(Arrival::Disconnected { local, server }).await;
        });
        Self {
            local,
            server,
            queue,
            task,
        }
    }
}

/// Connects, and carries packets both ways until that fails.
async fn carry(
    local: SocketAddr,
    server: SocketAddr,
    mut packets: mpsc::Receiver<Vec<u8>>,
    arrivals: &mpsc::Sender<Arrival>,
) -> io::Result<std::convert::Infallible> {
    let connecting = connect(local, server);
    let stream = tokio::time::timeout(CONNECT_TIMEOUT, connecting).await??;
    let (reader, mut writer) = stream.into_split();
    let mut reader = BufReader::new(reader);
    let sending = async {
        writer.write_all(&frames::PROLOGUE).await?;
        while let Some(packet) = packets.recv().await {
            frames::write(&mut writer, &packet).await?;
        }
        Err(io::ErrorKind::ConnectionAborted.into())
    };
    let receiving = async {
        loop {
            let packet = Packet {
                source: server,
                destination: local,
                transport: Transport::Tcp,
                data: frames::read(&mut reader).await?,
            };
            if arrivals.send(Arrival::Packet(packet)).await.is_err() {
                return Err(io::ErrorKind::ConnectionAborted.into());
            }
        }
    };
    tokio::select! {
        ended = sending => ended,
        ended = receiving => ended,
    }
}

async fn connect(local: SocketAddr, server: SocketAddr) -> io::Result<TcpStream> {
    let socket = match local {
        SocketAddr::V4(_) => TcpSocket::new_v4(),
        SocketAddr::V6(_) => TcpSocket::new_v6(),
    }?;
    socket.bind((local.ip(), 0).into())?;
    let stream = socket.connect(server).await?;
    // Sound can't wait for more to fill a segment.
    stream.set_nodelay(true)?;
    Ok(stream)
}
