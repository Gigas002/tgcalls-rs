use super::*;
use crate::call::world::{Datagram, Helper};

const SECOND: Duration = Duration::from_secs(1);
const CHECK: &[u8] = b"\x00\x01 a check";
const SOUND: &[u8] = b"\x80 some sound";

/// An address of this device, one of the peer's, and a server between them.
struct Way {
    now: Instant,
    allocations: Allocations,
    helper: Helper,
    /// The server doesn't get anything.
    silent: bool,
    /// How many packets were sent to the server.
    asked: usize,
    /// What the peer got.
    arrived: Vec<Datagram>,
}

fn local() -> SocketAddr {
    ([10, 0, 0, 1], 4000).into()
}

fn peer() -> SocketAddr {
    ([203, 0, 113, 7], 5000).into()
}

impl Way {
    fn new(credentials: Credentials) -> Self {
        let now = Instant::now();
        let server = vec![(Helper::address(), credentials)];
        let mut allocations = Allocations::new(now, server);
        allocations.add_host(now, local());
        Self {
            now,
            allocations,
            helper: Helper::new(now),
            silent: false,
            asked: 0,
            arrived: Vec::new(),
        }
    }

    /// With an address at the server.
    fn open() -> (Self, SocketAddr) {
        let mut way = Self::new(Helper::credentials());
        way.run(SECOND);
        let Some(Change::Found {
            local: from,
            relayed,
        }) = way.allocations.poll_change()
        else {
            panic!("no address")
        };
        assert!(from == local() && Helper::is_at(relayed));
        assert!(way.allocations.contain(relayed) && !way.allocations.contain(from));
        (way, relayed)
    }

    fn send(&mut self, packet: Packet) {
        self.asked += 1;
        if self.silent {
            return;
        }
        let datagram = (packet.source, packet.destination, packet.data);
        for datagram in self.helper.receive(self.now, &datagram) {
            match datagram.1 == local() {
                true => assert_eq!(self.receive(datagram), Received::Nothing),
                false => self.arrived.push(datagram),
            }
        }
    }

    fn receive(&mut self, (source, destination, data): Datagram) -> Received {
        let packet = Packet {
            source,
            destination,
            transport: Transport::Udp,
            data,
        };
        self.allocations.receive(self.now, &packet)
    }

    fn run(&mut self, time: Duration) {
        let end = self.now + time;
        loop {
            while let Some(packet) = self.allocations.poll_packet(self.now) {
                self.send(packet);
            }
            match self.allocations.poll_timeout() {
                Some(next) if next <= end => self.now = next,
                _ => break,
            }
        }
        self.now = end;
    }

    /// Sends something from `relayed` to the peer; how much this takes on the way to the
    /// server, if it doesn't have to wait.
    fn say(&mut self, relayed: SocketAddr, data: &[u8]) -> Option<usize> {
        let packet = Packet {
            source: relayed,
            destination: peer(),
            transport: Transport::Udp,
            data: data.to_vec(),
        };
        let packet = self.allocations.wrap(self.now, packet)?;
        let len = packet.data.len();
        self.send(packet);
        Some(len)
    }
}

#[test]
fn the_first_packet_waits_for_the_server() {
    let (mut way, relayed) = Way::open();
    assert_eq!(way.say(relayed, b"\x00\x01 too early"), None);
    assert_eq!(way.say(relayed, CHECK), None);
    way.run(SECOND);
    let first = (relayed, peer(), CHECK.to_vec());
    assert_eq!(way.arrived, [first]);

    let answer = way
        .helper
        .receive(way.now, &(peer(), relayed, SOUND.to_vec()));
    let received = way.receive(answer[0].clone());
    let Received::Relayed(packet) = received else {
        panic!("{received:?}")
    };
    assert_eq!((packet.source, packet.destination), (peer(), relayed));
    assert_eq!(packet.data, SOUND);
}

#[test]
fn sound_soon_takes_less_around_it() {
    let (mut way, relayed) = Way::open();
    way.say(relayed, CHECK);
    way.run(SECOND);
    let first = way.say(relayed, SOUND).unwrap();
    way.run(SECOND);
    let second = way.say(relayed, SOUND).unwrap();
    assert!(first > SOUND.len() + 30, "{first}");
    assert!(second < SOUND.len() + 8, "{second}");
    assert_eq!(way.arrived[1].2, way.arrived[2].2);
}

#[test]
fn an_address_lasts_as_long_as_it_is_wanted() {
    let (mut way, relayed) = Way::open();
    way.say(relayed, CHECK);
    way.run(SECOND);
    way.say(relayed, SOUND);
    way.asked = 0;
    for minutes in 1..=120 {
        way.run(SECOND * 60);
        way.arrived.clear();
        assert!(way.say(relayed, SOUND).is_some(), "after {minutes} min");
        assert_eq!(way.arrived.len(), 1, "after {minutes} min");
        let answer = way
            .helper
            .receive(way.now, &(peer(), relayed, SOUND.to_vec()));
        assert_eq!(answer.len(), 1, "after {minutes} min");
    }
    assert_eq!(way.allocations.poll_change(), None);
    assert!(way.asked < 250, "{}", way.asked);
}

#[test]
fn a_server_that_refuses_is_asked_seldom() {
    let mut way = Way::new(Credentials {
        password: "wrong".into(),
        ..Helper::credentials()
    });
    way.run(SECOND * 60);
    assert_eq!(way.allocations.poll_change(), None);
    assert!((6..30).contains(&way.asked), "{}", way.asked);
    // Nor at all while there is another way, once it has refused.
    way.allocations.set_connected(true);
    way.run(SECOND * 60);
    way.asked = 0;
    way.run(SECOND * 60);
    assert_eq!((way.asked, way.allocations.poll_timeout()), (0, None));
}

#[test]
fn a_server_that_comes_back_is_used_again() {
    let (mut way, relayed) = Way::open();
    way.say(relayed, CHECK);
    way.silent = true;
    way.run(SECOND * 3600);
    assert_eq!(way.allocations.poll_change(), Some(Change::Lost(relayed)));
    assert_eq!(way.allocations.poll_change(), None);
    assert!(!way.allocations.contain(relayed));
    assert_eq!(way.say(relayed, SOUND), None);
    assert!(way.asked < 1000, "{}", way.asked);

    way.silent = false;
    way.run(SECOND * 60);
    let found = way.allocations.poll_change();
    let Some(Change::Found { relayed: other, .. }) = found else {
        panic!("{found:?}")
    };
    assert_ne!(other, relayed);
}

#[test]
fn only_the_server_is_listened_to() {
    let (mut way, relayed) = Way::open();
    way.say(relayed, CHECK);
    way.run(SECOND);
    let answer = way
        .helper
        .receive(way.now, &(peer(), relayed, SOUND.to_vec()));
    let (_, destination, data) = answer[0].clone();
    let stranger = ([203, 0, 113, 8], 3478).into();
    assert_eq!(
        way.receive((stranger, destination, data.clone())),
        Received::Direct
    );
    let other_host = ([10, 0, 0, 2], 4000).into();
    let stray = (Helper::address(), other_host, data);
    assert_eq!(way.receive(stray), Received::Direct);
    for nonsense in [
        &b""[..],
        b"\x40",
        b"\x40\x00\xff\xff",
        b"\x01\x01\x00\x00",
        &[0; 20],
    ] {
        let nonsense = (Helper::address(), local(), nonsense.to_vec());
        assert_eq!(way.receive(nonsense), Received::Nothing);
    }
}

#[test]
fn a_removed_address_has_none_at_the_server() {
    let mut way = Way::new(Helper::credentials());
    way.run(SECOND);
    way.allocations.remove_host(local());
    assert_eq!(way.allocations.poll_change(), None);
    assert_eq!(way.allocations.poll_packet(way.now), None);
    assert_eq!(way.allocations.poll_timeout(), None);
}

#[test]
fn an_address_is_given_back_at_the_end() {
    let (mut way, relayed) = Way::open();
    assert_eq!(way.say(relayed, CHECK), None);
    way.run(SECOND);
    let sound = (peer(), relayed, SOUND.to_vec());
    assert_eq!(way.helper.receive(way.now, &sound).len(), 1);
    way.say(relayed, SOUND);
    let last = way.allocations.end(way.now);
    assert_eq!(last.len(), 1);
    for packet in last {
        let datagram = (packet.source, packet.destination, packet.data);
        way.helper.receive(way.now, &datagram);
    }
    assert_eq!(way.helper.receive(way.now, &sound), []);
    assert_eq!(way.allocations.end(way.now), []);
}

#[test]
fn debug_output_has_no_secrets() {
    let (way, _) = Way::open();
    let shown = format!("{:?}", way.allocations);
    assert!(shown.contains("4000"), "{shown}");
    for secret in ["user", "secret"] {
        assert!(!shown.contains(secret), "{shown}");
    }
}
