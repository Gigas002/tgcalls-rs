//! The two directions of sound: numbering what the microphone gives, and one jitter buffer for
//! each stream the peer sends.

use std::time::{Duration, Instant};

use crate::Result;
use crate::audio::jitter::JitterStats;
use crate::audio::{Encoder, FRAME_LEN, JitterBuffer, SAMPLE_RATE};

#[cfg(test)]
mod tests;

/// The most streams heard at once. A peer has one; two while it changes to another.
const MAX_STREAMS: usize = 4;
/// A stream that sent nothing for this long is over.
const STREAM_END: Duration = Duration::from_secs(30);
/// The microphone may be this late before the pause becomes part of the stream.
const MAX_PAUSE: Duration = Duration::from_millis(100);

/// The microphone's side.
#[derive(Debug)]
pub(super) struct Speaking {
    encoder: Encoder,
    /// The number of the next packet's first sample. It wraps around, as it does in RTP.
    time: u32,
    last: Option<Instant>,
}

/// An encoded frame and the number of its first sample.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Spoken {
    pub(super) time: u32,
    pub(super) packet: Vec<u8>,
}

impl Speaking {
    pub(super) fn new() -> Result<Self> {
        Ok(Self {
            encoder: Encoder::new()?,
            time: 0,
            last: None,
        })
    }

    /// Encodes the 20 ms that were recorded until `now`.
    pub(super) fn encode(&mut self, now: Instant, frame: &[i16]) -> Result<Spoken> {
        let packet = self.encoder.encode(frame)?;
        let pause = self
            .last
            .map_or(Duration::ZERO, |last| now.saturating_duration_since(last));
        if pause > MAX_PAUSE {
            // The peer would take the frames after a pause for late ones.
            let samples = pause.as_millis() as u64 * u64::from(SAMPLE_RATE / 1000);
            self.time = self.time.wrapping_add(samples as u32 - FRAME_LEN as u32);
        }
        self.last = Some(now);
        let time = self.time;
        self.time = time.wrapping_add(FRAME_LEN as u32);
        Ok(Spoken { time, packet })
    }

    /// Uses this many bits per second from now on.
    pub(super) fn set_bitrate(&mut self, bitrate: u32) {
        self.encoder.set_bitrate(bitrate);
    }

    /// Takes in how much of what was sent got lost, from 0 to 1.
    pub(super) fn set_loss(&mut self, loss: f32) {
        self.encoder
            .set_expected_loss((loss.clamp(0.0, 1.0) * 100.0).ceil() as u8);
    }
}

/// The speaker's side.
#[derive(Debug, Default)]
pub(super) struct Hearing {
    streams: Vec<Stream>,
    /// What the streams that are over did.
    past: JitterStats,
}

#[derive(Debug)]
struct Stream {
    id: u32,
    last: Instant,
    buffer: JitterBuffer,
}

impl Hearing {
    /// Takes a packet of the stream `id`.
    pub(super) fn insert(
        &mut self,
        now: Instant,
        id: u32,
        time: i64,
        packet: Vec<u8>,
    ) -> Result<()> {
        let known = self.streams.iter().position(|stream| stream.id == id);
        let index = match known {
            Some(index) => index,
            None => {
                self.make_room(now);
                let buffer = JitterBuffer::new()?;
                self.streams.push(Stream {
                    id,
                    last: now,
                    buffer,
                });
                self.streams.len() - 1
            }
        };
        let stream = &mut self.streams[index];
        stream.last = now;
        stream.buffer.insert(now, time, packet);
        Ok(())
    }

    fn make_room(&mut self, now: Instant) {
        self.streams.sort_by_key(|stream| stream.last);
        let over = self
            .streams
            .iter()
            .filter(|stream| now.saturating_duration_since(stream.last) >= STREAM_END)
            .count();
        let excess = (self.streams.len() + 1).saturating_sub(MAX_STREAMS);
        for stream in self.streams.drain(..over.max(excess)) {
            self.past = sum(self.past, stream.buffer.stats());
        }
    }

    /// The next 20 ms of all streams together.
    pub(super) fn pull(&mut self) -> [i16; FRAME_LEN] {
        let mut mixed = [0; FRAME_LEN];
        for stream in &mut self.streams {
            for (to, from) in mixed.iter_mut().zip(stream.buffer.pull()) {
                *to = i16::saturating_add(*to, from);
            }
        }
        mixed
    }

    /// What all streams together did so far.
    pub(super) fn stats(&self) -> JitterStats {
        self.streams
            .iter()
            .map(|stream| stream.buffer.stats())
            .fold(self.past, sum)
    }
}

fn sum(a: JitterStats, b: JitterStats) -> JitterStats {
    JitterStats {
        played: a.played + b.played,
        recovered: a.recovered + b.recovered,
        concealed: a.concealed + b.concealed,
        late: a.late + b.late,
        squeezed: a.squeezed + b.squeezed,
        stretched: a.stretched + b.stretched,
    }
}
