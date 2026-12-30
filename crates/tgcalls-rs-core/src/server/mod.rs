//! The servers that help two devices to reach each other, as Telegram describes them.

use std::collections::BTreeSet;
use std::fmt;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use crate::reflector::{PEER_TAG_LEN, Relay, Transport};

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
    /// A `phoneConnectionWebrtc`: any server for WebRTC.
    WebRtc {
        /// It says what a device's address looks like from outside.
        stun: bool,
        /// It passes on what the sides send each other, for those who know this.
        turn: Option<Credentials>,
    },
}

/// What a TURN server asks for.
#[derive(Clone, PartialEq, Eq)]
pub struct Credentials {
    /// Who uses it.
    pub username: String,
    /// What proves that.
    pub password: String,
}

impl fmt::Debug for Credentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Credentials").finish_non_exhaustive()
    }
}

impl fmt::Debug for ServerKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Reflector { tcp, .. } => f
                .debug_struct("Reflector")
                .field("tcp", tcp)
                .finish_non_exhaustive(),
            Self::WebRtc { stun, turn } => f
                .debug_struct("WebRtc")
                .field("stun", stun)
                .field("turn", turn)
                .finish(),
        }
    }
}

impl Server {
    pub(crate) fn addresses(&self) -> impl Iterator<Item = SocketAddr> + use<> {
        let port = self.port;
        [self.ipv4.map(IpAddr::from), self.ipv6.map(IpAddr::from)]
            .into_iter()
            .flatten()
            .map(move |ip| (ip, port).into())
    }
}

/// The relays among `servers`, one for each address.
pub(crate) fn relays(servers: &[Server]) -> Vec<Relay> {
    let reflectors = || {
        servers.iter().filter_map(|server| match server.kind {
            ServerKind::Reflector { peer_tag, tcp } => Some((server, peer_tag, tcp)),
            ServerKind::WebRtc { .. } => None,
        })
    };
    let ids: BTreeSet<i64> = reflectors().map(|(server, ..)| server.id).collect();
    let relays = reflectors().flat_map(|(server, peer_tag, tcp)| {
        let number = 1 + ids.range(..server.id).count();
        server.addresses().filter_map(move |address| {
            Some(Relay {
                number: number.try_into().ok()?,
                address,
                transport: if tcp { Transport::Tcp } else { Transport::Udp },
                peer_tag,
            })
        })
    });
    relays.collect()
}

/// The STUN servers among `servers`. A TURN server is one as well.
pub(crate) fn mirrors(servers: &[Server]) -> Vec<SocketAddr> {
    let asked = |server: &&Server| match &server.kind {
        ServerKind::WebRtc { stun, turn } => *stun || turn.is_some(),
        ServerKind::Reflector { .. } => false,
    };
    let servers = servers.iter().filter(asked);
    servers.flat_map(Server::addresses).collect()
}

/// The TURN servers among `servers`, and what they ask for.
pub(crate) fn allocators(servers: &[Server]) -> Vec<(SocketAddr, Credentials)> {
    let mut allocators = Vec::new();
    for server in servers {
        let ServerKind::WebRtc {
            turn: Some(turn), ..
        } = &server.kind
        else {
            continue;
        };
        // Telegram leaves them out where there are none.
        if !turn.username.is_empty() && !turn.password.is_empty() {
            allocators.extend(server.addresses().map(|address| (address, turn.clone())));
        }
    }
    allocators
}
