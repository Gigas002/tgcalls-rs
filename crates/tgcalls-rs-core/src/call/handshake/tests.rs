use super::*;

fn begin(now: Instant) -> Box<dyn DtlsInstance> {
    let certificate = Patient.generate_certificate().unwrap();
    let mut dtls = Patient
        .new_dtls(&certificate, now, DtlsVersion::Dtls12, None)
        .unwrap();
    dtls.set_active(true);
    dtls.handle_timeout(now).unwrap();
    dtls
}

/// What there is to send, and when to come again.
fn poll(dtls: &mut dyn DtlsInstance) -> (usize, Instant) {
    let mut buffer = [0; 2000];
    let mut packets = 0;
    loop {
        match dtls.poll_output(&mut buffer) {
            DtlsOutput::Packet(_) => packets += 1,
            DtlsOutput::Timeout(at) => return (packets, at),
            other => panic!("{other:?}"),
        }
    }
}

#[test]
fn what_gets_lost_is_sent_again_soon() {
    let start = Instant::now();
    let mut dtls = begin(start);
    let (first, at) = poll(&mut *dtls);
    assert!(first > 0);
    assert!(at - start < RESEND_AFTER * 3 / 2, "{:?}", at - start);
    dtls.handle_timeout(at).unwrap();
    assert_eq!(poll(&mut *dtls).0, first);
}

#[test]
fn a_handshake_goes_on_for_as_long_as_a_call_waits() {
    let start = Instant::now();
    let mut dtls = begin(start);
    loop {
        let (_, at) = poll(&mut *dtls);
        if dtls.handle_timeout(at).is_err() {
            assert!(at - start > Duration::from_secs(20), "{:?}", at - start);
            return;
        }
    }
}

#[test]
fn debug_output_has_no_secrets() {
    let dtls = begin(Instant::now());
    assert_eq!(format!("{dtls:?}"), "Handshake { .. }");
}
