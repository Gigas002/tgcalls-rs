//! The subcommands, one module each. They write to the `Write` they are given, so tests
//! capture the output without a process.

mod call;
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
        Command::Call(args) => call::run(args, out),
    };
    match done {
        Err(Error::Output(e)) if e.kind() == io::ErrorKind::BrokenPipe => Ok(()),
        done => done,
    }
}
