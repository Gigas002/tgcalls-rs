//! Telegram's relays, called reflectors. Each side says hello to one, and it passes on what a
//! side sends to the other's [`Name`] there.
//!
//! What goes through is encrypted already. The relay's tag, which only the two sides get from
//! the server, keeps others from using it.

mod switchboard;

use std::fmt;
use std::net::{Ipv6Addr, SocketAddr};
use std::num::NonZeroU32;
use std::time::{Duration, Instant};

pub use switchboard::Switchboard;

#[cfg(test)]
mod tests;

/// The length of the tag the server gives both sides.
pub const PEER_TAG_LEN: usize = 16;
/// The part of it that packets start with. The rest is where the receiver's own tag goes.
const PREFIX_LEN: usize = PEER_TAG_LEN - 4;
/// Before the content of a packet: the receiver's tags, the sender's, and its length.
const HEADER_LEN: usize = PEER_TAG_LEN + 4 + 4;
/// Follows the tags in packets that are the relay's own.
const RELAYS_OWN: [u8; 12] = [0xff; 12];
/// The rest of a hello.
const HELLO: [u8; 12] = [0xfe, 0xff, 0xff, 0xff, 0, 0, 0, 0, 0, 0, 0, 123];
/// What follows the tags in a hello by TCP.
const STREAM_HELLO: [u8; 4] = [0; 4];
/// How often to say hello until the relay answers, and then so it doesn't forget this side.
pub(crate) const HELLO_INTERVAL: Duration = Duration::from_millis(500);
const KEEP_INTERVAL: Duration = Duration::from_secs(10);

/// What carries packets to a server and back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transport {
    /// Datagrams.
    Udp,
    /// A connection, on which every packet comes after its length.
    Tcp,
}

/// A relay, as the server describes it to both sides.
#[derive(Clone, PartialEq, Eq)]
pub struct Relay {
    /// Its number in names: its place, from 1, among the call's relays by their id.
    pub number: u8,
    /// Where it is.
    pub address: SocketAddr,
    /// How it is reached.
    pub transport: Transport,
    /// Its tag for this call.
    pub peer_tag: [u8; PEER_TAG_LEN],
}

impl fmt::Debug for Relay {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Relay")
            .field("number", &self.number)
            .field("address", &self.address)
            .field("transport", &self.transport)
            .finish_non_exhaustive()
    }
}

/// How one side is called at a relay. Peers send each other these where an address belongs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Name {
    /// The relay's number.
    pub number: u8,
    /// What this side calls itself.
    pub tag: NonZeroU32,
}

impl Name {
    /// Reads a name; `None` if it isn't one.
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        let (number, tag) = name
            .strip_prefix("reflector-")?
            .strip_suffix(".reflector")?
            .split_once('-')?;
        Some(Self {
            number: number.parse().ok()?,
            tag: tag.parse().ok()?,
        })
    }

    /// An address that stands for the name where only an address will do. It is one of those
    /// that lead nowhere (RFC 6666).
    #[must_use]
    pub fn address(self, port: u16) -> SocketAddr {
        let [a, b, c, d] = self.tag.get().to_be_bytes();
        let [high, low] = [[a, b], [c, d]].map(u16::from_be_bytes);
        let ip = Ipv6Addr::new(0x100, 0, 0, 0, 0, u16::from(self.number), high, low);
        (ip, port).into()
    }

    /// The name an address stands for, if it does.
    #[must_use]
    pub fn of(address: SocketAddr) -> Option<Self> {
        let SocketAddr::V6(address) = address else {
            return None;
        };
        let [0x100, 0, 0, 0, 0, number, high, low] = address.ip().segments() else {
            return None;
        };
        Some(Self {
            number: number.try_into().ok()?,
            tag: NonZeroU32::new(u32::from(high) << 16 | u32::from(low))?,
        })
    }
}

impl fmt::Display for Name {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "reflector-{}-{}.reflector", self.number, self.tag)
    }
}

/// This side at a relay.
#[derive(Debug)]
pub struct Reflector {
    relay: Relay,
    name: Name,
    ready: bool,
    next_hello: Instant,
    /// How often connecting to it failed since something came from it.
    failures: u32,
}

impl Reflector {
    /// This side at `relay`, which hasn't heard of it yet. `tag` has to be random: it tells
    /// the two sides apart.
    #[must_use]
    pub fn new(relay: Relay, tag: NonZeroU32, now: Instant) -> Self {
        Self {
            name: Name {
                number: relay.number,
                tag,
            },
            // One that is reached by TCP doesn't answer: it is there once it is connected.
            ready: relay.transport == Transport::Tcp,
            relay,
            next_hello: now,
            failures: 0,
        }
    }

    /// Where the relay is.
    #[must_use]
    pub fn relay(&self) -> SocketAddr {
        self.relay.address
    }

    /// How it is reached.
    #[must_use]
    pub fn transport(&self) -> Transport {
        self.relay.transport
    }

    /// The connection to the relay broke: it has to hear of this side again. The more often
    /// that happens without anything coming from it, the longer this waits.
    pub fn forgotten(&mut self, now: Instant) {
        let interval = HELLO_INTERVAL * 2_u32.pow(self.failures.min(8));
        self.next_hello = now + interval.min(KEEP_INTERVAL);
        self.failures = self.failures.saturating_add(1);
    }

    /// What this side is called there.
    #[must_use]
    pub fn name(&self) -> Name {
        self.name
    }

    /// Whether the relay has answered.
    #[must_use]
    pub fn is_ready(&self) -> bool {
        self.ready
    }

    /// When the next hello is due.
    #[must_use]
    pub fn poll_timeout(&self) -> Instant {
        self.next_hello
    }

    /// The hello to send to the relay now, if one is due.
    pub fn poll_hello(&mut self, now: Instant) -> Option<Vec<u8>> {
        if now < self.next_hello {
            return None;
        }
        let interval = if self.ready {
            KEEP_INTERVAL
        } else {
            HELLO_INTERVAL
        };
        self.next_hello = now + interval;
        let tags = self.tags(self.name);
        Some(match self.relay.transport {
            Transport::Udp => [&tags[..], &RELAYS_OWN, &HELLO].concat(),
            Transport::Tcp => [&tags[..], &STREAM_HELLO].concat(),
        })
    }

    /// The packet that brings `data` to the side called `to` at this relay.
    #[must_use]
    pub fn wrap(&self, to: Name, data: &[u8]) -> Vec<u8> {
        let len = data.len() as u32;
        let mut packet = Vec::with_capacity(HEADER_LEN + data.len().next_multiple_of(4));
        packet.extend(self.tags(to));
        packet.extend(self.name.tag.get().to_le_bytes());
        packet.extend(len.to_be_bytes());
        packet.extend(data);
        packet.resize(packet.len().next_multiple_of(4), 0);
        packet
    }

    /// Takes a packet of the relay: who sent it, and what is in it. `None` if it isn't for this
    /// call, or is the relay's own.
    pub fn receive<'a>(&mut self, packet: &'a [u8]) -> Option<(Name, &'a [u8])> {
        let (tags, rest) = packet.split_first_chunk::<PEER_TAG_LEN>()?;
        if !tags.starts_with(&self.relay.peer_tag[..PREFIX_LEN]) {
            return None;
        }
        self.ready = true;
        self.failures = 0;
        if rest.starts_with(&RELAYS_OWN) {
            return None;
        }
        let (tag, rest) = rest.split_first_chunk()?;
        let (len, rest) = rest.split_first_chunk()?;
        let from = Name {
            number: self.name.number,
            tag: NonZeroU32::new(u32::from_le_bytes(*tag))?,
        };
        let len = usize::try_from(u32::from_be_bytes(*len)).ok()?;
        rest.get(..len).map(|data| (from, data))
    }

    /// What a packet for the side called `to` starts with.
    fn tags(&self, to: Name) -> [u8; PEER_TAG_LEN] {
        let mut tags = self.relay.peer_tag;
        tags[PREFIX_LEN..].copy_from_slice(&to.tag.get().to_le_bytes());
        tags
    }
}
