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
const SECOND: Duration = Duration::from_secs(1);
/// Where the STUN and TURN server is.
const HELPER: [u8; 4] = [192, 0, 2, 200];

/// One device of a call, and what its user sees.
struct Side {
    call: Call,
    address: SocketAddr,
    /// What a router puts in its place, if there is one. It lets in only what comes from where
    /// something was sent to.
    outside: Option<SocketAddr>,
    timeout: Instant,
    events: Vec<Event>,
    /// The loudest sample of each of the last frames, over a syllable.
    levels: VecDeque<i16>,
    recorded: usize,
    /// When its user heard something first.
    heard: Option<Instant>,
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

    fn states(&self) -> Vec<State> {
        let state = |event: &Event| match event {
            Event::State(state) => Some(*state),
            Event::PeerMedia(_) => None,
        };
        self.events.iter().filter_map(state).collect()
    }

    fn peer_media(&self) -> Option<MediaState> {
        let media = |event: &Event| match event {
            Event::PeerMedia(media) => Some(*media),
            Event::State(_) => None,
        };
        self.events.iter().rev().find_map(media)
    }
}

fn key(role: Role) -> CallKey {
    CallKey::new(&[7; KEY_LEN], role).unwrap()
}

/// Straight to the peer, without any server.
fn direct() -> Settings {
    Settings {
        peer_to_peer: true,
        servers: Vec::new(),
    }
}

/// Through any of this many relays.
fn relayed(count: u8) -> Settings {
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
struct World {
    now: Instant,
    sides: [Side; 2],
    /// What is on the way: when it arrives and in which order it was sent, to whom.
    mail: BTreeMap<(Instant, u64), (usize, Mail)>,
    sent: u64,
    next_frame: Instant,
    delay: Duration,
    signaling_delay: Duration,
    /// How many packets in a hundred get lost.
    loss: u64,
    cut: bool,
    /// Nothing gets through from one side straight to the other.
    walled: bool,
    /// Only TCP gets through.
    no_datagrams: bool,
    relays: Vec<(Server, Switchboard)>,
    helper: TurnServer,
    /// Whom each side has sent something.
    known: BTreeSet<(usize, SocketAddr)>,
    /// How many packets went straight to the other side, and through relays.
    ways: [usize; 2],
    random: u64,
    inputs: usize,
}

impl World {
    /// Two calls that don't know their addresses yet.
    fn new(settings: &Settings) -> Self {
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
    fn with_hosts() -> Self {
        Self::with(&direct())
    }

    /// Two calls that do and may use this.
    fn with(settings: &Settings) -> Self {
        let mut world = Self::new(settings);
        world.add_host(0);
        world.add_host(1);
        world
    }

    fn add_host(&mut self, side: usize) {
        let address = self.sides[side].address;
        self.sides[side].call.add_host(self.now, address).unwrap();
        self.collect(side);
    }

    /// Gives a side another address in place of the one it had.
    fn move_host(&mut self, side: usize, address: SocketAddr) {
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
    fn collect(&mut self, side: usize) {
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

    fn run(&mut self, time: Duration) {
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

    fn levels(&self) -> [i16; 2] {
        [self.sides[0].level(), self.sides[1].level()]
    }

    fn both_hear(&self) -> bool {
        self.levels().iter().all(|level| *level > 5000)
    }

    fn states(&self) -> [Vec<State>; 2] {
        [self.sides[0].states(), self.sides[1].states()]
    }
}

#[test]
fn two_peers_hear_each_other() {
    let mut world = World::with_hosts();
    assert_eq!(world.sides[0].call.state(), State::Connecting);
    world.run(SECOND * 5);
    assert!(world.both_hear(), "{:?}", world.levels());
    assert_eq!(world.states(), [[State::Connected], [State::Connected]]);
    for side in &world.sides {
        let stats = side.call.hearing_stats();
        assert!(stats.played > 150, "{stats:?}");
        assert_eq!((stats.recovered, stats.late), (0, 0), "{stats:?}");
    }
}

#[test]
fn a_call_waits_and_does_not_spin() {
    let mut world = World::with_hosts();
    world.run(SECOND * 5);
    world.inputs = 0;
    world.run(SECOND * 10);
    // 500 frames each way are recorded and received; the rest is reports and checks.
    assert!(world.inputs < 4000, "{}", world.inputs);
}

#[test]
fn sound_survives_a_bad_network() {
    let mut world = World::with_hosts();
    world.loss = 10;
    world.delay = Duration::from_millis(200);
    world.run(SECOND * 20);
    assert_eq!(world.states(), [[State::Connected], [State::Connected]]);
    for side in &world.sides {
        let stats = side.call.hearing_stats();
        let whole = stats.played + stats.recovered;
        assert!(whole > 800 && stats.recovered > 20, "{stats:?}");
        assert!(stats.concealed < whole / 10, "{stats:?}");
    }
}

#[test]
fn addresses_found_late_are_announced() {
    let mut world = World::new(&direct());
    world.run(SECOND * 2);
    assert_eq!(world.states(), [[], []]);
    world.add_host(1);
    world.run(SECOND);
    world.add_host(0);
    let start = world.now;
    world.run(SECOND * 2);
    assert!(world.both_hear(), "{:?}", world.levels());
    // Nothing that was said before the connection holds up what is said now.
    for side in &world.sides {
        let wait = side.heard.unwrap() - start;
        assert!(wait < Duration::from_millis(700), "{wait:?}");
    }
}

#[test]
fn a_muted_peer_sends_silence_and_says_so() {
    let mut world = World::with_hosts();
    world.run(SECOND * 4);
    assert_eq!(world.sides[1].peer_media(), Some(MediaState::default()));
    world.sides[0].call.set_muted(true);
    world.collect(0);
    world.run(SECOND * 6);
    let [callee, caller] = world.levels();
    assert!(caller < 100 && callee > 5000, "{:?}", world.levels());
    assert!(world.sides[1].peer_media().unwrap().muted);
    assert_eq!(world.states(), [[State::Connected], [State::Connected]]);
    world.sides[0].call.set_muted(false);
    world.collect(0);
    world.run(SECOND);
    assert!(world.both_hear());
    assert!(!world.sides[1].peer_media().unwrap().muted);
}

#[test]
fn a_call_recovers_from_an_outage() {
    let mut world = World::with_hosts();
    world.run(SECOND * 5);
    world.cut = true;
    world.run(SECOND * 12);
    let lost = [State::Connected, State::Reconnecting];
    assert_eq!(world.states(), [lost, lost]);
    world.cut = false;
    world.run(SECOND * 8);
    let back = [State::Connected, State::Reconnecting, State::Connected];
    assert_eq!(world.states(), [back, back]);
    assert!(world.both_hear(), "{:?}", world.levels());
}

#[test]
fn a_call_goes_on_in_another_network() {
    for side in [0, 1] {
        let mut world = World::with_hosts();
        world.run(SECOND * 5);
        world.move_host(side, SocketAddr::from(([10, 0, 1, 2], 5000)));
        world.run(SECOND);
        assert!(world.both_hear(), "{side}: {:?}", world.levels());
        world.run(SECOND * 10);
        // Too short to bother the user with.
        assert_eq!(world.states(), [[State::Connected], [State::Connected]]);
    }
}

#[test]
fn a_call_goes_on_after_a_while_without_a_network() {
    let mut world = World::with_hosts();
    world.run(SECOND * 5);
    let nowhere = SocketAddr::from(([0, 0, 0, 0], 0));
    let old = std::mem::replace(&mut world.sides[1].address, nowhere);
    world.sides[1].call.remove_host(old);
    world.collect(1);
    world.run(SECOND * 10);
    let lost = [State::Connected, State::Reconnecting];
    assert_eq!(world.states(), [lost, lost]);
    world.move_host(1, SocketAddr::from(([10, 0, 1, 2], 5000)));
    world.run(SECOND * 2);
    assert!(world.both_hear(), "{:?}", world.levels());
}

/// An old address that nobody took back: the peer has to find out by itself.
#[test]
fn a_dead_address_is_given_up() {
    let mut world = World::with_hosts();
    world.run(SECOND * 5);
    world.sides[1].address = SocketAddr::from(([10, 0, 1, 2], 5000));
    world.add_host(1);
    world.run(SECOND * 7);
    assert!(world.both_hear(), "{:?}", world.levels());
}

#[test]
fn a_lost_call_fails_and_stays_quiet() {
    let mut world = World::with_hosts();
    world.run(SECOND * 5);
    world.cut = true;
    world.run(SECOND * 30);
    let expected = [State::Connected, State::Reconnecting, State::Failed];
    assert_eq!(world.states(), [expected, expected]);
}

#[test]
fn a_call_nobody_answers_fails() {
    let mut world = World::with_hosts();
    world.cut = true;
    world.run(SECOND * 25);
    assert_eq!(world.states(), [[State::Failed], [State::Failed]]);
}

#[test]
fn packets_of_strangers_change_nothing() {
    let mut world = World::with_hosts();
    world.run(SECOND * 5);
    let address = world.sides[0].address;
    let peer = world.sides[1].address;
    let stranger = SocketAddr::from(([10, 0, 0, 66], 6666));
    let mut contents: Vec<Vec<u8>> = (0..=255_u8).map(|first| vec![first; 60]).collect();
    contents.extend([vec![], vec![0x80], vec![0; 1500], vec![22, 254, 253]]);
    for data in contents {
        for source in [peer, stranger] {
            let packet = Packet {
                source,
                destination: address,
                transport: Transport::Udp,
                data: data.clone(),
            };
            world.sides[0].call.receive_packet(world.now, &packet);
            world.collect(0);
        }
        world.sides[0].call.receive_signaling(world.now, &data);
        world.collect(0);
    }
    world.run(SECOND * 5);
    assert_eq!(world.states(), [[State::Connected], [State::Connected]]);
    assert!(world.both_hear());
}

/// A peer that says what a test wants, and a call that listens.
struct Script {
    now: Instant,
    call: Call,
    link: SignalingLink,
}

impl Script {
    fn new(role: Role) -> Self {
        let now = Instant::now();
        Self {
            now,
            call: Call::new(&key(role), &direct(), now).unwrap(),
            link: SignalingLink::new(&key(role.peer()), now).unwrap(),
        }
    }

    /// Sends a message and returns what the call has to say.
    fn say(&mut self, message: &Message) -> Vec<Message> {
        self.link.send(self.now, message).unwrap();
        self.exchange()
    }

    fn exchange(&mut self) -> Vec<Message> {
        let mut quiet = false;
        while !quiet {
            quiet = true;
            while let Some(data) = self.link.poll_packet() {
                self.call.receive_signaling(self.now, &data);
                quiet = false;
            }
            loop {
                match self.call.poll(self.now) {
                    Output::Timeout(_) => break,
                    Output::Signaling(data) => {
                        self.link.receive(self.now, &data);
                        quiet = false;
                    }
                    Output::Packet(_) | Output::Event(_) => {}
                }
            }
        }
        std::iter::from_fn(|| self.link.poll_message()).collect()
    }
}

/// A peer's side of the negotiation.
fn peer() -> Rtc {
    Rtc::builder()
        .clear_codecs()
        .enable_opus(true, false)
        .build(Instant::now())
}

fn offer_of(peer: &mut Rtc) -> (String, SdpPendingOffer) {
    let mut changes = peer.sdp_api();
    changes.add_media(MediaKind::Audio, Direction::SendRecv, None, None, None);
    let (offer, pending) = changes.apply().unwrap();
    (offer.to_sdp_string(), pending)
}

fn answer_in(messages: &[Message]) -> Option<SdpAnswer> {
    messages.iter().find_map(|message| match message {
        Message::Answer { sdp } => Some(SdpAnswer::from_sdp_string(sdp).unwrap()),
        _ => None,
    })
}

#[test]
fn the_caller_offers_and_the_callee_waits() {
    let mut script = Script::new(Role::Caller);
    let said = script.exchange();
    let [Message::Offer { sdp }] = &said[..] else {
        panic!("{said:?}");
    };
    assert!(sdp.contains("m=audio ") && sdp.contains("m=application "));
    assert!(sdp.contains("opus/48000/2") && sdp.contains("a=setup:actpass"));
    assert_eq!(Script::new(Role::Callee).exchange(), []);
}

#[test]
fn addresses_are_told_after_the_description() {
    let mut script = Script::new(Role::Callee);
    let host = SocketAddr::from(([10, 0, 0, 2], 4000));
    script.call.add_host(script.now, host).unwrap();
    script.call.add_host(script.now, host).unwrap();
    assert_eq!(script.exchange(), []);
    let (sdp, _) = offer_of(&mut peer());
    let said = script.say(&Message::Offer { sdp });
    let [
        Message::Answer { sdp: answer },
        Message::Candidate { sdp, mid, mline },
    ] = &said[..]
    else {
        panic!("{said:?}");
    };
    assert!(!answer.contains("a=candidate"));
    assert!(sdp.starts_with("candidate:") && sdp.contains(" 10.0.0.2 4000 typ host"));
    assert_eq!(
        (Some(mid.as_str()), *mline),
        (sdp::attribute(answer, "mid"), 0)
    );
}

/// libwebrtc drops addresses with the tag of an earlier description.
#[test]
fn addresses_are_told_again_with_every_new_way_to_connect() {
    let mut script = Script::new(Role::Callee);
    let host = SocketAddr::from(([10, 0, 0, 2], 4000));
    script.call.add_host(script.now, host).unwrap();
    let mut peer = peer();
    let mut tags = Vec::new();
    for _ in 0..3 {
        let mut changes = peer.sdp_api();
        if tags.is_empty() {
            changes.add_media(MediaKind::Audio, Direction::SendRecv, None, None, None);
        } else {
            changes.ice_restart(true);
        }
        let (offer, pending) = changes.apply().unwrap();
        let sdp = offer.to_sdp_string();
        let said = script.say(&Message::Offer { sdp });
        let [
            Message::Answer { sdp: answer },
            Message::Candidate { sdp, .. },
        ] = &said[..]
        else {
            panic!("{said:?}");
        };
        let tag = sdp::attribute(answer, "ice-ufrag").unwrap().to_owned();
        assert!(sdp.ends_with(&format!(" ufrag {tag}")), "{sdp}");
        assert!(!tags.contains(&tag));
        tags.push(tag);
        let answer = answer_in(&said).unwrap();
        peer.sdp_api().accept_answer(pending, answer).unwrap();
    }
}

#[test]
fn of_two_offers_at_once_the_caller_gives_way() {
    let mut script = Script::new(Role::Caller);
    assert!(matches!(script.exchange()[..], [Message::Offer { .. }]));
    let mut peer = peer();
    let (sdp, pending) = offer_of(&mut peer);
    let said = script.say(&Message::Offer { sdp });
    peer.sdp_api()
        .accept_answer(pending, answer_in(&said).unwrap())
        .unwrap();
    // What it wanted itself comes after that.
    let Some(Message::Offer { sdp }) = said.last() else {
        panic!("{said:?}");
    };
    assert!(sdp.contains("m=application "));
}

#[test]
fn a_callee_keeps_its_offer() {
    let mut script = Script::new(Role::Callee);
    let mut peer = peer();
    let (sdp, pending) = offer_of(&mut peer);
    let answer = answer_in(&script.say(&Message::Offer { sdp })).unwrap();
    peer.sdp_api().accept_answer(pending, answer).unwrap();
    script.call.want_offer(Restart::Yes);
    assert!(matches!(script.exchange()[..], [Message::Offer { .. }]));
    let (sdp, _) = offer_of(&mut peer);
    assert_eq!(script.say(&Message::Offer { sdp }), []);
}

/// Older versions of tgcalls send their sound in a section of its own instead of the offered
/// one.
#[test]
fn a_second_stream_of_the_peer_is_accepted() {
    let mut script = Script::new(Role::Callee);
    let mut peer = peer();
    for sections in [1, 2] {
        let (sdp, pending) = offer_of(&mut peer);
        let answer = answer_in(&script.say(&Message::Offer { sdp })).unwrap();
        let accepted = answer.to_sdp_string().matches("a=sendrecv").count();
        assert_eq!(accepted, sections);
        peer.sdp_api().accept_answer(pending, answer).unwrap();
    }
}

#[test]
fn descriptions_that_make_no_sense_are_ignored() {
    let sdp = |text: &str| text.to_owned();
    for text in ["", "v=0", "v=0\r\na=candidate:", "\0\0", "m=audio 9 x 0"] {
        let mut script = Script::new(Role::Callee);
        assert_eq!(script.say(&Message::Offer { sdp: sdp(text) }), []);
        assert_eq!(script.say(&Message::Answer { sdp: sdp(text) }), []);
        // The call goes on.
        let (sdp, _) = offer_of(&mut peer());
        assert!(answer_in(&script.say(&Message::Offer { sdp })).is_some());
    }
}

#[test]
fn addresses_of_the_peer_are_kept_up_to_a_limit() {
    let mut script = Script::new(Role::Callee);
    for n in 0..200 {
        script.say(&Message::Candidate {
            sdp: format!("candidate:{n} 1 udp 2130706431 10.0.0.1 {} typ host", n + 1),
            mid: "0".into(),
            mline: 0,
        });
    }
    assert_eq!(script.call.held_candidates.len(), MAX_HELD_CANDIDATES);
}

#[test]
fn an_address_nobody_can_reach_is_refused() {
    let now = Instant::now();
    let mut call = Call::new(&key(Role::Caller), &direct(), now).unwrap();
    let address = SocketAddr::from(([0, 0, 0, 0], 4000));
    let refused = call.add_host(now, address);
    assert!(matches!(refused, Err(Error::Address { address: a }) if a == address));
}

#[test]
fn debug_output_has_no_secrets() {
    let call = Call::new(&key(Role::Caller), &direct(), Instant::now()).unwrap();
    let text = format!("{call:?}");
    assert!(text.starts_with("Call { role: Caller, state: Connecting"));
    assert!(!text.contains("ufrag") && !text.contains("pwd"));
}

#[test]
fn a_connection_takes_no_longer_than_it_has_to() {
    // Which of the peers' first packets come too early depends on the moment.
    for wait in 0..8 {
        let mut world = World::new(&direct());
        world.add_host(1);
        world.run(SECOND * 3 + Duration::from_millis(wait * 17));
        world.add_host(0);
        let start = world.now;
        world.run(SECOND);
        for side in &world.sides {
            let took = side.heard.unwrap() - start;
            assert!(took < Duration::from_millis(700), "{wait}: {took:?}");
        }
    }
}

#[test]
fn a_relay_carries_a_call_that_may_not_go_straight() {
    let mut world = World::with(&relayed(3));
    let start = world.now;
    world.run(SECOND * 5);
    assert!(world.both_hear(), "{:?}", world.levels());
    assert_eq!(world.states(), [[State::Connected], [State::Connected]]);
    assert_eq!(world.ways[0], 0);
    for side in &world.sides {
        let took = side.heard.unwrap() - start;
        assert!(took < SECOND, "{took:?}");
        // The peer isn't told where this device is.
        let own = side.address.ip().to_string();
        assert_eq!(side.call.addresses.len(), 3);
        for address in &side.call.addresses {
            assert!(!address.line.contains(&own), "{address:?}");
        }
    }
}

#[test]
fn a_relay_joins_different_networks() {
    let mut world = World::new(&relayed(2));
    world.sides[1].address = "[2001:db8::99]:4000".parse().unwrap();
    world.add_host(0);
    world.add_host(1);
    world.run(SECOND * 3);
    assert!(world.both_hear(), "{:?}", world.levels());
}

#[test]
fn the_straight_way_is_preferred() {
    let settings = Settings {
        peer_to_peer: true,
        ..relayed(2)
    };
    let mut world = World::with(&settings);
    world.run(SECOND * 5);
    world.ways = [0; 2];
    world.run(SECOND * 5);
    assert!(world.both_hear(), "{:?}", world.levels());
    let [straight, relayed] = world.ways;
    assert!(straight > 500 && relayed < 100, "{:?}", world.ways);
}

/// Both sides behind routers of their own, and what the servers say.
fn hidden(settings: &Settings) -> World {
    let mut world = World::new(settings);
    for side in 0..2 {
        let last = side as u8 + 1;
        world.sides[side].address = ([192, 168, 0, 2], 4000).into();
        world.sides[side].outside = Some(([203, 0, 113, last], 61_000).into());
        world.add_host(side);
    }
    world
}

fn helped(kind: ServerKind) -> Settings {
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

#[test]
fn peers_behind_routers_find_each_other() {
    let mut world = hidden(&helped(ServerKind::WebRtc { stun: true }));
    world.run(SECOND * 5);
    assert!(world.both_hear(), "{:?}", world.levels());
    world.ways = [0; 2];
    world.run(SECOND * 30);
    assert!(world.both_hear(), "{:?}", world.levels());
    // Nobody asks the server any more.
    let [straight, helped] = world.ways;
    assert!(straight > 2000 && helped == 0, "{:?}", world.ways);
}

#[test]
fn peers_behind_routers_need_help() {
    let mut world = hidden(&direct());
    world.run(SECOND * 5);
    assert_eq!(world.states(), [[], []]);
}

#[test]
fn a_relay_helps_where_there_is_no_straight_way() {
    let settings = Settings {
        peer_to_peer: true,
        ..relayed(2)
    };
    let mut world = World::with(&settings);
    world.walled = true;
    let start = world.now;
    world.run(SECOND * 5);
    assert!(world.both_hear(), "{:?}", world.levels());
    for side in &world.sides {
        let took = side.heard.unwrap() - start;
        assert!(took < SECOND, "{took:?}");
    }
    // The straight way opens: nobody notices.
    world.walled = false;
    world.run(SECOND * 5);
    assert!(world.both_hear(), "{:?}", world.levels());
    assert_eq!(world.states(), [[State::Connected], [State::Connected]]);
}

#[test]
fn a_call_goes_by_tcp_where_only_that_gets_through() {
    let mut settings = relayed(2);
    settings.servers[1].kind = ServerKind::Reflector {
        peer_tag: [2; 16],
        tcp: true,
    };
    let mut world = World::new(&settings);
    world.no_datagrams = true;
    world.add_host(0);
    world.add_host(1);
    let start = world.now;
    world.run(SECOND * 5);
    assert!(world.both_hear(), "{:?}", world.levels());
    for side in &world.sides {
        let took = side.heard.unwrap() - start;
        assert!(took < SECOND * 2, "{took:?}");
    }

    // Better ways are taken when there are any.
    world.no_datagrams = false;
    world.run(SECOND * 5);
    world.relays.remove(1);
    world.run(SECOND * 5);
    assert!(world.both_hear(), "{:?}", world.levels());
    assert_eq!(world.states(), [[State::Connected], [State::Connected]]);
}

#[test]
fn a_relayed_call_goes_on_in_another_network() {
    for side in [0, 1] {
        let mut world = World::with(&relayed(2));
        world.run(SECOND * 5);
        world.move_host(side, SocketAddr::from(([10, 0, 1, 2], 5000)));
        world.run(SECOND);
        assert!(world.both_hear(), "{side}: {:?}", world.levels());
        world.run(SECOND * 10);
        assert_eq!(world.states(), [[State::Connected], [State::Connected]]);
    }
}

#[test]
fn a_call_goes_on_when_its_relay_fails() {
    let mut world = World::with(&relayed(2));
    world.run(SECOND * 5);
    world.relays.remove(0);
    world.run(SECOND * 8);
    // It was the one in use.
    let back = [State::Connected, State::Reconnecting, State::Connected];
    assert_eq!(world.states(), [back, back]);
    assert!(world.both_hear(), "{:?}", world.levels());
}

#[test]
fn names_at_unknown_relays_are_ignored() {
    let mut script = Script::new(Role::Callee);
    let (sdp, _) = offer_of(&mut peer());
    script.say(&Message::Offer { sdp });
    for host in ["reflector-9-5.reflector", "100::9:0:5", "example.com"] {
        let said = script.say(&Message::Candidate {
            sdp: format!("candidate:1 1 udp 2 {host} 598 typ relay raddr 0.0.0.0 rport 0"),
            mid: "0".into(),
            mline: 0,
        });
        assert_eq!(said, []);
    }
}
