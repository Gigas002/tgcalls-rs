use super::*;

#[test]
fn lines_of_webrtc_are_read() {
    let line = "candidate:842163049 1 udp 1677729535 203.0.113.7 46154 typ srflx raddr 0.0.0.0 \
                rport 0 generation 0 ufrag EsAw network-id 1 network-cost 10";
    let candidate = CandidateLine::parse(line).unwrap();
    let at: SocketAddr = "203.0.113.7:46154".parse().unwrap();
    assert_eq!(candidate.address(), Some(at));
    let plain = "candidate:842163049 1 udp 1677729535 203.0.113.7 46154 typ srflx";
    assert_eq!(candidate.plain(at, Protocol::Udp), plain);
    assert!(str0m::Candidate::from_sdp_string(plain).is_ok());
    assert_eq!(CandidateLine::parse(&format!("a={line}")), Some(candidate));
}

#[test]
fn ipv6_is_read() {
    let line = "candidate:1 1 UDP 2 2001:db8::1 5000 typ host";
    let candidate = CandidateLine::parse(line).unwrap();
    let at = candidate.address().unwrap();
    assert_eq!(at, "[2001:db8::1]:5000".parse().unwrap());
    assert!(str0m::Candidate::from_sdp_string(&candidate.plain(at, Protocol::Udp)).is_ok());
}

#[test]
fn a_name_has_no_address() {
    let line =
        "candidate:1 1 udp 2 reflector-3-12345.reflector 598 typ relay raddr 0.0.0.0 rport 0";
    let candidate = CandidateLine::parse(line).unwrap();
    assert_eq!(candidate.address(), None);
    let name = Name::parse("reflector-3-12345.reflector").unwrap();
    assert_eq!(candidate.name(), Some((name, 598)));
    let plain = candidate.plain(name.address(598), Protocol::SslTcp);
    let read = str0m::Candidate::from_sdp_string(&plain).unwrap();
    assert_eq!(
        (read.addr(), read.proto()),
        (name.address(598), Protocol::SslTcp)
    );
}

#[test]
fn an_address_that_stands_for_a_name_is_not_one_of_the_peers() {
    let line = "candidate:1 1 udp 2 100::3:0:5 598 typ host";
    let candidate = CandidateLine::parse(line).unwrap();
    assert_eq!((candidate.address(), candidate.name()), (None, None));
}

#[test]
fn anything_else_is_refused() {
    for line in [
        "",
        "candidate:",
        "candidate:1 1 udp 2 192.0.2.1 5000",
        "candidate:1 1 udp 2 192.0.2.1 5000 typ",
        "candidate:1 1 udp 2 192.0.2.1 5000 typ magic",
        "candidate:1 1 udp 2 192.0.2.1 0 typ host",
        "candidate:1 1 udp 2 192.0.2.1 65536 typ host",
        "candidate:1 1 udp -2 192.0.2.1 5000 typ host",
        "candidate:1 2 udp 2 192.0.2.1 5000 typ host",
        "candidate:1 1 tcp 2 192.0.2.1 9 typ host tcptype active",
        "nonsense",
    ] {
        assert_eq!(CandidateLine::parse(line), None, "{line}");
    }
    let long = format!(
        "candidate:{} 1 udp 2 192.0.2.1 5000 typ host",
        "1".repeat(2000)
    );
    assert_eq!(CandidateLine::parse(&long), None);
}
