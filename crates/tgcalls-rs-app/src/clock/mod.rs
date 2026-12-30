//! The time everything here goes by.

use std::time::Instant;

#[cfg(test)]
mod tests;

/// The time now, by the clock tokio's timers go by: a test can stop that one, and doesn't
/// depend on how busy the computer is.
pub(crate) fn now() -> Instant {
    tokio::time::Instant::now().into_std()
}
