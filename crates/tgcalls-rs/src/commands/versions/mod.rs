//! `tgcalls-rs versions`: what a client may put into `phoneCallProtocol.library_versions`.

use std::io::Write;

use tgcalls_rs_app::SUPPORTED_VERSIONS;

use crate::error::Error;

#[cfg(test)]
mod tests;

pub(super) fn run(out: &mut impl Write) -> Result<(), Error> {
    for version in SUPPORTED_VERSIONS {
        writeln!(out, "{version}")?;
    }
    out.flush()?;
    Ok(())
}
