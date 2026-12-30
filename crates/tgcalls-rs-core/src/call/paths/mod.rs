//! The ways a packet can take between this device and the peer: straight, or through a relay.
//! WebRTC picks one. Its packets are made into what goes over the network here, and back.

mod allocations;
mod candidate;
mod mirrors;
mod relays;

use std::borrow::Cow;
use std::collections::VecDeque;
use std::net::SocketAddr;
use std::time::Instant;

use str0m::Candidate;
use str0m::net::Protocol;

use super::{Packet, Settings};
use crate::key::Role;
use crate::reflector::Name;
use crate::{Error, Result, server};
use allocations::{Allocations, Change};
use candidate::CandidateLine;
use mirrors::{Mirrored, Mirrors};
use relays::Relays;

#[cfg(test)]
mod tests;

/// All ways of a call.
#[derive(Debug)]
pub(super) struct Paths {
    peer_to_peer: bool,
    /// The addresses of this device.
    hosts: Vec<SocketAddr>,
    relays: Relays,
    mirrors: Mirrors,
    allocations: Allocations,
    found: VecDeque<Found>,
    lost: VecDeque<SocketAddr>,
}

/// What a packet that came in is.
#[derive(Debug, PartialEq, Eq)]
enum Received {
    /// It didn't come from a server.
    Direct,
    /// It is the server's own, or of no use.
    Nothing,
    /// The peer sent this through a server.
    Relayed(Packet),
}

/// An address at which the peer can reach this device.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Found {
    /// The address of this device it leads to.
    pub(super) local: SocketAddr,
    /// What WebRTC is told.
    pub(super) candidate: Candidate,
    /// Who has to know of it.
    pub(super) told: Told,
}

/// How two sides get to know where they can reach each other.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Told {
    /// The peer is told this.
    Peer(String),
    /// It knows, and is itself to be reached there.
    Us(Candidate),
}

impl Paths {
    pub(super) fn new(now: Instant, settings: &Settings, role: Role) -> Self {
        // Who may not tell its address needn't know what it looks like.
        let mirrors = match settings.peer_to_peer {
            true => server::mirrors(&settings.servers),
            false => Vec::new(),
        };
        let knows_names =
            settings.parameters.known_relay_names && !settings.version.has_descriptions();
        let relays = server::relays(&settings.servers);
        Self {
            peer_to_peer: settings.peer_to_peer,
            hosts: Vec::new(),
            relays: Relays::new(now, relays, knows_names.then_some(role)),
            mirrors: Mirrors::new(mirrors),
            allocations: Allocations::new(now, server::allocators(&settings.servers)),
            found: VecDeque::new(),
            lost: VecDeque::new(),
        }
    }

    /// Whether this device has no address at all.
    pub(super) fn is_empty(&self) -> bool {
        self.hosts.is_empty()
    }

    /// Adds an address of this device; does nothing if it is known.
    pub(super) fn add_host(&mut self, now: Instant, local: SocketAddr) -> Result<()> {
        if self.hosts.contains(&local) {
            return Ok(());
        }
        let candidate =
            Candidate::host(local, Protocol::Udp).map_err(|_| Error::Address { address: local })?;
        self.relays.add_host(now, local)?;
        self.mirrors.add_host(now, local);
        self.allocations.add_host(now, local);
        self.hosts.push(local);
        if self.peer_to_peer {
            self.found.extend(Found::new(local, local, candidate));
        }
        Ok(())
    }

    /// Forgets an address this device doesn't have any more.
    pub(super) fn remove_host(&mut self, local: SocketAddr) {
        self.hosts.retain(|host| *host != local);
        self.found.retain(|found| found.local != local);
        self.relays.remove_host(local);
        self.mirrors.remove_host(local);
        self.allocations.remove_host(local);
    }

    /// The next address at which the peer can reach this device since the last call.
    pub(super) fn poll_found(&mut self) -> Option<Found> {
        while let Some(Mirrored { local, outside }) = self.mirrors.poll_found() {
            // Whatever a server says, it has to be an address.
            let candidate = Candidate::server_reflexive(outside, local, Protocol::Udp).ok();
            let found = candidate.and_then(|candidate| Found::new(local, outside, candidate));
            self.found.extend(found);
        }
        while let Some(change) = self.allocations.poll_change() {
            match change {
                Change::Found { local, relayed } => {
                    let candidate = Candidate::relayed(relayed, local, Protocol::Udp).ok();
                    let found = candidate.and_then(|c| Found::new(local, relayed, c));
                    self.found.extend(found);
                }
                Change::Lost(relayed) => {
                    self.found.retain(|found| found.candidate.addr() != relayed);
                    self.lost.push_back(relayed);
                }
            }
        }
        let found = self.found.pop_front();
        found.or_else(|| self.relays.poll_found()?.describe())
    }

    /// The next address that this device doesn't have any more, though what it got it with is
    /// there.
    pub(super) fn poll_lost(&mut self) -> Option<SocketAddr> {
        self.lost.pop_front()
    }

    /// The next packet to a server that is due.
    pub(super) fn poll_packet(&mut self, now: Instant) -> Option<Packet> {
        let hello = self.relays.poll_hello(now);
        let packet = hello.or_else(|| self.mirrors.poll_question(now));
        packet.or_else(|| self.allocations.poll_packet(now))
    }

    pub(super) fn poll_timeout(&self) -> Option<Instant> {
        let timeouts = [
            self.relays.poll_timeout(),
            self.mirrors.poll_timeout(),
            self.allocations.poll_timeout(),
        ];
        timeouts.into_iter().flatten().min()
    }

    pub(super) fn handle_timeout(&mut self, now: Instant, connected: bool) -> Result<()> {
        self.mirrors.set_connected(connected);
        self.allocations.set_connected(connected);
        self.relays.handle_timeout(now, connected)
    }

    /// Leaves the servers that would keep something for this device: the packets that do it.
    pub(super) fn end(&mut self, now: Instant) -> Vec<Packet> {
        self.allocations.end(now)
    }

    /// The connection from `local` to a server that is reached by TCP broke.
    pub(super) fn disconnected(&mut self, now: Instant, local: SocketAddr, server: SocketAddr) {
        self.relays.disconnected(now, local, server);
    }

    /// What to send for a packet of WebRTC's; `None` if there is no such way any more.
    pub(super) fn wrap(&mut self, now: Instant, packet: Packet) -> Option<Packet> {
        if self.allocations.contain(packet.source) {
            return self.allocations.wrap(now, packet);
        }
        let packet = self.relays.wrap(packet)?;
        self.hosts.contains(&packet.source).then_some(packet)
    }

    /// The packet for WebRTC in one that came in; `None` if a server sent it for itself.
    pub(super) fn unwrap<'a>(
        &mut self,
        now: Instant,
        packet: &'a Packet,
    ) -> Option<Cow<'a, Packet>> {
        if self.mirrors.receive(now, packet) {
            return None;
        }
        let received = match self.allocations.receive(now, packet) {
            Received::Direct => self.relays.receive(packet),
            received => received,
        };
        match received {
            Received::Direct => Some(Cow::Borrowed(packet)),
            Received::Relayed(packet) => Some(Cow::Owned(packet)),
            Received::Nothing => None,
        }
    }

    /// What WebRTC is told of an address of the peer; `None` if it can't be reached there.
    pub(super) fn remote(&self, line: &str) -> Option<Candidate> {
        let line = CandidateLine::parse(line)?;
        let plain = match (line.address(), line.name()) {
            (Some(address), _) => line.plain(address, Protocol::Udp),
            (None, Some((name, port))) if self.relays.serve(name, port) => {
                line.plain(name.address(port), relays::PROTOCOL)
            }
            _ => return None,
        };
        Candidate::from_sdp_string(&plain).ok()
    }
}

/// What WebRTC knows the way as on which a packet came from `source`.
pub(super) fn protocol(source: SocketAddr) -> Protocol {
    match Name::of(source) {
        Some(_) => relays::PROTOCOL,
        None => Protocol::Udp,
    }
}

impl Found {
    /// The peer can reach `local` at `address`.
    fn new(local: SocketAddr, address: SocketAddr, candidate: Candidate) -> Option<Self> {
        let line = CandidateLine::parse(&candidate.to_sdp_string())?;
        Some(Self {
            local,
            candidate,
            told: Told::Peer(line.plain(address, Protocol::Udp)),
        })
    }
}
