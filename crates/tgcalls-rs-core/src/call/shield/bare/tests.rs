use super::*;

fn dtls(now: Instant) -> Box<dyn DtlsInstance> {
    let certificate = Bare.generate_certificate().unwrap();
    let made = Bare.new_dtls(&certificate, now, DtlsVersion::Dtls12, None);
    made.unwrap()
}

#[test]
fn it_is_over_at_once() {
    let now = Instant::now();
    let mut dtls = dtls(now);
    let mut buffer = [0; 100];
    let keys = dtls.poll_output(&mut buffer);
    assert!(matches!(keys, DtlsOutput::KeyingMaterial(..)), "{keys:?}");
    let connected = dtls.poll_output(&mut buffer);
    assert!(matches!(connected, DtlsOutput::Connected), "{connected:?}");
    let DtlsOutput::Timeout(at) = dtls.poll_output(&mut buffer) else {
        panic!("there is more");
    };
    assert!(at > now + Duration::from_secs(3600));
}

#[test]
fn data_goes_through_it() {
    let mut dtls = dtls(Instant::now());
    let mut buffer = [0; 100];
    for _ in 0..2 {
        dtls.poll_output(&mut buffer);
    }
    assert_eq!(dtls.send_application_data(b"ping").unwrap(), 4);
    let DtlsOutput::Packet(sent) = dtls.poll_output(&mut buffer) else {
        panic!("nothing is sent");
    };
    assert_eq!(sent, b"\xdc\xdc\xdc\xdcping");
    dtls.handle_packet(b"\x17\xdc\xdc\xdcpong").unwrap();
    let DtlsOutput::ApplicationData(received) = dtls.poll_output(&mut buffer) else {
        panic!("nothing is received");
    };
    assert_eq!(received, b"pong");
    dtls.handle_packet(b"\x17").unwrap();
    let nothing = dtls.poll_output(&mut buffer);
    assert!(matches!(nothing, DtlsOutput::Timeout(_)), "{nothing:?}");
}

#[test]
fn only_so_much_waits() {
    let mut dtls = dtls(Instant::now());
    let accepted = (0..1000).filter(|_| dtls.send_application_data(b"ping").unwrap() == 4);
    assert_eq!(accepted.count(), MAX_WAITING - 2);
}

#[test]
fn the_cipher_changes_nothing() {
    let mut cipher = Bare.aead_aes_128_gcm().create_cipher([1; 16], true);
    let mut sealed = [9; 20];
    cipher.encrypt(&[0; 12], &[], b"open", &mut sealed).unwrap();
    assert_eq!(sealed[..4], *b"open");
    let mut opened = [0; 4];
    let len = cipher.decrypt(&[0; 12], &[], &sealed, &mut opened).unwrap();
    assert_eq!(opened[..len], *b"open");
    assert!(cipher.encrypt(&[0; 12], &[], b"open", &mut [0; 3]).is_err());
}
