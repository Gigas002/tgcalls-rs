use std::collections::BTreeMap;

use super::*;
use crate::key::{KEY_LEN, Role};

/// The key of the packets below.
fn key(role: Role) -> CallKey {
    let bytes: Vec<u8> = (0..KEY_LEN).map(|i| (i * 7 + 3) as u8).collect();
    CallKey::new(&bytes, role).unwrap()
}

fn pair() -> [AckedChannel; 2] {
    [Role::Caller, Role::Callee].map(|role| AckedChannel::new(&key(role)))
}

fn unhex(hex: &str) -> Vec<u8> {
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
        .collect()
}

fn received(channel: &mut AckedChannel) -> Vec<String> {
    std::iter::from_fn(|| channel.poll_message())
        .map(|message| String::from_utf8(message).unwrap())
        .collect()
}

/// What a peer of tgcalls sent: "one" alone, "one" and "two", "one" to "three" after "one" was
/// sent again; made by its `EncryptedConnection::prepareForSendingRawMessage`.
const CALLER: [&str; 3] = [
    "a07314c3f8b0c3e1420c13590a0b97811a73cea72414ab40db1fb4bc",
    "ec6b210fa780bd27c54579d9dee2f2004bcc5188b972018b600219a4aceb9e5f96e5d6b8989f2b82d122f93be2",
    "d9f484add2abbca06ff2981b9e8fa5976def5aefbd5d57b1ab5c5c2a551a5827997a22f2b8bb9316f53b2677844c5f23d25c988a11479b3768e2e4",
];
/// The answer to the last two: "four" with their acknowledgements.
const CALLEE: &str =
    "e4e8b14bbfb0de49d1864f06f58177924ca77c8ea7bfae2dfb5f6d2c185167cf9f11a108f7fcc59fd62a6d4f";

#[test]
fn what_tgcalls_sends_is_read() {
    let mut callee = AckedChannel::new(&key(Role::Callee));
    callee.receive(&unhex(CALLER[0])).unwrap();
    assert_eq!(received(&mut callee), ["one"]);
    callee.receive(&unhex(CALLER[1])).unwrap();
    assert_eq!(received(&mut callee), ["two"]);
    callee.receive(&unhex(CALLER[2])).unwrap();
    assert_eq!(received(&mut callee), ["three"]);
}

#[test]
fn a_late_packet_repeats_nothing() {
    let mut callee = AckedChannel::new(&key(Role::Callee));
    callee.receive(&unhex(CALLER[2])).unwrap();
    assert_eq!(received(&mut callee), ["one", "two", "three"]);
    callee.receive(&unhex(CALLER[1])).unwrap();
    callee.receive(&unhex(CALLER[0])).unwrap();
    assert!(received(&mut callee).is_empty());
}

#[test]
fn acknowledgements_of_tgcalls_are_understood() {
    let now = Instant::now();
    let mut caller = AckedChannel::new(&key(Role::Caller));
    // The numbers tgcalls gave its messages: packets took the third and the fifth.
    caller.send(b"one").unwrap();
    for message in ["two", "three"] {
        caller.send(message.as_bytes()).unwrap();
        caller.poll_packet(now).unwrap();
    }
    assert_eq!(caller.waiting.len(), 3);
    caller.receive(&unhex(CALLEE)).unwrap();
    assert_eq!(received(&mut caller), ["four"]);
    assert_eq!(caller.waiting.len(), 0);
    assert_eq!(caller.poll_timeout(), None);
}

#[test]
fn messages_wait_for_each_other_in_one_packet() {
    let now = Instant::now();
    let [mut caller, mut callee] = pair();
    for message in ["one", "two", "three"] {
        caller.send(message.as_bytes()).unwrap();
    }
    let packet = caller.poll_packet(now).unwrap();
    assert_eq!(caller.poll_packet(now), None);
    callee.receive(&packet).unwrap();
    assert_eq!(received(&mut callee), ["one", "two", "three"]);
    let acks = callee.poll_packet(now).unwrap();
    assert_eq!(callee.poll_packet(now), None);
    assert_eq!(callee.poll_timeout(), None);
    caller.receive(&acks).unwrap();
    assert_eq!(caller.poll_packet(now), None);
    assert_eq!(caller.poll_timeout(), None);
}

#[test]
fn a_lost_message_is_sent_again_ever_more_rarely() {
    let mut now = Instant::now();
    let [mut caller, mut callee] = pair();
    caller.send(b"one").unwrap();
    caller.poll_packet(now).unwrap();
    let mut last = None;
    for seconds in [1, 2, 4, 5, 5] {
        let at = caller.poll_timeout().unwrap();
        assert_eq!(at - now, Duration::from_secs(seconds));
        assert_eq!(caller.poll_packet(at - Duration::from_millis(1)), None);
        now = at;
        last = caller.poll_packet(now);
    }
    callee.receive(&last.unwrap()).unwrap();
    assert_eq!(received(&mut callee), ["one"]);
}

#[test]
fn what_does_not_fit_into_a_packet_waits_for_the_next() {
    let now = Instant::now();
    let [mut caller, mut callee] = pair();
    let long = |letter: &str| letter.repeat(MAX_MESSAGE_LEN);
    for letter in ["a", "b", "c"] {
        caller.send(long(letter).as_bytes()).unwrap();
    }
    assert_eq!(
        caller.send(&[0; MAX_MESSAGE_LEN + 1]),
        Err(Error::MessageSize)
    );
    for letter in ["a", "b", "c"] {
        let packet = caller.poll_packet(now).unwrap();
        assert_eq!(packet.len(), 16 * 1024);
        assert_eq!(caller.poll_packet(now), None);
        callee.receive(&packet).unwrap();
        assert_eq!(received(&mut callee), [long(letter)]);
        caller.receive(&callee.poll_packet(now).unwrap()).unwrap();
    }
    assert_eq!(caller.poll_packet(now), None);
}

#[test]
fn a_silent_peer_does_not_fill_the_memory() {
    let mut caller = AckedChannel::new(&key(Role::Caller));
    for _ in 0..MAX_WAITING {
        caller.send(b"x").unwrap();
    }
    assert!(matches!(caller.send(b"x"), Err(Error::Channel { .. })));
}

#[test]
fn a_packet_that_makes_no_sense_changes_nothing() {
    let message = |len: u32, content: &[u8]| {
        let mut data = vec![MESSAGE];
        data.extend_from_slice(&len.to_be_bytes());
        data.extend_from_slice(content);
        data
    };
    let with = |mut data: Vec<u8>, seq: u32, more: &[u8]| {
        data.extend_from_slice(&seq.to_be_bytes());
        data.extend_from_slice(more);
        data
    };
    let good = message(3, b"one");
    for (seq, data) in [
        // An unknown type, a wrong length, half a number.
        (WANTS_ACK, vec![1]),
        (WANTS_ACK, message(4, b"one")),
        (WANTS_ACK, message(u32::MAX, b"one")),
        (WANTS_ACK, vec![MESSAGE, 0, 0]),
        (WANTS_ACK, with(good.clone(), 0, &[])),
        (WANTS_ACK, [good.clone(), vec![0, 0]].concat()),
        // An acknowledgement first, and something empty later.
        (0, vec![ACK]),
        (WANTS_ACK, with(good.clone(), 1, &[EMPTY])),
        // A message alone that isn't, or is second, and a second one that can't be acknowledged.
        (ALONE, with(good.clone(), WANTS_ACK | 1, &good)),
        (0, with(vec![EMPTY], ALONE | 1, &good)),
        (0, with(vec![EMPTY], 1, &good)),
    ] {
        assert_eq!(read(seq, &data), None, "{data:?}");
        let mut caller = PacketCipher::new(&key(Role::Caller), Channel::Signaling);
        let counter = caller.next_counter().unwrap();
        let packet = caller.seal_as(seq | counter, &data).unwrap();
        let mut callee = AckedChannel::new(&key(Role::Callee));
        assert!(matches!(
            callee.receive(&packet),
            Err(Error::Message { .. })
        ));
        assert_eq!(callee.poll_message(), None);
        assert_eq!(callee.poll_packet(Instant::now()), None);
    }
    assert_eq!(
        read(ALONE | 1, &good),
        Some(vec![Part::Message(ALONE | 1, b"one")])
    );
}

/// A network that loses a third of all packets, brings some twice and all in another order.
#[test]
fn everything_arrives_once_and_in_order_over_a_bad_network() {
    let start = Instant::now();
    let mut now = start;
    let mut channels = pair();
    let mut random = 0x9e37_79b9_7f4a_7c15_u64;
    let mut dice = move |sides: u64| {
        random ^= random << 13;
        random ^= random >> 7;
        random ^= random << 17;
        random % sides
    };
    let mut mail: BTreeMap<(Instant, u64), (usize, Vec<u8>)> = BTreeMap::new();
    let mut posted = 0;
    let mut heard = [Vec::new(), Vec::new()];
    let mut sent = [0, 0];
    while heard.iter().any(|heard| heard.len() < 50) {
        now += Duration::from_millis(50);
        assert!(now - start < Duration::from_secs(300), "{heard:?}");
        for side in 0..2 {
            if sent[side] < 50 && dice(4) == 0 {
                let message = format!("{side} {}", sent[side]);
                channels[side].send(message.as_bytes()).unwrap();
                sent[side] += 1;
            }
        }
        while let Some(entry) = mail.first_entry().filter(|entry| entry.key().0 <= now) {
            let (to, packet) = entry.remove();
            // The same packet for the second time is refused.
            let _ = channels[to].receive(&packet);
        }
        for side in 0..2 {
            heard[side].extend(received(&mut channels[side]));
            while let Some(packet) = channels[side].poll_packet(now) {
                for _ in 0..[0, 1, 2][dice(3) as usize] {
                    posted += 1;
                    let at = now + Duration::from_millis(dice(400));
                    mail.insert((at, posted), (1 - side, packet.clone()));
                }
            }
        }
    }
    let all = [1, 0].map(|side| (0..50).map(|i| format!("{side} {i}")).collect::<Vec<_>>());
    assert_eq!(heard, all);
}
