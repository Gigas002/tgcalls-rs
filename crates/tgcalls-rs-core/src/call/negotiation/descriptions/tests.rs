use std::sync::Arc;
use std::time::Instant;

use super::*;
use crate::call::handshake;

fn rtc() -> Rtc {
    Rtc::builder()
        .set_crypto_provider(Arc::new(handshake::crypto()))
        .build(Instant::now())
}

fn candidate(n: usize) -> Message {
    Message::Candidate {
        sdp: format!("candidate:{n} 1 udp 2130706431 10.0.0.1 {} typ host", n + 1),
        mid: "0".into(),
        mline: 0,
    }
}

#[test]
fn addresses_of_the_peer_wait_for_its_description() {
    let [mut caller, mut callee] = [Role::Caller, Role::Callee].map(Descriptions::new);
    let [mut ours, mut theirs] = [rtc(), rtc()];
    for n in 0..200 {
        callee.handle(&mut theirs, candidate(n));
    }
    assert_eq!(callee.poll_candidate(), None);
    assert!(caller.negotiate(&mut ours));
    callee.handle(&mut theirs, caller.poll_message().unwrap());
    let used = std::iter::from_fn(|| callee.poll_candidate());
    assert_eq!(used.count(), MAX_HELD_CANDIDATES);
}

#[test]
fn addresses_are_told_with_what_they_belong_to() {
    let mut caller = Descriptions::new(Role::Caller);
    caller.announce(&["candidate:1"]);
    assert_eq!(caller.tag(), None);
    assert_eq!(caller.poll_message(), None);
    caller.negotiate(&mut rtc());
    let tag = caller.tag().unwrap().to_owned();
    caller.announce(&["candidate:1"]);
    assert!(matches!(caller.poll_message(), Some(Message::Offer { .. })));
    let Some(Message::Candidate { sdp, .. }) = caller.poll_message() else {
        panic!("the address is missing");
    };
    assert_eq!(sdp, format!("candidate:1 ufrag {tag}"));
}

#[test]
fn a_callee_keeps_its_offer() {
    let [mut caller, mut callee] = [Role::Caller, Role::Callee].map(Descriptions::new);
    let [mut ours, mut theirs] = [rtc(), rtc()];
    caller.negotiate(&mut ours);
    callee.handle(&mut theirs, caller.poll_message().unwrap());
    caller.handle(&mut ours, callee.poll_message().unwrap());
    for (side, rtc) in [(&mut caller, &mut ours), (&mut callee, &mut theirs)] {
        side.want_offer(Restart::No);
        side.audio.clear();
        assert!(side.negotiate(rtc));
    }
    // Both offered at once: the callee's stands, and the caller makes its own again later.
    callee.handle(&mut theirs, caller.poll_message().unwrap());
    let offer = callee.poll_message().unwrap();
    assert!(matches!(offer, Message::Offer { .. }));
    assert_eq!(callee.poll_message(), None);
    caller.handle(&mut ours, offer);
    assert!(matches!(
        caller.poll_message(),
        Some(Message::Answer { .. })
    ));
    assert_eq!(caller.wants_offer, Some(Restart::No));
}
