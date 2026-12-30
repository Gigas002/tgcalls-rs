//! Sounds for tests, sample by sample.

use super::SAMPLE_RATE;

fn turns(n: usize, frequency: f64) -> f64 {
    n as f64 * frequency / f64::from(SAMPLE_RATE) * std::f64::consts::TAU
}

/// A tone. The codec doesn't take it for speech, so its packets carry no second copies.
pub(crate) fn tone(n: usize, frequency: f64) -> i16 {
    (turns(n, frequency).sin() * 8000.0) as i16
}

/// Something like a voice: a buzz with harmonics, and with syllables.
pub(crate) fn voice(n: usize) -> i16 {
    let syllables = 0.6 + 0.4 * turns(n, 4.0).sin();
    (harmonics(turns(n, 140.0) + turns(n, 2.0).sin() * 7.5, 20) * syllables * 5000.0) as i16
}

/// A voice that holds one note, almost.
pub(crate) fn buzz(n: usize, pitch: f64) -> i16 {
    (harmonics(turns(n, pitch) + turns(n, 3.0).sin() * 2.0, 11) * 4000.0) as i16
}

fn harmonics(phase: f64, count: u32) -> f64 {
    (1..=count)
        .map(|harmonic| (phase * f64::from(harmonic)).sin() / f64::from(harmonic))
        .sum()
}
