use super::*;
use crate::audio::SAMPLE_RATE;

fn tone(hz: f64, len: usize) -> VecDeque<i16> {
    (0..len)
        .map(|n| n as f64 * hz / f64::from(SAMPLE_RATE) * std::f64::consts::TAU)
        .map(|phase| (phase.sin() * 8000.0) as i16)
        .collect()
}

/// A noise in which no part repeats another.
fn noise(len: usize) -> VecDeque<i16> {
    let mut state = 1u32;
    std::iter::repeat_with(|| {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (state >> 17) as i16 - 16_384
    })
    .take(len)
    .collect()
}

/// The largest step between neighbouring samples: a click is a large one.
fn roughness(samples: &VecDeque<i16>) -> i32 {
    samples
        .iter()
        .zip(samples.range(1..))
        .map(|(a, b)| (i32::from(*a) - i32::from(*b)).abs())
        .max()
        .unwrap()
}

#[test]
fn a_tone_is_squeezed_and_stretched_by_whole_periods_without_a_click() {
    for hz in [120.0, 200.0, 333.0, 1000.0] {
        let original = tone(hz, 2000);
        let period = f64::from(SAMPLE_RATE) / hz;

        let mut squeezed = original.clone();
        let removed = squeeze(&mut squeezed, false);
        assert_eq!(squeezed.len(), original.len() - removed);
        let mut stretched = original.clone();
        let added = stretch(&mut stretched);
        assert_eq!(stretched.len(), original.len() + added);

        for (changed, by) in [(&squeezed, removed), (&stretched, added)] {
            assert!(by > 0, "{hz} Hz");
            let periods = by as f64 / period;
            assert!((periods - periods.round()).abs() * period <= STEP as f64);
            assert!(
                roughness(changed) <= roughness(&original) * 3 / 2,
                "{hz} Hz"
            );
        }
    }
}

#[test]
fn a_noise_is_left_alone_unless_it_has_to_go() {
    let original = noise(2000);
    let mut samples = original.clone();
    assert_eq!(squeeze(&mut samples, false), 0);
    assert_eq!(stretch(&mut samples), 0);
    assert_eq!(samples, original);
    let removed = squeeze(&mut samples, true);
    assert!(PERIODS.contains(&removed));
    assert_eq!(samples.len(), original.len() - removed);
}

#[test]
fn silence_can_always_be_changed() {
    let mut samples = VecDeque::from(vec![0; WINDOW]);
    assert!(squeeze(&mut samples, false) > 0);
    let mut samples = VecDeque::from(vec![0; WINDOW]);
    assert!(stretch(&mut samples) > 0);
}

#[test]
fn too_few_samples_are_left_alone() {
    let mut samples = tone(200.0, WINDOW - 1);
    assert_eq!(squeeze(&mut samples, true), 0);
    assert_eq!(stretch(&mut samples), 0);
}
