//! The servers that help two devices to reach each other, as Telegram describes them.

use std::collections::BTreeSet;
use std::fmt;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use crate::reflector::{PEER_TAG_LEN, Relay};

#[cfg(test)]
mod tests;

/// An entry of `phoneCall.connections`. Give a call all of them: both sides count them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Server {
    /// The server's number.
    pub id: i64,
    /// Where it is.
    pub ipv4: Option<Ipv4Addr>,
    /// Where it is, too.
    pub ipv6: Option<Ipv6Addr>,
    /// The port on both addresses.
    pub port: u16,
    /// What it does.
    pub kind: ServerKind,
}

/// What a [`Server`] does.
#[derive(Clone, PartialEq, Eq)]
pub enum ServerKind {
    /// A `phoneConnection`: a relay of Telegram's own.
    Reflector {
        /// What only the two sides of the call know.
        peer_tag: [u8; PEER_TAG_LEN],
        /// It is reached by TCP and not UDP.
        tcp: bool,
    },
}

impl fmt::Debug for ServerKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self::Reflector { tcp, .. } = self;
        f.debug_struct("Reflector")
            .field("tcp", tcp)
            .finish_non_exhaustive()
    }
}

/// The relays among `servers` that are reached by UDP, one for each address.
pub(crate) fn relays(servers: &[Server]) -> Vec<Relay> {
    let ids: BTreeSet<i64> = servers.iter().map(|server| server.id).collect();
    let relays = servers.iter().flat_map(|server| {
        let ServerKind::Reflector { peer_tag, tcp } = server.kind;
        let number = 1 + ids.range(..server.id).count();
        let addresses = [server.ipv4.map(IpAddr::from), server.ipv6.map(IpAddr::from)];
        let relay = move |address: IpAddr| {
            Some(Relay {
                number: number.try_into().ok()?,
                address: (address, server.port).into(),
                peer_tag,
            })
        };
        addresses
            .into_iter()
            .flatten()
            .filter(move |_| !tcp)
            .filter_map(relay)
    });
    relays.collect()
}
