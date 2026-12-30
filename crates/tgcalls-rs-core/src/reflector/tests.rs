use super::*;

const TAG: u32 = 0x1234_5678;
const PEERS_TAG: u32 = 4_000_000_001;

fn name(tag: u32) -> Name {
    let tag = NonZeroU32::new(tag).unwrap();
    Name { number: 3, tag }
}

fn reflector(tag: u32, now: Instant) -> Reflector {
    Reflector::new(relay(Transport::Udp), name(tag).tag, now)
}

fn relay(transport: Transport) -> Relay {
    Relay {
        number: 3,
        address: "192.0.2.7:598".parse().unwrap(),
        transport,
        peer_tag: std::array::from_fn(|i| 0xa0 + i as u8),
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Made by the lines of tgcalls' `ReflectorPort.cpp` that write packets.
#[test]
fn packets_are_the_ones_tgcalls_makes() {
    let now = Instant::now();
    let mut reflector = reflector(TAG, now);
    assert_eq!(
        hex(&reflector.poll_hello(now).unwrap()),
        "a0a1a2a3a4a5a6a7a8a9aaab78563412fffffffffffffffffffffffffeffffff000000000000007b"
    );
    for (data, packet) in [
        (
            "hello",
            "a0a1a2a3a4a5a6a7a8a9aaab01286bee785634120000000568656c6c6f000000",
        ),
        (
            "four",
            "a0a1a2a3a4a5a6a7a8a9aaab01286bee7856341200000004666f7572",
        ),
    ] {
        assert_eq!(
            hex(&reflector.wrap(name(PEERS_TAG), data.as_bytes())),
            packet
        );
    }
}

#[test]
fn hellos_are_rare_once_the_relay_answered() {
    let start = Instant::now();
    let mut reflector = reflector(TAG, start);
    let hello = |reflector: &mut Reflector| {
        let at = reflector.poll_timeout();
        let packet = reflector.poll_hello(at).unwrap();
        assert_eq!(reflector.poll_hello(at), None);
        (at - start, packet)
    };
    assert_eq!(hello(&mut reflector).0, Duration::ZERO);
    let (at, packet) = hello(&mut reflector);
    assert_eq!((at, reflector.is_ready()), (HELLO_INTERVAL, false));

    // Whatever carries the relay's tag is an answer.
    assert_eq!(reflector.receive(&packet), None);
    assert!(reflector.is_ready());
    assert_eq!(hello(&mut reflector).0, HELLO_INTERVAL * 2);
    assert_eq!(hello(&mut reflector).0, HELLO_INTERVAL * 2 + KEEP_INTERVAL);
}

#[test]
fn a_relay_reached_by_tcp_is_ready_and_hears_of_a_new_connection() {
    let start = Instant::now();
    let mut reflector = Reflector::new(relay(Transport::Tcp), name(TAG).tag, start);
    assert!(reflector.is_ready());
    let hello = "a0a1a2a3a4a5a6a7a8a9aaab7856341200000000";
    assert_eq!(hex(&reflector.poll_hello(start).unwrap()), hello);
    assert_eq!(reflector.poll_timeout(), start + KEEP_INTERVAL);
    let later = start + Duration::from_secs(1);
    reflector.forgotten(later);
    assert_eq!(reflector.poll_hello(later), None);
    assert!(reflector.poll_hello(later + HELLO_INTERVAL).is_some());
}

#[test]
fn a_relay_that_keeps_failing_is_tried_less_often() {
    let now = Instant::now();
    let mut reflector = Reflector::new(relay(Transport::Tcp), name(TAG).tag, now);
    let wait = |reflector: &mut Reflector| {
        reflector.forgotten(now);
        (reflector.poll_timeout() - now).as_millis()
    };
    let waits: Vec<_> = (0..12).map(|_| wait(&mut reflector)).collect();
    assert_eq!(waits[..6], [500, 1000, 2000, 4000, 8000, 10_000]);
    assert_eq!(waits[11], 10_000);
    let packet = reflector.wrap(name(PEERS_TAG), b"it works");
    reflector.receive(&packet).unwrap();
    assert_eq!(wait(&mut reflector), 500);
}

#[test]
fn both_sides_reach_each_other() {
    let now = Instant::now();
    let (mut a, mut b) = (reflector(TAG, now), reflector(PEERS_TAG, now));
    for len in 0..9 {
        let data = vec![len; usize::from(len)];
        let packet = a.wrap(b.name(), &data);
        assert_eq!(b.receive(&packet), Some((a.name(), &data[..])));
        let packet = b.wrap(a.name(), &data);
        assert_eq!(a.receive(&packet), Some((b.name(), &data[..])));
    }
}

#[test]
fn damaged_and_foreign_packets_are_ignored() {
    let now = Instant::now();
    let mut reflector = reflector(TAG, now);
    let good = reflector.wrap(name(PEERS_TAG), b"content");
    let mut foreign = good.clone();
    foreign[11] ^= 1;
    assert_eq!(reflector.receive(&foreign), None);
    assert_eq!(reflector.receive(&good[..PEER_TAG_LEN - 1]), None);
    assert!(!reflector.is_ready());

    // One byte less is the padding.
    for len in PEER_TAG_LEN..good.len() - 1 {
        assert_eq!(reflector.receive(&good[..len]), None, "{len}");
    }
    let mut too_long = good.clone();
    too_long[PEER_TAG_LEN + 4] = 0xff;
    assert_eq!(reflector.receive(&too_long), None);
    let mut from_nobody = good;
    from_nobody[PEER_TAG_LEN..][..4].fill(0);
    assert_eq!(reflector.receive(&from_nobody), None);
}

#[test]
fn names_are_read_and_written() {
    let written = "reflector-3-4000000001.reflector";
    assert_eq!(Name::parse(written), Some(name(PEERS_TAG)));
    assert_eq!(name(PEERS_TAG).to_string(), written);
    for wrong in [
        "",
        "192.0.2.7",
        "reflector-3.reflector",
        "reflector-3-.reflector",
        "reflector-3-0.reflector",
        "reflector-300-1.reflector",
        "reflector-3-4294967296.reflector",
        "reflector-3-1.reflector.example",
    ] {
        assert_eq!(Name::parse(wrong), None, "{wrong}");
    }
}

#[test]
fn a_name_has_an_address_of_its_own() {
    for tag in [1, TAG, u32::MAX] {
        let address = name(tag).address(598);
        assert_eq!((Name::of(address), address.port()), (Some(name(tag)), 598));
    }
    for other in [
        "192.0.2.7:598",
        "[2001:db8::3:1:1]:598",
        "[100::3:0:0]:598",
        "[100::300:0:1]:598",
        "[100::1:3:0:1]:598",
    ] {
        assert_eq!(Name::of(other.parse().unwrap()), None, "{other}");
    }
}

#[test]
fn the_tag_is_not_shown() {
    assert_eq!(
        format!("{:?}", relay(Transport::Udp)),
        "Relay { number: 3, address: 192.0.2.7:598, transport: Udp, .. }"
    );
}
