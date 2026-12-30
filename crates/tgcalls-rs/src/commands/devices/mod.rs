//! `tgcalls-rs devices`: the microphones and speakers, one a line, with the id by which `call`
//! takes them.

use std::io::{self, Write};

use tgcalls_rs_devices::{Device, microphones, speakers};

use crate::error::Error;

#[cfg(test)]
mod tests;

pub(super) async fn run(out: &mut impl Write) -> Result<(), Error> {
    write("microphone", &microphones().await?, out)?;
    write("speaker", &speakers().await?, out)?;
    out.flush()?;
    Ok(())
}

fn write(kind: &str, devices: &[Device], out: &mut impl Write) -> io::Result<()> {
    for Device {
        id,
        name,
        is_default,
    } in devices
    {
        let mark = if *is_default { " (default)" } else { "" };
        writeln!(out, "{kind}: {id}: {name}{mark}")?;
    }
    Ok(())
}
