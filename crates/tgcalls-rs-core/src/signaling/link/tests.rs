use super::*;
use crate::key::{KEY_LEN, Role};
use crate::signaling::MediaState;
use crate::version::SUPPORTED_VERSIONS;

fn link(version: Version, role: Role, key: u8, now: Instant) -> SignalingLink {
    asked_for(Parameters::default(), version, role, key, now)
}

fn asked_for(
    parameters: Parameters,
    version: Version,
    role: Role,
    key: u8,
    now: Instant,
) -> SignalingLink {
    let key = CallKey::new(&[key; KEY_LEN], role).unwrap();
    SignalingLink::new(&key, version, parameters, now).unwrap()
}

/// Passes packets both ways until neither has any.
fn exchange(a: &mut SignalingLink, b: &mut SignalingLink, now: Instant) {
    loop {
        let mut quiet = true;
        while let Some(packet) = a.poll_packet(now) {
            b.receive(now, &packet);
            quiet = false;
        }
        while let Some(packet) = b.poll_packet(now) {
            a.receive(now, &packet);
            quiet = false;
        }
        if quiet {
            return;
        }
    }
}

fn offer(sdp: &str) -> Message {
    Message::Offer { sdp: sdp.into() }
}

#[test]
fn messages_go_both_ways() {
    for version in SUPPORTED_VERSIONS {
        let now = Instant::now();
        let mut caller = link(version, Role::Caller, 1, now);
        let mut callee = link(version, Role::Callee, 1, now);
        let state = Message::MediaState(MediaState::default());
        caller.send(now, &offer("v=0")).unwrap();
        caller.send(now, &state).unwrap();
        exchange(&mut caller, &mut callee, now);
        assert_eq!(callee.poll_message(), Some(offer("v=0")));
        assert_eq!(callee.poll_message(), Some(state.clone()));
        assert_eq!(callee.poll_message(), None);
        callee.send(now, &state).unwrap();
        exchange(&mut caller, &mut callee, now);
        assert_eq!(caller.poll_message(), Some(state));
    }
}

#[test]
fn a_message_with_another_key_is_ignored() {
    for version in SUPPORTED_VERSIONS {
        let now = Instant::now();
        let mut caller = link(version, Role::Caller, 1, now);
        let mut callee = link(version, Role::Callee, 2, now);
        caller.send(now, &offer("v=0")).unwrap();
        exchange(&mut caller, &mut callee, now);
        assert_eq!(callee.poll_message(), None);
    }
}

#[test]
fn a_lost_packet_is_sent_again() {
    for version in SUPPORTED_VERSIONS {
        if version == Version::V7 {
            continue;
        }
        let start = Instant::now();
        let mut caller = link(version, Role::Caller, 1, start);
        let mut callee = link(version, Role::Callee, 1, start);
        caller.send(start, &offer("v=0")).unwrap();
        while caller.poll_packet(start).is_some() {}
        let again = caller.poll_timeout().unwrap();
        assert!(again - start <= std::time::Duration::from_secs(1));
        caller.handle_timeout(again);
        exchange(&mut caller, &mut callee, again);
        assert_eq!(callee.poll_message(), Some(offer("v=0")), "{version}");
    }
}

#[test]
fn nothing_readable_is_sent() {
    for version in SUPPORTED_VERSIONS {
        let now = Instant::now();
        let mut caller = link(version, Role::Caller, 1, now);
        let mut callee = link(version, Role::Callee, 1, now);
        exchange(&mut caller, &mut callee, now);
        let secret = "a=ice-pwd:secret";
        caller.send(now, &offer(secret)).unwrap();
        let packet = caller.poll_packet(now).unwrap();
        let has = |needle: &[u8]| packet.windows(needle.len()).any(|w| w == needle);
        assert!(!has(b"secret") && !has(b"offer") && !has(&[0x1f, 0x8b]));
    }
}

#[test]
fn versions_with_channels_can_be_asked_for_the_newest_signaling() {
    let newest = Parameters {
        newest_signaling: true,
        ..Parameters::default()
    };
    let now = Instant::now();
    for (version, understood) in [
        (Version::V7, true),
        (Version::V8, true),
        (Version::V13, true),
        // Of these it isn't asked.
        (Version::V10, false),
    ] {
        let mut asked = asked_for(newest, version, Role::Caller, 1, now);
        let mut callee = link(Version::V13, Role::Callee, 1, now);
        asked.send(now, &offer("v=0")).unwrap();
        exchange(&mut asked, &mut callee, now);
        assert_eq!(callee.poll_message().is_some(), understood, "{version}");
    }
}

#[test]
fn signaling_without_sctp_is_compressed_packets() {
    let without = Parameters {
        signaling_without_sctp: true,
        ..Parameters::default()
    };
    let now = Instant::now();
    let mut caller = asked_for(without, Version::V13, Role::Caller, 1, now);
    let mut callee = asked_for(without, Version::V13, Role::Callee, 1, now);
    caller.send(now, &offer("v=0")).unwrap();
    let packet = caller.poll_packet(now).unwrap();
    assert_eq!(caller.poll_packet(now), None);
    assert_eq!(caller.poll_timeout(), None);
    callee.receive(now, &packet);
    assert_eq!(callee.poll_message(), Some(offer("v=0")));

    let key = CallKey::new(&[1; KEY_LEN], Role::Callee).unwrap();
    let content = PacketCipher::new(&key, Channel::Signaling).open(&packet);
    assert_eq!(content.unwrap()[..2], [0x1f, 0x8b]);
}

#[test]
fn signaling_that_has_no_sctp_stays_as_it_is() {
    let without = Parameters {
        signaling_without_sctp: true,
        ..Parameters::default()
    };
    let now = Instant::now();
    for version in [Version::V7, Version::V8, Version::V10, Version::V11] {
        let mut asked = asked_for(without, version, Role::Caller, 1, now);
        let mut callee = link(version, Role::Callee, 1, now);
        asked.send(now, &offer("v=0")).unwrap();
        exchange(&mut asked, &mut callee, now);
        assert_eq!(callee.poll_message(), Some(offer("v=0")), "{version}");
    }
}
