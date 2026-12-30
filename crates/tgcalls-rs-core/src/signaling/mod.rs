//! What two peers tell each other through Telegram's servers to set up a call.

pub mod compression;
pub mod message;

pub use message::{MediaState, Message, Rotation, VideoState};
