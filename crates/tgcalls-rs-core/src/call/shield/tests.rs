use super::*;
use crate::key::{KEY_LEN, Role};

/// Not the same everywhere, or both directions would have the same part of it.
fn key(role: Role) -> CallKey {
    let bytes: [u8; KEY_LEN] = std::array::from_fn(|i| i as u8);
    CallKey::new(&bytes, role).unwrap()
}

fn shield(role: Role) -> Shield {
    let parameters = Parameters {
        without_handshake: true,
        ..Parameters::default()
    };
    Shield::new(&key(role), parameters)
}

/// What the peer finds in a packet when it has decrypted it.
fn content(packet: &[u8]) -> Vec<u8> {
    let key = key(Role::Callee);
    let mut cipher = PacketCipher::new(&key, Channel::Transport);
    let (seq, framed) = cipher.open_with_seq(packet).unwrap();
    assert_eq!(seq & ALONE, ALONE);
    let len = u32::from_be_bytes(framed[1..5].try_into().unwrap());
    assert_eq!((framed[0], len as usize), (MESSAGE, framed.len() - 5));
    framed[5..].to_vec()
}

const CHECK: [u8; 20] = [
    0, 1, 0, 0, 0x21, 0x12, 0xa4, 0x42, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
];

/// An RTP packet and an RTCP packet as WebRTC has them, and how long they are without the room
/// for what isn't there.
fn media() -> [(Vec<u8>, usize); 2] {
    let rtp = [&[0x80, 111, 0, 1][..], &[5; 20], &[0; 16]].concat();
    let rtcp = [&[0x80, 201, 0, 1][..], &[6; 4], &[0; 16], &[0x80, 0, 0, 0]].concat();
    [(rtp, 24), (rtcp, 8)]
}

#[test]
fn media_is_plain_inside_of_what_is_encrypted() {
    for (packet, len) in media() {
        let sealed = shield(Role::Caller).seal(packet.clone()).unwrap();
        assert!(!sealed.windows(8).any(|w| w == &packet[..8]));
        assert_eq!(content(&sealed), packet[..len]);
        let opened = shield(Role::Callee).open(&sealed).unwrap().into_owned();
        assert_eq!(opened, packet);
    }
}

#[test]
fn the_data_channel_is_behind_a_mark() {
    let packet = b"\xdc\xdc\xdc\xdcsctp".to_vec();
    let sealed = shield(Role::Caller).seal(packet.clone()).unwrap();
    assert_eq!(content(&sealed), packet);
    let mut callee = shield(Role::Callee);
    let opened = callee.open(&sealed).unwrap().into_owned();
    assert_eq!(opened, b"\x17\xdc\xdc\xdcsctp");
}

#[test]
fn checks_of_addresses_stay_as_they_are() {
    let mut caller = shield(Role::Caller);
    assert_eq!(caller.seal(CHECK.to_vec()).unwrap(), CHECK);
    assert_eq!(caller.open(&CHECK).unwrap(), &CHECK[..]);
}

#[test]
fn what_is_not_known_does_not_get_out() {
    let mut caller = shield(Role::Caller);
    let mut no_check = CHECK;
    no_check[4] = 0;
    // A handshake, something that only starts as a check, and media without its room.
    for packet in [&[22, 254, 253, 0, 0][..], &no_check, &[0x80, 111, 0], &[]] {
        assert_eq!(caller.seal(packet.to_vec()), None, "{packet:?}");
    }
}

#[test]
fn only_the_peer_is_let_in_and_only_once() {
    let [(packet, _), _] = media();
    let sealed = shield(Role::Caller).seal(packet.clone()).unwrap();
    let mut callee = shield(Role::Callee);
    assert_eq!(callee.open(&packet), None);
    let mut changed = sealed.clone();
    changed[30] ^= 1;
    assert_eq!(callee.open(&changed), None);
    assert!(callee.open(&sealed).is_some());
    assert_eq!(callee.open(&sealed), None);
    // A side doesn't hear itself.
    assert_eq!(shield(Role::Caller).open(&sealed), None);
}

#[test]
fn a_peer_that_frames_packets_wrong_is_ignored() {
    let key = key(Role::Caller);
    let mut caller = PacketCipher::new(&key, Channel::Transport);
    let mut callee = shield(Role::Callee);
    for framed in [
        &[MESSAGE][..],
        &[MESSAGE, 0, 0, 0, 9, 0x80, 111],
        &[1, 0, 0, 0, 2, 0x80, 111],
        &[MESSAGE, 0, 0, 0, 2, 22, 254],
        &[MESSAGE, 0, 0, 0, 0],
    ] {
        let sealed = caller.seal(framed).unwrap();
        assert_eq!(callee.open(&sealed), None, "{framed:?}");
    }
}

#[test]
fn with_a_handshake_nothing_changes() {
    let key = key(Role::Caller);
    let mut shield = Shield::new(&key, Parameters::default());
    assert_eq!(shield.seal(vec![1, 2]).unwrap(), [1, 2]);
    assert_eq!(shield.open(&[1, 2]).unwrap(), &[1, 2][..]);
}
