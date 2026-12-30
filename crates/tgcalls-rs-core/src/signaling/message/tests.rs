use super::*;

/// A message and the JSON tgcalls writes for it (its keys are sorted).
fn examples() -> Vec<(Message, &'static str)> {
    vec![
        (
            Message::Offer {
                sdp: "v=0\r\n".into(),
            },
            r#"{"@type": "offer", "sdp": "v=0\r\n"}"#,
        ),
        (
            Message::Answer {
                sdp: "v=0\r\n".into(),
            },
            r#"{"@type": "answer", "sdp": "v=0\r\n"}"#,
        ),
        (
            Message::Candidate {
                sdp: "candidate:1 1 udp 2 192.0.2.1 3 typ host".into(),
                mid: "0".into(),
                mline: 0,
            },
            r#"{"@type": "candidate", "mid": "0", "mline": 0, "sdp": "candidate:1 1 udp 2 192.0.2.1 3 typ host"}"#,
        ),
        (
            Message::MediaState(MediaState {
                muted: true,
                low_battery: false,
                video_state: VideoState::Active,
                video_rotation: Rotation::Quarter,
                screencast_state: VideoState::Suspended,
            }),
            r#"{"@type": "MediaState", "lowBattery": false, "muted": true, "screencastState": "suspended", "videoRotation": 90, "videoState": "active"}"#,
        ),
    ]
}

#[test]
fn messages_of_tgcalls_are_read() {
    for (message, json) in examples() {
        assert_eq!(Message::from_json(json.as_bytes()), Ok(message));
    }
}

#[test]
fn messages_have_the_fields_of_tgcalls() {
    for (message, json) in examples() {
        let ours: serde_json::Value = serde_json::from_slice(&message.to_json().unwrap()).unwrap();
        let theirs: serde_json::Value = serde_json::from_str(json).unwrap();
        assert_eq!(ours, theirs);
    }
}

#[test]
fn a_media_state_may_leave_fields_out_or_hold_new_ones() {
    let json = br#"{"@type":"MediaState","videoState":"holographic","videoRotation":45,"new":1}"#;
    assert_eq!(
        Message::from_json(json),
        Ok(Message::MediaState(MediaState::default()))
    );
}

#[test]
fn anything_else_is_an_error() {
    for json in [
        "",
        "[]",
        "{}",
        r#"{"@type":"offer"}"#,
        r#"{"@type":"offer","sdp":1}"#,
        r#"{"@type":"candidate","sdp":"","mline":0}"#,
        r#"{"@type":"MediaState","muted":"yes"}"#,
    ] {
        assert!(
            matches!(
                Message::from_json(json.as_bytes()),
                Err(Error::Message { .. })
            ),
            "{json}"
        );
    }
}

#[test]
fn an_error_quotes_the_peer_without_control_characters() {
    let json = format!(r#"{{"@type":"\u001b]0;title\u0007{}"}}"#, "x".repeat(1000));
    let Err(Error::Message { reason }) = Message::from_json(json.as_bytes()) else {
        panic!("an unknown type was accepted");
    };
    assert!(reason.contains("title"), "{reason}");
    assert!(!reason.contains(char::is_control));
    assert_eq!(reason.chars().count(), MAX_REASON_CHARS);
}

#[test]
fn deep_nesting_is_an_error() {
    let json = format!(r#"{{"@type":"offer","x":{}"#, "[".repeat(100_000));
    assert!(Message::from_json(json.as_bytes()).is_err());
}
