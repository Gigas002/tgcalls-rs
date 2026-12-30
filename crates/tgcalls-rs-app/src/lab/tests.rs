use tgcalls_rs_core::version::SUPPORTED_VERSIONS;

use super::*;

fn trial(loss: f64, delay: u64) -> Trial {
    Trial {
        version: Version::default(),
        talk: Duration::from_secs(1),
        conditions: Conditions {
            loss,
            delay: Duration::from_millis(delay),
            seed: 3,
        },
        signaling_loss: 0.0,
        parameters: Parameters::default(),
        relay: None,
    }
}

#[tokio::test(start_paused = true)]
async fn both_sides_are_heard_and_the_delay_is_found() {
    let report = try_call(trial(0.0, 40)).await.unwrap();
    assert!(report.connected_after.is_some());
    assert_eq!((report.losses, report.relayed), (0, None));
    for side in [report.caller, report.callee] {
        assert!(side.syllables > Some(0), "{side:?}");
        // The network's and the length of a frame at least.
        assert!(side.delay > Some(Duration::from_millis(60)), "{side:?}");
        assert!(side.statistics.packets.1 > 40, "{side:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn one_hears_oneself() {
    let line = Line::default();
    let Side {
        microphone,
        speaker,
        ..
    } = Side::new(&line, &line);
    let report = hear_yourself(trial(0.0, 40), Real(microphone), Real(speaker)).await;
    let report = report.unwrap();
    let heard = std::mem::take(&mut lock(&line).delays);
    assert!(!heard.is_empty());
    assert!(heard.iter().all(|delay| *delay > Duration::from_millis(60)));
    assert_eq!(report.callee.syllables, None);
    assert!(report.caller.syllables > Some(0));
}

/// A microphone or a speaker that a frontend brings.
struct Real<T: ?Sized>(Box<T>);

impl Microphone for Real<dyn Microphone> {
    fn record(&mut self, frame: &mut [i16; FRAME_LEN]) {
        self.0.record(frame);
    }
}

impl Speaker for Real<dyn Speaker> {
    fn play(&mut self, frame: &[i16; FRAME_LEN]) {
        self.0.play(frame);
    }
}

#[tokio::test(start_paused = true)]
async fn lost_packets_are_noticed() {
    let mut trial = trial(0.2, 5);
    trial.signaling_loss = 0.2;
    let report = try_call(trial).await.unwrap();
    let caller = report.caller.statistics;
    assert!(caller.packets.1 < report.callee.statistics.packets.0);
    assert!(caller.hearing.recovered + caller.hearing.concealed > 0);
}

#[tokio::test(start_paused = true)]
async fn a_relay_carries_everything() {
    for transport in [Transport::Udp, Transport::Tcp] {
        let mut trial = trial(0.0, 5);
        trial.relay = Some(transport);
        let report = try_call(trial).await.unwrap();
        let relayed = report.relayed.unwrap();
        for side in [report.caller, report.callee] {
            assert!(side.syllables > Some(0), "{side:?}");
            assert!(relayed > side.statistics.packets.0, "{relayed}");
        }
    }
}

#[tokio::test(start_paused = true)]
async fn every_version_carries_a_call() {
    for version in SUPPORTED_VERSIONS {
        let trial = Trial {
            version,
            ..trial(0.0, 5)
        };
        let report = try_call(trial).await.unwrap();
        for side in [report.caller, report.callee] {
            assert!(side.syllables > Some(0), "{version}: {side:?}");
        }
    }
}

#[test]
fn an_ear_measures_from_the_mouth() {
    let line = Line::default();
    let mut mouth = Mouth {
        sample: 0,
        line: line.clone(),
    };
    let mut ear = Ear {
        quiet: 0,
        line: line.clone(),
    };
    let mut frame = [0; FRAME_LEN];
    for _ in 0..75 {
        mouth.record(&mut frame);
        ear.play(&frame);
    }
    // The first one has no silence before it.
    let delays = &lock(&line).delays;
    assert_eq!(delays.len(), 2);
    // A frame can't be heard before all of it was said.
    assert!(delays.iter().all(|delay| *delay >= samples(FRAME_LEN)));
}
