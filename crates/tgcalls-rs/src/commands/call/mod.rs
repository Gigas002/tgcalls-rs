//! `tgcalls-rs call`: a call between two peers on this device, and a report of it, one
//! `key: value` a line.

use std::io::{self, Write};
use std::time::Duration;

use tgcalls_rs_app::lab::{self, Experience, Report, Trial};

use crate::cli::CallArgs;
#[cfg(feature = "devices")]
use crate::cli::SoundArgs;
use crate::error::Error;

#[cfg(test)]
mod tests;

pub(super) async fn run(args: &CallArgs, out: &mut impl Write) -> Result<(), Error> {
    let trial = Trial::from(args);
    #[cfg(feature = "devices")]
    if args.sound.devices {
        return with_devices(&args.sound, trial, out).await;
    }
    finish(&lab::try_call(trial).await?, out)
}

fn finish(report: &Report, out: &mut impl Write) -> Result<(), Error> {
    let connected_after = report.connected_after.ok_or(Error::NotConnected)?;
    write(report, connected_after, out)?;
    Ok(())
}

#[cfg(feature = "devices")]
async fn with_devices(args: &SoundArgs, trial: Trial, out: &mut impl Write) -> Result<(), Error> {
    use tgcalls_rs_devices::{Choice, Status, play, record};

    let choice = |id: &Option<String>| id.clone().map_or(Choice::Default, Choice::Id);
    let (mut input, microphone) = record(choice(&args.microphone));
    let (mut output, speaker) = play(choice(&args.speaker));
    for device in [&mut input, &mut output] {
        if let Status::Failed(error) = device.changed().await {
            return Err(error.into());
        }
    }
    let report = lab::hear_yourself(trial, microphone, speaker).await?;
    finish(&report, out)?;
    for (name, device) in [("microphone", input), ("speaker", output)] {
        let (gaps, dropped) = device.troubles();
        writeln!(out, "{name} had nothing: {gaps} times")?;
        writeln!(out, "{name} was too late: {dropped} samples")?;
    }
    out.flush()?;
    Ok(())
}

fn write(report: &Report, connected_after: Duration, out: &mut impl Write) -> io::Result<()> {
    writeln!(out, "connected after: {} ms", connected_after.as_millis())?;
    writeln!(out, "connection lost: {} times", report.losses)?;
    if let Some(relayed) = report.relayed {
        writeln!(out, "relay passed on: {relayed} packets")?;
    }
    write_side("caller", &report.caller, out)?;
    write_side("callee", &report.callee, out)?;
    out.flush()
}

fn write_side(name: &str, side: &Experience, out: &mut impl Write) -> io::Result<()> {
    let Experience {
        syllables,
        delay,
        statistics,
    } = side;
    if let Some(syllables) = syllables {
        writeln!(out, "{name} heard: {syllables} syllables")?;
        match delay {
            Some(delay) => writeln!(out, "{name} mouth to ear: {} ms", delay.as_millis())?,
            None => writeln!(out, "{name} mouth to ear: unknown")?,
        }
    }
    let hearing = statistics.hearing;
    writeln!(out, "{name} played: {} packets", hearing.played)?;
    writeln!(out, "{name} rebuilt: {} packets", hearing.recovered)?;
    writeln!(out, "{name} came too late: {} packets", hearing.late)?;
    writeln!(out, "{name} made up: {} ms", hearing.concealed * 20)?;
    let ((packets, _), (bytes, _)) = (statistics.packets, statistics.bytes);
    writeln!(out, "{name} sent: {packets} packets, {bytes} bytes")
}
