use super::*;

const LOCAL: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);

#[test]
fn a_route_to_this_device_starts_here() {
    // What other addresses there are depends on the device; none of them is a useless one.
    assert_eq!(source_for(LOCAL), None);
    for address in SystemInterfaces.addresses() {
        assert!(!address.is_unspecified() && !address.is_loopback());
    }
}

#[tokio::test]
async fn sockets_follow_the_addresses() {
    let mut sockets = Sockets::default();
    let Changes { lost, new } = sockets.update(&[LOCAL]).await;
    assert_eq!((lost.len(), new.len()), (0, 1));
    assert_eq!(new[0].ip(), LOCAL);
    assert_eq!(sockets.update(&[LOCAL]).await, Changes::default());
    let gone = sockets.update(&[]).await;
    assert_eq!((gone.lost, gone.new), (new, vec![]));
    assert_eq!(sockets.open.len(), 0);
}

#[tokio::test]
async fn an_address_of_another_device_is_left_out() {
    let mut sockets = Sockets::default();
    assert_eq!(sockets.update(&[ANYWHERE[0]]).await, Changes::default());
}

#[tokio::test]
async fn datagrams_go_out_through_the_socket_they_name() {
    let mut sockets = Sockets::default();
    let source = sockets.update(&[LOCAL]).await.new[0];
    let peer = UdpSocket::bind((LOCAL, 0)).await.unwrap();
    let destination = peer.local_addr().unwrap();
    sockets.open[0].1.writable().await.unwrap();
    sockets.send(SocketAddr::new(LOCAL, 1), destination, b"not mine");
    sockets.send(source, destination, b"hello");
    let mut buffer = [0; 100];
    let (len, from) = peer.recv_from(&mut buffer).await.unwrap();
    assert_eq!((&buffer[..len], from), (&b"hello"[..], source));
}

#[tokio::test]
async fn datagrams_come_in_on_every_socket() {
    let mut sockets = Sockets::default();
    let mut more = Sockets::default();
    sockets.update(&[LOCAL]).await;
    more.update(&[LOCAL]).await;
    sockets.open.append(&mut more.open);
    let peer = UdpSocket::bind((LOCAL, 0)).await.unwrap();
    let source = peer.local_addr().unwrap();
    let mut buffer = [0; 4];
    for index in [1, 0, 1] {
        let local = sockets.open[index].0;
        peer.send_to(b"too long", local).await.unwrap();
        assert_eq!(sockets.receive(&mut buffer).await, (local, source, 4));
    }
}
