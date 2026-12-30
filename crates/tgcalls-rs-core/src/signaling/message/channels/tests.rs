use super::*;
use crate::Error;
use crate::signaling::Message;

/// Messages and the JSON tgcalls writes for them (its keys are sorted).
fn examples() -> Vec<(Message, &'static str)> {
    let opus = PayloadType {
        id: 111,
        name: "opus".into(),
        clockrate: 48000,
        channels: 2,
        feedback_types: vec![FeedbackType {
            kind: "transport-cc".into(),
            subtype: String::new(),
        }],
        parameters: [("minptime", "10"), ("useinbandfec", "1")]
            .map(|(name, value)| (name.into(), value.into()))
            .into(),
    };
    let audio = Content {
        kind: ContentKind::Audio,
        ssrc: Number(3_000_000_000),
        ssrc_groups: Vec::new(),
        payload_types: vec![opus],
        rtp_extensions: vec![RtpExtension {
            id: 3,
            uri: "http://www.ietf.org/id/draft-holmer-rmcat-transport-wide-cc-extensions-01".into(),
        }],
    };
    let video = Content {
        kind: ContentKind::Video,
        ssrc: Number(1),
        ssrc_groups: vec![SsrcGroup {
            semantics: "FID".into(),
            ssrcs: vec![Number(1), Number(2)],
        }],
        payload_types: Vec::new(),
        rtp_extensions: Vec::new(),
    };
    vec![
        (
            Message::InitialSetup(InitialSetup {
                ufrag: "abcd".into(),
                pwd: "secret".into(),
                renomination: true,
                fingerprints: vec![Fingerprint {
                    hash: "sha-256".into(),
                    setup: "actpass".into(),
                    fingerprint: "00:AB".into(),
                }],
            }),
            r#"{"@type": "InitialSetup", "fingerprints": [{"fingerprint": "00:AB", "hash": "sha-256", "setup": "actpass"}], "pwd": "secret", "renomination": true, "ufrag": "abcd"}"#,
        ),
        (
            Message::NegotiateChannels(Channels {
                exchange_id: Number(4_000_000_000),
                contents: vec![audio, video],
            }),
            r#"{"@type": "NegotiateChannels", "contents": [{"payloadTypes": [{"channels": 2, "clockrate": 48000, "feedbackTypes": [{"subtype": "", "type": "transport-cc"}], "id": 111, "name": "opus", "parameters": {"minptime": "10", "useinbandfec": "1"}}], "rtpExtensions": [{"id": 3, "uri": "http://www.ietf.org/id/draft-holmer-rmcat-transport-wide-cc-extensions-01"}], "ssrc": "3000000000", "type": "audio"}, {"rtpExtensions": [], "ssrc": "1", "ssrcGroups": [{"semantics": "FID", "ssrcs": ["1", "2"]}], "type": "video"}], "exchangeId": "4000000000"}"#,
        ),
        (
            Message::Candidates {
                candidates: vec![Candidate {
                    sdp_string: "candidate:1 1 udp 2 192.0.2.1 3 typ host".into(),
                }],
            },
            r#"{"@type": "Candidates", "candidates": [{"sdpString": "candidate:1 1 udp 2 192.0.2.1 3 typ host"}]}"#,
        ),
    ]
}

#[test]
fn messages_of_tgcalls_are_read_and_written() {
    for (message, json) in examples() {
        let ours: serde_json::Value = serde_json::from_slice(&message.to_json().unwrap()).unwrap();
        let theirs: serde_json::Value = serde_json::from_str(json).unwrap();
        assert_eq!(ours, theirs);
        assert_eq!(Message::from_json(json.as_bytes()), Ok(message));
    }
}

#[test]
fn numbers_may_come_as_numbers_and_most_fields_may_be_missing() {
    let json = br#"{"@type":"NegotiateChannels","exchangeId":7,"contents":[{"type":"audio","ssrc":8,"payloadTypes":[{"id":111,"name":"opus","clockrate":48000}],"new":1}]}"#;
    let Ok(Message::NegotiateChannels(channels)) = Message::from_json(json) else {
        panic!("it isn't read");
    };
    assert_eq!(channels.exchange_id, Number(7));
    assert_eq!(channels.contents[0].ssrc, Number(8));
    assert_eq!(channels.contents[0].payload_types[0].channels, 0);
    let empty = Message::from_json(br#"{"@type":"NegotiateChannels","exchangeId":"7"}"#);
    let nothing = Channels {
        exchange_id: Number(7),
        contents: Vec::new(),
    };
    assert_eq!(empty, Ok(Message::NegotiateChannels(nothing)));
}

#[test]
fn anything_else_is_an_error() {
    for json in [
        r#"{"@type":"InitialSetup","ufrag":"a","pwd":"b"}"#,
        r#"{"@type":"InitialSetup","ufrag":"a","pwd":"b","fingerprints":[{}]}"#,
        r#"{"@type":"NegotiateChannels"}"#,
        r#"{"@type":"NegotiateChannels","exchangeId":"-1"}"#,
        r#"{"@type":"NegotiateChannels","exchangeId":4294967296}"#,
        r#"{"@type":"NegotiateChannels","exchangeId":"1","contents":[{"type":"smell","ssrc":"1"}]}"#,
        r#"{"@type":"Candidates","candidates":["candidate:1"]}"#,
    ] {
        let read = Message::from_json(json.as_bytes());
        assert!(matches!(read, Err(Error::Message { .. })), "{json}");
    }
}
