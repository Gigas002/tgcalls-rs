//! A simulated network with two calls in it, in a time of its own.

use std::collections::{BTreeMap, BTreeSet};
use std::net::IpAddr;

use turn_server_proto::api::TurnServerApi;
use turn_server_proto::server::TurnServer;
use turn_server_proto::types::prelude::DelayedTransmitBuild;
use turn_server_proto::types::{Instant as ServerInstant, TransportType};

use super::*;
use crate::audio::signals;
use crate::key::KEY_LEN;
use crate::reflector::Switchboard;
use crate::server::ServerKind;

const FRAME: Duration = Duration::from_millis(20);
pub(super) const SECOND: Duration = Duration::from_secs(1);
/// Where the STUN and TURN server is.
const HELPER: [u8; 4] = [192, 0, 2, 200];

/// One device of a call, and what its user sees.
pub(super) struct Side {
    pub(super) call: Call,
    pub(super) address: SocketAddr,
    /// What a router puts in its place, if there is one. It lets in only what comes from where
    /// something was sent to.
    outside: Option<SocketAddr>,
    timeout: Instant,
    events: Vec<Event>,
    /// The loudest sample of each of the last frames, over a syllable.
    pub(super) levels: VecDeque<i16>,
    recorded: usize,
    /// When its user heard something first.
    pub(super) heard: Option<Instant>,
}

impl Side {
    fn new(role: Role, settings: &Settings, now: Instant) -> Self {
        let call = Call::new(&key(role), settings, now).unwrap();
        let last = match role {
            Role::Caller => 1,
            Role::Callee => 2,
        };
        Self {
            call,
            address: SocketAddr::from(([10, 0, 0, last], 4000)),
            outside: None,
            timeout: now,
            events: Vec::new(),
            levels: VecDeque::new(),
            recorded: 0,
            heard: None,
        }
    }

    /// How others see it.
    fn seen_as(&self) -> SocketAddr {
        self.outside.unwrap_or(self.address)
    }

    fn record(&mut self) -> Vec<i16> {
        let from = self.recorded;
        self.recorded += FRAME_LEN;
        (from..self.recorded).map(signals::voice).collect()
    }

    fn listen(&mut self, now: Instant) {
        let heard = self.call.receive_audio().map(i16::saturating_abs);
        let level = heard.into_iter().max().unwrap();
        self.levels.push_back(level);
        if self.levels.len() > 13 {
            self.levels.pop_front();
        }
        if level > 1000 {
            self.heard.get_or_insert(now);
        }
    }

    fn level(&self) -> i16 {
        self.levels.iter().copied().max().unwrap_or(0)
    }

    pub(super) fn states(&self) -> Vec<State> {
        let state = |event: &Event| match event {
            Event::State(state) => Some(*state),
            Event::PeerMedia(_) => None,
        };
        self.events.iter().filter_map(state).collect()
    }

    pub(super) fn peer_media(&self) -> Option<MediaState> {
        let media = |event: &Event| match event {
            Event::PeerMedia(media) => Some(*media),
            Event::State(_) => None,
        };
        self.events.iter().rev().find_map(media)
    }
}

pub(super) fn key(role: Role) -> CallKey {
    CallKey::new(&[7; KEY_LEN], role).unwrap()
}

/// Straight to the peer, without any server.
pub(super) fn direct() -> Settings {
    Settings {
        peer_to_peer: true,
        servers: Vec::new(),
    }
}

/// Through any of this many relays.
pub(super) fn relayed(count: u8) -> Settings {
    let server = |n| Server {
        id: i64::from(n) * 1000,
        ipv4: Some([192, 0, 2, n].into()),
        ipv6: Some([0x2001, 0xdb8, 0, 0, 0, 0, 0, n.into()].into()),
        port: 598,
        kind: ServerKind::Reflector {
            peer_tag: [n; 16],
            tcp: false,
        },
    };
    Settings {
        peer_to_peer: false,
        servers: (1..=count).map(server).collect(),
    }
}

fn is_tcp(server: &Server) -> bool {
    matches!(server.kind, ServerKind::Reflector { tcp: true, .. })
}

enum Mail {
    Signaling(Vec<u8>),
    Packet(Packet),
}

/// Two calls and the network between them, in a time of its own.
pub(super) struct World {
    pub(super) now: Instant,
    pub(super) sides: [Side; 2],
    /// What is on the way: when it arrives and in which order it was sent, to whom.
    mail: BTreeMap<(Instant, u64), (usize, Mail)>,
    sent: u64,
    next_frame: Instant,
    pub(super) delay: Duration,
    signaling_delay: Duration,
    /// How many packets in a hundred get lost.
    pub(super) loss: u64,
    pub(super) cut: bool,
    /// Nothing gets through from one side straight to the other.
    pub(super) walled: bool,
    /// Only TCP gets through.
    pub(super) no_datagrams: bool,
    pub(super) relays: Vec<(Server, Switchboard)>,
    helper: TurnServer,
    /// Whom each side has sent something.
    known: BTreeSet<(usize, SocketAddr)>,
    /// How many packets went straight to the other side, and through relays.
    pub(super) ways: [usize; 2],
    random: u64,
    pub(super) inputs: usize,
}

impl World {
    /// Two calls that don't know their addresses yet.
    pub(super) fn new(settings: &Settings) -> Self {
        let now = Instant::now();
        let relay = |server: &Server| (server.clone(), Switchboard::default());
        let mut world = Self {
            now,
            sides: [Role::Caller, Role::Callee].map(|role| Side::new(role, settings, now)),
            mail: BTreeMap::new(),
            sent: 0,
            next_frame: now,
            delay: Duration::from_millis(30),
            signaling_delay: Duration::from_millis(100),
            loss: 0,
            cut: false,
            walled: false,
            no_datagrams: false,
            relays: settings.servers.iter().map(relay).collect(),
            helper: TurnServer::new(TransportType::Udp, (HELPER, 3478).into(), "here".into()),
            known: BTreeSet::new(),
            ways: [0; 2],
            random: 0x9e37_79b9_7f4a_7c15,
            inputs: 0,
        };
        world.collect(0);
        world.collect(1);
        world
    }

    /// Two calls that do.
    pub(super) fn with_hosts() -> Self {
        Self::with(&direct())
    }

    /// Two calls that do and may use this.
    pub(super) fn with(settings: &Settings) -> Self {
        let mut world = Self::new(settings);
        world.add_host(0);
        world.add_host(1);
        world
    }

    pub(super) fn add_host(&mut self, side: usize) {
        let address = self.sides[side].address;
        self.sides[side].call.add_host(self.now, address).unwrap();
        self.collect(side);
    }

    /// Gives a side another address in place of the one it had.
    pub(super) fn move_host(&mut self, side: usize, address: SocketAddr) {
        let old = std::mem::replace(&mut self.sides[side].address, address);
        self.sides[side].call.remove_host(old);
        self.add_host(side);
    }

    fn lost(&mut self) -> bool {
        self.random ^= self.random << 13;
        self.random ^= self.random >> 7;
        self.random ^= self.random << 17;
        self.cut || self.random % 100 < self.loss
    }

    /// Whom a packet of a side reaches, and how it looks there.
    fn route(&mut self, side: usize, packet: Packet) -> Vec<(usize, Packet)> {
        let tcp = packet.transport == Transport::Tcp;
        if self.no_datagrams && !tcp || packet.source != self.sides[side].address {
            return Vec::new();
        }
        self.known.insert((side, packet.destination));
        let mut reached = Vec::new();
        let source = self.sides[side].seen_as();
        let mut on_the_way = vec![(source, packet.destination, packet.data)];
        while let Some((source, destination, data)) = on_the_way.pop() {
            let mut sides = self.sides.iter();
            if let Some(to) = sides.position(|side| side.seen_as() == destination) {
                let straight = source == self.sides[side].seen_as();
                self.ways[usize::from(!straight)] += 1;
                let hidden = self.sides[to].outside.is_some();
                let let_in = !hidden || self.known.contains(&(to, source));
                if let_in && !(straight && self.walled) {
                    let packet = Packet {
                        source,
                        destination: self.sides[to].address,
                        transport: packet.transport,
                        data,
                    };
                    reached.push((to, packet));
                }
            } else if destination.ip() == IpAddr::from(HELPER) {
                on_the_way.extend(self.ask_helper(source, destination, &data));
            } else {
                on_the_way.extend(self.ask_relay(tcp, source, destination, &data));
            }
        }
        reached
    }

    /// What a relay sends for a packet.
    fn ask_relay(
        &mut self,
        tcp: bool,
        source: SocketAddr,
        relay: SocketAddr,
        data: &[u8],
    ) -> Option<(SocketAddr, SocketAddr, Vec<u8>)> {
        let (server, switchboard) = self.relays.iter_mut().find(|(server, _)| {
            is_tcp(server) == tcp && server.addresses().any(|address| address == relay)
        })?;
        let (destination, data) = switchboard.receive(source, data)?;
        let same = |address: &SocketAddr| address.is_ipv4() == destination.is_ipv4();
        let source = server.addresses().find(same)?;
        Some((source, destination, data))
    }

    /// What the STUN and TURN server sends for a packet.
    fn ask_helper(
        &mut self,
        source: SocketAddr,
        destination: SocketAddr,
        data: &[u8],
    ) -> Vec<(SocketAddr, SocketAddr, Vec<u8>)> {
        let now = ServerInstant::from_std(self.now);
        let received = turn_server_proto::stun::agent::Transmit::new(
            data,
            TransportType::Udp,
            source,
            destination,
        );
        let answer = self.helper.recv(received, now);
        let mut sent: Vec<_> = answer
            .map(|answer| {
                // turn-server-proto 0.8 sends the answer to a STUN question to itself.
                let to = Some(answer.to).filter(|to| *to != destination);
                (answer.from, to.unwrap_or(source), answer.data.build())
            })
            .into_iter()
            .collect();
        while let Some(more) = self.helper.poll_transmit(now) {
            sent.push((more.from, more.to, more.data));
        }
        sent
    }

    /// Takes everything a side has to say.
    pub(super) fn collect(&mut self, side: usize) {
        self.inputs += 1;
        loop {
            match self.sides[side].call.poll(self.now) {
                Output::Timeout(at) => {
                    self.sides[side].timeout = at;
                    return;
                }
                Output::Event(event) => self.sides[side].events.push(event),
                Output::Signaling(data) => {
                    self.send(self.signaling_delay, 1 - side, Mail::Signaling(data));
                }
                Output::Packet(packet) if !self.lost() => {
                    for (to, packet) in self.route(side, packet) {
                        self.send(self.delay, to, Mail::Packet(packet));
                    }
                }
                Output::Packet(_) => {}
            }
        }
    }

    fn send(&mut self, delay: Duration, to: usize, mail: Mail) {
        self.sent += 1;
        self.mail.insert((self.now + delay, self.sent), (to, mail));
    }

    pub(super) fn run(&mut self, time: Duration) {
        let end = self.now + time;
        loop {
            let timeouts = self.sides.iter().map(|side| side.timeout);
            let arrival = self.mail.keys().next().map(|(at, _)| *at);
            let next = timeouts
                .chain(arrival)
                .chain([self.next_frame])
                .min()
                .unwrap();
            if next > end {
                self.now = end;
                return;
            }
            self.now = self.now.max(next);
            self.step();
        }
    }

    fn step(&mut self) {
        let now = self.now;
        while let Some(entry) = self.mail.first_entry() {
            if entry.key().0 > now {
                break;
            }
            let (to, mail) = entry.remove();
            match mail {
                Mail::Signaling(data) => self.sides[to].call.receive_signaling(now, &data),
                Mail::Packet(packet) => self.sides[to].call.receive_packet(now, &packet),
            }
            self.collect(to);
        }
        for side in 0..2 {
            if self.sides[side].timeout <= now {
                self.sides[side].call.handle_timeout(now);
                self.collect(side);
            }
        }
        if self.next_frame <= now {
            self.next_frame += FRAME;
            for side in 0..2 {
                let frame = self.sides[side].record();
                self.sides[side].call.send_audio(now, &frame).unwrap();
                self.collect(side);
                self.sides[side].listen(now);
            }
        }
    }

    pub(super) fn levels(&self) -> [i16; 2] {
        [self.sides[0].level(), self.sides[1].level()]
    }

    pub(super) fn both_hear(&self) -> bool {
        self.levels().iter().all(|level| *level > 5000)
    }

    pub(super) fn states(&self) -> [Vec<State>; 2] {
        [self.sides[0].states(), self.sides[1].states()]
    }
}

/// Both sides behind routers of their own, and what the servers say.
pub(super) fn hidden(settings: &Settings) -> World {
    let mut world = World::new(settings);
    for side in 0..2 {
        let last = side as u8 + 1;
        world.sides[side].address = ([192, 168, 0, 2], 4000).into();
        world.sides[side].outside = Some(([203, 0, 113, last], 61_000).into());
        world.add_host(side);
    }
    world
}

pub(super) fn helped(kind: ServerKind) -> Settings {
    Settings {
        peer_to_peer: true,
        servers: vec![Server {
            id: 9,
            ipv4: Some(HELPER.into()),
            ipv6: None,
            port: 3478,
            kind,
        }],
    }
}
