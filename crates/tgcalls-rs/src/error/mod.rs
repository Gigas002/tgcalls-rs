//! Why a command failed.

use std::io;

/// The program's error.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The call broke down.
    #[error("the call broke down: {0}")]
    Call(#[from] tgcalls_rs_app::Error),
    /// The peers never found each other.
    #[error("the peers never connected")]
    NotConnected,
    /// A microphone or a speaker can't be used.
    #[cfg(feature = "devices")]
    #[error("cannot use {0}")]
    Device(#[from] tgcalls_rs_devices::Error),
    /// The operating system refused something.
    #[error("cannot start: {0}")]
    Start(#[source] io::Error),
    /// The output can't be written.
    #[error("cannot write the output: {0}")]
    Output(#[from] io::Error),
}
