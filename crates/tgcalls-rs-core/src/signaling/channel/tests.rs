use dcsctp::api::{DcSctpSocket, Options, PpId, SendOptions, SocketEvent, SocketTime, StreamId};

use super::*;

/// One end of the channel under test: ours, or WebRTC's.
trait Peer {
    fn send(&mut self, now: Instant, message: &[u8]);
    fn receive(&mut self, now: Instant, packet: &[u8]);
    fn handle_timeout(&mut self, now: Instant);
    fn poll_timeout(&self) -> Option<Instant>;
    fn poll_packet(&mut self) -> Option<Vec<u8>>;
    fn poll_message(&mut self) -> Option<Vec<u8>>;
}

impl Peer for SctpChannel {
    fn send(&mut self, now: Instant, message: &[u8]) {
        self.send(now, message.to_vec()).unwrap();
    }
    fn receive(&mut self, now: Instant, packet: &[u8]) {
        self.receive(now, packet);
    }
    fn handle_timeout(&mut self, now: Instant) {
        self.handle_timeout(now);
    }
    fn poll_timeout(&self) -> Option<Instant> {
        self.poll_timeout()
    }
    fn poll_packet(&mut self) -> Option<Vec<u8>> {
        self.poll_packet()
    }
    fn poll_message(&mut self) -> Option<Vec<u8>> {
        self.poll_message()
    }
}

/// `dcsctp`, the library behind tgcalls' signaling channel, used as tgcalls does.
struct DcSctp {
    socket: Box<dyn DcSctpSocket>,
    start: Instant,
    started: bool,
    packets: VecDeque<Vec<u8>>,
}

impl DcSctp {
    fn new(role: Role, start: Instant) -> Self {
        let options = Options {
            t1_init_timeout: Duration::from_millis(400),
            t1_cookie_timeout: Duration::from_millis(400),
            max_timer_backoff_duration: Some(Duration::from_millis(750)),
            ..Options::default()
        };
        let mut peer = Self {
            socket: dcsctp::new_socket("peer", &options),
            start,
            started: false,
            packets: VecDeque::new(),
        };
        if role == Role::Caller {
            peer.start();
        }
        peer
    }

    fn start(&mut self) {
        if !std::mem::replace(&mut self.started, true) {
            self.socket.connect();
            self.pump();
        }
    }

    fn advance(&mut self, now: Instant) {
        self.socket
            .advance_time(SocketTime::zero() + (now - self.start));
    }

    fn pump(&mut self) {
        while let Some(event) = self.socket.poll_event() {
            if let SocketEvent::SendPacket(packet) = event {
                self.packets.push_back(packet.to_vec());
            }
        }
    }
}

impl Peer for DcSctp {
    fn send(&mut self, now: Instant, message: &[u8]) {
        self.advance(now);
        let message = dcsctp::api::Message::new(StreamId(0), PpId(53), message.to_vec().into());
        self.socket.send(message, &SendOptions::default()).unwrap();
        self.pump();
    }
    fn receive(&mut self, now: Instant, packet: &[u8]) {
        self.advance(now);
        // tgcalls' callee becomes writable, and so connects, with the first packet.
        self.start();
        self.socket.handle_input(Bytes::copy_from_slice(packet));
        self.pump();
    }
    fn handle_timeout(&mut self, now: Instant) {
        self.advance(now);
        self.pump();
    }
    fn poll_timeout(&self) -> Option<Instant> {
        let since_start = self.socket.poll_timeout() - SocketTime::zero();
        self.start.checked_add(since_start)
    }
    fn poll_packet(&mut self) -> Option<Vec<u8>> {
        self.packets.pop_front()
    }
    fn poll_message(&mut self) -> Option<Vec<u8>> {
        self.socket
            .get_next_message()
            .map(|message| message.payload.to_vec())
    }
}

/// Two peers and the updates between them, in simulated time.
struct Network {
    now: Instant,
    peers: [Box<dyn Peer>; 2],
    /// Packets on their way: when they arrive, and at whom.
    flying: Vec<(Instant, usize, Vec<u8>)>,
    received: [Vec<Vec<u8>>; 2],
    sent: usize,
    /// What happens to the n-th packet: the delays after which copies of it arrive.
    fate: fn(usize) -> &'static [u64],
}

impl Network {
    fn new(caller: impl Peer + 'static, callee: impl Peer + 'static, now: Instant) -> Self {
        Self {
            now,
            peers: [Box::new(caller), Box::new(callee)],
            flying: Vec::new(),
            received: [Vec::new(), Vec::new()],
            sent: 0,
            fate: |_| &[50],
        }
    }

    fn send(&mut self, peer: usize, message: &[u8]) {
        self.peers[peer].send(self.now, message);
        self.collect();
    }

    fn collect(&mut self) {
        for (peer, received) in self.peers.iter_mut().zip(&mut self.received) {
            received.extend(std::iter::from_fn(|| peer.poll_message()));
        }
        for from in 0..2 {
            while let Some(packet) = self.peers[from].poll_packet() {
                for delay in (self.fate)(self.sent) {
                    let at = self.now + Duration::from_millis(*delay);
                    self.flying.push((at, 1 - from, packet.clone()));
                }
                self.sent += 1;
            }
        }
    }

    /// Lets time pass until both have received this many messages; panics if a simulated
    /// minute isn't enough.
    fn run_until_received(&mut self, counts: [usize; 2]) {
        let end = self.now + Duration::from_secs(60);
        self.collect();
        while self.received[0].len() < counts[0] || self.received[1].len() < counts[1] {
            let received = self.received.each_ref().map(Vec::len);
            assert!(self.step() <= end, "received only {received:?}");
        }
    }

    fn step(&mut self) -> Instant {
        let timeouts = self.peers.iter().filter_map(|peer| peer.poll_timeout());
        let next = timeouts.chain(self.flying.iter().map(|(at, ..)| *at)).min();
        self.now = next.expect("something is pending").max(self.now);
        let (arrived, flying) = std::mem::take(&mut self.flying)
            .into_iter()
            .partition(|(at, ..)| *at <= self.now);
        self.flying = flying;
        for (_, to, packet) in arrived {
            self.peers[to].receive(self.now, &packet);
        }
        for peer in &mut self.peers {
            if peer.poll_timeout().is_some_and(|at| at <= self.now) {
                peer.handle_timeout(self.now);
            }
        }
        self.collect();
        self.now
    }
}

/// Every pair of peers: ours with ours, and with WebRTC's in both roles.
fn networks() -> Vec<(&'static str, Network)> {
    let now = Instant::now();
    let ours = |role| SctpChannel::new(role, now).unwrap();
    let theirs = |role| DcSctp::new(role, now);
    vec![
        (
            "ours with ours",
            Network::new(ours(Role::Caller), ours(Role::Callee), now),
        ),
        (
            "ours calls dcsctp",
            Network::new(ours(Role::Caller), theirs(Role::Callee), now),
        ),
        (
            "dcsctp calls ours",
            Network::new(theirs(Role::Caller), ours(Role::Callee), now),
        ),
    ]
}

/// Messages both ways, some longer than a packet.
fn talk(network: &mut Network) {
    let message = |from: u8, n: usize| vec![from + n as u8; 1 + n * 700];
    let count = 8;
    for n in 0..count {
        network.send(0, &message(100, n));
    }
    network.run_until_received([0, 1]);
    for n in 0..count {
        network.send(1, &message(200, n));
    }
    network.run_until_received([count, count]);
    assert_eq!(
        network.received[1],
        Vec::from_iter((0..count).map(|n| message(100, n)))
    );
    assert_eq!(
        network.received[0],
        Vec::from_iter((0..count).map(|n| message(200, n)))
    );
}

#[test]
fn messages_arrive_whole_and_in_order() {
    for (name, mut network) in networks() {
        println!("{name}");
        talk(&mut network);
    }
}

/// A number below 100 for the n-th packet, the same in every run.
fn dice(n: usize) -> u64 {
    let mixed = (n as u64 + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    ((mixed ^ (mixed >> 29)).wrapping_mul(0xbf58_476d_1ce4_e5b9) >> 32) % 100
}

#[test]
fn messages_survive_loss_repetition_and_reordering() {
    // Not periodic patterns: both sides send in cycles, and a pattern in step with them loses
    // the same packet for ever.
    let fates: [fn(usize) -> &'static [u64]; 4] = [
        |n| if dice(n) < 30 { &[] } else { &[50] },
        |n| if n < 4 { &[] } else { &[300] },
        |_| &[50, 60, 900],
        |n| match dice(n) {
            0..20 => &[400],
            20..40 => &[20, 30],
            40..60 => &[],
            _ => &[200],
        },
    ];
    for (i, fate) in fates.into_iter().enumerate() {
        for (name, mut network) in networks() {
            println!("{name}, fate {i}");
            network.fate = fate;
            talk(&mut network);
        }
    }
}

#[test]
fn an_init_sent_to_the_caller_is_ignored() {
    let now = Instant::now();
    let mut caller = SctpChannel::new(Role::Caller, now).unwrap();
    let init = caller.poll_packet().unwrap();
    assert_eq!(init[FIRST_CHUNK_TYPE], CHUNK_INIT);
    caller.receive(now, &init);
    assert_eq!(caller.poll_packet(), None);
}

#[test]
fn a_second_init_does_not_replace_a_connected_association() {
    let now = Instant::now();
    let mut network = Network::new(
        SctpChannel::new(Role::Caller, now).unwrap(),
        SctpChannel::new(Role::Callee, now).unwrap(),
        now,
    );
    network.send(0, b"before");
    network.run_until_received([0, 1]);
    let mut other = SctpChannel::new(Role::Caller, now).unwrap();
    let init = other.poll_packet().unwrap();
    network.peers[1].receive(network.now, &init);
    network.send(0, b"after");
    network.run_until_received([0, 2]);
    assert_eq!(network.received[1], [b"before".to_vec(), b"after".to_vec()]);
}

#[test]
fn a_lost_association_is_started_again_by_the_caller() {
    let now = Instant::now();
    let mut caller = SctpChannel::new(Role::Caller, now).unwrap();
    caller.link.as_mut().unwrap().association.close().unwrap();
    caller.pump(now);
    assert!(!caller.is_connected());
    while caller.poll_packet().is_some() {}
    let at = caller.poll_timeout().unwrap();
    assert_eq!(at, now + LONGEST_RESEND);
    caller.handle_timeout(at);
    let packet = caller.poll_packet().unwrap();
    assert_eq!(packet[FIRST_CHUNK_TYPE], CHUNK_INIT);
}

#[test]
fn damaged_packets_do_no_harm() {
    let now = Instant::now();
    for role in [Role::Caller, Role::Callee] {
        let mut other = SctpChannel::new(role.peer(), now).unwrap();
        let mut packets: Vec<Vec<u8>> = std::iter::from_fn(|| other.poll_packet()).collect();
        packets.push(vec![0; 64]);
        for packet in packets {
            for len in 0..=packet.len() {
                SctpChannel::new(role, now)
                    .unwrap()
                    .receive(now, &packet[..len]);
            }
            for i in 0..packet.len() {
                for value in [0, 1, 2, 10, 127, 255] {
                    let mut packet = packet.clone();
                    packet[i] = value;
                    SctpChannel::new(role, now).unwrap().receive(now, &packet);
                }
            }
        }
    }
}

#[test]
fn a_message_the_peer_would_refuse_is_not_sent() {
    let now = Instant::now();
    let mut channel = SctpChannel::new(Role::Caller, now).unwrap();
    let longest = MAX_MESSAGE_LEN as usize;
    assert_eq!(channel.send(now, vec![0; longest]), Ok(()));
    assert_eq!(
        channel.send(now, vec![0; longest + 1]),
        Err(Error::MessageSize)
    );
}
