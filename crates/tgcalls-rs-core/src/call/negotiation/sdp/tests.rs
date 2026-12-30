use super::*;

const SDP: &str = "v=0\r\n\
                   m=audio 9 UDP/TLS/RTP/SAVPF 111\r\n\
                   a=candidate:1 1 udp 2 192.0.2.1 5000 typ host\r\n\
                   a=candidate:2 1 udp 1 reflector-1-2.reflector 598 typ relay\r\n\
                   a=end-of-candidates\r\n\
                   a=ice-ufrag:EsAw\r\n\
                   a=mid:x\r\n\
                   m=application 9 UDP/DTLS/SCTP webrtc-datachannel\r\n\
                   a=mid:y\r\n";

#[test]
fn candidates_are_taken_out() {
    let sdp = without_candidates(SDP);
    assert_eq!(candidates(&sdp).count(), 0);
    assert_eq!(candidates(SDP).count(), 2);
    assert_eq!(sdp.lines().count(), SDP.lines().count() - 3);
    assert!(sdp.ends_with("a=mid:y\r\n"));
    assert_eq!(without_candidates(&sdp), sdp);
}

#[test]
fn the_first_attribute_of_a_name_is_found() {
    assert_eq!(attribute(SDP, "mid"), Some("x"));
    assert_eq!(attribute(SDP, "ice-ufrag"), Some("EsAw"));
    assert_eq!(attribute(SDP, "ice"), None);
    assert_eq!(attribute("", "mid"), None);
}
