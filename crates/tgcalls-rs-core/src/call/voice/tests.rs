use super::*;

const FRAME: Duration = Duration::from_millis(20);

fn packet() -> Vec<u8> {
    let loud: Vec<i16> = (0..FRAME_LEN)
        .map(|n| if n % 100 < 50 { 9000 } else { -9000 })
        .collect();
    Encoder::new().unwrap().encode(&loud).unwrap()
}

#[test]
fn frames_are_numbered_by_their_samples() {
    let start = Instant::now();
    let mut speaking = Speaking::new().unwrap();
    let mut time = |ms| {
        let now = start + Duration::from_millis(ms);
        speaking.encode(now, &[0; FRAME_LEN]).unwrap().time
    };
    // A microphone that isn't quite even changes nothing.
    assert_eq!(
        [time(0), time(20), time(55), time(60)],
        [0, 960, 1920, 2880]
    );
    // One that stopped for a second does.
    assert_eq!([time(1060), time(1080)], [2880 + 48_000, 3840 + 48_000]);
}

#[test]
fn the_numbers_wrap_around() {
    let mut speaking = Speaking::new().unwrap();
    speaking.time = u32::MAX - 100;
    let now = Instant::now();
    speaking.encode(now, &[0; FRAME_LEN]).unwrap();
    let next = speaking.encode(now, &[0; FRAME_LEN]).unwrap();
    assert_eq!(next.time, 859);
}

#[test]
fn streams_are_heard_together() {
    let now = Instant::now();
    let mut hearing = Hearing::default();
    for n in 0..3 {
        for id in [1, 2] {
            let time = n * FRAME_LEN as i64;
            hearing
                .insert(now + FRAME * n as u32, id, time, packet())
                .unwrap();
        }
    }
    hearing.pull();
    assert!(hearing.pull().iter().any(|sample| sample.abs() > 3000));
    assert_eq!(hearing.stats().played, 4);
}

#[test]
fn streams_are_few_and_the_oldest_go_first() {
    let now = Instant::now();
    let mut hearing = Hearing::default();
    for id in 0..100 {
        let now = now + FRAME * id;
        hearing.insert(now, id, 0, packet()).unwrap();
        hearing.pull();
    }
    let ids: Vec<u32> = hearing.streams.iter().map(|stream| stream.id).collect();
    assert_eq!(ids, [96, 97, 98, 99]);
    assert_eq!(hearing.stats().played, 100);
}

#[test]
fn a_stream_that_is_over_makes_room() {
    let now = Instant::now();
    let mut hearing = Hearing::default();
    hearing.insert(now, 1, 0, packet()).unwrap();
    hearing.insert(now + STREAM_END, 2, 0, packet()).unwrap();
    assert_eq!(hearing.streams.len(), 1);
}
