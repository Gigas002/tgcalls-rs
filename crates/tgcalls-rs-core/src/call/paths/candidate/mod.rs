//! The addresses a peer may be reached at, as the lines peers send each other.
//!
//! WebRTC adds attributes in an order of its own, and tgcalls puts names of Telegram's relays
//! where an address belongs, so lines are read here and only what connecting needs is passed
//! on.

use std::net::{IpAddr, SocketAddr};

use str0m::net::Protocol;

use crate::reflector::Name;

#[cfg(test)]
mod tests;

/// The most characters a line may have: real ones have some 150.
const MAX_LINE_LEN: usize = 1024;

/// What a `candidate:` line says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct CandidateLine {
    foundation: String,
    priority: u32,
    host: String,
    port: u16,
    kind: String,
}

impl CandidateLine {
    /// Reads a line; `None` if it isn't one, or is for TCP or another component than the one
    /// everything goes over.
    pub(super) fn parse(line: &str) -> Option<Self> {
        if line.len() > MAX_LINE_LEN {
            return None;
        }
        let line = line.strip_prefix("a=").unwrap_or(line);
        let mut fields = line.strip_prefix("candidate:")?.split_ascii_whitespace();
        let foundation = fields.next()?.to_owned();
        let component = fields.next()?;
        let protocol = fields.next()?;
        let priority = fields.next()?.parse().ok()?;
        let host = fields.next()?.to_owned();
        let port = fields.next()?.parse().ok()?;
        let typ = fields.next()?;
        let kind = fields.next()?.to_owned();
        let known = matches!(kind.as_str(), "host" | "srflx" | "prflx" | "relay");
        let usable = component == "1" && protocol.eq_ignore_ascii_case("udp");
        (typ == "typ" && known && usable && port != 0).then_some(Self {
            foundation,
            priority,
            host,
            port,
            kind,
        })
    }

    /// The address, if it is one and not a name.
    pub(super) fn address(&self) -> Option<SocketAddr> {
        let ip: IpAddr = self.host.parse().ok()?;
        let address = SocketAddr::new(ip, self.port);
        // One that stands for a name is only made here.
        Name::of(address).is_none().then_some(address)
    }

    /// The name at a relay and the relay's port, if it is one.
    pub(super) fn name(&self) -> Option<(Name, u16)> {
        Some((Name::parse(&self.host)?, self.port))
    }

    /// The line with nothing in it but what connecting needs, for the address `at`.
    pub(super) fn plain(&self, at: SocketAddr, protocol: Protocol) -> String {
        format!(
            "candidate:{} 1 {protocol} {} {} {} typ {}",
            self.foundation,
            self.priority,
            at.ip(),
            at.port(),
            self.kind
        )
    }
}
