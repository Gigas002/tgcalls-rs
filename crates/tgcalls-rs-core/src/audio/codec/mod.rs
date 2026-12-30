//! The voice codec of every Telegram call: Opus, with the error correction that lets a lost
//! packet be rebuilt from the one after it. One library encodes and another decodes, as each is
//! better at (docs/DECISIONS.md).

use std::fmt;

use opus_pure::{OpusDecoder, OpusMode, Repacketizer, packet as opus};
use opus_rs::{Application, OpusEncoder};

use super::{FRAME_LEN, MAX_PACKET_SAMPLES, SAMPLE_RATE};
use crate::{Error, Result};

#[cfg(test)]
mod tests;

/// The bitrate tgcalls sends voice at.
pub const DEFAULT_BITRATE: u32 = 32_000;
/// Opus' own limits.
const BITRATES: std::ops::RangeInclusive<u32> = 6_000..=510_000;
/// The largest packet Opus makes of a 20 ms frame.
const MAX_FRAME_BYTES: usize = 1275;
/// Trades processor time for quality, from 0 to 10: WebRTC's choice on computers.
const COMPLEXITY: i32 = 9;

/// Turns frames of samples into packets.
pub struct Encoder {
    inner: OpusEncoder,
}

impl Encoder {
    /// An encoder for speech at [`DEFAULT_BITRATE`].
    ///
    /// # Errors
    ///
    /// [`Error::Audio`] if the codec refuses its settings.
    pub fn new() -> Result<Self> {
        let mut inner =
            OpusEncoder::new(SAMPLE_RATE as i32, 1, Application::Voip).map_err(audio_error)?;
        inner.complexity = COMPLEXITY;
        inner.use_inband_fec = true;
        let mut encoder = Self { inner };
        encoder.set_bitrate(DEFAULT_BITRATE);
        Ok(encoder)
    }

    /// Changes the bitrate, in bits per second, to the nearest one Opus has.
    pub fn set_bitrate(&mut self, bitrate: u32) {
        self.inner.bitrate_bps = bitrate.clamp(*BITRATES.start(), *BITRATES.end()) as i32;
    }

    /// Says how many percent of the packets get lost: the more, the more of the bitrate goes
    /// into rebuilding them.
    pub fn set_expected_loss(&mut self, percent: u8) {
        self.inner.packet_loss_perc = i32::from(percent.min(100));
    }

    /// Encodes one frame.
    ///
    /// # Errors
    ///
    /// [`Error::FrameLength`] if it hasn't [`FRAME_LEN`] samples, [`Error::Audio`] if the codec
    /// fails.
    pub fn encode(&mut self, frame: &[i16]) -> Result<Vec<u8>> {
        if frame.len() != FRAME_LEN {
            return Err(Error::FrameLength { len: frame.len() });
        }
        let mut packet = vec![0; MAX_FRAME_BYTES];
        let len = self
            .inner
            .encode_i16(frame, FRAME_LEN, &mut packet)
            .map_err(audio_error)?;
        packet.truncate(len);
        Ok(packet)
    }
}

impl fmt::Debug for Encoder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Encoder")
            .field("bitrate", &self.inner.bitrate_bps)
            .finish_non_exhaustive()
    }
}

/// Turns packets back into samples, and makes up for the ones that are missing.
#[derive(Debug)]
pub struct Decoder {
    inner: OpusDecoder,
}

impl Decoder {
    /// A decoder.
    ///
    /// # Errors
    ///
    /// [`Error::Audio`] if the codec refuses its settings.
    pub fn new() -> Result<Self> {
        let inner = OpusDecoder::new(SAMPLE_RATE as i32, 1).map_err(audio_error)?;
        Ok(Self { inner })
    }

    /// Decodes a packet: up to [`MAX_PACKET_SAMPLES`], whatever the sender chose.
    ///
    /// # Errors
    ///
    /// [`Error::Audio`] if it isn't an Opus packet.
    pub fn decode(&mut self, packet: &[u8]) -> Result<Vec<i16>> {
        if packet.is_empty() {
            // The codec takes an empty packet for a lost one.
            return Err(Error::Audio {
                reason: "the packet is empty".into(),
            });
        }
        let mut samples = vec![0; MAX_PACKET_SAMPLES];
        let len = self
            .inner
            .decode_s16(packet, MAX_PACKET_SAMPLES, &mut samples)
            .map_err(audio_error)?;
        samples.truncate(len);
        Ok(samples)
    }

    /// Makes up a frame in place of one that is lost, from what came before it.
    ///
    /// # Errors
    ///
    /// [`Error::Audio`] if the codec fails.
    pub fn conceal(&mut self) -> Result<Vec<i16>> {
        let mut samples = vec![0; FRAME_LEN];
        self.inner
            .decode_s16(&[], FRAME_LEN, &mut samples)
            .map_err(audio_error)?;
        Ok(samples)
    }

    /// Rebuilds the end of a lost packet from the packet after it: as much as that
    /// [carries](carried). It still has to be [decoded](Self::decode) itself.
    ///
    /// # Errors
    ///
    /// [`Error::Audio`] if `next` isn't an Opus packet.
    pub fn recover(&mut self, next: &[u8]) -> Result<Vec<i16>> {
        let len = opus::samples_per_frame(next, SAMPLE_RATE as i32).map_err(audio_error)?;
        let mut samples = vec![0; len];
        self.inner
            .decode_fec_s16(next, len, &mut samples)
            .map_err(audio_error)?;
        Ok(samples)
    }
}

/// How many samples a packet stands for; `None` if it isn't an Opus packet.
#[must_use]
pub fn duration(packet: &[u8]) -> Option<usize> {
    opus::samples_48k(packet).ok().filter(|len| *len > 0)
}

/// How many of the samples before it a packet has a second copy of, for
/// [`Decoder::recover`].
#[must_use]
pub fn carried(packet: &[u8]) -> usize {
    read_carried(packet).unwrap_or(0)
}

fn read_carried(packet: &[u8]) -> opus_pure::Result<usize> {
    if opus::mode(packet)? == OpusMode::CeltOnly {
        return Ok(0);
    }
    let len = opus::samples_per_frame(packet, SAMPLE_RATE as i32)?;
    let mut frames = Repacketizer::new();
    frames.cat(packet)?;
    let first = frames.out_range(0, 1)?;
    // RFC 6716 §4.2.3: after a bit for each 20 ms that says whether there is a voice comes one
    // that says whether there is a second copy; for stereo, all of that twice.
    let voice_bits = len.div_ceil(FRAME_LEN);
    let bits = first.get(1).copied().unwrap_or(0);
    let mono = bits >> (7 - voice_bits) & 1 == 1;
    let side = opus::channels(packet)? == 2 && bits >> (6 - 2 * voice_bits) & 1 == 1;
    Ok(if mono || side { len } else { 0 })
}

fn audio_error(e: impl fmt::Display) -> Error {
    Error::Audio {
        reason: e.to_string(),
    }
}
