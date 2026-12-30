//! What keeps others from reading and changing what the peers send each other: WebRTC's
//! handshake, or the call's key.
//!
//! With the call's key there is no handshake. Every packet but the checks of addresses is
//! encrypted as a whole, and in it are plain RTP, plain RTCP, or SCTP after a mark. WebRTC is
//! given a handshake that is over at once and a cipher that only makes room; the
//! [`Shield`] takes that room away again and encrypts, and lets nothing out that it doesn't
//! know.

mod bare;

use std::borrow::Cow;

use str0m::crypto::CryptoProvider;

use super::handshake;
use crate::key::CallKey;
use crate::packet::{Channel, PacketCipher};
use crate::parameters::Parameters;
use crate::signaling::acked::{ALONE, MESSAGE};
use bare::{DATA_MARK, RECORD, TAG_LEN};

#[cfg(test)]
mod tests;

/// Before the content of a packet: its kind and its length.
const HEADER_LEN: usize = 5;
/// After encrypted RTCP: that it is encrypted, and its number.
const RTCP_INDEX: [u8; 4] = [0x80, 0, 0, 0];
/// The start of the second word of a check of an address: STUN, by RFC 8489.
const STUN_COOKIE: [u8; 4] = [0x21, 0x12, 0xa4, 0x42];

/// What protects the packets of a call.
#[derive(Debug)]
pub(super) enum Shield {
    /// WebRTC does it itself.
    Handshake,
    /// The call's key.
    Key(Box<PacketCipher>),
}

impl Shield {
    /// The one that both sides of the call have to use.
    pub(super) fn new(key: &CallKey, parameters: Parameters) -> Self {
        match parameters.without_handshake {
            true => Self::Key(Box::new(PacketCipher::new(key, Channel::Transport))),
            false => Self::Handshake,
        }
    }

    /// The cryptography for a WebRTC whose every packet goes through this.
    pub(super) fn crypto(&self) -> CryptoProvider {
        match self {
            Self::Handshake => handshake::crypto(),
            Self::Key(_) => bare::crypto(),
        }
    }

    /// The packet for the network from one of WebRTC's; `None` if it can't be protected.
    pub(super) fn seal(&mut self, packet: Vec<u8>) -> Option<Vec<u8>> {
        let Self::Key(cipher) = self else {
            return Some(packet);
        };
        if is_check(&packet) {
            return Some(packet);
        }
        let content = match kind(&packet) {
            Kind::Data => &packet[..],
            Kind::Rtp => packet.split_last_chunk::<TAG_LEN>()?.0,
            Kind::Rtcp => {
                let (rest, _index) = packet.split_last_chunk::<{ RTCP_INDEX.len() }>()?;
                rest.split_last_chunk::<TAG_LEN>()?.0
            }
            Kind::Unknown => {
                tracing::error!("a packet that can't be encrypted isn't sent");
                return None;
            }
        };
        let len = u32::try_from(content.len()).ok()?;
        let mut framed = Vec::with_capacity(HEADER_LEN + content.len());
        framed.push(MESSAGE);
        framed.extend_from_slice(&len.to_be_bytes());
        framed.extend_from_slice(content);
        let sealed = cipher
            .next_counter()
            .and_then(|counter| cipher.seal_as(counter | ALONE, &framed));
        sealed
            .inspect_err(|e| tracing::error!("a packet can't be encrypted: {e}"))
            .ok()
    }

    /// The packet for WebRTC in one from the network; `None` if the peer didn't send it, or
    /// it came before.
    pub(super) fn open<'a>(&mut self, packet: &'a [u8]) -> Option<Cow<'a, [u8]>> {
        let Self::Key(cipher) = self else {
            return Some(Cow::Borrowed(packet));
        };
        if is_check(packet) {
            return Some(Cow::Borrowed(packet));
        }
        let mut content = cipher
            .open(packet)
            .inspect_err(|e| tracing::debug!("a packet is ignored: {e}"))
            .ok()?;
        let (header, rest) = content.split_first_chunk::<HEADER_LEN>()?;
        let [kind_byte, len @ ..] = *header;
        if kind_byte != MESSAGE || u32::from_be_bytes(len) as usize != rest.len() {
            return None;
        }
        content.drain(..HEADER_LEN);
        match kind(&content) {
            // To WebRTC only a record of the handshake can hold it.
            Kind::Data => content[0] = RECORD,
            Kind::Rtp => content.extend_from_slice(&[0; TAG_LEN]),
            Kind::Rtcp => {
                content.extend_from_slice(&[0; TAG_LEN]);
                content.extend_from_slice(&RTCP_INDEX);
            }
            Kind::Unknown => return None,
        }
        Some(Cow::Owned(content))
    }
}

/// What a packet without encryption is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Data,
    Rtp,
    Rtcp,
    Unknown,
}

/// Tells packets apart as the peer does: by the mark, and RTCP from RTP by RFC 5761.
fn kind(packet: &[u8]) -> Kind {
    match packet {
        _ if packet.starts_with(&DATA_MARK) => Kind::Data,
        [128..=191, second, ..] if matches!(second & 0x7f, 64..=95) => Kind::Rtcp,
        [128..=191, _, ..] => Kind::Rtp,
        _ => Kind::Unknown,
    }
}

/// Whether a packet only finds out if an address can be reached. An encrypted one may start
/// with any byte, so one byte is not enough.
fn is_check(packet: &[u8]) -> bool {
    matches!(packet.first(), Some(0..=3)) && packet.get(4..8) == Some(&STUN_COOKIE[..])
}
