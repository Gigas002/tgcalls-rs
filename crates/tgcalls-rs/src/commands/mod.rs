//! The subcommands, one module each. They write to the `Write` they are given, so tests
//! capture the output without a process.

mod call;
#[cfg(feature = "devices")]
mod devices;
mod versions;

use std::io::{self, Write};

use crate::cli::Command;
use crate::error::Error;

/// Runs a command. A closed output (`tgcalls-rs versions | head`) isn't an error.
///
/// # Errors
///
/// What the command fails with.
pub fn run(command: &Command, out: &mut impl Write) -> Result<(), Error> {
    let done = match command {
        Command::Versions => versions::run(out),
        Command::Call(args) => runtime()?.block_on(call::run(args, out)),
        #[cfg(feature = "devices")]
        Command::Devices => runtime()?.block_on(devices::run(out)),
    };
    match done {
        Err(Error::Output(e)) if e.kind() == io::ErrorKind::BrokenPipe => Ok(()),
        done => done,
    }
}

fn runtime() -> Result<tokio::runtime::Runtime, Error> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(Error::Start)
}
