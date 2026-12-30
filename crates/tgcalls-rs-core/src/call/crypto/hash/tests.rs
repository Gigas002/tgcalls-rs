use super::super::tests::hex;
use super::*;

#[test]
fn a_hash_with_a_key_is_that_of_rfc_2202() {
    let hash = |key: &[u8], payloads: &[&[u8]]| Hashes.sha1_hmac(key, payloads).to_vec();
    assert_eq!(
        hash(&[0x0b; 20], &[b"Hi There"]),
        hex("b617318655057264e28bc0b6fb378c8ef146be00")
    );
    assert_eq!(
        hash(b"Jefe", &[b"what do ya want ", b"for nothing?"]),
        hex("effcdf6ae5eb2fa2d27416d5f184df9c259a7c79")
    );
    let text = b"Test Using Larger Than Block-Size Key - Hash Key First";
    assert_eq!(
        hash(&[0xaa; 80], &[text]),
        hex("aa4ae5e15272d00e95705637ce8a3b55ed402112")
    );
}

#[test]
fn hashes_are_those_of_fips_180() {
    assert_eq!(
        Hashes.sha1(b"abc").to_vec(),
        hex("a9993e364706816aba3e25717850c26c9cd0d89d")
    );
    assert_eq!(
        Hashes.sha256(b"abc").to_vec(),
        hex("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
    );
}
