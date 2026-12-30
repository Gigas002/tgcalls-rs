use super::super::tests::hex;
use super::*;

fn array<const N: usize>(text: &str) -> [u8; N] {
    hex(text).try_into().unwrap()
}

#[test]
fn a_round_is_that_of_rfc_3711() {
    let mut output = [0; 32];
    Srtp.srtp_aes_128_ecb_round(
        &hex("e1f97a0d3e018be0d64fa32c06de4139"),
        &hex("0ec675ad498afeebb6960b3aabe60000"),
        &mut output,
    );
    assert_eq!(output[..16], hex("c61e7a93744f39ee10734afe3ff7a087"));
}

#[test]
fn a_round_with_a_long_key_is_that_of_fips_197() {
    let mut output = [0; 32];
    Srtp.srtp_aes_256_ecb_round(
        &hex("000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f"),
        &hex("00112233445566778899aabbccddeeff"),
        &mut output,
    );
    assert_eq!(output[..16], hex("8ea2b7ca516745bfeafc49904b496089"));
}

fn counter() -> Box<dyn Aes128CmSha1_80Cipher> {
    let key = array("2b7e151628aed2a6abf7158809cf4f3c");
    Srtp.aes_128_cm_sha1_80().create_cipher(key, true)
}

#[test]
fn the_counter_mode_is_that_of_rfc_3711() {
    let iv = array("f0f1f2f3f4f5f6f7f8f9fafbfcfd0000");
    let mut output = [0; 40];
    counter().encrypt(&iv, &[0; 40], &mut output).unwrap();
    let expected = "e03ead0935c95e80e166b16dd92b4eb4 d23513162b02d0f72a43a2fe4a5f97ab
        41e95b3bb0a2e8dd";
    assert_eq!(output.to_vec(), hex(expected));
    let mut back = [1; 40];
    counter().decrypt(&iv, &output, &mut back).unwrap();
    assert_eq!(back, [0; 40]);
}

const IV: &str = "51753c6580c2726f20718414";
const HEADER: &str = "8040f17b8041f8d35501a0b2";
const PLAIN: &[u8] = b"Gallia est omnis divisa in partes tres";
/// RFC 7714, 16.1.1.
const SEALED_128: &str = "f24de3a3fb34de6cacba861c9d7e4bca be633bd50d294e6f42a5f47a51c7d19b
    36de3adf8833899d7f27beb16a9152cf 765ee4390cce";
/// RFC 7714, 16.2.1.
const SEALED_256: &str = "32b1de78a822fe12ef9f78fa332e33aa b18012389a58e2f3b50b2a0276ffae0f
    1ba63799b87b7aa3db36dfffd6b0f9bb 7878d7a76c13";

fn short() -> Box<dyn AeadAes128GcmCipher> {
    let key = array("000102030405060708090a0b0c0d0e0f");
    Srtp.aead_aes_128_gcm().create_cipher(key, true)
}

fn long() -> Box<dyn AeadAes256GcmCipher> {
    let key = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
    Srtp.aead_aes_256_gcm().create_cipher(array(key), true)
}

#[test]
fn packets_are_sealed_as_in_rfc_7714() {
    let (iv, header) = (array(IV), hex(HEADER));
    let mut output = [0; 54];
    let mut back = [0; 38];
    short().encrypt(&iv, &header, PLAIN, &mut output).unwrap();
    assert_eq!(output.to_vec(), hex(SEALED_128));
    let len = short().decrypt(&iv, &[&header], &output, &mut back);
    assert_eq!((len.unwrap(), &back[..]), (PLAIN.len(), PLAIN));
    long().encrypt(&iv, &header, PLAIN, &mut output).unwrap();
    assert_eq!(output.to_vec(), hex(SEALED_256));
    let len = long().decrypt(&iv, &[&header], &output, &mut back);
    assert_eq!((len.unwrap(), &back[..]), (PLAIN.len(), PLAIN));
}

#[test]
fn a_header_may_come_in_parts() {
    let header = hex(HEADER);
    let (first, second) = header.split_at(5);
    let mut back = [0; 38];
    let sealed = hex(SEALED_128);
    let len = short().decrypt(&array(IV), &[first, second], &sealed, &mut back);
    assert_eq!((len.unwrap(), &back[..]), (PLAIN.len(), PLAIN));
}

#[test]
fn nothing_is_written_of_a_packet_that_was_changed() {
    let header = hex(HEADER);
    let sealed = hex(SEALED_128);
    for bit in 0..sealed.len() * 8 {
        let mut changed = sealed.clone();
        changed[bit / 8] ^= 1 << (bit % 8);
        let mut back = [0; 38];
        let result = short().decrypt(&array(IV), &[&header], &changed, &mut back);
        assert!(result.is_err(), "{bit}");
        assert_eq!(back, [0; 38], "{bit}");
    }
    let mut back = [0; 38];
    let result = short().decrypt(&array(IV), &[&header[1..]], &sealed, &mut back);
    assert!(result.is_err());
}

#[test]
fn packets_and_room_of_any_length_are_fine() {
    let (iv, header) = (array(IV), hex(HEADER));
    let mut room = [0; 64];
    for input in 0..32 {
        for output in 0..64 {
            let (input, output) = (&[7; 32][..input], &mut room[..output]);
            let fits = output.len() >= input.len() + TAG_LEN;
            let sealed = short().encrypt(&iv, &header, input, output);
            assert_eq!(sealed.is_ok(), fits);
            assert!(short().decrypt(&iv, &[&header], input, output).is_err());
            let fits = output.len() >= input.len();
            let encrypted = counter().encrypt(&[0; 16], input, output);
            assert_eq!(encrypted.is_ok(), fits);
        }
    }
}

#[test]
fn debug_output_has_no_secrets() {
    assert_eq!(format!("{:?}", counter()), "Counter { .. }");
    assert_eq!(format!("{:?}", short()), "Gcm { .. }");
    assert_eq!(format!("{:?}", long()), "Gcm { .. }");
}
