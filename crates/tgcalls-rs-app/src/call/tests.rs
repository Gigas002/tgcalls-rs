use std::net::{IpAddr, Ipv4Addr};
use std::sync::{Arc, Mutex};

use tgcalls_rs_core::audio::SAMPLE_RATE;
use tgcalls_rs_core::key::{KEY_LEN, Role};
use tokio::sync::Notify;

use super::*;

/// A device with one address, which can be taken away.
#[derive(Clone)]
struct Network(Arc<Mutex<Vec<IpAddr>>>);

impl Interfaces for Network {
    fn addresses(&mut self) -> Vec<IpAddr> {
        self.0.lock().unwrap().clone()
    }
}

/// A microphone that hears a tone.
struct Tone(usize);

impl Microphone for Tone {
    fn record(&mut self, frame: &mut [i16; FRAME_LEN]) {
        for sample in frame {
            let turns = self.0 as f32 * 440.0 / SAMPLE_RATE as f32;
            *sample = ((turns * std::f32::consts::TAU).sin() * 8000.0) as i16;
            self.0 += 1;
        }
    }
}

/// A speaker that says when it has played something loud.
#[derive(Clone, Default)]
struct Ear(Arc<Notify>);

impl Speaker for Ear {
    fn play(&mut self, frame: &[i16; FRAME_LEN]) {
        if frame.iter().any(|sample| sample.unsigned_abs() > 5000) {
            self.0.notify_one();
        }
    }
}

fn direct() -> Settings {
    Settings {
        peer_to_peer: true,
        ..Settings::default()
    }
}

struct Side {
    call: Call,
    events: mpsc::UnboundedReceiver<CallEvent>,
    ear: Ear,
    network: Network,
}

impl Side {
    fn new(role: Role) -> Self {
        Self::with(role, |_| {})
    }

    /// With ports that were changed.
    fn with(role: Role, change: impl Fn(&mut Ports)) -> Self {
        let network = Network(Arc::new(Mutex::new(vec![Ipv4Addr::LOCALHOST.into()])));
        let ear = Ear::default();
        let mut ports = Ports {
            microphone: Box::new(Tone(0)),
            speaker: Box::new(ear.clone()),
            interfaces: Box::new(network.clone()),
            conditions: Conditions::PERFECT,
            #[cfg(feature = "audio-processing")]
            cleaning: None,
        };
        change(&mut ports);
        let key = CallKey::new(&[3; KEY_LEN], role).unwrap();
        let (call, events) = Call::start_checking(&key, &direct(), ports, FRAME).unwrap();
        Self {
            call,
            events,
            ear,
            network,
        }
    }
}

/// Carries signaling between two calls until both have reported what is `wanted`.
async fn until(a: &mut Side, b: &mut Side, wanted: &CallEvent) {
    let mut seen = [false; 2];
    while seen != [true; 2] {
        let (index, event, other) = tokio::select! {
            event = a.events.recv() => (0, event.unwrap(), &b.call),
            event = b.events.recv() => (1, event.unwrap(), &a.call),
        };
        seen[index] |= event == *wanted;
        if let CallEvent::Signaling(data) = event {
            other.receive_signaling(data).await.unwrap();
        }
    }
}

#[tokio::test(start_paused = true)]
async fn two_calls_on_this_device_hear_each_other() {
    let mut caller = Side::new(Role::Caller);
    let mut callee = Side::new(Role::Callee);
    let connected = CallEvent::State(State::Connected);
    until(&mut caller, &mut callee, &connected).await;
    caller.ear.0.notified().await;
    callee.ear.0.notified().await;

    let muted = MediaState {
        muted: true,
        ..MediaState::default()
    };
    caller.call.set_muted(true).await.unwrap();
    callee.call.set_muted(true).await.unwrap();
    until(&mut caller, &mut callee, &CallEvent::PeerMedia(muted)).await;

    let caller = caller.call.stop().await.unwrap();
    let callee = callee.call.stop().await.unwrap();
    for statistics in [caller, callee] {
        assert!(statistics.packets.0 > 5 && statistics.packets.1 > 5);
        assert!(statistics.bytes.0 > statistics.packets.0);
        assert!(statistics.hearing.played > 0, "{statistics:?}");
    }
}

#[cfg(feature = "audio-processing")]
#[tokio::test(start_paused = true)]
async fn a_microphone_is_cleaned() {
    // A tone that never ends is noise.
    let quiet = Cleaning {
        level: false,
        ..Cleaning::default()
    };
    let mut caller = Side::with(Role::Caller, |ports| ports.cleaning = Some(quiet));
    let mut callee = Side::new(Role::Callee);
    let connected = CallEvent::State(State::Connected);
    until(&mut caller, &mut callee, &connected).await;
    tokio::time::sleep(Duration::from_secs(5)).await;
    let ears = [&caller.ear.0, &callee.ear.0];
    let mut heard = [0; 2];
    for (ear, heard) in ears.into_iter().zip(&mut heard) {
        // What was heard before.
        ear.notify_one();
        ear.notified().await;
        while *heard < 10 {
            let waited = tokio::time::timeout(Duration::from_secs(1), ear.notified()).await;
            if waited.is_err() {
                break;
            }
            *heard += 1;
        }
    }
    assert_eq!(heard, [10, 0]);
}

#[tokio::test(start_paused = true)]
async fn a_call_moves_to_another_address() {
    let mut caller = Side::new(Role::Caller);
    let mut callee = Side::new(Role::Callee);
    let connected = CallEvent::State(State::Connected);
    until(&mut caller, &mut callee, &connected).await;

    *caller.network.0.lock().unwrap() = vec![Ipv4Addr::new(127, 0, 0, 2).into()];
    let ear = callee.ear.clone();
    let hearing = async {
        // More than what the jitter buffer has or makes up when nothing comes any more.
        for _ in 0..40 {
            ear.0.notified().await;
        }
    };
    tokio::select! {
        () = hearing => {}
        () = until(&mut caller, &mut callee, &CallEvent::State(State::Reconnecting)) => {
            panic!("the call was lost");
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_call_takes_no_commands_after_a_port_failed() {
    struct Broken;
    impl Microphone for Broken {
        fn record(&mut self, _: &mut [i16; FRAME_LEN]) {
            panic!("this test's microphone always fails");
        }
    }
    let key = CallKey::new(&[3; KEY_LEN], Role::Callee).unwrap();
    let (call, mut events) =
        Call::start(&key, &direct(), Ports::new(Broken, Ear::default())).unwrap();
    assert_eq!(events.recv().await, None);
    assert!(matches!(call.set_muted(true).await, Err(Error::Over)));
    assert!(matches!(call.stop().await, Err(Error::Over)));
}

#[tokio::test(start_paused = true)]
async fn a_dropped_call_ends() {
    let mut side = Side::new(Role::Callee);
    side.network.0.lock().unwrap().clear();
    drop(side.call);
    assert_eq!(side.events.recv().await, None);
}
