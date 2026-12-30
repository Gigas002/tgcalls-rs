use std::time::Duration;

use opus_pure::{Application, OpusEncoder};

use super::*;
use crate::audio::signals;

const FRAME: Duration = Duration::from_millis(20);
/// Where the sender's clock starts: anywhere.
const START: i64 = 987_654;

/// Packets of a sound, each `len` samples long.
fn packets_of(sound: Sound, len: usize, count: usize) -> Vec<Vec<u8>> {
    let rate = SAMPLE_RATE as i32;
    let mut encoder = OpusEncoder::new(rate, 1, Application::Voip).unwrap();
    encoder.bitrate_bps = 32_000;
    encoder.use_inband_fec = true;
    encoder.packet_loss_perc = 20;
    (0..count)
        .map(|n| {
            let frame: Vec<i16> = (n * len..(n + 1) * len).map(sound).collect();
            let mut packet = vec![0; 1275 * 6];
            let size = encoder.encode_s16(&frame, len, &mut packet).unwrap();
            packet.truncate(size);
            packet
        })
        .collect()
}

/// A sound, sample by sample.
type Sound = fn(usize) -> i16;

/// Played evenly it has no steps, so a click is found easily.
fn tone(n: usize) -> i16 {
    signals::tone(n, 300.0)
}

/// The end of a stream.
struct Played {
    buffer: JitterBuffer,
    samples: Vec<i16>,
    /// How long after it was sent the last packet was played.
    delay: Duration,
    /// How many packets that never came the one after them could rebuild.
    rebuildable: u64,
}

/// Plays `count` packets over a network that delivers the n-th one `late(n)` ms late, or never
/// for `None`, and pulls every 20 ms until 2 s after the last one was sent.
fn play(count: usize, late: impl Fn(usize) -> Option<u64>) -> Played {
    play_sound(tone, FRAME_LEN, count, late)
}

/// The same with another sound, in packets of `len` samples.
fn play_sound(
    sound: Sound,
    len: usize,
    count: usize,
    late: impl Fn(usize) -> Option<u64>,
) -> Played {
    let frames = (len / FRAME_LEN) as u32;
    let start = Instant::now();
    let packets = packets_of(sound, len, count);
    let rebuildable = (0..count - 1)
        .filter(|n| late(*n).is_none() && late(n + 1).is_some())
        .filter(|n| codec::carried(&packets[n + 1]) > 0)
        .count() as u64;
    let mut arrivals: Vec<(Duration, i64, Vec<u8>)> = packets
        .into_iter()
        .enumerate()
        .filter_map(|(n, packet)| {
            let at = FRAME * frames * n as u32 + Duration::from_millis(late(n)?);
            Some((at, START + (n * len) as i64, packet))
        })
        .collect();
    arrivals.sort_by_key(|(at, ..)| *at);
    let mut arrivals = arrivals.into_iter().peekable();
    let mut buffer = JitterBuffer::new().unwrap();
    let mut samples = Vec::new();
    let last = START + ((count - 1) * len) as i64;
    let mut delay = None;
    for tick in 0..count as u32 * frames + 100 {
        // Between two packets, as a real speaker's clock would be.
        let now = FRAME * tick + FRAME / 2;
        while let Some((at, time, packet)) = arrivals.next_if(|(at, ..)| *at <= now) {
            buffer.insert(start + at, time, packet);
        }
        samples.extend(buffer.pull());
        if delay.is_none() && buffer.next.is_some_and(|next| next > last) {
            delay = Some(now - FRAME * frames * (count as u32 - 1));
        }
    }
    Played {
        buffer,
        samples,
        delay: delay.expect("the last packet was played"),
        rebuildable,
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
    let decoded: Vec<i16> = packets_of(tone, FRAME_LEN, 200)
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
    let played = play_sound(signals::voice, FRAME_LEN, 1000, |n| {
        (n % 10 != 5).then_some(0)
    });
    let stats = played.buffer.stats();
    assert_eq!(stats.played, 900);
    // Only the first few come before the buffer waits for the packet after a lost one.
    let rebuildable = played.rebuildable;
    assert!(
        rebuildable > 50 && stats.recovered + 6 >= rebuildable,
        "{rebuildable} {stats:?}"
    );
    assert!(played.delay <= FRAME * 3, "{:?}", played.delay);
    let heard = sounding(&played.samples);
    assert!((19.8..20.4).contains(&heard), "{heard}");
}

#[test]
fn a_rare_loss_adds_no_delay() {
    let played = play_sound(signals::voice, FRAME_LEN, 1000, |n| {
        (n % 200 != 5).then_some(0)
    });
    assert_eq!(played.buffer.target(), FRAME_LEN);
    assert!(played.delay <= FRAME * 2, "{:?}", played.delay);
}

#[test]
fn the_wait_for_the_next_packet_ends_with_the_losses() {
    let played = play_sound(signals::voice, FRAME_LEN, 1500, |n| {
        (n > 500 || n % 10 != 5).then_some(0)
    });
    assert_eq!(played.buffer.target(), FRAME_LEN);
    assert!(played.delay <= FRAME * 2, "{:?}", played.delay);
}

/// What official apps send in group calls.
const LONG: [usize; 2] = [3 * FRAME_LEN, 6 * FRAME_LEN];

#[test]
fn long_packets_are_played_untouched() {
    for len in LONG {
        let played = play_sound(tone, len, 100, |_| Some(0));
        let stats = played.buffer.stats();
        assert_eq!((stats.played, stats.late), (100, 0));
        assert_eq!((stats.squeezed, stats.stretched), (0, 0), "{len}");
        assert_eq!(played.buffer.target(), len);
        let mut decoder = Decoder::new().unwrap();
        let decoded: Vec<i16> = packets_of(tone, len, 100)
            .iter()
            .flat_map(|packet| decoder.decode(packet).unwrap())
            .collect();
        assert!(played.samples[..decoded.len()] == decoded, "{len}");
    }
}

#[test]
fn long_packets_are_rebuilt() {
    for len in LONG {
        let played = play_sound(signals::voice, len, 300, |n| {
            (n % 10 != 5).then_some(dice(n, 20))
        });
        let stats = played.buffer.stats();
        assert_eq!((stats.played, stats.late), (270, 0), "{len}: {stats:?}");
        let rebuildable = played.rebuildable;
        assert!(
            rebuildable > 15 && stats.recovered + 6 >= rebuildable,
            "{rebuildable} {stats:?}"
        );
        let seconds = (300 * len) as f64 / f64::from(SAMPLE_RATE);
        let heard = sounding(&played.samples);
        assert!((heard - seconds).abs() < 0.6, "{len}: {heard} of {seconds}");
    }
}

#[test]
fn losses_under_jitter_are_mostly_rebuilt() {
    let played = play_sound(signals::voice, FRAME_LEN, 1000, |n| {
        (n % 10 != 5).then_some(dice(n, 60))
    });
    let stats = played.buffer.stats();
    let rebuildable = played.rebuildable;
    assert!(
        rebuildable > 50 && stats.recovered + 6 >= rebuildable,
        "{rebuildable} {stats:?}"
    );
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
    let packets = packets_of(tone, FRAME_LEN, 20);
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
        buffer.insert(now, n * 960, vec![0x78; 50]);
    }
    assert_eq!(buffer.packets.len(), MAX_PACKETS);
    for time in [i64::MAX, i64::MIN, 0, i64::MAX - 1, 1, -1] {
        buffer.insert(now, time, Vec::new());
        buffer.insert(now, time, vec![0xff; 3]);
        buffer.insert(now, time, vec![0x78; 50]);
        for _ in 0..5 {
            buffer.pull();
        }
    }
}

#[test]
fn a_stream_that_stops_fades_out() {
    for sound in [tone as Sound, signals::voice] {
        let played = play_sound(sound, FRAME_LEN, 100, |_| Some(0));
        let after = |ms: usize| &played.samples[101 * FRAME_LEN + ms * 48..][..FRAME_LEN];
        assert!(after(40).iter().any(|sample| sample.abs() > 1000));
        assert!(
            played.samples[101 * FRAME_LEN + 300 * 48..]
                .iter()
                .all(|sample| *sample == 0)
        );
    }
}
