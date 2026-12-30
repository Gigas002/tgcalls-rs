use super::*;

#[test]
fn a_key_of_the_wrong_length_is_refused() {
    for len in [0, 255, 257] {
        assert_eq!(
            CallKey::new(&vec![1; len], Role::Caller).err(),
            Some(Error::KeyLength { len })
        );
    }
}

#[test]
fn debug_output_does_not_show_the_key() {
    let key = CallKey::new(&[0xab; KEY_LEN], Role::Callee).unwrap();
    assert_eq!(format!("{key:?}"), "CallKey { role: Callee, .. }");
}

#[test]
fn a_part_is_the_bytes_at_its_offset() {
    let bytes: Vec<u8> = (0..=255).collect();
    let key = CallKey::new(&bytes, Role::Caller).unwrap();
    assert_eq!(key.part::<3>(88), [88, 89, 90]);
    assert_eq!(key.part::<4>(252), [252, 253, 254, 255]);
}

#[test]
fn each_role_is_the_other_ones_peer() {
    assert_eq!(Role::Caller.peer(), Role::Callee);
    assert_eq!(Role::Callee.peer(), Role::Caller);
}
