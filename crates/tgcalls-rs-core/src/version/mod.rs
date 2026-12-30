//! The versions of the protocol for private calls.

use std::fmt;
use std::str::FromStr;

use crate::{Error, Result};

#[cfg(test)]
mod tests;

/// A version of the protocol, as peers agree on it through Telegram: they say which ones they
/// have in `phoneCallProtocol.library_versions`, and get the one to use in `phoneCall.protocol`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum Version {
    /// WebRTC's session descriptions, in messages that are acknowledged one by one.
    V10,
    /// The same over SCTP, compressed: what Telegram's apps use.
    #[default]
    V11,
}

/// The versions a call can use, newest first.
pub const SUPPORTED_VERSIONS: [Version; 2] = [Version::V11, Version::V10];

impl Version {
    /// Its name in Telegram's API.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::V10 => "10.0.0",
            Self::V11 => "11.0.0",
        }
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(self.as_str())
    }
}

impl FromStr for Version {
    type Err = Error;

    fn from_str(name: &str) -> Result<Self> {
        SUPPORTED_VERSIONS
            .into_iter()
            .find(|version| version.as_str() == name)
            .ok_or(Error::Version)
    }
}
