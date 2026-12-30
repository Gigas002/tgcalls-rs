use std::time::Duration;

use super::*;

const PORT: u16 = 598;

fn relay(number: u8, address: &str) -> Relay {
    Relay {
        number,
        address: (address.parse::<std::net::IpAddr>().unwrap(), PORT).into(),
        transport: Transport::Udp,
        peer_tag: [number; 16],
    }
}

fn relays() -> Relays {
    Relays::new(
        Instant::now(),
        vec![
            relay(1, "192.0.2.1"),
            relay(1, "2001:db8::1"),
            relay(2, "192.0.2.2"),
        ],
        None,
    )
}

/// What a relay says to a hello.
fn answer(hello: Packet) -> Packet {
    Packet {
        source: hello.destination,
        destination: hello.source,
        ..hello
    }
}

#[test]
fn a_host_greets_the_relays_it_can_reach() {
    let now = Instant::now();
    let mut relays = relays();
    let [v4, v6] = ["10.0.0.1:4000", "[2001:db8::99]:4000"].map(|a| a.parse().unwrap());
    relays.add_host(now, v4).unwrap();
    relays.add_host(now, v6).unwrap();
    let greeted: Vec<_> = iter::from_fn(|| relays.poll_hello(now))
        .map(|hello| (hello.source, hello.destination.ip().to_string()))
        .collect();
    let wanted = [(v4, "192.0.2.1"), (v4, "192.0.2.2"), (v6, "2001:db8::1")];
    assert_eq!(greeted, wanted.map(|(from, to)| (from, to.to_owned())));
    let next = now + Duration::from_millis(500);
    assert_eq!(relays.poll_timeout(), Some(next));
    relays.remove_host(v4);
    relays.remove_host(v6);
    assert_eq!(
        (relays.poll_timeout(), relays.poll_hello(next)),
        (None, None)
    );
}

#[test]
fn sides_that_know_their_names_find_each_other_at_every_relay() {
    let now = Instant::now();
    for (role, own, peer) in [(Role::Caller, 1, 2), (Role::Callee, 2, 1)] {
        let mut relays = Relays::new(now, vec![relay(7, "192.0.2.1")], Some(role));
        let local = "10.0.0.1:4000".parse().unwrap();
        relays.add_host(now, local).unwrap();
        let hello = relays.poll_hello(now).unwrap();
        relays.receive(&answer(hello));
        let found = relays.poll_found().unwrap();
        let name = |tag| Name {
            number: 7,
            tag: NonZeroU32::new(tag).unwrap(),
        };
        assert_eq!((found.name, found.peer), (name(own), Some(name(peer))));
        let Told::Us(candidate) = found.describe().unwrap().told else {
            panic!("the peer would be told");
        };
        assert_eq!(candidate.addr(), name(peer).address(PORT));
        assert!(!relays.serve(name(peer), PORT));
    }
}

#[test]
fn an_answer_gives_a_name_once() {
    let now = Instant::now();
    let mut relays = relays();
    let local = ([10, 0, 0, 1], 4000).into();
    relays.add_host(now, local).unwrap();
    let hello = answer(relays.poll_hello(now).unwrap());
    let mut foreign = hello.clone();
    foreign.data[0] = 0;
    assert_eq!(relays.receive(&foreign), Received::Nothing);
    assert_eq!(relays.poll_found(), None);
    assert_eq!(relays.receive(&hello), Received::Nothing);
    let found = relays.poll_found().unwrap();
    assert_eq!(
        (found.local, found.name.number, found.port),
        (local, 1, PORT)
    );
    assert_eq!(relays.receive(&hello), Received::Nothing);
    assert_eq!(relays.poll_found(), None);
}

#[test]
fn packets_go_to_the_relay_of_the_name() {
    let now = Instant::now();
    let mut relays = relays();
    let local = ([10, 0, 0, 1], 4000).into();
    relays.add_host(now, local).unwrap();
    let hello = answer(relays.poll_hello(now).unwrap());
    relays.receive(&hello);
    let stand_in = relays.poll_found().unwrap().stand_in;
    let packet = |source, destination| Packet {
        source,
        destination,
        transport: Transport::Udp,
        data: b"content".to_vec(),
    };
    for (number, relay) in [(1, "192.0.2.1:598"), (2, "192.0.2.2:598")] {
        let tag = NonZeroU32::new(77).unwrap();
        let peer = Name { number, tag }.address(PORT);
        let sent = relays.wrap(packet(stand_in, peer)).unwrap();
        assert_eq!(
            (sent.source, sent.destination),
            (local, relay.parse().unwrap())
        );
        // It has the tag of the peer first: this side's comes back the same way.
        let mut received = answer(sent);
        let (to, from) = received.data[12..20].split_at_mut(4);
        to.swap_with_slice(from);
        assert_eq!(
            relays.receive(&received),
            Received::Relayed(packet(peer, stand_in))
        );
    }
    let elsewhere = Name {
        number: 3,
        tag: NonZeroU32::MIN,
    }
    .address(PORT);
    assert_eq!(relays.wrap(packet(stand_in, elsewhere)), None);
    assert_eq!(relays.wrap(packet(stand_in, local)), None);

    relays.remove_host(local);
    let peer = Name {
        number: 1,
        tag: NonZeroU32::MIN,
    }
    .address(PORT);
    assert_eq!(relays.wrap(packet(stand_in, peer)), None);
}

#[test]
fn what_is_not_of_a_relay_passes() {
    let now = Instant::now();
    let mut relays = relays();
    let local = ([10, 0, 0, 1], 4000).into();
    relays.add_host(now, local).unwrap();
    let packet = Packet {
        source: local,
        destination: ([10, 0, 0, 2], 4000).into(),
        transport: Transport::Udp,
        data: b"content".to_vec(),
    };
    assert_eq!(relays.receive(&answer(packet.clone())), Received::Direct);
    assert_eq!(relays.wrap(packet.clone()), Some(packet));
}

#[test]
fn tcp_is_for_when_nothing_else_connects() {
    let start = Instant::now();
    let tcp = Relay {
        transport: Transport::Tcp,
        ..relay(2, "192.0.2.2")
    };
    let server = tcp.address;
    let mut relays = Relays::new(start, vec![relay(1, "192.0.2.1"), tcp], None);
    let [local, other] = [4000, 5000].map(|port| ([10, 0, 0, 1], port).into());
    let hellos = |relays: &mut Relays, now, connected| {
        relays.handle_timeout(now, connected).unwrap();
        iter::from_fn(|| relays.poll_hello(now))
            .filter(|hello| hello.transport == Transport::Tcp)
            .map(|hello| (hello.source, hello.destination))
            .collect::<Vec<_>>()
    };
    relays.add_host(start, local).unwrap();
    let moment = Duration::from_millis(1);
    let connected = start + TCP_DELAY - moment;
    assert_eq!(hellos(&mut relays, connected, true), []);
    let mut now = connected + TCP_DELAY;
    assert_eq!(hellos(&mut relays, now - moment, false), []);
    assert_eq!(hellos(&mut relays, now, false), [(local, server)]);
    assert_eq!(relays.poll_found().unwrap().transport, Transport::Tcp);

    // From now on for every address.
    relays.add_host(now, other).unwrap();
    assert_eq!(hellos(&mut relays, now, true), [(other, server)]);
    assert_eq!(relays.poll_found().unwrap().local, other);

    now += Duration::from_secs(1);
    relays.disconnected(now, other, server);
    assert_eq!(hellos(&mut relays, now, true), []);
    now += Duration::from_secs(1);
    assert_eq!(hellos(&mut relays, now, true), [(other, server)]);
}
