use super::*;

#[test]
fn the_default_device_is_marked() {
    let device = |id: &str, is_default| Device {
        id: id.into(),
        name: format!("The {id}"),
        is_default,
    };
    let mut out = Vec::new();
    let devices = [device("headset", false), device("speakers", true)];
    write("speaker", &devices, &mut out).unwrap();
    let expected = "\
speaker: headset: The headset
speaker: speakers: The speakers (default)
";
    assert_eq!(String::from_utf8(out).unwrap(), expected);
}
