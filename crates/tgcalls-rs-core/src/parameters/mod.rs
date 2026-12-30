//! What Telegram's servers ask of both sides of a call, apart from the protocol's version.

use serde_json::{Map, Value};

#[cfg(test)]
mod tests;

/// The settings in `phoneCall.custom_parameters` that change what the peers send each other.
/// Both sides get the same ones; if one didn't follow them, they couldn't talk.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Parameters {
    /// `network_kcp_experiment`: signaling as in version 13.0.0, whichever of the versions with
    /// channels the call has.
    pub newest_signaling: bool,
    /// `network_signaling_nosctp`: that signaling without SCTP, so that nothing makes up for
    /// messages that get lost.
    pub signaling_without_sctp: bool,
    /// `network_use_mtproto`: what goes from peer to peer is encrypted with the call's key,
    /// and there is no handshake of DTLS.
    pub without_handshake: bool,
    /// `network_standalone_reflectors`: in versions with channels, the names of both sides at a
    /// relay are known from the start, and the peers don't tell each other.
    pub known_relay_names: bool,
}

impl Parameters {
    /// Reads them. What is missing, unknown or not what it should be is left out, as the peer
    /// does it.
    #[must_use]
    pub fn from_json(json: &str) -> Self {
        let all: Map<String, Value> = serde_json::from_str(json).unwrap_or_default();
        let is_on = |name| all.get(name) == Some(&Value::Bool(true));
        Self {
            newest_signaling: is_on("network_kcp_experiment"),
            signaling_without_sctp: is_on("network_signaling_nosctp"),
            without_handshake: is_on("network_use_mtproto"),
            known_relay_names: is_on("network_standalone_reflectors"),
        }
    }
}
