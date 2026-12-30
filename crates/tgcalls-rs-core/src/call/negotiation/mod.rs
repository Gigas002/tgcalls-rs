//! What the two sides of a call agree on: how to connect, and which streams they send.

mod descriptions;
pub(super) mod sdp;

pub(super) use descriptions::Descriptions;

/// The name of the data channel peers tell each other their state on, and of their streams.
pub(super) const CHANNEL_LABEL: &str = "data";
/// The most addresses of the peer that are kept until they can be used.
pub(super) const MAX_HELD_CANDIDATES: usize = 100;

/// Whether an offer asks to connect anew.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Restart {
    No,
    Yes,
}
