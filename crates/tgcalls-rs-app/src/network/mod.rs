//! This device's place in the network: a socket for each family of addresses it has, on the
//! address the system itself would use.
//!
//! Only that address is found, by asking the system for a route: a list of all interfaces
//! would tell the peer more about the device than it needs.

use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::task::Poll;

use tokio::io::ReadBuf;
use tokio::net::UdpSocket;

#[cfg(test)]
mod tests;

/// Where to look for a route to: any public address does, and nothing is sent. These are for
/// documentation (RFC 5737, RFC 3849).
const ANYWHERE: [IpAddr; 2] = [
    IpAddr::V4(Ipv4Addr::new(192, 0, 2, 1)),
    IpAddr::V6(Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, 1)),
];

/// Finds the addresses this device has now, at most one of each family.
pub trait Interfaces: Send {
    /// The addresses.
    fn addresses(&mut self) -> Vec<IpAddr>;
}

/// The addresses the system would send from.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemInterfaces;

impl Interfaces for SystemInterfaces {
    fn addresses(&mut self) -> Vec<IpAddr> {
        ANYWHERE.into_iter().filter_map(source_for).collect()
    }
}

/// The address datagrams to `destination` would come from; `None` without a route.
fn source_for(destination: IpAddr) -> Option<IpAddr> {
    let any: IpAddr = match destination {
        IpAddr::V4(_) => Ipv4Addr::UNSPECIFIED.into(),
        IpAddr::V6(_) => Ipv6Addr::UNSPECIFIED.into(),
    };
    let socket = std::net::UdpSocket::bind((any, 0)).ok()?;
    socket.connect((destination, 9)).ok()?;
    let address = socket.local_addr().ok()?.ip();
    (!address.is_unspecified() && !address.is_loopback()).then_some(address)
}

/// The sockets of a call.
#[derive(Debug, Default)]
pub(crate) struct Sockets {
    open: Vec<(SocketAddr, UdpSocket)>,
}

/// What changed in [`Sockets::update`].
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Changes {
    pub(crate) lost: Vec<SocketAddr>,
    pub(crate) new: Vec<SocketAddr>,
}

impl Sockets {
    /// Closes the sockets on addresses that are gone and opens some on new ones.
    pub(crate) async fn update(&mut self, addresses: &[IpAddr]) -> Changes {
        let mut changes = Changes::default();
        self.open.retain(|(local, _)| {
            let kept = addresses.contains(&local.ip());
            if !kept {
                changes.lost.push(*local);
            }
            kept
        });
        for address in addresses {
            if self.open.iter().any(|(local, _)| local.ip() == *address) {
                continue;
            }
            match open(*address).await {
                Ok((local, socket)) => {
                    self.open.push((local, socket));
                    changes.new.push(local);
                }
                Err(e) => tracing::warn!("no socket on an address of this device: {e}"),
            }
        }
        changes
    }

    /// Waits for a datagram on any of the sockets: where it came to, where from, and how many
    /// bytes of `buffer` it takes.
    pub(crate) async fn receive(&self, buffer: &mut [u8]) -> (SocketAddr, SocketAddr, usize) {
        std::future::poll_fn(|cx| {
            for (local, socket) in &self.open {
                loop {
                    let mut buffer = ReadBuf::new(buffer);
                    match socket.poll_recv_from(cx, &mut buffer) {
                        Poll::Ready(Ok(source)) => {
                            return Poll::Ready((*local, source, buffer.filled().len()));
                        }
                        // About a datagram sent before (on Windows): there may be more.
                        Poll::Ready(Err(e)) if e.kind() == io::ErrorKind::ConnectionReset => {}
                        Poll::Ready(Err(e)) => {
                            tracing::warn!("a socket can't receive: {e}");
                            break;
                        }
                        Poll::Pending => break,
                    }
                }
            }
            Poll::Pending
        })
        .await
    }

    /// Sends a datagram, or drops it if the system can't take it now, as a network would.
    pub(crate) fn send(&self, source: SocketAddr, destination: SocketAddr, data: &[u8]) {
        let socket = self.open.iter().find(|(local, _)| *local == source);
        let Some((_, socket)) = socket else {
            return;
        };
        if let Err(e) = socket.try_send_to(data, destination) {
            tracing::debug!("a datagram is dropped: {e}");
        }
    }
}

async fn open(address: IpAddr) -> io::Result<(SocketAddr, UdpSocket)> {
    let socket = UdpSocket::bind((address, 0)).await?;
    Ok((socket.local_addr()?, socket))
}
