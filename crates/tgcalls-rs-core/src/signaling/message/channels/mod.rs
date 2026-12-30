//! What versions 7.0.0 to 9.0.0, 12.0.0 and 13.0.0 say instead of session descriptions: how to
//! connect once, and then which streams each side wants to send.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

#[cfg(test)]
mod tests;

/// How to connect to the sender, and how to know that it is the sender.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InitialSetup {
    /// The name it answers to when it is asked whether it can be reached.
    pub ufrag: String,
    /// What proves that somebody may ask.
    pub pwd: String,
    /// It understands WebRTC's way to change its mind about the best address.
    #[serde(default)]
    pub renomination: bool,
    /// Its certificates. Only the first counts.
    pub fingerprints: Vec<Fingerprint>,
}

/// The hash of the certificate with which a side encrypts the connection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fingerprint {
    /// The hash function, as in `sha-256`.
    pub hash: String,
    /// Which side begins the handshake, in the words of session descriptions.
    pub setup: String,
    /// The hash: hexadecimal bytes with colons between them.
    pub fingerprint: String,
}

/// An offer lists all streams its sender wants to send. The answer has the same number, and
/// lists those that the other side takes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Channels {
    /// The offer's number.
    pub exchange_id: Number,
    /// The streams.
    #[serde(default)]
    pub contents: Vec<Content>,
}

/// A stream.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Content {
    /// What it carries.
    #[serde(rename = "type")]
    pub kind: ContentKind,
    /// The number in its packets.
    pub ssrc: Number,
    /// What belongs to it: resent packets, and other sizes of a picture.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ssrc_groups: Vec<SsrcGroup>,
    /// The codecs it may use, the preferred one first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub payload_types: Vec<PayloadType>,
    /// What else its packets may say.
    #[serde(default)]
    pub rtp_extensions: Vec<RtpExtension>,
}

/// What a stream carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ContentKind {
    /// Sound.
    Audio,
    /// A picture.
    Video,
}

/// Streams that belong together.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SsrcGroup {
    /// How: `FID` for a stream and its resent packets, `SIM` for sizes of the same picture.
    pub semantics: String,
    /// Their numbers.
    pub ssrcs: Vec<Number>,
}

/// A codec and the number it has in packets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PayloadType {
    /// The number.
    pub id: u32,
    /// The codec.
    pub name: String,
    /// The ticks per second of its packets' times.
    pub clockrate: u32,
    /// Of sound; 0 for a picture.
    #[serde(default)]
    pub channels: u32,
    /// What the receiver may report about it.
    #[serde(default)]
    pub feedback_types: Vec<FeedbackType>,
    /// The codec's settings.
    #[serde(default)]
    pub parameters: BTreeMap<String, String>,
}

/// Something a receiver may report, in the words of session descriptions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FeedbackType {
    /// As in `nack`.
    #[serde(rename = "type")]
    pub kind: String,
    /// As in `pli`; may be empty.
    pub subtype: String,
}

/// Something packets may say in their header.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RtpExtension {
    /// Its number in packets.
    pub id: u32,
    /// What it is.
    pub uri: String,
}

/// An address where the sender may be reached.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Candidate {
    /// The `candidate:...` line.
    pub sdp_string: String,
}

/// A number that is sent as text, and may come as a number.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(into = "String", try_from = "Written")]
pub struct Number(pub u32);

/// How a number may be written.
#[derive(Deserialize)]
#[serde(untagged)]
enum Written {
    Text(String),
    Number(u32),
}

impl TryFrom<Written> for Number {
    type Error = std::num::ParseIntError;

    fn try_from(written: Written) -> Result<Self, Self::Error> {
        match written {
            Written::Text(text) => text.parse().map(Self),
            Written::Number(number) => Ok(Self(number)),
        }
    }
}

impl From<Number> for String {
    fn from(number: Number) -> Self {
        number.0.to_string()
    }
}
