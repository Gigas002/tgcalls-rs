//! This device's place in the network: a socket for each family of addresses it has, on the
//! address the system itself would use.
//!
//! Only that address is found, by asking the system for a route: a list of all interfaces
//! would tell the peer more about the device than it needs.

use std::collections::VecDeque;
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::task::Poll;
use std::time::{Duration, Instant};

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

/// The largest datagram that is read whole; peers send at most 1500 bytes.
pub(crate) const MAX_DATAGRAM: usize = 2048;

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

/// A worse network than the real one, to try calls in: what happens to the datagrams a call
/// sends.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Conditions {
    /// The share that gets lost, from 0 to 1.
    pub loss: f64,
    /// How much later the others are sent.
    pub delay: Duration,
    /// Which ones get lost is random, but the same for the same seed.
    pub seed: u64,
}

impl Conditions {
    /// Nothing is lost or late.
    pub const PERFECT: Self = Self {
        loss: 0.0,
        delay: Duration::ZERO,
        seed: 0,
    };
}

/// Decides what gets lost.
#[derive(Debug)]
pub(crate) struct Dice {
    loss: f64,
    state: u64,
}

impl Dice {
    pub(crate) fn new(loss: f64, seed: u64) -> Self {
        Self { loss, state: seed }
    }

    pub(crate) fn loses(&mut self) -> bool {
        // SplitMix64: even neighbouring seeds give unrelated numbers.
        self.state = self.state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut mixed = self.state;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        mixed ^= mixed >> 31;
        (mixed as f64) < self.loss * u64::MAX as f64
    }
}

/// The sockets of a call.
#[derive(Debug)]
pub(crate) struct Sockets {
    open: Vec<(SocketAddr, UdpSocket)>,
    dice: Dice,
    delay: Duration,
    /// Datagrams that are sent later, and when.
    late: VecDeque<(Instant, Datagram)>,
}

/// A datagram on its way out.
#[derive(Debug)]
pub(crate) struct Datagram {
    pub(crate) source: SocketAddr,
    pub(crate) destination: SocketAddr,
    pub(crate) data: Vec<u8>,
}

/// What changed in [`Sockets::update`].
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Changes {
    pub(crate) lost: Vec<SocketAddr>,
    pub(crate) new: Vec<SocketAddr>,
}

impl Sockets {
    /// No sockets yet, in a network of these conditions.
    pub(crate) fn new(conditions: Conditions) -> Self {
        Self {
            open: Vec::new(),
            dice: Dice::new(conditions.loss, conditions.seed),
            delay: conditions.delay,
            late: VecDeque::new(),
        }
    }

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

    /// Sends a datagram, now or when the network's conditions say.
    pub(crate) fn send(&mut self, now: Instant, datagram: Datagram) {
        if self.dice.loses() {
            return;
        }
        if self.delay.is_zero() {
            self.send_now(&datagram);
        } else {
            self.late.push_back((now + self.delay, datagram));
        }
    }

    /// Sends what was held back until `now`, and returns when there is more.
    pub(crate) fn send_late(&mut self, now: Instant) -> Option<Instant> {
        while let Some((at, datagram)) = self.late.pop_front() {
            if at > now {
                self.late.push_front((at, datagram));
                return Some(at);
            }
            self.send_now(&datagram);
        }
        None
    }

    /// Sends a datagram, or drops it if the system can't take it now, as a network would.
    fn send_now(&self, datagram: &Datagram) {
        let from = |(local, _): &&(SocketAddr, UdpSocket)| *local == datagram.source;
        let Some((_, socket)) = self.open.iter().find(from) else {
            return;
        };
        if let Err(e) = socket.try_send_to(&datagram.data, datagram.destination) {
            tracing::debug!("a datagram is dropped: {e}");
        }
    }
}

async fn open(address: IpAddr) -> io::Result<(SocketAddr, UdpSocket)> {
    let socket = UdpSocket::bind((address, 0)).await?;
    // Until tokio has seen that it is, `try_send_to` drops everything.
    socket.writable().await?;
    Ok((socket.local_addr()?, socket))
}
