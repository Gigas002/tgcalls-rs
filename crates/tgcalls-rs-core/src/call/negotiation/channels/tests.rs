use std::sync::Arc;
use std::time::Instant;

use super::*;
use crate::call::handshake;
use say::{FeedbackType, RtpExtension, SsrcGroup};

struct Side {
    rtc: Rtc,
    channels: Channels,
}

impl Side {
    fn new(role: Role) -> Self {
        let mut rtc = Rtc::builder()
            .clear_codecs()
            .enable_opus(true, false)
            .set_rtp_mode(true)
            .set_crypto_provider(Arc::new(handshake::crypto()))
            .build(Instant::now());
        let channels = Channels::new(role, &mut rtc);
        Self { rtc, channels }
    }

    /// Everything it has to say after it heard this.
    fn hear(&mut self, messages: Vec<Message>) -> Vec<Message> {
        for message in messages {
            self.channels.handle(&mut self.rtc, message);
        }
        self.speak()
    }

    fn speak(&mut self) -> Vec<Message> {
        self.channels.negotiate(&mut self.rtc);
        std::iter::from_fn(|| self.channels.poll_message()).collect()
    }

    fn sends(&self) -> bool {
        self.channels.outgoing_audio(&self.rtc).is_some()
    }
}

fn sides() -> [Side; 2] {
    [Role::Caller, Role::Callee].map(Side::new)
}

fn voice(ssrc: u32) -> Content {
    Content {
        kind: ContentKind::Audio,
        ssrc: Number(ssrc),
        ssrc_groups: Vec::new(),
        payload_types: vec![opus()],
        rtp_extensions: Vec::new(),
    }
}

fn channels(id: u32, contents: Vec<Content>) -> Message {
    Message::NegotiateChannels(say::Channels {
        exchange_id: Number(id),
        contents,
    })
}

fn contents_of(message: &Message) -> &[Content] {
    match message {
        Message::NegotiateChannels(channels) => &channels.contents,
        other => panic!("{other:?}"),
    }
}

fn setup_of(message: &Message) -> InitialSetup {
    match message {
        Message::InitialSetup(setup) => setup.clone(),
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_caller_begins_and_the_callee_follows() {
    let [mut caller, mut callee] = sides();
    assert_eq!(callee.speak(), []);
    let call = caller.speak();
    assert_eq!(setup_of(&call[0]).fingerprints[0].setup, "actpass");
    assert_eq!(contents_of(&call[1]).len(), 1);
    // How to connect, the answer, and an offer of its own.
    let reply = callee.hear(call.clone());
    assert_eq!(setup_of(&reply[0]).fingerprints[0].setup, "passive");
    assert_eq!(reply[1], call[1]);
    assert_eq!(reply.len(), 3);
    assert!(!caller.sends() && !callee.sends());
    let end = caller.hear(reply.clone());
    assert_eq!(end, [reply[2].clone()]);
    assert_eq!(callee.hear(end), []);
    assert!(caller.sends() && callee.sends());
}

/// What tgcalls' caller does with the callee's offer when both are made at once.
#[test]
fn of_two_offers_at_once_the_callee_gives_way() {
    let [mut caller, mut callee] = sides();
    let mut call = caller.speak();
    let offer = call.pop().unwrap();
    callee.hear(call);
    callee.channels.may_offer = true;
    let own = callee.speak();
    assert_eq!(caller.hear(own.clone()), []);
    let reply = callee.hear(vec![offer.clone()]);
    assert_eq!(reply[0], offer);
    // It makes its own again, and an answer to the first one comes too late.
    assert_eq!(contents_of(&reply[1]), contents_of(&own[0]));
    assert_ne!(reply[1], own[0]);
    assert_eq!(callee.hear(own), []);
    assert!(!callee.sends());
    let end = caller.hear(reply);
    callee.hear(end);
    assert!(caller.sends() && callee.sends());
}

#[test]
fn a_stream_the_peer_does_not_take_is_not_sent() {
    let [mut caller, _] = sides();
    let mut call = caller.speak();
    let Some(Message::NegotiateChannels(mut answer)) = call.pop() else {
        panic!("there is no offer");
    };
    answer.contents.clear();
    caller.hear(vec![Message::NegotiateChannels(answer)]);
    assert!(!caller.sends());
}

#[test]
fn only_voices_are_taken_and_without_extras() {
    let [_, mut callee] = sides();
    let mut rich = voice(7);
    rich.ssrc_groups.push(SsrcGroup {
        semantics: "FID".into(),
        ssrcs: vec![Number(7), Number(8)],
    });
    rich.payload_types[0].feedback_types.push(FeedbackType {
        kind: "transport-cc".into(),
        subtype: String::new(),
    });
    rich.payload_types.insert(
        0,
        PayloadType {
            id: 110,
            name: "red".into(),
            ..opus()
        },
    );
    rich.rtp_extensions.push(RtpExtension {
        id: 3,
        uri: "urn:something".into(),
    });
    let film = Content {
        kind: ContentKind::Video,
        ..voice(9)
    };
    let mut strange = voice(10);
    strange.payload_types[0].id = 96;
    let reply = callee.hear(vec![channels(1, vec![rich, film, voice(0), strange])]);
    let [taken] = contents_of(&reply[0]) else {
        panic!("{reply:?}");
    };
    assert_eq!(taken.ssrc, Number(7));
    assert_eq!(taken.ssrc_groups.len(), 1);
    assert_eq!(taken.payload_types, [opus()]);
    assert_eq!(taken.rtp_extensions, []);
}

#[test]
fn an_offer_is_all_the_peer_sends() {
    let [_, mut callee] = sides();
    let mut heard = |id, ssrcs: std::ops::Range<u32>| {
        callee.hear(vec![channels(id, ssrcs.map(voice).collect())]);
        let mut api = callee.rtc.direct_api();
        (1..200_u32)
            .filter(|ssrc| api.stream_rx(&(*ssrc).into()).is_some())
            .collect::<Vec<_>>()
    };
    assert_eq!(heard(1, 1..3), [1, 2]);
    assert_eq!(heard(2, 2..4), [2, 3]);
    assert_eq!(heard(3, 2..4), [2, 3]);
    assert_eq!(heard(4, 100..200).len(), MAX_STREAMS);
    assert!(heard(5, 0..0).is_empty());
}

#[test]
fn a_peer_keeps_its_certificate() {
    let [mut caller, mut callee] = sides();
    let mut setup = setup_of(&caller.speak()[0]);
    let mut say = |setup: &InitialSetup| callee.hear(vec![Message::InitialSetup(setup.clone())]);
    let good = std::mem::take(&mut setup.fingerprints);
    assert_eq!(say(&setup), []);
    for bad in [
        ("sha-256", ""),
        ("sha-256", "00:AB"),
        ("sha-1", &good[0].fingerprint[..]),
        ("sha-256", "zz"),
    ] {
        setup.fingerprints = vec![say::Fingerprint {
            hash: bad.0.into(),
            fingerprint: bad.1.into(),
            ..good[0].clone()
        }];
        assert_eq!(say(&setup), [], "{bad:?}");
    }
    setup.fingerprints = good;
    let ours = say(&setup);
    assert_eq!(ours.len(), 1);
    // It may say it again, and connect another way.
    setup.ufrag = "another".into();
    assert_eq!(say(&setup), ours);
    let first = &mut setup.fingerprints[0].fingerprint;
    let other = if first.starts_with("00") { "01" } else { "00" };
    first.replace_range(..2, other);
    assert_eq!(say(&setup), []);
}

#[test]
fn addresses_wait_until_the_peer_is_known() {
    let [mut caller, mut callee] = sides();
    let candidates = (0..200).map(|n| Candidate {
        sdp_string: format!("candidate:{n}"),
    });
    let candidates = Message::Candidates {
        candidates: candidates.collect(),
    };
    callee.hear(vec![candidates.clone()]);
    assert_eq!(callee.channels.poll_candidate(), None);
    callee.hear(caller.speak());
    let mut used = || std::iter::from_fn(|| callee.channels.poll_candidate()).count();
    assert_eq!(used(), MAX_HELD_CANDIDATES);
    assert_eq!(used(), 0);
}

#[test]
fn addresses_are_told_with_what_they_belong_to() {
    let [mut caller, mut callee] = sides();
    assert_eq!(callee.channels.tag(), None);
    callee.hear(caller.speak());
    let tag = callee.channels.tag().unwrap().to_owned();
    callee.channels.announce(&["candidate:1", "candidate:2"]);
    let expected = ["candidate:1", "candidate:2"].map(|line| Candidate {
        sdp_string: format!("{line} ufrag {tag}"),
    });
    assert_eq!(
        callee.speak(),
        [Message::Candidates {
            candidates: expected.into(),
        }]
    );
    callee.channels.announce(&[]);
    assert_eq!(callee.speak(), []);
}
