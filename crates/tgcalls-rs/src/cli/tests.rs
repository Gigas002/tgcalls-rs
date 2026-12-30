use clap::CommandFactory;

use super::*;

fn call(args: &[&str]) -> Result<CallArgs, clap::Error> {
    let args = ["tgcalls-rs", "call"].iter().chain(args);
    match Cli::try_parse_from(args)?.command {
        Command::Call(args) => Ok(args),
        Command::Versions => unreachable!("it was asked for a call"),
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
    ] {
        let refused = call(&args).unwrap_err();
        assert_eq!(refused.exit_code(), 2, "{args:?}");
    }
}
