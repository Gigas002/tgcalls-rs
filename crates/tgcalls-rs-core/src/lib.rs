//! The protocol of Telegram calls, with no IO: packets, samples and the time go in, and
//! packets, samples and events come out.
//!
//! The template's placeholders, [`counter`] and [`greeting`], go once the program does
//! something real.

pub mod audio;
pub mod call;
pub mod counter;
mod error;
pub mod greeting;
pub mod key;
pub mod packet;
pub mod signaling;

pub use call::Call;
pub use counter::Counter;
pub use error::{Error, Result};
#[cfg(feature = "extra")]
pub use greeting::extra_greet;
pub use greeting::greet;
pub use key::{CallKey, Role};
