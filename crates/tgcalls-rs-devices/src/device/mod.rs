//! The devices there are.

use crate::Result;
use crate::system::{System, This};

/// Which way a device moves sound.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Direction {
    Record,
    Play,
}

/// A microphone or a speaker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device {
    /// What the system knows it as: for [`Choice::Id`]. It stays the same.
    pub id: String,
    /// What to show the user.
    pub name: String,
    /// It is what [`Choice::Default`] leads to at the moment.
    pub is_default: bool,
}

/// Which device to use.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Choice {
    /// The one the user has set for the whole system, also when they set another one later.
    #[default]
    Default,
    /// The one with this [`Device::id`]. If it can't be used, the default one takes its place.
    Id(String),
}

/// The microphones of this device.
///
/// # Errors
///
/// [`Error`](crate::Error) if the system doesn't say.
pub async fn microphones() -> Result<Vec<Device>> {
    This::default().devices(Direction::Record).await
}

/// The speakers of this device, headphones included.
///
/// # Errors
///
/// [`Error`](crate::Error) if the system doesn't say.
pub async fn speakers() -> Result<Vec<Device>> {
    This::default().devices(Direction::Play).await
}
