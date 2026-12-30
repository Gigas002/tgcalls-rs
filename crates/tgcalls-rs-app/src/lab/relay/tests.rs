use std::num::NonZeroU32;
use std::time::Instant;

use tgcalls_rs_core::reflector::{Reflector, Relay, Transport};
use tokio::io::AsyncWriteExt;
use tokio::net::TcpStream;

use super::*;

#[tokio::test]
async fn packets_are_passed_on_and_counted() {
    let relay = LocalRelay::start(Transport::Udp).await.unwrap();
    let ServerKind::Reflector { peer_tag, .. } = relay.server().kind else {
        panic!("another kind of server")
    };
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

#[tokio::test]
async fn packets_are_passed_on_by_tcp() {
    let relay = LocalRelay::start(Transport::Tcp).await.unwrap();
    let ServerKind::Reflector { peer_tag, tcp } = relay.server().kind else {
        panic!("another kind of server")
    };
    assert!(tcp);
    let address = (Ipv4Addr::LOCALHOST, relay.server().port).into();
    let mut stranger = TcpStream::connect(address).await.unwrap();
    stranger.write_all(b"GET / HTTP/1.1").await.unwrap();
    let mut sides = Vec::new();
    for tag in [1, 2] {
        let mut stream = TcpStream::connect(address).await.unwrap();
        stream.write_all(&frames::PROLOGUE).await.unwrap();
        let relay = Relay {
            number: 1,
            address,
            transport: Transport::Tcp,
            peer_tag,
        };
        let now = Instant::now();
        let mut reflector = Reflector::new(relay, NonZeroU32::new(tag).unwrap(), now);
        let hello = reflector.poll_hello(now).unwrap();
        frames::write(&mut stream, &hello).await.unwrap();
        // This comes back once the relay knows the name.
        let echo = reflector.wrap(reflector.name(), b"echo");
        frames::write(&mut stream, &echo).await.unwrap();
        assert_eq!(frames::read(&mut stream).await.unwrap(), echo);
        sides.push((stream, reflector));
    }
    let [(from, a), (to, b)] = &mut sides[..] else {
        unreachable!("there are two")
    };
    let packet = a.wrap(b.name(), b"to you");
    frames::write(from, &packet).await.unwrap();
    let received = frames::read(to).await.unwrap();
    assert_eq!(b.receive(&received), Some((a.name(), &b"to you"[..])));
    assert_eq!(relay.passed(), 3);
}
