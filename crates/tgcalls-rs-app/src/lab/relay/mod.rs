//! A relay on this device, in place of Telegram's.

use std::io;
use std::net::Ipv4Addr;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use tgcalls_rs_core::reflector::{PEER_TAG_LEN, Switchboard};
use tgcalls_rs_core::server::{Server, ServerKind};
use tokio::net::UdpSocket;
use tokio::task::JoinHandle;

use crate::network::MAX_DATAGRAM;

#[cfg(test)]
mod tests;

/// It runs until it is dropped.
#[derive(Debug)]
pub(super) struct LocalRelay {
    server: Server,
    passed: Arc<AtomicU64>,
    task: JoinHandle<()>,
}

impl LocalRelay {
    pub(super) async fn start() -> io::Result<Self> {
        let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        let server = Server {
            id: 1,
            ipv4: Some(Ipv4Addr::LOCALHOST),
            ipv6: None,
            port: socket.local_addr()?.port(),
            // Nobody else is there who shouldn't know it.
            kind: ServerKind::Reflector {
                peer_tag: [1; PEER_TAG_LEN],
                tcp: false,
            },
        };
        let passed = Arc::new(AtomicU64::new(0));
        let task = tokio::spawn(pass_on(socket, Arc::clone(&passed)));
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

async fn pass_on(socket: UdpSocket, passed: Arc<AtomicU64>) {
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
