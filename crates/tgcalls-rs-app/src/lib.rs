//! tgcalls-rs's use cases, shared by every frontend: what they do with the domain apart from
//! drawing it and reading input, and the ports they inject ([`Clock`]).

pub mod call;
pub mod clock;
mod error;
pub mod lab;
pub mod network;
pub mod session;

pub use call::Call;
pub use clock::{Clock, ManualClock, SystemClock};
pub use error::{Error, Result};
pub use session::Session;
pub use tgcalls_rs_core::call::SUPPORTED_VERSIONS;
