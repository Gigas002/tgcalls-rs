use super::*;

fn server(id: i64, tcp: bool) -> Server {
    let peer_tag = [id as u8; PEER_TAG_LEN];
    Server {
        id,
        ipv4: Some([192, 0, 2, id as u8].into()),
        ipv6: None,
        port: 598,
        kind: ServerKind::Reflector { peer_tag, tcp },
    }
}

#[test]
fn relays_are_counted_by_their_id() {
    let v6 = "2001:db8::1".parse().unwrap();
    let both = Server {
        ipv6: Some(v6),
        ..server(-5, false)
    };
    let servers = [server(30, false), server(7, true), both, server(30, false)];
    let relays = relays(&servers);
    let found: Vec<_> = relays
        .iter()
        .map(|relay| (relay.number, relay.address.ip(), relay.transport))
        .collect();
    let [first, second, last] = [251, 7, 30].map(|n| [192, 0, 2, n].into());
    let (tcp, udp) = (Transport::Tcp, Transport::Udp);
    let wanted = [
        (3, last, udp),
        (2, second, tcp),
        (1, first, udp),
        (1, v6.into(), udp),
        (3, last, udp),
    ];
    assert_eq!(found, wanted);
}

#[test]
fn stun_servers_are_told_apart_and_not_counted() {
    let stun = |id, stun| Server {
        kind: ServerKind::WebRtc { stun },
        ..server(id, false)
    };
    let servers = [stun(1, true), server(2, false), stun(3, false)];
    assert_eq!(mirrors(&servers), [([192, 0, 2, 1], 598).into()]);
    let numbers: Vec<_> = relays(&servers).iter().map(|relay| relay.number).collect();
    assert_eq!(numbers, [1]);
}

#[test]
fn a_number_has_to_fit_into_a_name() {
    let servers: Vec<_> = (0..300).map(|id| server(id, false)).collect();
    let numbers: Vec<_> = relays(&servers).iter().map(|relay| relay.number).collect();
    assert_eq!(numbers, (1..=255).collect::<Vec<u8>>());
}

#[test]
fn the_tag_is_not_shown() {
    let shown = format!("{:?}", server(77, false));
    assert!(
        shown.contains("tcp: false") && !shown.contains("peer_tag"),
        "{shown}"
    );
}
