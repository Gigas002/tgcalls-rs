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
    let mut sockets = Sockets::new(Conditions::PERFECT);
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
    let mut sockets = Sockets::new(Conditions::PERFECT);
    assert_eq!(sockets.update(&[ANYWHERE[0]]).await, Changes::default());
}

#[tokio::test]
async fn datagrams_go_out_through_the_socket_they_name() {
    let mut sockets = Sockets::new(Conditions::PERFECT);
    let source = sockets.update(&[LOCAL]).await.new[0];
    let peer = UdpSocket::bind((LOCAL, 0)).await.unwrap();
    let destination = peer.local_addr().unwrap();
    let now = Instant::now();
    for (source, data) in [(SocketAddr::new(LOCAL, 1), "not mine"), (source, "hello")] {
        let data = data.into();
        let transport = Transport::Udp;
        let packet = Packet {
            source,
            destination,
            transport,
            data,
        };
        sockets.send(now, packet);
    }
    let mut buffer = [0; 100];
    let (len, from) = peer.recv_from(&mut buffer).await.unwrap();
    assert_eq!((&buffer[..len], from), (&b"hello"[..], source));
}

#[tokio::test]
async fn datagrams_come_in_on_every_socket() {
    let mut sockets = Sockets::new(Conditions::PERFECT);
    let mut more = Sockets::new(Conditions::PERFECT);
    sockets.update(&[LOCAL]).await;
    more.update(&[LOCAL]).await;
    sockets.open.append(&mut more.open);
    let peer = UdpSocket::bind((LOCAL, 0)).await.unwrap();
    let source = peer.local_addr().unwrap();
    let mut buffer = [0; 8];
    for index in [1, 0, 1] {
        let local = sockets.open[index].0;
        peer.send_to(b"too long to fit", local).await.unwrap();
        let packet = Packet {
            source,
            destination: local,
            transport: Transport::Udp,
            data: b"too long".to_vec(),
        };
        assert_eq!(sockets.receive(&mut buffer).await, Arrival::Packet(packet));
    }
}

#[tokio::test]
async fn a_bad_network_loses_and_delays() {
    let delay = Duration::from_secs(1);
    let mut sockets = Sockets::new(Conditions {
        loss: 0.25,
        delay,
        seed: 1,
    });
    let start = Instant::now();
    let nowhere = SocketAddr::new(LOCAL, 1);
    for n in 0..1000 {
        let packet = Packet {
            source: nowhere,
            destination: nowhere,
            transport: Transport::Udp,
            data: Vec::new(),
        };
        sockets.send(start + Duration::from_millis(n), packet);
    }
    assert!(
        (700..800).contains(&sockets.late.len()),
        "{}",
        sockets.late.len()
    );
    let first = sockets.send_late(start).unwrap();
    assert!((start + delay..start + delay + Duration::from_millis(50)).contains(&first));
    let half = start + delay + Duration::from_millis(500);
    assert!(sockets.send_late(half).unwrap() > half);
    assert!((300..450).contains(&sockets.late.len()));
    assert_eq!(sockets.send_late(start + delay * 2), None);
}

#[test]
fn a_dice_can_lose_nothing_or_all() {
    let losses = |loss| {
        let mut dice = Dice::new(loss, 7);
        (0..1000).filter(|_| dice.loses()).count()
    };
    assert_eq!((losses(0.0), losses(1.0)), (0, 1000));
}
