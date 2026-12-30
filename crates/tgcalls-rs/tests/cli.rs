//! `tgcalls-rs` end to end: the real binary, with a cleared environment and a temporary HOME.

use std::path::Path;
use std::process::{Command, Output};

fn run(home: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_tgcalls-rs"))
        .args(args)
        .env_clear()
        .env("HOME", home)
        .current_dir(home)
        .output()
        .expect("tgcalls-rs runs")
}

#[test]
fn versions_are_listed_on_stdout() {
    let home = tempfile::tempdir().unwrap();
    let o = run(home.path(), &["versions"]);
    assert_eq!(
        (o.status.code(), &o.stdout[..]),
        (
            Some(0),
            &b"13.0.0\n12.0.0\n11.0.0\n10.0.0\n9.0.0\n8.0.0\n7.0.0\n"[..]
        )
    );
    assert!(o.stderr.is_empty());
}

#[test]
fn a_call_is_made_and_reported() {
    let home = tempfile::tempdir().unwrap();
    let args = ["call", "--seconds", "1", "--loss", "5", "--delay", "10"];
    let o = run(home.path(), &args);
    let out = String::from_utf8(o.stdout).unwrap();
    assert_eq!(o.status.code(), Some(0), "{out}");
    assert!(out.starts_with("connected after: "), "{out}");
    assert_eq!(out.lines().filter(|line| !line.contains(": ")).count(), 0);
    assert!(o.stderr.is_empty());
    assert_eq!(home.path().read_dir().unwrap().count(), 0);
}

/// This environment names no sound server, so the one of this device is left alone.
#[cfg(all(feature = "devices", target_os = "linux"))]
#[test]
fn no_sound_server_is_an_error() {
    let home = tempfile::tempdir().unwrap();
    for args in [&["devices"][..], &["call", "--devices"]] {
        let o = run(home.path(), args);
        assert_eq!(o.status.code(), Some(1));
        assert!(o.stdout.is_empty());
        let err = String::from_utf8(o.stderr).unwrap();
        assert!(err.contains("cannot use the sound system"), "{err}");
    }
}

#[test]
fn bad_usage_exits_with_2() {
    let home = tempfile::tempdir().unwrap();
    let o = run(home.path(), &["call", "--signaling-loss", "150"]);
    assert_eq!(o.status.code(), Some(2));
    assert!(o.stdout.is_empty());
    let err = String::from_utf8(o.stderr).unwrap();
    assert!(err.contains("not a number from 0 to 100"), "{err}");
}
