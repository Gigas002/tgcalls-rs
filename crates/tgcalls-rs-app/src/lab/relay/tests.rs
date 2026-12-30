use std::num::NonZeroU32;
use std::time::Instant;

use tgcalls_rs_core::reflector::{Reflector, Relay, Transport};

use super::*;

#[tokio::test]
async fn packets_are_passed_on_and_counted() {
    let relay = LocalRelay::start().await.unwrap();
    let ServerKind::Reflector { peer_tag, .. } = relay.server().kind;
    let address = (Ipv4Addr::LOCALHOST, relay.server().port).into();
    let mut sides = Vec::new();
    let mut buffer = [0; 100];
    for tag in [1, 2] {
        let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        socket.connect(address).await.unwrap();
        let relay = Relay {
            number: 1,
            address,
            transport: Transport::Udp,
            peer_tag,
        };
        let now = Instant::now();
        let mut reflector = Reflector::new(relay, NonZeroU32::new(tag).unwrap(), now);
        socket.send(b"nonsense").await.unwrap();
        let hello = reflector.poll_hello(now).unwrap();
        socket.send(&hello).await.unwrap();
        let len = socket.recv(&mut buffer).await.unwrap();
        assert_eq!(reflector.receive(&buffer[..len]), None);
        assert!(reflector.is_ready());
        sides.push((socket, reflector));
    }
    assert_eq!(relay.passed(), 0);
    let [(from, a), (to, b)] = &mut sides[..] else {
        unreachable!("there are two")
    };
    from.send(&a.wrap(b.name(), b"to you")).await.unwrap();
    let len = to.recv(&mut buffer).await.unwrap();
    assert_eq!(b.receive(&buffer[..len]), Some((a.name(), &b"to you"[..])));
    assert_eq!(relay.passed(), 1);
}
