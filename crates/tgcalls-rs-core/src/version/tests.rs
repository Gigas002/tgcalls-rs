use super::*;

#[test]
fn a_name_is_read_as_the_version_that_has_it() {
    for version in SUPPORTED_VERSIONS {
        assert_eq!(version.to_string().parse(), Ok(version));
    }
    for name in ["", "11", "11.0.0 ", "2.7.7"] {
        assert_eq!(name.parse::<Version>(), Err(Error::Version));
    }
}

#[test]
fn the_versions_are_listed_once_and_newest_first() {
    assert!(SUPPORTED_VERSIONS.is_sorted_by(|a, b| a > b));
}
