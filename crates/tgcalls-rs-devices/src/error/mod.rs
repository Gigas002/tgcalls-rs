//! What can go wrong with a device.

/// A device can't be used.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// The system's sound server refuses, or isn't there.
    #[error("the sound system: {reason}")]
    System {
        /// What it says.
        reason: String,
    },
    /// The device doesn't take or give any sound.
    #[error("the device has stopped")]
    Stopped,
    /// There is no way to the devices of this system yet.
    #[error("sound devices of this system are not supported")]
    Unsupported,
}

/// A result with this crate's [`Error`].
pub type Result<T> = std::result::Result<T, Error>;
