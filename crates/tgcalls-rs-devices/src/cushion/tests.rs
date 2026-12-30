use super::*;

/// A frame whose samples are all this.
fn frame(sample: i16) -> [i16; FRAME_LEN] {
    [sample; FRAME_LEN]
}

fn recorded(recorder: &mut Recorder) -> [i16; FRAME_LEN] {
    let mut heard = [99; FRAME_LEN];
    recorder.record(&mut heard);
    heard
}

#[test]
fn sound_flows_once_there_is_enough() {
    let cushion = Cushion::default();
    let mut recorder = Recorder(cushion.clone());
    assert_eq!(recorded(&mut recorder), frame(0));
    cushion.recorded([1; FRAME_LEN].into_iter());
    assert_eq!(recorded(&mut recorder), frame(0));
    cushion.recorded([2; FRAME_LEN].into_iter());
    assert_eq!(recorded(&mut recorder), frame(1));
    // From here on it only has to be there.
    assert_eq!(recorded(&mut recorder), frame(2));
    assert_eq!(cushion.troubles(), (0, 0));
}

#[test]
fn a_gap_is_silent_and_collects_anew() {
    let cushion = Cushion::default();
    let mut recorder = Recorder(cushion.clone());
    cushion.recorded([1; TARGET].into_iter());
    recorded(&mut recorder);
    let heard = recorded(&mut recorder);
    let left = TARGET - FRAME_LEN;
    assert!(heard[..left].iter().all(|sample| *sample == 1));
    assert!(heard[left..].iter().all(|sample| *sample == 0));
    cushion.recorded([2; FRAME_LEN].into_iter());
    assert_eq!(recorded(&mut recorder), frame(0));
    assert_eq!(cushion.troubles(), (1, 0));
}

#[test]
fn sound_never_gets_later_than_it_may() {
    let cushion = Cushion::default();
    let mut player = Player(cushion.clone());
    for sample in 0..100 {
        player.play(&frame(sample));
        assert!(cushion.inner().samples.len() <= MOST);
    }
    // What is left is the newest.
    let mut last = vec![0; cushion.inner().samples.len()];
    cushion.to_play(&mut last);
    assert_eq!(last.last(), Some(&99));
    assert!(cushion.troubles().1 > 0);
}

#[test]
fn devices_may_take_pieces_of_any_length() {
    let cushion = Cushion::default();
    let mut player = Player(cushion.clone());
    let mut next = 0..;
    let mut played = Vec::new();
    for turn in 0..30 {
        player.play(&std::array::from_fn(|_| next.next().unwrap()));
        if turn > 0 {
            let mut piece = [0; 441];
            for _ in 0..2 {
                cushion.to_play(&mut piece);
                played.extend(piece);
            }
            let mut rest = [0; FRAME_LEN - 882];
            cushion.to_play(&mut rest);
            played.extend(rest);
        }
    }
    let wanted: Vec<i16> = (0..).take(played.len()).collect();
    assert_eq!(played, wanted);
}

#[test]
fn devices_have_bytes() {
    let cushion = Cushion::default();
    let sound: Vec<u8> = (0..TARGET as i16).flat_map(i16::to_le_bytes).collect();
    cushion.recorded_bytes(&sound);
    let mut played = [99; 7];
    // The odd one can't be part of a sample.
    assert_eq!(cushion.bytes_to_play(&mut played), 6);
    assert_eq!(played, [0, 0, 1, 0, 2, 0, 99]);
    assert_eq!(cushion.visits(), 2);
}

#[test]
fn another_device_starts_from_nothing() {
    let cushion = Cushion::default();
    let mut recorder = Recorder(cushion.clone());
    cushion.recorded([1; TARGET].into_iter());
    assert_eq!(cushion.visits(), 1);
    recorded(&mut recorder);
    cushion.clear();
    assert_eq!(recorded(&mut recorder), frame(0));
    assert_eq!(cushion.troubles(), (0, 0));
}

#[test]
fn debug_output_has_no_sound() {
    let cushion = Cushion::default();
    cushion.recorded([12345; 5].into_iter());
    assert_eq!(format!("{cushion:?}"), "Cushion { samples: 5, .. }");
}
