//! Playing sound a little faster or slower without changing its pitch: one period of the
//! voice is left out, or repeated, and blended with its neighbour.

use std::collections::VecDeque;

#[cfg(test)]
mod tests;

/// How many samples either function looks at: 20 ms.
pub(super) const WINDOW: usize = 960;
/// The periods searched, in samples: 2.5 to 10 ms, voices of 100 to 400 Hz.
const PERIODS: std::ops::RangeInclusive<usize> = 120..=480;
/// How much of each period is compared: 10 ms.
const COMPARED: usize = 480;
/// Only every so many samples and periods are compared.
const STEP: usize = 4;
/// How alike two periods must be, from 0 to 1, for the change not to be heard.
const ALIKE: f64 = 0.9;
/// The mean square of a sound too quiet for any change to be heard.
const QUIET: f64 = 60.0 * 60.0;

/// Leaves out a period from the start of `samples`, if that isn't heard or `insist`; returns
/// how many samples are gone.
pub(super) fn squeeze(samples: &mut VecDeque<i16>, insist: bool) -> usize {
    let Some((period, unheard)) = find_period(samples) else {
        return 0;
    };
    if !unheard && !insist {
        return 0;
    }
    for i in 0..period {
        samples[i + period] = blend(samples[i], samples[i + period], i, period);
    }
    samples.drain(..period);
    period
}

/// Repeats a period at the start of `samples`, if that isn't heard; returns how many samples
/// were added.
pub(super) fn stretch(samples: &mut VecDeque<i16>) -> usize {
    let Some((period, true)) = find_period(samples) else {
        return 0;
    };
    // The first period again, then one that turns from the second into the first.
    let repeated: Vec<i16> = (0..period)
        .map(|i| samples[i])
        .chain((0..period).map(|i| blend(samples[i + period], samples[i], i, period)))
        .collect();
    samples.drain(..period);
    for sample in repeated.into_iter().rev() {
        samples.push_front(sample);
    }
    period
}

/// The period after which the sound repeats itself best, and whether leaving one out or in
/// would go unheard.
fn find_period(samples: &VecDeque<i16>) -> Option<(usize, bool)> {
    if samples.len() < WINDOW {
        return None;
    }
    let window: Vec<f64> = samples
        .range(..WINDOW)
        .map(|sample| f64::from(*sample))
        .collect();
    let energy = |from: usize| -> f64 {
        window[from..from + COMPARED]
            .iter()
            .step_by(STEP)
            .map(|x| x * x)
            .sum()
    };
    let first = energy(0);
    let (period, likeness) = PERIODS
        .step_by(STEP)
        .map(|period| {
            let dot: f64 = window[..COMPARED]
                .iter()
                .zip(&window[period..])
                .step_by(STEP)
                .map(|(a, b)| a * b)
                .sum();
            let scale = (first * energy(period)).sqrt();
            (period, if scale > 0.0 { dot / scale } else { 0.0 })
        })
        .max_by(|(_, a), (_, b)| a.total_cmp(b))?;
    let quiet = first / ((COMPARED / STEP) as f64) < QUIET;
    Some((period, quiet || likeness >= ALIKE))
}

/// The sample `i` of `len` while `from` turns into `to`.
fn blend(from: i16, to: i16, i: usize, len: usize) -> i16 {
    let (i, len) = (i as i32, len as i32);
    ((i32::from(from) * (len - i) + i32::from(to) * i) / len) as i16
}
