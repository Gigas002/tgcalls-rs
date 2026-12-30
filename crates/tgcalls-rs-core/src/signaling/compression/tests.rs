use flate2::write::ZlibEncoder;

use super::*;

#[test]
fn a_message_survives() {
    let message = br#"{"@type":"offer","sdp":"v=0"}"#;
    let packed = compress(message).unwrap();
    assert_eq!(&packed[..2], [0x1f, 0x8b]);
    assert_eq!(decompress(&packed).unwrap(), &message[..]);
}

#[test]
fn zlib_and_plain_messages_are_read_too() {
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(b"{}").unwrap();
    let packed = encoder.finish().unwrap();
    assert_eq!(&packed[..2], [0x78, 0x9c]);
    assert_eq!(decompress(&packed).unwrap(), &b"{}"[..]);
    assert_eq!(decompress(b"{}").unwrap(), &b"{}"[..]);
    assert_eq!(decompress(b"").unwrap(), &b""[..]);
}

#[test]
fn a_message_of_the_largest_size_is_read_and_a_longer_one_is_not() {
    let packed = compress(&vec![0; MAX_MESSAGE_LEN]).unwrap();
    assert_eq!(decompress(&packed).unwrap().len(), MAX_MESSAGE_LEN);
    let bomb = compress(&vec![0; MAX_MESSAGE_LEN * 8]).unwrap();
    assert!(bomb.len() < 32 * 1024);
    assert_eq!(decompress(&bomb), Err(Error::MessageSize));
    assert_eq!(
        decompress(&vec![b' '; MAX_MESSAGE_LEN + 1]),
        Err(Error::MessageSize)
    );
}

#[test]
fn damaged_data_is_an_error() {
    let packed = compress(b"hello hello hello").unwrap();
    for len in 2..packed.len() {
        assert_eq!(decompress(&packed[..len]), Err(Error::Compression));
    }
}
