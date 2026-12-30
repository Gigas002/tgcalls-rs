//! Packets on a connection to a relay: each after its length.

use std::io;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

#[cfg(test)]
mod tests;

/// What a connection starts with, for the server to know what follows.
pub(crate) const PROLOGUE: [u8; 4] = [0xee; 4];
/// The longest packet the original takes.
const MAX_LEN: usize = 64 * 1024;

/// Reads the next packet.
///
/// # Errors
///
/// If the connection ends, or what comes isn't a packet.
pub(crate) async fn read(reader: &mut (impl AsyncRead + Unpin)) -> io::Result<Vec<u8>> {
    let len = reader.read_u32_le().await?;
    let len = usize::try_from(len).unwrap_or(usize::MAX);
    if len > MAX_LEN {
        let error = format!("a packet of {len} bytes");
        return Err(io::Error::new(io::ErrorKind::InvalidData, error));
    }
    let mut packet = vec![0; len];
    reader.read_exact(&mut packet).await?;
    Ok(packet)
}

/// Writes a packet.
///
/// # Errors
///
/// If the connection ends, or the packet is longer than any may be.
pub(crate) async fn write(writer: &mut (impl AsyncWrite + Unpin), packet: &[u8]) -> io::Result<()> {
    let len = u32::try_from(packet.len()).map_err(io::Error::other)?;
    // At once, for each write is a segment of its own.
    let frame = [&len.to_le_bytes(), packet].concat();
    writer.write_all(&frame).await
}
