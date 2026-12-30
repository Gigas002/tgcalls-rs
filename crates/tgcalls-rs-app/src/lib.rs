//! Telegram calls that run, for a client to embed: give a [`Call`] the key both sides agreed
//! on, what the server says of the call, a microphone and a speaker, and pass on its
//! signaling.
//!
//! ```no_run
//! use tgcalls_rs_app::call::{Call, CallEvent, Microphone, Ports, Speaker};
//! use tgcalls_rs_app::{
//!     CallKey, FRAME_LEN, KEY_LEN, Parameters, Role, Server, ServerKind, Settings, State, Version,
//! };
//!
//! struct Silence;
//!
//! impl Microphone for Silence {
//!     fn record(&mut self, frame: &mut [i16; FRAME_LEN]) {
//!         frame.fill(0);
//!     }
//! }
//!
//! impl Speaker for Silence {
//!     fn play(&mut self, _frame: &[i16; FRAME_LEN]) {}
//! }
//!
//! # async fn send_signaling_data(data: Vec<u8>) {}
//! # async fn example(
//! #     shared_key: [u8; KEY_LEN],
//! #     peer_tag: [u8; 16],
//! #     custom_parameters: &str,
//! # ) -> tgcalls_rs_app::Result<()> {
//! let key = CallKey::new(&shared_key, Role::Caller)?;
//! // One for every `phoneConnection` of the `phoneCall`.
//! let server = Server {
//!     id: 1,
//!     ipv4: Some([192, 0, 2, 1].into()),
//!     ipv6: None,
//!     port: 598,
//!     kind: ServerKind::Reflector { peer_tag, tcp: false },
//! };
//! let version = "11.0.0".parse::<Version>()?;
//! let parameters = Parameters::from_json(custom_parameters);
//! let settings = Settings { version, peer_to_peer: false, servers: vec![server], parameters };
//! let (call, mut events) = Call::start(&key, &settings, Ports::new(Silence, Silence))?;
//! // Whatever `updatePhoneCallSignalingData` brings goes to `call.receive_signaling`.
//! while let Some(event) = events.recv().await {
//!     match event {
//!         CallEvent::Signaling(data) => send_signaling_data(data).await,
//!         CallEvent::State(State::Failed) => break,
//!         CallEvent::State(state) => println!("{state:?}"),
//!         CallEvent::PeerMedia(media) => println!("muted: {}", media.muted),
//!     }
//! }
//! println!("{:?}", call.stop().await?);
//! # Ok(())
//! # }
//! ```

pub mod call;
mod clock;
mod error;
pub mod lab;
pub mod network;

pub use call::Call;
pub use error::{Error, Result};
#[cfg(feature = "audio-processing")]
pub use tgcalls_rs_core::audio::cleaning::Cleaning;
pub use tgcalls_rs_core::audio::jitter::JitterStats;
pub use tgcalls_rs_core::audio::{FRAME_LEN, SAMPLE_RATE};
pub use tgcalls_rs_core::call::{Settings, State};
pub use tgcalls_rs_core::key::{CallKey, KEY_LEN, Role};
pub use tgcalls_rs_core::parameters::Parameters;
pub use tgcalls_rs_core::reflector::Transport;
pub use tgcalls_rs_core::server::{Credentials, Server, ServerKind};
pub use tgcalls_rs_core::signaling::{MediaState, Rotation, VideoState};
pub use tgcalls_rs_core::version::{SUPPORTED_VERSIONS, Version};
