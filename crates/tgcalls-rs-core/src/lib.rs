//! The protocol of Telegram calls, with no IO: packets, samples and the time go in, and
//! packets, samples and events come out.

pub mod audio;
pub mod call;
mod error;
pub mod key;
pub mod packet;
pub mod parameters;
pub mod reflector;
pub mod server;
pub mod signaling;
pub mod version;

pub use call::Call;
pub use error::{Error, Result};
pub use key::{CallKey, Role};
pub use parameters::Parameters;
pub use server::{Credentials, Server, ServerKind};
pub use version::{SUPPORTED_VERSIONS, Version};
