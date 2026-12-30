use clap::CommandFactory;
use tgcalls_rs_app::SUPPORTED_VERSIONS;

use super::*;

fn call(args: &[&str]) -> Result<CallArgs, clap::Error> {
    let args = ["tgcalls-rs", "call"].iter().chain(args);
    match Cli::try_parse_from(args)?.command {
        Command::Call(args) => Ok(args),
        _ => unreachable!("it was asked for a call"),
    }
}

#[test]
fn the_definition_is_sound() {
    Cli::command().debug_assert();
}

#[test]
fn a_call_is_perfect_by_default() {
    let trial = Trial::from(&call(&[]).unwrap());
    assert_eq!(trial.talk, Duration::from_secs(5));
    assert_eq!((trial.conditions.loss, trial.signaling_loss), (0.0, 0.0));
    assert_eq!(
        (trial.conditions.delay, trial.relay),
        (Duration::ZERO, None)
    );
}

#[test]
fn a_relay_is_reached_by_udp_unless_told_otherwise() {
    for (args, relay) in [
        (&["--relay"][..], Transport::Udp),
        (&["--relay", "udp"], Transport::Udp),
        (&["--relay", "tcp"], Transport::Tcp),
        (&["--relay", "--seed", "3"], Transport::Udp),
    ] {
        assert_eq!(Trial::from(&call(args).unwrap()).relay, Some(relay));
    }
}

#[test]
fn a_call_is_in_the_version_asked_for() {
    let version = |args: &[&str]| Trial::from(&call(args).unwrap()).version;
    assert_eq!(version(&[]), Version::V11);
    for wanted in SUPPORTED_VERSIONS {
        assert_eq!(version(&["--protocol", wanted.as_str()]), wanted);
    }
}

#[test]
fn a_call_does_what_the_server_asks_for() {
    let json = r#"{"network_use_mtproto": true, "audio_dred": false}"#;
    let trial = Trial::from(&call(&["--parameters", json]).unwrap());
    assert!(trial.parameters.without_handshake);
}

#[test]
fn flags_make_the_network_worse() {
    let args = ["--loss", "12.5", "--delay", "80", "--signaling-loss", "50%"];
    let trial = Trial::from(&call(&args).unwrap());
    assert_eq!((trial.conditions.loss, trial.signaling_loss), (0.125, 0.5));
    assert_eq!(trial.conditions.delay, Duration::from_millis(80));
}

#[test]
fn nonsense_is_refused() {
    for args in [
        ["--loss", "101"],
        ["--loss", "NaN"],
        ["--loss", "much"],
        ["--signaling-loss", "-1"],
        ["--delay", "401"],
        ["--seconds", "0"],
        ["--relay", "smoke"],
        ["--protocol", "2.7.7"],
        ["--parameters", r#"{"network_use_mtproto": 1}"#],
        ["--parameters", "network_use_mtproto"],
    ] {
        let refused = call(&args).unwrap_err();
        assert_eq!(refused.exit_code(), 2, "{args:?}");
    }
}

#[cfg(feature = "devices")]
#[test]
fn a_device_is_chosen_only_if_devices_take_part() {
    let sound = call(&["--devices", "--speaker", "headset"]).unwrap().sound;
    assert!(sound.devices);
    assert_eq!(
        (sound.microphone, sound.speaker),
        (None, Some("headset".into()))
    );
    assert!(!call(&[]).unwrap().sound.devices);
    for device in ["--speaker", "--microphone"] {
        assert!(call(&[device, "headset"]).is_err());
    }
}
