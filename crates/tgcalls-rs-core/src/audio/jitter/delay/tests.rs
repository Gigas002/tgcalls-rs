use std::time::Duration;

use super::*;
use crate::audio::FRAME_LEN;

/// The target after packets every 20 ms, the n-th one `late(n)` ms late.
fn target(packets: usize, late: impl Fn(usize) -> u64) -> usize {
    let start = Instant::now();
    let mut estimator = DelayEstimator::default();
    for n in 0..packets {
        let arrived = start + Duration::from_millis(20 * n as u64 + late(n));
        estimator.record(arrived, (n * FRAME_LEN) as i64 + 123_456);
    }
    estimator.target()
}

const MS: usize = SAMPLE_RATE as usize / 1000;

#[test]
fn an_even_stream_needs_no_wait() {
    assert_eq!(DelayEstimator::default().target(), 0);
    assert_eq!(target(100, |_| 0), 0);
    assert_eq!(target(100, |_| 300), 0);
}

#[test]
fn late_packets_are_waited_for() {
    assert_eq!(target(100, |n| (n % 4) as u64 * 10), 30 * MS);
}

#[test]
fn a_rare_delay_is_not() {
    assert_eq!(target(500, |n| u64::from(n == 250) * 400), 0);
}

#[test]
fn a_bad_time_is_forgotten() {
    let late = |n: usize| if n < 200 { (n % 2) as u64 * 100 } else { 0 };
    assert_eq!(target(200, late), 100 * MS);
    assert_eq!(target(200 + HISTORY, late), 0);
}

#[test]
fn the_wait_is_bounded_whatever_the_sender_claims() {
    let now = Instant::now();
    for times in [[0, i64::MAX], [i64::MIN, i64::MAX], [i64::MAX, i64::MIN]] {
        let mut estimator = DelayEstimator::default();
        for time in times {
            estimator.record(now, time);
        }
        for _ in 0..10 {
            estimator.record(now, 0);
        }
        assert!(estimator.target() <= MAX_TARGET as usize);
    }
}
