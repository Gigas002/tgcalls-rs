//! `tgcalls-rs call`: a call between two peers on this device, and a report of it, one
//! `key: value` a line.

use std::io::{self, Write};
use std::time::Duration;

use tgcalls_rs_app::lab::{self, Experience, Report, Trial};

use crate::cli::CallArgs;
use crate::error::Error;

#[cfg(test)]
mod tests;

pub(super) fn run(args: &CallArgs, out: &mut impl Write) -> Result<(), Error> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(Error::Start)?;
    let report = runtime.block_on(lab::try_call(Trial::from(args)))?;
    let connected_after = report.connected_after.ok_or(Error::NotConnected)?;
    write(&report, connected_after, out)?;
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
    writeln!(out, "{name} heard: {syllables} syllables")?;
    match delay {
        Some(delay) => writeln!(out, "{name} mouth to ear: {} ms", delay.as_millis())?,
        None => writeln!(out, "{name} mouth to ear: unknown")?,
    }
    let hearing = statistics.hearing;
    writeln!(out, "{name} played: {} packets", hearing.played)?;
    writeln!(out, "{name} rebuilt: {} packets", hearing.recovered)?;
    writeln!(out, "{name} came too late: {} packets", hearing.late)?;
    writeln!(out, "{name} made up: {} ms", hearing.concealed * 20)?;
    let ((packets, _), (bytes, _)) = (statistics.packets, statistics.bytes);
    writeln!(out, "{name} sent: {packets} packets, {bytes} bytes")
}
