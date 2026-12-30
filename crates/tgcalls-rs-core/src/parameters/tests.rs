use super::*;

#[test]
fn what_is_on_is_read() {
    let json = r#"{"network_kcp_experiment":true,"audio_dred":false,"other":[1,{}]}"#;
    let read = Parameters::from_json(json);
    assert!(read.newest_signaling && !read.signaling_without_sctp);
    let read = Parameters::from_json(r#"{"network_signaling_nosctp":true}"#);
    assert!(!read.newest_signaling && read.signaling_without_sctp);
    let read = Parameters::from_json(r#"{"network_use_mtproto":true}"#);
    assert!(!read.newest_signaling && read.without_handshake);
    let read = Parameters::from_json(r#"{"network_standalone_reflectors":true}"#);
    assert!(!read.newest_signaling && read.known_relay_names);
}

#[test]
fn what_makes_no_sense_is_left_out() {
    let nothing = Parameters::default();
    for json in [
        "",
        "{",
        "null",
        "[]",
        "{}",
        r#"{"network_kcp_experiment":1,"network_signaling_nosctp":"true"}"#,
        r#"{"network_kcp_experiment":false}"#,
    ] {
        assert_eq!(Parameters::from_json(json), nothing, "{json}");
    }
}
