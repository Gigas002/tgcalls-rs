//! Makes what a microphone in a room records fit to be sent: without what the speaker next to
//! it plays, without steady noise, and as loud as a voice should be.

use std::fmt;

use sonora::config::{
    AdaptiveDigital, EchoCanceller, GainController2, HighPassFilter, NoiseSuppression,
    NoiseSuppressionLevel,
};
use sonora::{AudioProcessing, Config, StreamConfig};

use super::{FRAME_LEN, SAMPLE_RATE};
use crate::{Error, Result};

#[cfg(test)]
mod tests;

/// The processing works on 10 ms at a time.
const PART_LEN: usize = FRAME_LEN / 2;

/// What to do with the sound of a microphone. By default all of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cleaning {
    /// Remove what the speaker plays.
    pub echo: bool,
    /// Remove steady noise.
    pub noise: bool,
    /// Bring voices to the same level.
    pub level: bool,
}

impl Default for Cleaning {
    fn default() -> Self {
        Self {
            echo: true,
            noise: true,
            level: true,
        }
    }
}

/// Cleans the sound of one microphone.
pub struct Cleaner {
    inner: Box<AudioProcessing>,
}

impl Cleaner {
    /// A cleaner that does this.
    #[must_use]
    pub fn new(cleaning: Cleaning) -> Self {
        let Cleaning { echo, noise, level } = cleaning;
        // The settings of WebRTC's voice engine.
        let config = Config {
            high_pass_filter: (echo || noise).then(HighPassFilter::default),
            echo_canceller: echo.then(EchoCanceller::default),
            noise_suppression: noise.then(|| NoiseSuppression {
                level: NoiseSuppressionLevel::High,
                ..NoiseSuppression::default()
            }),
            gain_controller2: level.then(|| GainController2 {
                adaptive_digital: Some(AdaptiveDigital::default()),
                ..GainController2::default()
            }),
            ..Config::default()
        };
        let stream = StreamConfig::new(SAMPLE_RATE, 1);
        let inner = AudioProcessing::builder()
            .config(config)
            .capture_config(stream)
            .render_config(stream)
            .build();
        Self {
            inner: Box::new(inner),
        }
    }

    /// Takes in what the speaker is about to play.
    ///
    /// # Errors
    ///
    /// [`Error::Audio`] if it can't be used.
    pub fn play(&mut self, frame: &[i16; FRAME_LEN]) -> Result<()> {
        let mut unused = [0; PART_LEN];
        for part in frame.as_chunks::<PART_LEN>().0 {
            self.inner
                .process_render_i16(part, &mut unused)
                .map_err(cleaning_error)?;
        }
        Ok(())
    }

    /// Cleans what the microphone recorded.
    ///
    /// # Errors
    ///
    /// [`Error::Audio`] if it can't be used.
    pub fn clean(&mut self, frame: &mut [i16; FRAME_LEN]) -> Result<()> {
        let recorded = *frame;
        let (from, _) = recorded.as_chunks::<PART_LEN>();
        let (to, _) = frame.as_chunks_mut::<PART_LEN>();
        for (from, to) in from.iter().zip(to) {
            self.inner
                .process_capture_i16(from, to)
                .map_err(cleaning_error)?;
        }
        Ok(())
    }
}

impl fmt::Debug for Cleaner {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Cleaner").finish_non_exhaustive()
    }
}

fn cleaning_error(e: sonora::Error) -> Error {
    Error::Audio {
        reason: e.to_string(),
    }
}
