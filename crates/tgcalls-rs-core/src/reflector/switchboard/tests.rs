use std::num::NonZeroU32;
use std::time::Instant;

use super::super::{Reflector, Relay, Transport};
use super::*;

fn side(tag: u32) -> (Reflector, SocketAddr) {
    side_by(Transport::Udp, tag)
}

fn side_by(transport: Transport, tag: u32) -> (Reflector, SocketAddr) {
    let relay = Relay {
        number: 1,
        address: ([192, 0, 2, 1], 598).into(),
        transport,
        peer_tag: [5; PEER_TAG_LEN],
    };
    let tag = NonZeroU32::new(tag).unwrap();
    let address = ([10, 0, 0, 1], u16::try_from(tag.get()).unwrap()).into();
    (Reflector::new(relay, tag, Instant::now()), address)
}

fn hello(switchboard: &mut Switchboard, (reflector, address): &mut (Reflector, SocketAddr)) {
    let hello = reflector.poll_hello(reflector.poll_timeout()).unwrap();
    let (to, answer) = switchboard.receive(*address, &hello).unwrap();
    assert_eq!((to, reflector.receive(&answer)), (*address, None));
    assert!(reflector.is_ready());
}

#[test]
fn packets_reach_the_side_they_name() {
    let mut switchboard = Switchboard::default();
    let mut sides = [1, 2, 3].map(side);
    for side in &mut sides {
        hello(&mut switchboard, side);
    }
    for (from, to) in [(0, 2), (1, 0)] {
        let name = sides[from].0.name();
        let packet = sides[from].0.wrap(sides[to].0.name(), b"to you");
        let (address, packet) = switchboard.receive(sides[from].1, &packet).unwrap();
        assert_eq!(address, sides[to].1);
        assert_eq!(sides[to].0.receive(&packet), Some((name, &b"to you"[..])));
    }
}

#[test]
fn a_hello_by_tcp_gets_no_answer_but_counts() {
    let mut switchboard = Switchboard::default();
    let mut sides = [1, 2].map(|tag| side_by(Transport::Tcp, tag));
    for (reflector, address) in &mut sides {
        let hello = reflector.poll_hello(reflector.poll_timeout()).unwrap();
        assert_eq!(switchboard.receive(*address, &hello), None);
    }
    let [a, b] = sides;
    let packet = a.0.wrap(b.0.name(), b"to you");
    assert_eq!(switchboard.receive(a.1, &packet), Some((b.1, packet)));
}

#[test]
fn only_those_who_said_hello_are_served() {
    let mut switchboard = Switchboard::default();
    let [mut a, mut b] = [1, 2].map(side);
    let packet = a.0.wrap(b.0.name(), b"to you");
    assert_eq!(switchboard.receive(a.1, &packet), None);
    hello(&mut switchboard, &mut b);
    assert_eq!(switchboard.receive(a.1, &packet), None);
    hello(&mut switchboard, &mut a);
    assert!(switchboard.receive(a.1, &packet).is_some());
    // Somebody else with the same name.
    assert_eq!(switchboard.receive(b.1, &packet), None);
    assert_eq!(switchboard.receive(a.1, &packet[..18]), None);
}

#[test]
fn a_side_that_moved_is_found_and_old_ones_are_forgotten() {
    let mut switchboard = Switchboard::default();
    let [mut a, mut b] = [1, 2].map(side);
    hello(&mut switchboard, &mut a);
    hello(&mut switchboard, &mut b);
    b.1.set_port(9);
    hello(&mut switchboard, &mut b);
    let packet = a.0.wrap(b.0.name(), b"to you");
    assert_eq!(switchboard.receive(a.1, &packet).unwrap().0, b.1);

    for tag in 0..MAX_SIDES as u32 {
        hello(&mut switchboard, &mut side(100 + tag));
    }
    assert_eq!(switchboard.sides.len(), MAX_SIDES);
    assert_eq!(switchboard.receive(a.1, &packet), None);
}
