//! The way to this system's devices.

use std::future::Future;

use crate::cushion::Cushion;
use crate::device::{Device, Direction};
use crate::{Error, Result};

#[cfg(target_os = "linux")]
mod pulse;
#[cfg(target_os = "linux")]
pub(crate) use pulse::Pulse as This;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub(crate) use windows::Wasapi as This;

#[cfg(not(any(target_os = "linux", windows)))]
mod missing;
#[cfg(not(any(target_os = "linux", windows)))]
pub(crate) use missing::Missing as This;

/// What a system has to be able to do.
pub(crate) trait System: Send + Sync + 'static {
    /// The devices for one direction.
    fn devices(&self, direction: Direction) -> impl Future<Output = Result<Vec<Device>>> + Send;

    /// Moves sound between a device, the default one without an id, and the cushion until it
    /// can't any more or isn't polled any more; calls `opened` when it starts. Why it ended.
    fn run(
        &self,
        direction: Direction,
        id: Option<&str>,
        cushion: Cushion,
        opened: impl FnOnce() + Send,
    ) -> impl Future<Output = Error> + Send;
}
