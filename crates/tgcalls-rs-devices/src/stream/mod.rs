//! A device in use, and another one when that is wanted or needed.

use std::time::Duration;

use tokio::sync::watch;
use tokio::task::JoinHandle;

use crate::Error;
use crate::cushion::{Cushion, Player, Recorder};
use crate::device::{Choice, Direction};
use crate::system::{System, This};

#[cfg(test)]
mod tests;

/// How long to wait until a device that failed is tried again.
const RETRY: Duration = Duration::from_secs(1);

/// How a device is doing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    /// It isn't ready yet.
    Opening,
    /// Sound goes through it.
    Open,
    /// It can't be used at the moment. It is tried again every second.
    Failed(Error),
}

/// A microphone or a speaker in use, until this is dropped. The call has the other end of it
/// and doesn't notice when the device changes.
#[derive(Debug)]
pub struct Stream {
    choice: watch::Sender<Choice>,
    status: watch::Receiver<Status>,
    cushion: Cushion,
    task: JoinHandle<()>,
}

/// Records from a microphone. Must be called in a tokio runtime.
#[must_use]
pub fn record(choice: Choice) -> (Stream, Recorder) {
    let stream = Stream::start(This::default(), Direction::Record, choice);
    let recorder = Recorder(stream.cushion.clone());
    (stream, recorder)
}

/// Plays on a speaker. Must be called in a tokio runtime.
#[must_use]
pub fn play(choice: Choice) -> (Stream, Player) {
    let stream = Stream::start(This::default(), Direction::Play, choice);
    let player = Player(stream.cushion.clone());
    (stream, player)
}

impl Stream {
    fn start(system: impl System, direction: Direction, choice: Choice) -> Self {
        let cushion = Cushion::default();
        let (choice, wanted) = watch::channel(choice);
        let (told, status) = watch::channel(Status::Opening);
        let task = tokio::spawn(keep(system, direction, cushion.clone(), wanted, told));
        Self {
            choice,
            status,
            cushion,
            task,
        }
    }

    /// Goes on with another device, if it isn't the one in use.
    pub fn choose(&self, choice: Choice) {
        self.choice.send_if_modified(|current| {
            let differs = *current != choice;
            *current = choice;
            differs
        });
    }

    /// How the device is doing.
    #[must_use]
    pub fn status(&self) -> Status {
        self.status.borrow().clone()
    }

    /// Waits until that changes, and says how it is then.
    pub async fn changed(&mut self) -> Status {
        // It only fails when the task is gone, which this keeps.
        let _ = self.status.changed().await;
        self.status()
    }

    /// How often sound was missing since the start, and how many samples were thrown away
    /// because they were too late.
    #[must_use]
    pub fn troubles(&self) -> (u64, u64) {
        self.cushion.troubles()
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Keeps the wanted device open, and the default one while that fails.
async fn keep(
    system: impl System,
    direction: Direction,
    cushion: Cushion,
    mut wanted: watch::Receiver<Choice>,
    status: watch::Sender<Status>,
) {
    let mut fallback = false;
    loop {
        let choice = wanted.borrow_and_update().clone();
        let id = match &choice {
            Choice::Id(id) if !fallback => Some(&id[..]),
            _ => None,
        };
        cushion.clear();
        let opened = || {
            status.send_replace(Status::Open);
        };
        let error = tokio::select! {
            error = system.run(direction, id, cushion.clone(), opened) => error,
            changed = wanted.changed() => match changed {
                Ok(()) => {
                    fallback = false;
                    status.send_replace(Status::Opening);
                    continue;
                }
                Err(_) => return,
            }
        };
        tracing::warn!("a sound device can't be used: {error}");
        if id.is_some() {
            // Better to be heard over another one than not at all.
            fallback = true;
            continue;
        }
        fallback = false;
        status.send_replace(Status::Failed(error));
        tokio::select! {
            () = tokio::time::sleep(RETRY) => {}
            changed = wanted.changed() => if changed.is_err() {
                return;
            }
        }
    }
}
