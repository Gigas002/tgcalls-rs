use p256::ecdsa::VerifyingKey;
use p256::ecdsa::signature::Verifier;
use p256::pkcs8::DecodePrivateKey;
use x509_cert::Certificate;
use x509_cert::der::Decode;
use x509_cert::der::referenced::OwnedToRef;

use super::*;

fn read(made: &DtlsCert) -> Certificate {
    Certificate::from_der(&made.certificate).unwrap()
}

#[test]
fn a_certificate_is_signed_with_its_own_key() {
    let made = certificate().unwrap();
    let certificate = read(&made);
    let content = certificate.tbs_certificate();
    let key = content.subject_public_key_info().owned_to_ref();
    let key = VerifyingKey::try_from(key).unwrap();
    let signature = DerSignature::from_bytes(certificate.signature().raw_bytes()).unwrap();
    key.verify(&content.to_der().unwrap(), &signature).unwrap();
    let private = SigningKey::from_pkcs8_der(&made.private_key).unwrap();
    assert_eq!(private.verifying_key(), &key);
}

#[test]
fn a_certificate_says_what_those_of_webrtc_do() {
    let certificate = read(&certificate().unwrap());
    let content = certificate.tbs_certificate();
    assert_eq!(content.subject().to_string(), "CN=WebRTC");
    assert_eq!(content.issuer(), content.subject());
    let dates = content.validity();
    assert_eq!(dates.not_before.to_string(), "2000-01-01T00:00:00Z");
    assert_eq!(dates.not_after.to_string(), "2049-12-31T23:59:59Z");
}

#[test]
fn every_certificate_is_another() {
    let (first, second) = (certificate().unwrap(), certificate().unwrap());
    assert_ne!(first.private_key, second.private_key);
    let serial = |made| read(made).tbs_certificate().serial_number().clone();
    assert_ne!(serial(&first), serial(&second));
}
