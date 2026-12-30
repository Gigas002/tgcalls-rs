//! A simulated network with two calls in it, in a time of its own.

mod helper;

use std::collections::{BTreeMap, BTreeSet};

use super::*;
use crate::audio::signals;
use crate::key::{KEY_LEN, Role};
use crate::reflector::Switchboard;
use crate::server::ServerKind;
pub(super) use helper::{Datagram, Helper};

const FRAME: Duration = Duration::from_millis(20);
pub(super) const SECOND: Duration = Duration::from_secs(1);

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
    /// It sends no sound and no reports while it is muted, as tgcalls does in some versions.
    pub(super) stops: bool,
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
            stops: false,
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
        ..Settings::default()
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
        servers: (1..=count).map(server).collect(),
        ..Settings::default()
    }
}

fn is_tcp(server: &Server) -> bool {
    matches!(server.kind, ServerKind::Reflector { tcp: true, .. })
}

enum Mail {
    Signaling(Vec<u8>),
    Packet(Packet),
}

/// What a narrow link holds back; what is more gets lost.
const QUEUE: Duration = Duration::from_millis(500);
/// What IPv4 and UDP put before each datagram.
const DATAGRAM_HEADERS: usize = 28;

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
    /// How many packets in a hundred get lost, and how many signaling packets.
    pub(super) loss: u64,
    pub(super) signaling_loss: u64,
    pub(super) cut: bool,
    /// How many packets of each side get lost before the first gets through.
    pub(super) lost_first: [usize; 2],
    /// How many bits each side has sent.
    pub(super) bits: [u32; 2],
    /// How many bits per second each side can send, if there is a limit.
    pub(super) bandwidth: Option<u32>,
    /// When the link of each side has sent what it holds back.
    free: [Instant; 2],
    /// Nothing gets through from one side straight to the other.
    pub(super) walled: bool,
    /// Only TCP gets through.
    pub(super) no_datagrams: bool,
    pub(super) relays: Vec<(Server, Switchboard)>,
    helper: Helper,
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
            signaling_loss: 0,
            cut: false,
            lost_first: [0; 2],
            bits: [0; 2],
            bandwidth: None,
            free: [now; 2],
            walled: false,
            no_datagrams: false,
            relays: settings.servers.iter().map(relay).collect(),
            helper: Helper::new(now),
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

    /// Whether something is among this many in a hundred.
    fn chance(&mut self, percent: u64) -> bool {
        self.random ^= self.random << 13;
        self.random ^= self.random >> 7;
        self.random ^= self.random << 17;
        self.random % 100 < percent
    }

    fn lost(&mut self) -> bool {
        self.chance(self.loss) || self.cut
    }

    /// Whether it is one of a side's first packets, which don't get through.
    fn too_soon(&mut self, side: usize) -> bool {
        let left = &mut self.lost_first[side];
        let lost = *left > 0;
        *left = left.saturating_sub(1);
        lost
    }

    /// How long a packet of a side waits for its link; `None` if it doesn't get in.
    fn wait(&mut self, side: usize, packet: &Packet) -> Option<Duration> {
        let bits = (packet.data.len() + DATAGRAM_HEADERS) as u32 * 8;
        self.bits[side] += bits;
        let Some(bandwidth) = self.bandwidth else {
            return Some(Duration::ZERO);
        };
        let free = self.free[side].max(self.now) + SECOND * bits / bandwidth;
        let wait = free - self.now;
        (wait <= QUEUE).then(|| {
            self.free[side] = free;
            wait
        })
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
            } else if Helper::is_at(destination) {
                let datagram = (source, destination, data);
                on_the_way.extend(self.helper.receive(self.now, &datagram));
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
    ) -> Option<Datagram> {
        let (server, switchboard) = self.relays.iter_mut().find(|(server, _)| {
            is_tcp(server) == tcp && server.addresses().any(|address| address == relay)
        })?;
        let (destination, data) = switchboard.receive(source, data)?;
        let same = |address: &SocketAddr| address.is_ipv4() == destination.is_ipv4();
        let source = server.addresses().find(same)?;
        Some((source, destination, data))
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
                    if !self.chance(self.signaling_loss) {
                        self.send(self.signaling_delay, 1 - side, Mail::Signaling(data));
                    }
                }
                Output::Packet(packet) => {
                    let sender = &self.sides[side];
                    // RTP and RTCP, by RFC 7983.
                    let media = matches!(packet.data.first(), Some(128..=191));
                    if media && sender.stops && sender.call.media.muted {
                        continue;
                    }
                    let lost = self.too_soon(side) || self.lost();
                    let Some(wait) = self.wait(side, &packet).filter(|_| !lost) else {
                        continue;
                    };
                    for (to, packet) in self.route(side, packet) {
                        self.send(wait + self.delay, to, Mail::Packet(packet));
                    }
                }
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

    /// How long the last packet of a side waits for its link.
    pub(super) fn waiting(&self, side: usize) -> Duration {
        self.free[side].saturating_duration_since(self.now)
    }

    /// How many frames each side had to make up.
    pub(super) fn concealed(&self) -> [u64; 2] {
        let stats = |side: &Side| side.call.hearing_stats().concealed;
        [stats(&self.sides[0]), stats(&self.sides[1])]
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

/// With the help of a STUN server, or also of a TURN server.
pub(super) fn helped(turn: bool) -> Settings {
    let credentials = turn.then(Helper::credentials);
    Settings {
        peer_to_peer: true,
        servers: vec![Helper::describe(!turn, credentials)],
        ..Settings::default()
    }
}
