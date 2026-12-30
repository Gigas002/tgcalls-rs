use super::*;
use crate::key::{KEY_LEN, Role};
use crate::signaling::MediaState;

fn link(role: Role, key: u8, now: Instant) -> SignalingLink {
    SignalingLink::new(&CallKey::new(&[key; KEY_LEN], role).unwrap(), now).unwrap()
}

/// Passes packets both ways until neither has any.
fn exchange(a: &mut SignalingLink, b: &mut SignalingLink, now: Instant) {
    loop {
        let mut quiet = true;
        while let Some(packet) = a.poll_packet() {
            b.receive(now, &packet);
            quiet = false;
        }
        while let Some(packet) = b.poll_packet() {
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
    let now = Instant::now();
    let mut caller = link(Role::Caller, 1, now);
    let mut callee = link(Role::Callee, 1, now);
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

#[test]
fn a_message_with_another_key_is_ignored() {
    let now = Instant::now();
    let mut caller = link(Role::Caller, 1, now);
    let mut callee = link(Role::Callee, 2, now);
    caller.send(now, &offer("v=0")).unwrap();
    exchange(&mut caller, &mut callee, now);
    assert_eq!(callee.poll_message(), None);
}

#[test]
fn nothing_readable_is_sent() {
    let now = Instant::now();
    let mut caller = link(Role::Caller, 1, now);
    let mut callee = link(Role::Callee, 1, now);
    exchange(&mut caller, &mut callee, now);
    let secret = "a=ice-pwd:secret";
    caller.send(now, &offer(secret)).unwrap();
    let packet = caller.poll_packet().unwrap();
    let has = |needle: &[u8]| packet.windows(needle.len()).any(|w| w == needle);
    assert!(!has(b"secret") && !has(b"offer") && !has(&[0x1f, 0x8b]));
}
