use super::*;
use crate::audio::signals;

/// How long the speaker's sound takes to the microphone: 3 frames and a bit.
const ECHO_DELAY: usize = 3 * FRAME_LEN + 130;

const ONLY_ECHO: Cleaning = Cleaning {
    echo: true,
    noise: false,
    level: false,
};
const ONLY_NOISE: Cleaning = Cleaning {
    echo: false,
    noise: true,
    level: false,
};
const ONLY_LEVEL: Cleaning = Cleaning {
    echo: false,
    noise: false,
    level: true,
};

/// Seconds of what comes out of a microphone that records `near`, while the speaker plays
/// `far`: the loudness of each, before and after.
fn clean(
    cleaning: Cleaning,
    seconds: usize,
    far: impl Fn(usize) -> i16,
    near: impl Fn(usize) -> i16,
) -> Vec<(f64, f64)> {
    let mut cleaner = Cleaner::new(cleaning);
    let mut loudness = Vec::new();
    for second in 0..seconds {
        let mut sums = (0.0, 0.0);
        for frame in second * 50..(second + 1) * 50 {
            let samples = |sound: &dyn Fn(usize) -> i16| -> [i16; FRAME_LEN] {
                std::array::from_fn(|n| sound(frame * FRAME_LEN + n))
            };
            let mut recorded = samples(&near);
            sums.0 += power(&recorded);
            cleaner.clean(&mut recorded).unwrap();
            sums.1 += power(&recorded);
            cleaner.play(&samples(&far)).unwrap();
        }
        loudness.push((sums.0.sqrt(), sums.1.sqrt()));
    }
    loudness
}

fn power(frame: &[i16]) -> f64 {
    frame.iter().map(|sample| f64::from(*sample).powi(2)).sum()
}

fn decibels(from: f64, to: f64) -> f64 {
    20.0 * (to.max(1.0) / from.max(1.0)).log10()
}

fn silence(_: usize) -> i16 {
    0
}

/// Noise that is as loud at every frequency (splitmix64).
fn noise(n: usize) -> i16 {
    let mixed = (n as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    let mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    let mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    ((mixed ^ (mixed >> 31)) >> 53) as i16 - 1024
}

/// A voice with the hiss that real ones have, by which an echo is found.
fn hoarse(n: usize) -> i16 {
    let syllable = (n / (FRAME_LEN * 10)) % 3;
    signals::voice(n) / 2 + noise(n) * syllable as i16
}

#[test]
fn an_echo_is_removed() {
    let echo = |n: usize| n.checked_sub(ECHO_DELAY).map_or(0, hoarse) / 3;
    let seconds = clean(ONLY_ECHO, 10, hoarse, echo);
    let (before, after) = seconds[9];
    assert!(decibels(before, after) < -25.0, "{seconds:?}");
    // It stays where the speaker has nothing to do with it.
    let seconds = clean(ONLY_ECHO, 5, silence, signals::voice);
    let (before, after) = seconds[4];
    assert!(decibels(before, after).abs() < 1.5, "{seconds:?}");
}

#[test]
fn noise_is_removed() {
    let seconds = clean(ONLY_NOISE, 6, silence, noise);
    let (before, after) = seconds[5];
    assert!(decibels(before, after) < -12.0, "{seconds:?}");
    // A voice makes pauses, by which it is told from noise.
    let words = |n: usize| match n % (FRAME_LEN * 25) {
        ..=9599 => signals::voice(n),
        _ => 0,
    };
    let seconds = clean(ONLY_NOISE, 6, silence, words);
    let (before, after) = seconds[5];
    assert!(decibels(before, after) > -4.0, "{seconds:?}");
}

#[test]
fn a_quiet_voice_gets_louder() {
    let quiet = |n| signals::voice(n) / 30;
    let seconds = clean(ONLY_LEVEL, 8, silence, quiet);
    let (before, after) = seconds[7];
    assert!(decibels(before, after) > 10.0, "{seconds:?}");
}

#[test]
fn nothing_is_done_if_nothing_is_asked_for() {
    let nothing = Cleaning {
        echo: false,
        noise: false,
        level: false,
    };
    let mut frame = std::array::from_fn(signals::voice);
    let recorded = frame;
    Cleaner::new(nothing).clean(&mut frame).unwrap();
    assert_eq!(frame, recorded);
}
