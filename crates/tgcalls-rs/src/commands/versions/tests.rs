use super::*;

#[test]
fn one_version_a_line() {
    let mut out = Vec::new();
    run(&mut out).unwrap();
    assert_eq!(out, b"11.0.0\n10.0.0\n");
}
