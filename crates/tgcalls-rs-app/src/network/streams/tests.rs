use std::future::poll_fn;
use std::net::Ipv4Addr;

use tokio::net::TcpListener;

use super::*;

async fn listener() -> (TcpListener, SocketAddr) {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let address = listener.local_addr().unwrap();
    (listener, address)
}

/// The port isn't used for a connection.
fn local() -> SocketAddr {
    (Ipv4Addr::LOCALHOST, 4000).into()
}

fn packet(server: SocketAddr, data: &[u8]) -> Packet {
    Packet {
        source: local(),
        destination: server,
        transport: Transport::Tcp,
        data: data.to_vec(),
    }
}

async fn receive(streams: &mut Streams) -> Arrival {
    poll_fn(|cx| streams.poll_receive(cx)).await
}

#[tokio::test]
async fn packets_go_both_ways_on_one_connection() {
    let (listener, server) = listener().await;
    let mut streams = Streams::new();
    for data in [b"one", b"two"] {
        streams.send(&packet(server, data));
    }
    let (mut stream, _) = listener.accept().await.unwrap();
    let mut prologue = [0; 4];
    tokio::io::AsyncReadExt::read_exact(&mut stream, &mut prologue)
        .await
        .unwrap();
    assert_eq!(prologue, frames::PROLOGUE);
    for data in [b"one", b"two"] {
        assert_eq!(frames::read(&mut stream).await.unwrap(), data);
    }
    frames::write(&mut stream, b"three").await.unwrap();
    let answer = Packet {
        source: server,
        destination: local(),
        ..packet(server, b"three")
    };
    assert_eq!(receive(&mut streams).await, Arrival::Packet(answer));

    drop(stream);
    let (local, end) = (
        local(),
        Arrival::Disconnected {
            local: local(),
            server,
        },
    );
    assert_eq!(receive(&mut streams).await, end);
    // The next packet goes on a new one.
    streams.send(&packet(server, b"four"));
    listener.accept().await.unwrap();
    streams.close(local);
    assert!(streams.open.is_empty());
}

#[tokio::test]
async fn a_server_that_is_not_there_is_reported() {
    let (listener, server) = listener().await;
    drop(listener);
    let mut streams = Streams::new();
    streams.send(&packet(server, b"hello"));
    let end = Arrival::Disconnected {
        local: local(),
        server,
    };
    assert_eq!(receive(&mut streams).await, end);
    assert!(streams.open.is_empty());
}

#[tokio::test]
async fn what_waits_too_long_is_dropped() {
    let (_listener, server) = listener().await;
    let mut streams = Streams::new();
    // Nothing is sent before this test waits for something.
    for _ in 0..QUEUE + 5 {
        streams.send(&packet(server, b"late"));
    }
    assert_eq!(streams.open.len(), 1);
    assert_eq!(streams.open[0].queue.capacity(), 0);
}
