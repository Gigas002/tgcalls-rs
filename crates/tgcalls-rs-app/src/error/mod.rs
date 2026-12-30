//! What can go wrong with a running call.

/// The crate's error.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The call can't be set up.
    #[error(transparent)]
    Call(#[from] tgcalls_rs_core::Error),
    /// The lab's relay can't be started.
    #[error("cannot start a relay: {0}")]
    Relay(#[source] std::io::Error),
    /// The call is over.
    #[error("the call is over")]
    Over,
}

/// The crate's result.
pub type Result<T> = std::result::Result<T, Error>;
