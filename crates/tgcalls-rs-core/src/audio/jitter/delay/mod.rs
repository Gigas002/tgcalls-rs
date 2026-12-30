//! How much sound has to wait for the packets that come late.

use std::collections::VecDeque;
use std::time::Instant;

use crate::audio::{FRAME_LEN, SAMPLE_RATE};

#[cfg(test)]
mod tests;

/// The packets it learns from: the last 10 s of the usual ones.
const HISTORY: usize = 500;
/// How many percent of the packets should arrive in time.
const IN_TIME: usize = 97;
/// The most sound that ever waits, in samples: 1 s.
const MAX_TARGET: i64 = SAMPLE_RATE as i64;

/// Learns how unevenly packets arrive.
#[derive(Debug, Default)]
pub(super) struct DelayEstimator {
    start: Option<Instant>,
    /// For each packet, when it arrived less when it was made. The two clocks have nothing in
    /// common, so only the differences between these mean something. In samples.
    transits: VecDeque<i64>,
    target: i64,
}

impl DelayEstimator {
    /// A packet made at sample `time` of the sender's arrived at `now`.
    pub(super) fn record(&mut self, now: Instant, time: i64) {
        let start = *self.start.get_or_insert(now);
        let micros = i64::try_from(now.saturating_duration_since(start).as_micros());
        let arrived = micros.unwrap_or(i64::MAX / i64::from(SAMPLE_RATE))
            * i64::from(SAMPLE_RATE / 1000)
            / 1000;
        if self.transits.len() == HISTORY {
            self.transits.pop_front();
        }
        self.transits.push_back(arrived.saturating_sub(time));

        let quickest = self.transits.iter().copied().min().unwrap_or(0);
        let mut delays: Vec<i64> = self
            .transits
            .iter()
            .map(|transit| transit.saturating_sub(quickest))
            .collect();
        let last = delays.len() - 1;
        let (_, delay, _) = delays.select_nth_unstable(last * IN_TIME / 100);
        self.target = (*delay).clamp(0, MAX_TARGET);
    }

    /// How much sound should wait, in samples: one frame to play from, and what the late
    /// packets need.
    pub(super) fn target(&self) -> usize {
        FRAME_LEN + self.target as usize
    }
}
