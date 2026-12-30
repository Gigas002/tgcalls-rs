use super::*;

#[tokio::test]
async fn packets_are_told_apart() {
    let mut line = Vec::new();
    for packet in [&b"hello"[..], b"", b"x"] {
        write(&mut line, packet).await.unwrap();
    }
    assert_eq!(line, b"\x05\0\0\0hello\0\0\0\0\x01\0\0\0x");
    let mut line = &line[..];
    for packet in [&b"hello"[..], b"", b"x"] {
        assert_eq!(read(&mut line).await.unwrap(), packet);
    }
    let end = read(&mut line).await.unwrap_err();
    assert_eq!(end.kind(), io::ErrorKind::UnexpectedEof);
}

#[tokio::test]
async fn what_is_too_long_or_cut_short_is_refused() {
    let too_long = [&65_537_u32.to_le_bytes()[..], &[0; 70_000]].concat();
    let refused = read(&mut &too_long[..]).await.unwrap_err();
    assert_eq!(refused.kind(), io::ErrorKind::InvalidData);
    let cut = read(&mut &b"\x05\0\0\0hell"[..]).await.unwrap_err();
    assert_eq!(cut.kind(), io::ErrorKind::UnexpectedEof);
}
