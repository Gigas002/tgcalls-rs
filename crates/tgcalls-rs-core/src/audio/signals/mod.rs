//! Sounds for tests, sample by sample.

use super::SAMPLE_RATE;

fn turns(n: usize, frequency: f64) -> f64 {
    n as f64 * frequency / f64::from(SAMPLE_RATE) * std::f64::consts::TAU
}

/// A tone. The codec doesn't take it for speech, so its packets carry no second copies.
pub(super) fn tone(n: usize, frequency: f64) -> i16 {
    (turns(n, frequency).sin() * 8000.0) as i16
}

/// Something like a voice: a buzz with harmonics, and with syllables.
pub(super) fn voice(n: usize) -> i16 {
    let pitch = turns(n, 140.0) + turns(n, 2.0).sin() * 7.5;
    let buzz: f64 = (1..=20)
        .map(|harmonic| (pitch * f64::from(harmonic)).sin() / f64::from(harmonic))
        .sum();
    let syllables = 0.6 + 0.4 * turns(n, 4.0).sin();
    (buzz * syllables * 5000.0) as i16
}
