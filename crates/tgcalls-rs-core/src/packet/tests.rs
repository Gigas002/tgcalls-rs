use super::*;
use crate::key::KEY_LEN;

/// The key of the vectors below.
fn key(role: Role) -> CallKey {
    let bytes: Vec<u8> = (0..KEY_LEN).map(|i| (i * 7 + 3) as u8).collect();
    CallKey::new(&bytes, role).unwrap()
}

fn cipher(role: Role, channel: Channel) -> PacketCipher {
    PacketCipher::new(&key(role), channel)
}

fn unhex(hex: &str) -> Vec<u8> {
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
        .collect()
}

/// "hello", then "x", encrypted by tgcalls' own `EncryptedConnection::encryptRawPacket`.
const VECTORS: [(Role, Channel, [&str; 2]); 4] = [
    (
        Role::Callee,
        Channel::Signaling,
        [
            "5f62d1e9232b5f54163d2955f180d04a6c3357fcaa57425deb",
            "bdc9c76d8ea41cfa2ce16ccf7b0b3ebdd915d416cb",
        ],
    ),
    (
        Role::Callee,
        Channel::Transport,
        [
            "3b53c6c26529cc8f5231306efc86880eb93fad7470bc42b772",
            "ad878414b6f064c8558165d9d50ec5e10cd4256f72",
        ],
    ),
    (
        Role::Caller,
        Channel::Signaling,
        [
            "7ef6995fe7a08e0cd60c0d8b40e0dcceeee57f2ad06f366893",
            "42764018e3ffc8c32452fa89dd391277134a3894d8",
        ],
    ),
    (
        Role::Caller,
        Channel::Transport,
        [
            "0198772362e0ce12799a25ebccca41b2352636b8303f8b4313",
            "a8c401388ea1e81c31c268587533c0157fc66bdb58",
        ],
    ),
];

#[test]
fn packets_are_the_ones_tgcalls_makes() {
    for (role, channel, [hello, x]) in VECTORS {
        let mut sender = cipher(role, channel);
        assert_eq!(sender.seal(b"hello").unwrap(), unhex(hello));
        assert_eq!(sender.seal(b"x").unwrap(), unhex(x));
    }
}

#[test]
fn packets_of_tgcalls_are_read_by_the_other_side() {
    for (role, channel, [hello, x]) in VECTORS {
        let mut receiver = cipher(role.peer(), channel);
        assert_eq!(receiver.open(&unhex(hello)).unwrap(), b"hello");
        assert_eq!(receiver.open(&unhex(x)).unwrap(), b"x");
    }
}

#[test]
fn a_packet_is_only_for_its_direction_and_channel() {
    let packet = cipher(Role::Caller, Channel::Signaling)
        .seal(b"hello")
        .unwrap();
    for (role, channel) in [
        (Role::Caller, Channel::Signaling),
        (Role::Callee, Channel::Transport),
        (Role::Caller, Channel::Transport),
    ] {
        assert_eq!(
            cipher(role, channel).open(&packet),
            Err(Error::PacketForged)
        );
    }
}

#[test]
fn any_changed_bit_is_noticed() {
    let packet = cipher(Role::Caller, Channel::Signaling)
        .seal(b"hello")
        .unwrap();
    let mut receiver = cipher(Role::Callee, Channel::Signaling);
    for bit in 0..packet.len() * 8 {
        let mut changed = packet.clone();
        changed[bit / 8] ^= 1 << (bit % 8);
        assert_eq!(receiver.open(&changed), Err(Error::PacketForged));
    }
    assert_eq!(receiver.open(&packet).unwrap(), b"hello");
}

#[test]
fn a_packet_is_read_once_and_in_any_order() {
    let mut sender = cipher(Role::Caller, Channel::Signaling);
    let mut receiver = cipher(Role::Callee, Channel::Signaling);
    let first = sender.seal(b"first").unwrap();
    let second = sender.seal(b"second").unwrap();
    assert_eq!(receiver.open(&second).unwrap(), b"second");
    assert_eq!(receiver.open(&first).unwrap(), b"first");
    assert_eq!(
        receiver.open(&first),
        Err(Error::PacketReplayed { counter: 1 })
    );
}

#[test]
fn sizes_are_bounded_both_ways() {
    let mut cipher = cipher(Role::Caller, Channel::Signaling);
    for len in [0, 20, MAX_PACKET_LEN + 1] {
        assert_eq!(cipher.open(&vec![0; len]), Err(Error::PacketSize { len }));
    }
    assert_eq!(cipher.seal(b""), Err(Error::PacketSize { len: 20 }));
    let largest = MAX_PACKET_LEN - 20;
    assert_eq!(
        cipher.seal(&vec![0; largest]).map(|p| p.len()),
        Ok(MAX_PACKET_LEN)
    );
    assert_eq!(
        cipher.seal(&vec![0; largest + 1]),
        Err(Error::PacketSize {
            len: MAX_PACKET_LEN + 1
        })
    );
}

#[test]
fn the_counter_never_runs_into_the_flags() {
    let mut cipher = cipher(Role::Caller, Channel::Signaling);
    cipher.sent = COUNTER_MASK - 1;
    assert!(cipher.seal(b"last").is_ok());
    assert_eq!(cipher.seal(b"over"), Err(Error::PacketsExhausted));
}

#[test]
fn debug_output_does_not_show_keys() {
    let cipher = cipher(Role::Caller, Channel::Signaling);
    assert_eq!(format!("{cipher:?}"), "PacketCipher { sent: 0, .. }");
}
