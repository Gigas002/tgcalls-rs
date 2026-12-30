//! The ways through TURN servers. Each gives this device an address of its own, and passes on
//! what comes to it and goes out from it.

use std::collections::VecDeque;
use std::net::{IpAddr, SocketAddr};
use std::time::{Duration, Instant};
use std::{fmt, iter};

use turn_client_proto::api::{TurnConfig, TurnEvent, TurnPollRet, TurnRecvRet};
use turn_client_proto::prelude::*;
use turn_client_proto::stun::agent::Transmit;
use turn_client_proto::types::{Instant as Tick, TransportType, TurnCredentials};
use turn_client_proto::udp::TurnClientUdp;

use super::super::is_check;
use super::{Packet, Received};
use crate::reflector::{Name, Transport};
use crate::server::Credentials;

#[cfg(test)]
mod tests;

const UDP: TransportType = TransportType::Udp;
/// How long to leave a server alone that refused or didn't answer.
const RETRY_INTERVAL: Duration = Duration::from_secs(10);
/// How long a client waits from one request to the next.
const PACE: Duration = Duration::from_millis(50);
/// How soon and how late to look after a client that says when it wants to be. It can fail
/// without saying so until it is looked after again.
const WAIT: [Duration; 2] = [Duration::from_millis(10), Duration::from_secs(10)];
/// The most packets that wait until a server agrees to pass them on.
const MAX_HELD: usize = 16;

/// The addresses at the TURN servers of a call, from all addresses of this device.
#[derive(Debug)]
pub(super) struct Allocations {
    servers: Vec<(SocketAddr, Credentials)>,
    clock: Clock,
    allocations: Vec<Allocation>,
    connected: bool,
    changes: VecDeque<Change>,
}

/// Something that happened to an address at a server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Change {
    /// The address `local` of this device has got one.
    Found {
        local: SocketAddr,
        relayed: SocketAddr,
    },
    /// This one is of no use any more.
    Lost(SocketAddr),
}

/// An address of this device, and a server that is asked to give it another.
struct Allocation {
    local: SocketAddr,
    server: SocketAddr,
    credentials: Credentials,
    /// What speaks with the server; none until it is time to try again.
    client: Option<Box<TurnClientUdp>>,
    /// When to look after the client, or to try again.
    next: Instant,
    /// The address at the server.
    relayed: Option<SocketAddr>,
    /// The peer's addresses the server has been asked about: whether it lets them in, and
    /// whether it carries what goes to them with less around it.
    asked: Vec<IpAddr>,
    channels: Vec<SocketAddr>,
    /// The last packet to each address the server doesn't let in yet.
    held: Vec<Packet>,
}

/// Turns time into what the clients count in.
#[derive(Debug, Clone, Copy)]
struct Clock(Instant);

impl Allocations {
    pub(super) fn new(now: Instant, servers: Vec<(SocketAddr, Credentials)>) -> Self {
        Self {
            servers,
            clock: Clock(now),
            allocations: Vec::new(),
            connected: false,
            changes: VecDeque::new(),
        }
    }

    pub(super) fn add_host(&mut self, now: Instant, local: SocketAddr) {
        let servers = self.servers.iter();
        let reachable = servers.filter(|(server, _)| server.is_ipv4() == local.is_ipv4());
        self.allocations
            .extend(reachable.map(|(server, credentials)| Allocation {
                local,
                server: *server,
                credentials: credentials.clone(),
                client: None,
                next: now,
                relayed: None,
                asked: Vec::new(),
                channels: Vec::new(),
                held: Vec::new(),
            }));
    }

    /// Forgets the addresses that `local` has got.
    pub(super) fn remove_host(&mut self, local: SocketAddr) {
        let relayed = |a: &Allocation| a.relayed.filter(|_| a.local == local);
        let lost: Vec<_> = self.allocations.iter().filter_map(relayed).collect();
        self.allocations.retain(|a| a.local != local);
        self.changes.retain(|change| match change {
            Change::Found { relayed, .. } | Change::Lost(relayed) => !lost.contains(relayed),
        });
    }

    /// While there is a connection no server is asked again that failed.
    pub(super) fn set_connected(&mut self, connected: bool) {
        self.connected = connected;
    }

    /// The next thing that happened.
    pub(super) fn poll_change(&mut self) -> Option<Change> {
        self.changes.pop_front()
    }

    pub(super) fn poll_timeout(&self) -> Option<Instant> {
        let waiting = |a: &&Allocation| a.client.is_some() || !self.connected;
        self.allocations
            .iter()
            .filter(waiting)
            .map(|a| a.next)
            .min()
    }

    /// The next packet to a server that is due.
    pub(super) fn poll_packet(&mut self, now: Instant) -> Option<Packet> {
        let (clock, connected) = (self.clock, self.connected);
        self.allocations
            .iter_mut()
            .filter(|a| a.next <= now && (a.client.is_some() || !connected))
            .find_map(|a| a.poll_packet(clock, now, &mut self.changes))
    }

    /// Gives all addresses back: the packets that do it.
    pub(super) fn end(&mut self, now: Instant) -> Vec<Packet> {
        let clock = self.clock;
        let allocations = self.allocations.iter_mut();
        allocations.filter_map(|a| a.end(clock, now)).collect()
    }

    /// Whether this is an address at a server.
    pub(super) fn contain(&self, address: SocketAddr) -> bool {
        self.allocations.iter().any(|a| a.relayed == Some(address))
    }

    /// What to send for a packet of WebRTC's from one of the addresses at the servers; `None`
    /// if it has to wait for the server.
    pub(super) fn wrap(&mut self, now: Instant, packet: Packet) -> Option<Packet> {
        let clock = self.clock;
        let mut allocations = self.allocations.iter_mut();
        let from = allocations.find(|a| a.relayed == Some(packet.source))?;
        from.wrap(clock, now, packet)
    }

    /// Takes a packet that came in.
    pub(super) fn receive(&mut self, now: Instant, packet: &Packet) -> Received {
        let ends = (packet.destination, packet.source, packet.transport);
        let mut allocations = self.allocations.iter_mut();
        let allocation = allocations.find(|a| (a.local, a.server, Transport::Udp) == ends);
        match allocation {
            Some(to) => to.receive(self.clock, now, packet, &mut self.changes),
            None => Received::Direct,
        }
    }
}

impl Allocation {
    fn poll_packet(
        &mut self,
        clock: Clock,
        now: Instant,
        changes: &mut VecDeque<Change>,
    ) -> Option<Packet> {
        let (local, server, credentials) = (self.local, self.server, &self.credentials);
        self.client.get_or_insert_with(|| {
            let credentials = TurnCredentials::new(&credentials.username, &credentials.password);
            let config = TurnConfig::new(credentials);
            Box::new(TurnClientUdp::allocate(local, server, config))
        });
        loop {
            let client = self.client.as_mut()?;
            if let Some(transmit) = client.poll_transmit(clock.tick(now)) {
                return Some(self.packet(transmit.data.to_vec()));
            }
            let let_in = |held: &Packet| client.have_permission(UDP, held.destination.ip());
            if let Some(index) = self.held.iter().position(let_in) {
                let packet = self.held.swap_remove(index);
                return self.wrap(clock, now, packet);
            }
            let polled = client.poll(clock.tick(now));
            if self.take_events(changes) {
                continue;
            }
            self.next = match polled {
                TurnPollRet::WaitUntil(tick) => {
                    let [soonest, latest] = WAIT;
                    clock.time(tick).clamp(now + soonest, now + latest)
                }
                TurnPollRet::Closed => {
                    tracing::debug!("a TURN server is of no use");
                    self.client = None;
                    self.asked.clear();
                    self.channels.clear();
                    self.held.clear();
                    changes.extend(self.relayed.take().map(Change::Lost));
                    now + RETRY_INTERVAL
                }
                // They are about TCP, which nobody asked for.
                TurnPollRet::AllocateTcpSocket { .. } | TurnPollRet::TcpClose { .. } => {
                    now + WAIT[0]
                }
            };
            return None;
        }
    }

    fn end(&mut self, clock: Clock, now: Instant) -> Option<Packet> {
        self.relayed.take()?;
        let mut client = self.client.take()?;
        let mut tick = clock.tick(now);
        client.delete(tick).ok()?;
        // It comes after all that is waiting, and there is no time left to keep the distance.
        let requests = iter::from_fn(|| {
            tick += PACE;
            client.poll_transmit(tick)
        });
        let transmit = requests.take(MAX_HELD).last()?;
        Some(self.packet(transmit.data.to_vec()))
    }

    /// Takes what happened to the client; whether something did.
    fn take_events(&mut self, changes: &mut VecDeque<Change>) -> bool {
        let Some(client) = &mut self.client else {
            return false;
        };
        let mut any = false;
        while let Some(event) = client.poll_event() {
            any = true;
            match event {
                // An address that stands for a name is only made here.
                TurnEvent::AllocationCreated(UDP, relayed) if Name::of(relayed).is_none() => {
                    self.relayed = Some(relayed);
                    changes.push_back(Change::Found {
                        local: self.local,
                        relayed,
                    });
                }
                TurnEvent::PermissionCreated(_, ip) | TurnEvent::PermissionCreateFailed(_, ip) => {
                    self.asked.retain(|asked| *asked != ip);
                }
                // Without a channel packets are only longer: that is no reason to ask again.
                _ => {}
            }
        }
        any
    }

    fn wrap(&mut self, clock: Clock, now: Instant, packet: Packet) -> Option<Packet> {
        let client = self.client.as_mut()?;
        let (peer, tick) = (packet.destination, clock.tick(now));
        if !client.have_permission(UDP, peer.ip()) {
            if !self.asked.contains(&peer.ip()) {
                client.create_permission(UDP, peer.ip(), tick).ok()?;
                self.asked.push(peer.ip());
                self.next = now;
            }
            self.held.retain(|held| held.destination != peer);
            if self.held.len() < MAX_HELD {
                self.held.push(packet);
            }
            return None;
        }
        // Checks go to every address of the peer, the rest only to the best of them.
        if !is_check(&packet.data) && !self.channels.contains(&peer) {
            self.channels.push(peer);
            if client.bind_channel(UDP, peer, tick).is_ok() {
                self.next = now;
            }
        }
        let sent = client.send_to(UDP, peer, packet.data, tick).ok()??;
        Some(self.packet(sent.data.build()))
    }

    fn receive(
        &mut self,
        clock: Clock,
        now: Instant,
        packet: &Packet,
        changes: &mut VecDeque<Change>,
    ) -> Received {
        let Some(client) = &mut self.client else {
            return Received::Nothing;
        };
        let transmit = Transmit::new(&packet.data[..], UDP, packet.source, packet.destination);
        match client.recv(transmit, clock.tick(now)) {
            TurnRecvRet::PeerData(data) => match self.relayed {
                Some(relayed) if Name::of(data.peer).is_none() => Received::Relayed(Packet {
                    source: data.peer,
                    destination: relayed,
                    transport: Transport::Udp,
                    data: data.data().to_vec(),
                }),
                _ => Received::Nothing,
            },
            // What the client ignores is of no use to WebRTC either.
            _ => {
                self.take_events(changes);
                self.next = now;
                Received::Nothing
            }
        }
    }

    /// A packet to the server.
    fn packet(&self, data: Vec<u8>) -> Packet {
        Packet {
            source: self.local,
            destination: self.server,
            transport: Transport::Udp,
            data,
        }
    }
}

/// Without the credentials, which the client has as well.
impl fmt::Debug for Allocation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Allocation")
            .field("local", &self.local)
            .field("server", &self.server)
            .field("relayed", &self.relayed)
            .finish_non_exhaustive()
    }
}

impl Clock {
    fn tick(self, now: Instant) -> Tick {
        Tick::ZERO + now.saturating_duration_since(self.0)
    }

    fn time(self, tick: Tick) -> Instant {
        self.0 + (tick - Tick::ZERO)
    }
}
