use clap::Parser;

use super::*;
use crate::cli::{Cli, Command};

/// On a clock of its own: how long a call takes to connect depends on how busy the computer is,
/// and it doesn't wait forever.
#[tokio::test(start_paused = true)]
async fn a_call_is_made_and_reported() {
    let args = "tgcalls-rs call --seconds 1 --loss 5 --delay 10";
    let Command::Call(args) = Cli::parse_from(args.split(' ')).command else {
        unreachable!("it was asked for a call");
    };
    let mut out = Vec::new();
    run(&args, &mut out).await.unwrap();
    let out = String::from_utf8(out).unwrap();
    assert!(out.starts_with("connected after: "), "{out}");
    assert!(out.lines().all(|line| line.contains(": ")), "{out}");
}

#[test]
fn the_report_has_a_line_for_everything() {
    let mut side = Experience {
        syllables: Some(9),
        delay: Some(Duration::from_micros(61_900)),
        ..Experience::default()
    };
    side.statistics.packets = (260, 255);
    side.statistics.bytes = (30_000, 29_000);
    side.statistics.hearing.played = 240;
    side.statistics.hearing.recovered = 5;
    side.statistics.hearing.concealed = 3;
    let report = Report {
        connected_after: None,
        losses: 1,
        relayed: Some(530),
        caller: side,
        callee: Experience::default(),
    };
    let mut out = Vec::new();
    write(&report, Duration::from_millis(75), &mut out).unwrap();
    let expected = "\
connected after: 75 ms
connection lost: 1 times
relay passed on: 530 packets
caller heard: 9 syllables
caller mouth to ear: 61 ms
caller played: 240 packets
caller rebuilt: 5 packets
caller came too late: 0 packets
caller made up: 60 ms
caller sent: 260 packets, 30000 bytes
callee played: 0 packets
callee rebuilt: 0 packets
callee came too late: 0 packets
callee made up: 0 ms
callee sent: 0 packets, 0 bytes
";
    assert_eq!(String::from_utf8(out).unwrap(), expected);
}
