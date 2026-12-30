//! Microphones and speakers for calls: what [`record`] and [`play`] return goes into the
//! [`Ports`](tgcalls_rs_app::call::Ports) of a call.
//!
//! ```no_run
//! use tgcalls_rs_app::call::Ports;
//! use tgcalls_rs_devices::{Choice, play, record};
//!
//! # async fn example() {
//! let (input, microphone) = record(Choice::Default);
//! let (output, speaker) = play(Choice::Default);
//! let ports = Ports::new(microphone, speaker);
//! // ... Call::start(&key, &settings, ports), and while it lasts:
//! output.choose(Choice::Id("alsa_output.usb-headset".into()));
//! # drop((input, ports));
//! # }
//! ```

#[cfg_attr(
    not(any(target_os = "linux", windows)),
    allow(dead_code, reason = "no device comes for sound there")
)]
mod cushion;
mod device;
mod error;
mod stream;
mod system;

pub use cushion::{Player, Recorder};
pub use device::{Choice, Device, microphones, speakers};
pub use error::{Error, Result};
pub use stream::{Status, Stream, play, record};
