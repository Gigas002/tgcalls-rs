//! Compression of signaling messages: gzip when sending; gzip, zlib or nothing when
//! receiving.

use std::borrow::Cow;
use std::io::{Read, Write};

use flate2::Compression;
use flate2::read::{GzDecoder, ZlibDecoder};
use flate2::write::GzEncoder;

use crate::{Error, Result};

#[cfg(test)]
mod tests;

/// The largest message accepted, decompressed: a small packet can hold gigabytes of zeros.
pub const MAX_MESSAGE_LEN: usize = 2 * 1024 * 1024;

/// Compresses a message.
///
/// # Errors
///
/// None in practice: it writes to memory.
pub fn compress(message: &[u8]) -> Result<Vec<u8>> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder
        .write_all(message)
        .and_then(|()| encoder.finish())
        .map_err(|_| Error::Compression)
}

/// Decompresses a message, or returns it as it is if it isn't compressed.
///
/// # Errors
///
/// [`Error::Compression`] if the data is damaged, [`Error::MessageSize`] if it is longer than
/// [`MAX_MESSAGE_LEN`].
pub fn decompress(data: &[u8]) -> Result<Cow<'_, [u8]>> {
    match data {
        [0x1f, 0x8b, ..] => read_all(GzDecoder::new(data)).map(Cow::Owned),
        [0x78, 0x9c, ..] => read_all(ZlibDecoder::new(data)).map(Cow::Owned),
        _ if data.len() > MAX_MESSAGE_LEN => Err(Error::MessageSize),
        _ => Ok(Cow::Borrowed(data)),
    }
}

fn read_all(decoder: impl Read) -> Result<Vec<u8>> {
    let mut message = Vec::new();
    decoder
        .take(MAX_MESSAGE_LEN as u64 + 1)
        .read_to_end(&mut message)
        .map_err(|_| Error::Compression)?;
    if message.len() > MAX_MESSAGE_LEN {
        return Err(Error::MessageSize);
    }
    Ok(message)
}
