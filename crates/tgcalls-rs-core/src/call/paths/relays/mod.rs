//! The ways through Telegram's relays. To WebRTC they look like one more address of this
//! device, a stand-in, from which it reaches every name of the peer: if each relay had one,
//! it would also try all the pairs of different relays, and those lead nowhere.

use std::collections::VecDeque;
use std::iter;
use std::net::{Ipv6Addr, SocketAddr};
use std::num::NonZeroU32;
use std::time::{Duration, Instant};

use str0m::Candidate;
use str0m::net::Protocol;

use super::candidate::CandidateLine;
use super::{Found, Packet, Received, Told};
use crate::key::Role;
use crate::reflector::{Name, Reflector, Relay, Transport};
use crate::{Error, Result};

#[cfg(test)]
mod tests;

/// What these ways are to WebRTC, which pairs only addresses of the same protocol: names can't
/// be reached from the device's own addresses.
pub(super) const PROTOCOL: Protocol = Protocol::SslTcp;

/// How long to do without the relays that are reached by TCP. Where datagrams get through they
/// are of no use: what is lost on the way holds up everything after it.
const TCP_DELAY: Duration = Duration::from_secs(1);

/// All relays of a call, from all addresses of this device.
#[derive(Debug)]
pub(super) struct Relays {
    relays: Vec<Relay>,
    /// Which side this is, if that is all that names it.
    known_as: Option<Role>,
    hosts: Vec<Host>,
    /// When to turn to TCP, while there are relays for it that aren't used yet.
    tcp_at: Option<Instant>,
    /// How many hosts there have been.
    counted: u16,
    found: VecDeque<FoundRelay>,
}

/// The relays from one address of this device.
#[derive(Debug)]
struct Host {
    local: SocketAddr,
    stand_in: SocketAddr,
    reflectors: Vec<Reflector>,
}

/// The peer can reach this side at another relay.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct FoundRelay {
    /// The address of this device.
    local: SocketAddr,
    /// What stands for it and all its relays.
    stand_in: SocketAddr,
    /// What this side is called there, and the peer if that is known.
    name: Name,
    peer: Option<Name>,
    /// The relay's port, which belongs to the name.
    port: u16,
    transport: Transport,
}

impl Relays {
    /// `known_as` is given if both sides know what they are called.
    pub(super) fn new(now: Instant, relays: Vec<Relay>, known_as: Option<Role>) -> Self {
        let tcp = relays.iter().any(|relay| relay.transport == Transport::Tcp);
        Self {
            relays,
            known_as,
            tcp_at: tcp.then_some(now + TCP_DELAY),
            hosts: Vec::new(),
            counted: 0,
            found: VecDeque::new(),
        }
    }

    /// Goes to the relays from another address of this device.
    pub(super) fn add_host(&mut self, now: Instant, local: SocketAddr) -> Result<()> {
        self.counted = self.counted.wrapping_add(1);
        // Like a name's address, but with the number of no relay.
        let ip = Ipv6Addr::new(0x100, 0, 0, 0, 0, 0xffff, 0, self.counted);
        self.hosts.push(Host {
            local,
            stand_in: (ip, 1).into(),
            reflectors: Vec::new(),
        });
        let index = self.hosts.len() - 1;
        self.join(now, index, Transport::Udp)?;
        if self.tcp_at.is_none() {
            self.join(now, index, Transport::Tcp)?;
        }
        Ok(())
    }

    /// Goes to all relays of a kind that a host can reach.
    fn join(&mut self, now: Instant, host: usize, transport: Transport) -> Result<()> {
        let host = &mut self.hosts[host];
        for relay in &self.relays {
            let reachable = relay.address.is_ipv4() == host.local.is_ipv4();
            if relay.transport != transport || !reachable {
                continue;
            }
            let tag = match self.known_as {
                Some(role) => known_tag(role),
                None => random_tag()?,
            };
            let reflector = Reflector::new(relay.clone(), tag, now);
            if reflector.is_ready() {
                self.found.push_back(host.found(&reflector, self.known_as));
            }
            host.reflectors.push(reflector);
        }
        Ok(())
    }

    /// Turns to TCP when it took too long to connect without.
    pub(super) fn handle_timeout(&mut self, now: Instant, connected: bool) -> Result<()> {
        match self.tcp_at {
            Some(_) if connected => self.tcp_at = Some(now + TCP_DELAY),
            Some(at) if now >= at => {
                self.tcp_at = None;
                for index in 0..self.hosts.len() {
                    self.join(now, index, Transport::Tcp)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// The connection from `local` to a relay that is reached by TCP broke.
    pub(super) fn disconnected(&mut self, now: Instant, local: SocketAddr, relay: SocketAddr) {
        let hosts = self.hosts.iter_mut().filter(|host| host.local == local);
        hosts
            .flat_map(|host| &mut host.reflectors)
            .filter(|r| (r.relay(), r.transport()) == (relay, Transport::Tcp))
            .for_each(|reflector| reflector.forgotten(now));
    }

    /// Leaves the relays that were reached from an address this device doesn't have any more.
    pub(super) fn remove_host(&mut self, local: SocketAddr) {
        self.hosts.retain(|host| host.local != local);
        self.found.retain(|found| found.local != local);
    }

    /// Whether the peer can be reached at a name with this port.
    pub(super) fn serve(&self, name: Name, port: u16) -> bool {
        let same = |relay: &Relay| (relay.number, relay.address.port()) == (name.number, port);
        // A name that is known already only comes from a peer that thinks it isn't.
        self.known_as.is_none() && self.relays.iter().any(same)
    }

    /// The next relay that has answered since the last call.
    pub(super) fn poll_found(&mut self) -> Option<FoundRelay> {
        self.found.pop_front()
    }

    /// The next hello that is due.
    pub(super) fn poll_hello(&mut self, now: Instant) -> Option<Packet> {
        self.hosts.iter_mut().find_map(|host| {
            host.reflectors.iter_mut().find_map(|reflector| {
                Some(Packet {
                    data: reflector.poll_hello(now)?,
                    source: host.local,
                    destination: reflector.relay(),
                    transport: reflector.transport(),
                })
            })
        })
    }

    pub(super) fn poll_timeout(&self) -> Option<Instant> {
        let reflectors = self.hosts.iter().flat_map(|host| &host.reflectors);
        reflectors
            .map(Reflector::poll_timeout)
            .chain(self.tcp_at)
            .min()
    }

    /// What to send for a packet of WebRTC's; `None` if there is no such way.
    pub(super) fn wrap(&self, packet: Packet) -> Option<Packet> {
        let Some(host) = self.hosts.iter().find(|h| h.stand_in == packet.source) else {
            return (!is_stand_in(packet.source)).then_some(packet);
        };
        let name = Name::of(packet.destination)?;
        let mut reflectors = host.reflectors.iter();
        let reflector = reflectors.find(|r| r.name().number == name.number)?;
        Some(Packet {
            source: host.local,
            destination: reflector.relay(),
            transport: reflector.transport(),
            data: reflector.wrap(name, &packet.data),
        })
    }

    /// Takes a packet that came in.
    pub(super) fn receive(&mut self, packet: &Packet) -> Received {
        for host in &mut self.hosts {
            if host.local != packet.destination {
                continue;
            }
            let mut reflectors = host.reflectors.iter();
            let sender = (packet.source, packet.transport);
            let Some(index) = reflectors.position(|r| (r.relay(), r.transport()) == sender) else {
                continue;
            };
            let reflector = &mut host.reflectors[index];
            let known = reflector.is_ready();
            let received = reflector.receive(&packet.data);
            let port = packet.source.port();
            if !known && reflector.is_ready() {
                self.found
                    .push_back(host.found(&host.reflectors[index], self.known_as));
            }
            return received.map_or(Received::Nothing, |(from, data)| {
                Received::Relayed(Packet {
                    source: from.address(port),
                    destination: host.stand_in,
                    transport: packet.transport,
                    data: data.to_vec(),
                })
            });
        }
        Received::Direct
    }
}

impl Host {
    fn found(&self, reflector: &Reflector, known_as: Option<Role>) -> FoundRelay {
        FoundRelay {
            local: self.local,
            stand_in: self.stand_in,
            name: reflector.name(),
            peer: known_as.map(|role| Name {
                tag: known_tag(role.peer()),
                ..reflector.name()
            }),
            port: reflector.relay().port(),
            transport: reflector.transport(),
        }
    }
}

impl FoundRelay {
    /// The address it gives this side.
    pub(super) fn describe(self) -> Option<Found> {
        let candidate = Candidate::relayed(self.stand_in, self.local, PROTOCOL).ok()?;
        // As RFC 8445 computes it, with the preferences WebRTC has for relays.
        let preference = match self.transport {
            Transport::Udp => 2_u32,
            Transport::Tcp => 1,
        };
        let number = self.name.number;
        let priority = (preference << 24) + ((65535 - u32::from(number)) << 8) + 255;
        let (name, port) = (self.peer.unwrap_or(self.name), self.port);
        let line = format!(
            "candidate:{number} 1 udp {priority} {name} {port} typ relay raddr 0.0.0.0 rport 0"
        );
        let told = match self.peer {
            None => Told::Peer(line),
            Some(peer) => {
                let line = CandidateLine::parse(&line)?.plain(peer.address(port), PROTOCOL);
                Told::Us(Candidate::from_sdp_string(&line).ok()?)
            }
        };
        Some(Found {
            local: self.local,
            candidate,
            told,
        })
    }
}

/// Whether an address stands for the relays, those from a former address included.
fn is_stand_in(address: SocketAddr) -> bool {
    matches!(address, SocketAddr::V6(v6) if v6.ip().segments()[..6] == [0x100, 0, 0, 0, 0, 0xffff])
}

/// What a side calls itself if the peer isn't told.
fn known_tag(role: Role) -> NonZeroU32 {
    match role {
        Role::Caller => NonZeroU32::MIN,
        Role::Callee => NonZeroU32::MIN.saturating_add(1),
    }
}

fn random_tag() -> Result<NonZeroU32> {
    let random = iter::repeat_with(getrandom::u32);
    let mut tags = random.filter_map(|tag| tag.map(NonZeroU32::new).transpose());
    match tags.next() {
        Some(Ok(tag)) => Ok(tag),
        _ => Err(Error::Randomness),
    }
}
