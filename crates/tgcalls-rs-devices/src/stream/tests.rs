use std::sync::{Arc, Mutex};

use tokio::sync::mpsc;

use super::*;
use crate::Result;
use crate::device::Device;

/// Devices that work or fail as they are told, and say when they are used.
#[derive(Clone)]
struct Fake {
    broken: Arc<Mutex<Vec<&'static str>>>,
    used: mpsc::UnboundedSender<String>,
}

/// What the default device is called here.
const DEFAULT: &str = "default";

impl Fake {
    fn new(broken: &[&'static str]) -> (Self, mpsc::UnboundedReceiver<String>) {
        let (used, uses) = mpsc::unbounded_channel();
        let broken = Arc::new(Mutex::new(broken.to_vec()));
        (Self { broken, used }, uses)
    }
}

impl System for Fake {
    async fn devices(&self, _direction: Direction) -> Result<Vec<Device>> {
        Ok(Vec::new())
    }

    async fn run(
        &self,
        _direction: Direction,
        id: Option<&str>,
        _cushion: Cushion,
        opened: impl FnOnce() + Send,
    ) -> Error {
        let name = id.unwrap_or(DEFAULT);
        self.used.send(name.into()).unwrap();
        if self.broken.lock().unwrap().contains(&name) {
            return Error::Stopped;
        }
        opened();
        std::future::pending().await
    }
}

fn start(system: &Fake, choice: Choice) -> Stream {
    Stream::start(system.clone(), Direction::Play, choice)
}

fn named(id: &str) -> Choice {
    Choice::Id(id.into())
}

#[tokio::test(start_paused = true)]
async fn the_chosen_device_is_used() {
    let (fake, mut uses) = Fake::new(&[]);
    let mut stream = start(&fake, named("headset"));
    assert_eq!(stream.status(), Status::Opening);
    assert_eq!(stream.changed().await, Status::Open);
    assert_eq!(uses.recv().await.unwrap(), "headset");
}

#[tokio::test(start_paused = true)]
async fn the_default_device_takes_the_place_of_one_that_fails() {
    let (fake, mut uses) = Fake::new(&["headset"]);
    let mut stream = start(&fake, named("headset"));
    assert_eq!(stream.changed().await, Status::Open);
    assert_eq!(uses.recv().await.unwrap(), "headset");
    assert_eq!(uses.recv().await.unwrap(), DEFAULT);
}

#[tokio::test(start_paused = true)]
async fn a_device_that_fails_is_tried_again() {
    let (fake, mut uses) = Fake::new(&["headset", DEFAULT]);
    let start_time = tokio::time::Instant::now();
    let mut stream = start(&fake, named("headset"));
    assert_eq!(stream.changed().await, Status::Failed(Error::Stopped));
    fake.broken.lock().unwrap().clear();
    assert_eq!(stream.changed().await, Status::Open);
    assert_eq!(start_time.elapsed(), RETRY);
    for wanted in ["headset", DEFAULT, "headset"] {
        assert_eq!(uses.recv().await.unwrap(), wanted);
    }
}

#[tokio::test(start_paused = true)]
async fn another_choice_takes_over_at_once() {
    let (fake, mut uses) = Fake::new(&["broken", DEFAULT]);
    let mut stream = start(&fake, named("broken"));
    assert_eq!(stream.changed().await, Status::Failed(Error::Stopped));
    let chosen = tokio::time::Instant::now();
    stream.choose(named("headset"));
    assert_eq!(stream.changed().await, Status::Open);
    stream.choose(named("speakers"));
    assert_eq!(stream.changed().await, Status::Open);
    assert_eq!(chosen.elapsed(), Duration::ZERO);
    for wanted in ["broken", DEFAULT, "headset", "speakers"] {
        assert_eq!(uses.recv().await.unwrap(), wanted);
    }
}

#[tokio::test(start_paused = true)]
async fn the_same_choice_changes_nothing() {
    let (fake, mut uses) = Fake::new(&[]);
    let mut stream = start(&fake, Choice::Default);
    assert_eq!(stream.changed().await, Status::Open);
    stream.choose(Choice::Default);
    tokio::time::sleep(RETRY).await;
    assert_eq!(uses.recv().await.unwrap(), DEFAULT);
    assert!(uses.try_recv().is_err());
}

#[tokio::test(start_paused = true)]
async fn a_dropped_stream_lets_go_of_its_device() {
    let (fake, mut uses) = Fake::new(&[]);
    let mut stream = start(&fake, Choice::Default);
    assert_eq!(stream.changed().await, Status::Open);
    drop((stream, fake));
    assert_eq!(uses.recv().await.unwrap(), DEFAULT);
    // The last one that could say more is gone.
    assert_eq!(uses.recv().await, None);
}
