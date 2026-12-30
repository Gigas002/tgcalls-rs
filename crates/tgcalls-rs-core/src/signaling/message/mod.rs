//! The messages themselves: JSON objects, told apart by `@type`.

pub mod channels;

use serde::{Deserialize, Serialize};

use crate::{Error, Result};
use channels::{Candidate, Channels, InitialSetup};

#[cfg(test)]
mod tests;

/// How much of a parser's complaint is kept: it may quote what the peer sent.
const MAX_REASON_CHARS: usize = 200;

/// One signaling message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "@type")]
#[non_exhaustive]
pub enum Message {
    /// A session description that asks for an answer.
    #[serde(rename = "offer")]
    Offer {
        /// The description.
        sdp: String,
    },
    /// The answer to an offer.
    #[serde(rename = "answer")]
    Answer {
        /// The description.
        sdp: String,
    },
    /// An address where the sender may be reached.
    #[serde(rename = "candidate")]
    Candidate {
        /// The `candidate:...` line.
        sdp: String,
        /// The media section it belongs to, by name.
        mid: String,
        /// The media section it belongs to, by position.
        mline: i32,
    },
    /// How to connect to the sender, in versions without session descriptions.
    InitialSetup(InitialSetup),
    /// The streams the sender wants to send, or takes, in versions without session
    /// descriptions.
    NegotiateChannels(Channels),
    /// Addresses where the sender may be reached, in versions without session descriptions.
    Candidates {
        /// The addresses.
        candidates: Vec<Candidate>,
    },
    /// What the sender is sending. It goes over the peers' own connection once that is up.
    MediaState(MediaState),
}

impl Message {
    /// The message as sent.
    ///
    /// # Errors
    ///
    /// None in practice: every message can be written as JSON.
    pub fn to_json(&self) -> Result<Vec<u8>> {
        serde_json::to_vec(self).map_err(|e| bad_message(&e))
    }

    /// Reads a message from the peer. Fields this version doesn't know are ignored.
    ///
    /// # Errors
    ///
    /// [`Error::Message`] if `json` isn't a message, or is one of a type unknown here.
    pub fn from_json(json: &[u8]) -> Result<Self> {
        serde_json::from_slice(json).map_err(|e| bad_message(&e))
    }
}

fn bad_message(e: &serde_json::Error) -> Error {
    let reason = e.to_string();
    Error::Message {
        reason: reason
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .take(MAX_REASON_CHARS)
            .collect(),
    }
}

/// What a peer is sending, for the other side to show.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct MediaState {
    /// The microphone is off.
    pub muted: bool,
    /// The device is running out of battery.
    pub low_battery: bool,
    /// The camera.
    pub video_state: VideoState,
    /// How far the picture has to be turned.
    pub video_rotation: Rotation,
    /// The shared screen.
    pub screencast_state: VideoState,
}

/// Whether a video is being sent.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum VideoState {
    /// It is.
    Active,
    /// It is paused, with its last picture still shown.
    Suspended,
    /// It isn't. A state unknown here counts as this one, as in tgcalls.
    #[default]
    #[serde(other)]
    Inactive,
}

/// How far a picture has to be turned clockwise to be upright.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "i64", into = "i64")]
pub enum Rotation {
    /// Not at all.
    #[default]
    None,
    /// By 90 degrees.
    Quarter,
    /// By 180 degrees.
    Half,
    /// By 270 degrees.
    ThreeQuarters,
}

impl From<i64> for Rotation {
    /// An angle that isn't a multiple of 90 counts as none, as in tgcalls.
    fn from(degrees: i64) -> Self {
        match degrees {
            90 => Self::Quarter,
            180 => Self::Half,
            270 => Self::ThreeQuarters,
            _ => Self::None,
        }
    }
}

impl From<Rotation> for i64 {
    fn from(rotation: Rotation) -> Self {
        match rotation {
            Rotation::None => 0,
            Rotation::Quarter => 90,
            Rotation::Half => 180,
            Rotation::ThreeQuarters => 270,
        }
    }
}
