//! The ways through Telegram's relays. To WebRTC they look like one more address of this
//! device, a stand-in, from which it reaches every name of the peer: if each relay had one,
//! it would also try all the pairs of different relays, and those lead nowhere.

use std::collections::VecDeque;
use std::iter;
use std::net::{Ipv6Addr, SocketAddr};
use std::num::NonZeroU32;
use std::time::Instant;

use str0m::net::Protocol;

use super::Packet;
use crate::reflector::{Name, Reflector, Relay};
use crate::{Error, Result};

#[cfg(test)]
mod tests;

/// What these ways are to WebRTC, which pairs only addresses of the same protocol: names can't
/// be reached from the device's own addresses.
pub(super) const PROTOCOL: Protocol = Protocol::SslTcp;

/// All relays of a call, from all addresses of this device.
#[derive(Debug)]
pub(super) struct Relays {
    relays: Vec<Relay>,
    hosts: Vec<Host>,
    /// How many hosts there have been.
    counted: u16,
    found: VecDeque<Found>,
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
pub(super) struct Found {
    /// The address of this device.
    pub(super) local: SocketAddr,
    /// What stands for it and all its relays.
    pub(super) stand_in: SocketAddr,
    /// What this side is called there.
    pub(super) name: Name,
    /// The relay's port, which belongs to the name.
    pub(super) port: u16,
}

/// What a packet that came in is.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Received {
    /// It didn't come from a relay.
    Direct,
    /// It is the relay's own, or of no use.
    Nothing,
    /// The peer sent this through a relay.
    Relayed(Packet),
}

impl Relays {
    pub(super) fn new(relays: Vec<Relay>) -> Self {
        Self {
            relays,
            hosts: Vec::new(),
            counted: 0,
            found: VecDeque::new(),
        }
    }

    /// Goes to the relays from another address of this device.
    pub(super) fn add_host(&mut self, now: Instant, local: SocketAddr) -> Result<()> {
        let reachable = |relay: &&Relay| relay.address.is_ipv4() == local.is_ipv4();
        let reflectors: Vec<Reflector> = self
            .relays
            .iter()
            .filter(reachable)
            .map(|relay| Ok(Reflector::new(relay.clone(), random_tag()?, now)))
            .collect::<Result<_>>()?;
        if !reflectors.is_empty() {
            self.counted = self.counted.wrapping_add(1);
            // Like a name's address, but with the number of no relay.
            let ip = Ipv6Addr::new(0x100, 0, 0, 0, 0, 0xffff, 0, self.counted);
            self.hosts.push(Host {
                local,
                stand_in: (ip, 1).into(),
                reflectors,
            });
        }
        Ok(())
    }

    /// Leaves the relays that were reached from an address this device doesn't have any more.
    pub(super) fn remove_host(&mut self, local: SocketAddr) {
        self.hosts.retain(|host| host.local != local);
        self.found.retain(|found| found.local != local);
    }

    /// Whether the peer can be reached at a name with this port.
    pub(super) fn serve(&self, name: Name, port: u16) -> bool {
        let same = |relay: &Relay| (relay.number, relay.address.port()) == (name.number, port);
        self.relays.iter().any(same)
    }

    /// The next relay that has answered since the last call.
    pub(super) fn poll_found(&mut self) -> Option<Found> {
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
                })
            })
        })
    }

    pub(super) fn poll_timeout(&self) -> Option<Instant> {
        let reflectors = self.hosts.iter().flat_map(|host| &host.reflectors);
        reflectors.map(Reflector::poll_timeout).min()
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
            data: reflector.wrap(name, &packet.data),
        })
    }

    /// Takes a packet that came in.
    pub(super) fn receive(&mut self, packet: &Packet) -> Received {
        for host in &mut self.hosts {
            if host.local != packet.destination {
                continue;
            }
            let mut reflectors = host.reflectors.iter_mut();
            let Some(reflector) = reflectors.find(|r| r.relay() == packet.source) else {
                continue;
            };
            let known = reflector.is_ready();
            let received = reflector.receive(&packet.data);
            let port = packet.source.port();
            if !known && reflector.is_ready() {
                self.found.push_back(Found {
                    local: host.local,
                    stand_in: host.stand_in,
                    name: reflector.name(),
                    port,
                });
            }
            return received.map_or(Received::Nothing, |(from, data)| {
                Received::Relayed(Packet {
                    source: from.address(port),
                    destination: host.stand_in,
                    data: data.to_vec(),
                })
            });
        }
        Received::Direct
    }
}

/// Whether an address stands for the relays, those from a former address included.
fn is_stand_in(address: SocketAddr) -> bool {
    matches!(address, SocketAddr::V6(v6) if v6.ip().segments()[..6] == [0x100, 0, 0, 0, 0, 0xffff])
}

fn random_tag() -> Result<NonZeroU32> {
    let random = iter::repeat_with(getrandom::u32);
    let mut tags = random.filter_map(|tag| tag.map(NonZeroU32::new).transpose());
    match tags.next() {
        Some(Ok(tag)) => Ok(tag),
        _ => Err(Error::Randomness),
    }
}
