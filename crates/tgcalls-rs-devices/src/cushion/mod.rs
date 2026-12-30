//! What lies between a device and a call. Each takes and gives sound at its own pace, on its
//! own thread, and their clocks differ a little.

use std::collections::VecDeque;
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use tgcalls_rs_app::call::{Microphone, Speaker};
use tgcalls_rs_app::{FRAME_LEN, SAMPLE_RATE};

#[cfg(test)]
mod tests;

/// The bytes of a sample: with its lowest byte first, as each system has it.
pub(crate) const SAMPLE_LEN: usize = size_of::<i16>();
const MILLISECOND: usize = SAMPLE_RATE as usize / 1000;
/// How much sound is collected before any is handed on: a frame, and as much as a device is
/// late with its next piece.
const TARGET: usize = 30 * MILLISECOND;
/// What is more than this is thrown away: the device's clock is faster, or the other side
/// stood still for a moment.
const MOST: usize = 90 * MILLISECOND;

/// Sound on its way, for both ends of it.
#[derive(Clone, Default)]
pub(crate) struct Cushion(Arc<Mutex<Inner>>);

#[derive(Default)]
struct Inner {
    samples: VecDeque<i16>,
    /// There was enough, and there has been something since.
    flowing: bool,
    /// How often sound was missing after it flowed, and how much was thrown away.
    gaps: u64,
    dropped: u64,
    /// How often the device came.
    visits: u64,
}

impl Cushion {
    fn inner(&self) -> MutexGuard<'_, Inner> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The device has recorded this.
    pub(crate) fn recorded(&self, samples: impl Iterator<Item = i16>) {
        let mut inner = self.inner();
        inner.visits += 1;
        inner.push(samples);
    }

    /// The device plays this next.
    pub(crate) fn to_play(&self, samples: &mut [i16]) {
        let mut inner = self.inner();
        inner.visits += 1;
        inner.pull(samples);
    }

    /// The device has recorded these samples.
    pub(crate) fn recorded_bytes(&self, bytes: &[u8]) {
        let (samples, _) = bytes.as_chunks::<SAMPLE_LEN>();
        self.recorded(samples.iter().copied().map(i16::from_le_bytes));
    }

    /// Fills in the samples that the device plays next, and says how many bytes they are: an
    /// odd one stays as it is.
    pub(crate) fn bytes_to_play(&self, bytes: &mut [u8]) -> usize {
        let (chunks, _) = bytes.as_chunks_mut::<SAMPLE_LEN>();
        let mut samples = vec![0; chunks.len()];
        self.to_play(&mut samples);
        for (chunk, sample) in chunks.iter_mut().zip(&samples) {
            *chunk = sample.to_le_bytes();
        }
        samples.len() * SAMPLE_LEN
    }

    /// How often the device came: a number that stands still means it is gone.
    #[cfg_attr(
        not(target_os = "linux"),
        allow(
            dead_code,
            reason = "only PulseAudio doesn't say that a device is gone"
        )
    )]
    pub(crate) fn visits(&self) -> u64 {
        self.inner().visits
    }

    /// Another device takes over: what the last one left is of no use.
    pub(crate) fn clear(&self) {
        let mut inner = self.inner();
        inner.samples.clear();
        inner.flowing = false;
    }

    /// How often sound was missing, and how many samples were too many.
    pub(crate) fn troubles(&self) -> (u64, u64) {
        let inner = self.inner();
        (inner.gaps, inner.dropped)
    }
}

impl Inner {
    fn push(&mut self, samples: impl Iterator<Item = i16>) {
        self.samples.extend(samples);
        if self.samples.len() > MOST {
            let excess = self.samples.len() - TARGET;
            self.samples.drain(..excess);
            self.dropped += excess as u64;
        }
    }

    /// Fills in what there is, and silence for the rest.
    fn pull(&mut self, out: &mut [i16]) {
        self.flowing |= self.samples.len() >= TARGET;
        let there = match self.flowing {
            true => out.len().min(self.samples.len()),
            false => 0,
        };
        let (sound, silence) = out.split_at_mut(there);
        for (out, sample) in sound.iter_mut().zip(self.samples.drain(..there)) {
            *out = sample;
        }
        silence.fill(0);
        if self.flowing && !silence.is_empty() {
            self.flowing = false;
            self.gaps += 1;
        }
    }
}

impl fmt::Debug for Cushion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Cushion")
            .field("samples", &self.inner().samples.len())
            .finish_non_exhaustive()
    }
}

/// The microphone of a call: whatever device is recording at the moment.
#[derive(Debug)]
pub struct Recorder(pub(crate) Cushion);

impl Microphone for Recorder {
    fn record(&mut self, frame: &mut [i16; FRAME_LEN]) {
        self.0.inner().pull(frame);
    }
}

/// The speaker of a call: whatever device is playing at the moment.
#[derive(Debug)]
pub struct Player(pub(crate) Cushion);

impl Speaker for Player {
    fn play(&mut self, frame: &[i16; FRAME_LEN]) {
        self.0.inner().push(frame.iter().copied());
    }
}
