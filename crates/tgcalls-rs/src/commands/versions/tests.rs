use super::*;

#[test]
fn one_version_a_line() {
    let mut out = Vec::new();
    run(&mut out).unwrap();
    assert_eq!(
        out,
        b"13.0.0\n12.0.0\n11.0.0\n10.0.0\n9.0.0\n8.0.0\n7.0.0\n"
    );
}
