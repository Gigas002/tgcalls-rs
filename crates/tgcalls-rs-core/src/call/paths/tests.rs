use super::*;
use crate::reflector::Transport;
use crate::server::{Server, ServerKind};

fn paths(peer_to_peer: bool) -> Paths {
    let server = Server {
        id: 5,
        ipv4: Some([192, 0, 2, 1].into()),
        ipv6: None,
        port: 598,
        kind: ServerKind::Reflector {
            peer_tag: [1; 16],
            tcp: false,
        },
    };
    let settings = Settings {
        peer_to_peer,
        servers: vec![server],
        ..Settings::default()
    };
    Paths::new(Instant::now(), &settings, Role::Caller)
}

/// What the peer is told of an address.
fn line(found: &Found) -> &str {
    match &found.told {
        Told::Peer(line) => line,
        Told::Us(peer) => panic!("{peer:?} is known"),
    }
}

fn local() -> SocketAddr {
    ([10, 0, 0, 1], 4000).into()
}

/// The packet back, as a relay answers a hello.
fn answer(packet: Packet) -> Packet {
    Packet {
        source: packet.destination,
        destination: packet.source,
        ..packet
    }
}

#[test]
fn an_address_is_told_only_if_it_may_be() {
    let now = Instant::now();
    for peer_to_peer in [false, true] {
        let mut paths = paths(peer_to_peer);
        for _ in 0..2 {
            paths.add_host(now, local()).unwrap();
        }
        let direct: Vec<_> = std::iter::from_fn(|| paths.poll_found()).collect();
        assert_eq!(direct.len(), usize::from(peer_to_peer));
        for found in direct {
            assert!(
                line(&found).ends_with(" 10.0.0.1 4000 typ host"),
                "{found:?}"
            );
            assert_eq!(found.candidate.addr(), local());
        }
        let hello = paths.poll_packet(now).unwrap();
        assert!(paths.unwrap(now, &answer(hello)).is_none());
        let relayed = paths.poll_found().unwrap();
        let (start, end) = (
            "candidate:1 1 udp 50331391 reflector-1-",
            ".reflector 598 typ relay raddr 0.0.0.0 rport 0",
        );
        let line = line(&relayed);
        assert!(line.starts_with(start) && line.ends_with(end));
        assert_eq!((relayed.local, paths.poll_found()), (local(), None));
    }
}

#[test]
fn a_removed_address_is_not_told_any_more() {
    let now = Instant::now();
    let mut paths = paths(true);
    paths.add_host(now, local()).unwrap();
    assert!(!paths.is_empty());
    paths.remove_host(local());
    assert!(paths.is_empty());
    assert_eq!((paths.poll_found(), paths.poll_packet(now)), (None, None));
}

#[test]
fn addresses_of_the_peer_are_read() {
    let paths = paths(true);
    let read = |host: &str| {
        let line = format!("candidate:1 1 udp 2 {host} 598 typ relay raddr 0.0.0.0 rport 0");
        paths.remote(&line).map(|c| (c.addr(), c.proto()))
    };
    let direct: SocketAddr = ([203, 0, 113, 7], 598).into();
    assert_eq!(read("203.0.113.7"), Some((direct, Protocol::Udp)));
    assert_eq!(protocol(direct), Protocol::Udp);
    let (name, proto) = read("reflector-1-77.reflector").unwrap();
    assert_eq!(
        (protocol(name), proto),
        (relays::PROTOCOL, relays::PROTOCOL)
    );
    // Another relay's, and something that only looks like the first.
    for host in ["reflector-2-77.reflector", "100::1:0:4d", "example.com", ""] {
        assert_eq!(read(host), None, "{host}");
    }
}

#[test]
fn what_comes_straight_stays_as_it_is() {
    let now = Instant::now();
    let mut paths = paths(true);
    paths.add_host(now, local()).unwrap();
    let packet = Packet {
        source: ([203, 0, 113, 7], 5000).into(),
        destination: local(),
        transport: Transport::Udp,
        data: b"straight".to_vec(),
    };
    assert_eq!(paths.unwrap(now, &packet).as_deref(), Some(&packet));
    assert_eq!(
        paths.wrap(now, answer(packet.clone())),
        Some(answer(packet.clone()))
    );
    // Nothing leaves from an address that was taken back.
    paths.remove_host(local());
    assert_eq!(paths.wrap(now, answer(packet)), None);
}
