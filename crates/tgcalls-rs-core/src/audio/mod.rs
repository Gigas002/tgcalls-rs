//! Sound: 48 kHz, one channel, 16-bit samples.

#[cfg(feature = "audio-processing")]
pub mod cleaning;
pub mod codec;
pub mod jitter;
#[cfg(test)]
pub(crate) mod signals;

pub use codec::{Decoder, Encoder};
pub use jitter::JitterBuffer;

/// Samples per second of everything here.
pub const SAMPLE_RATE: u32 = 48_000;
/// Samples in one encoded frame: 20 ms.
pub const FRAME_LEN: usize = 960;
/// The most samples one packet can hold: 120 ms, Opus' limit.
pub const MAX_PACKET_SAMPLES: usize = 5760;
