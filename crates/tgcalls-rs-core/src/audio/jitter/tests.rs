use std::time::Duration;

use super::*;
use crate::audio::Encoder;

const FRAME: Duration = Duration::from_millis(20);
/// Where the sender's clock starts: anywhere.
const START: i64 = 987_654;

/// Packets of a 300 Hz tone.
fn packets(count: usize) -> Vec<Vec<u8>> {
    let mut encoder = Encoder::new().unwrap();
    encoder.set_expected_loss(20);
    let step = std::f64::consts::TAU * 300.0 / f64::from(SAMPLE_RATE);
    (0..count)
        .map(|n| {
            let frame: Vec<i16> = (n * FRAME_LEN..(n + 1) * FRAME_LEN)
                .map(|i| ((i as f64 * step).sin() * 8000.0) as i16)
                .collect();
            encoder.encode(&frame).unwrap()
        })
        .collect()
}

/// The end of a stream.
struct Played {
    buffer: JitterBuffer,
    samples: Vec<i16>,
    /// How long after it was sent the last packet was played.
    delay: Duration,
}

/// Plays `count` packets over a network that delivers the n-th one `late(n)` ms late, or never
/// for `None`, and pulls every 20 ms until 2 s after the last one was sent.
fn play(count: usize, late: impl Fn(usize) -> Option<u64>) -> Played {
    let start = Instant::now();
    let mut arrivals: Vec<(Duration, i64, Vec<u8>)> = packets(count)
        .into_iter()
        .enumerate()
        .filter_map(|(n, packet)| {
            let at = FRAME * n as u32 + Duration::from_millis(late(n)?);
            Some((at, START + (n * FRAME_LEN) as i64, packet))
        })
        .collect();
    arrivals.sort_by_key(|(at, ..)| *at);
    let mut arrivals = arrivals.into_iter().peekable();
    let mut buffer = JitterBuffer::new().unwrap();
    let mut samples = Vec::new();
    let last = START + ((count - 1) * FRAME_LEN) as i64;
    let mut delay = None;
    for tick in 0..count as u32 + 100 {
        // Between two packets, as a real speaker's clock would be.
        let now = FRAME * tick + FRAME / 2;
        while let Some((at, time, packet)) = arrivals.next_if(|(at, ..)| *at <= now) {
            buffer.insert(start + at, time, packet);
        }
        samples.extend(buffer.pull());
        if delay.is_none() && buffer.next.is_some_and(|next| next > last) {
            delay = Some(now - FRAME * (count as u32 - 1));
        }
    }
    Played {
        buffer,
        samples,
        delay: delay.expect("the last packet was played"),
    }
}

/// Seconds of `samples` in which there is sound.
fn sounding(samples: &[i16]) -> f64 {
    let (frames, _) = samples.as_chunks::<FRAME_LEN>();
    let loud = |frame: &&[i16; FRAME_LEN]| frame.iter().any(|sample| sample.abs() > 1000);
    frames.iter().filter(loud).count() as f64 * FRAME.as_secs_f64()
}

/// The largest step between neighbouring samples.
fn roughness(samples: &[i16]) -> i32 {
    samples
        .iter()
        .zip(&samples[1..])
        .map(|(a, b)| (i32::from(*a) - i32::from(*b)).abs())
        .max()
        .unwrap()
}

/// A number below `limit` for the n-th packet, the same in every run.
fn dice(n: usize, limit: u64) -> u64 {
    let mixed = (n as u64 + 7).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    ((mixed ^ (mixed >> 29)).wrapping_mul(0xbf58_476d_1ce4_e5b9) >> 32) % limit
}

#[test]
fn an_even_stream_is_played_untouched_one_frame_later() {
    let played = play(200, |_| Some(0));
    let stats = played.buffer.stats();
    assert_eq!((stats.played, stats.recovered, stats.late), (200, 0, 0));
    assert_eq!((stats.squeezed, stats.stretched), (0, 0));

    let mut decoder = Decoder::new().unwrap();
    let decoded: Vec<i16> = packets(200)
        .iter()
        .flat_map(|packet| decoder.decode(packet).unwrap())
        .collect();
    assert_eq!(played.samples[..decoded.len()], decoded);
}

#[test]
fn uneven_arrival_is_evened_out() {
    let played = play(1000, |n| Some(dice(n, 80)));
    let stats = played.buffer.stats();
    let missed = stats.late + stats.recovered;
    assert!(missed < 40, "{stats:?}");
    assert!(
        (19.0..21.5).contains(&sounding(&played.samples)),
        "{}",
        sounding(&played.samples)
    );
    let target = played.buffer.target();
    assert!((3000..=80 * 48 + FRAME_LEN).contains(&target), "{target}");
}

#[test]
fn the_delay_goes_away_with_its_cause() {
    let played = play(1500, |n| Some(if n < 300 { dice(n, 150) } else { 0 }));
    let stats = played.buffer.stats();
    assert!(stats.squeezed > 2000, "{stats:?}");
    assert_eq!(played.buffer.target(), FRAME_LEN);
    assert!(played.delay <= FRAME * 3, "{:?}", played.delay);
    assert!(
        roughness(&played.samples) < 2000,
        "{}",
        roughness(&played.samples)
    );
}

#[test]
fn single_losses_are_rebuilt() {
    let played = play(500, |n| (n % 10 != 5).then_some(0));
    let stats = played.buffer.stats();
    assert_eq!(stats.played, 450);
    // The packet after a lost one is there in time only if the buffer holds more than a frame,
    // so some are concealed; none is skipped.
    assert!(stats.recovered + stats.concealed >= 50, "{stats:?}");
    assert!(
        (9.8..10.4).contains(&sounding(&played.samples)),
        "{}",
        sounding(&played.samples)
    );
}

#[test]
fn losses_under_jitter_are_mostly_rebuilt() {
    let played = play(1000, |n| (n % 10 != 5).then_some(dice(n, 60)));
    let stats = played.buffer.stats();
    assert!(stats.recovered > 70, "{stats:?}");
}

#[test]
fn a_burst_of_losses_does_not_add_delay() {
    let played = play(500, |n| (!(100..110).contains(&n)).then_some(0));
    let stats = played.buffer.stats();
    assert_eq!(stats.played, 490, "{stats:?}");
    assert!(played.delay <= FRAME * 3, "{:?}", played.delay);
}

#[test]
fn after_a_stall_everything_that_waited_is_played() {
    // Packets 100 to 149 all arrive 1 s after the first of them was due.
    let played = play(1000, |n| {
        Some(if (100..150).contains(&n) {
            (150 - n as u64) * 20
        } else {
            0
        })
    });
    let stats = played.buffer.stats();
    assert_eq!((stats.played, stats.late), (1000, 0), "{stats:?}");
    assert!(stats.squeezed > 40_000, "{stats:?}");
}

#[test]
fn a_silent_sender_is_waited_for() {
    // Nothing is sent for 6 s, as with a sender that doesn't send silence.
    let played = play(600, |n| (!(100..400).contains(&n)).then_some(0));
    let stats = played.buffer.stats();
    assert_eq!((stats.played, stats.late), (300, 0), "{stats:?}");
}

#[test]
fn a_sender_that_starts_again_is_heard() {
    let now = Instant::now();
    let mut buffer = JitterBuffer::new().unwrap();
    let packets = packets(20);
    for start in [START * 1000, 5, -START] {
        for (n, packet) in packets.iter().enumerate() {
            let at = now + FRAME * n as u32;
            buffer.insert(at, start + (n * FRAME_LEN) as i64, packet.clone());
            buffer.pull();
        }
    }
    assert!(buffer.stats().played >= 55, "{:?}", buffer.stats());
}

#[test]
fn nothing_but_silence_comes_from_an_empty_buffer() {
    let mut buffer = JitterBuffer::new().unwrap();
    assert_eq!(buffer.pull(), [0; FRAME_LEN]);
    assert_eq!(buffer.stats(), JitterStats::default());
}

#[test]
fn a_flood_and_nonsense_do_no_harm() {
    let now = Instant::now();
    let mut buffer = JitterBuffer::new().unwrap();
    for n in 0..10_000 {
        buffer.insert(now, n * 960, vec![0xff; 3]);
    }
    assert_eq!(buffer.packets.len(), MAX_PACKETS);
    for time in [i64::MAX, i64::MIN, 0, i64::MAX - 1, 1, -1] {
        buffer.insert(now, time, Vec::new());
        buffer.insert(now, time, vec![0x78; 50]);
        for _ in 0..5 {
            buffer.pull();
        }
    }
}
