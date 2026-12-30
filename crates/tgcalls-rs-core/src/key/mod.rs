//! The key both sides of a private call agreed on (the `phone.*` methods' Diffie-Hellman
//! exchange), and which side this is.

use std::fmt;

use zeroize::Zeroizing;

use crate::{Error, Result};

#[cfg(test)]
mod tests;

/// The length of a call's key in bytes.
pub const KEY_LEN: usize = 256;

/// Which side of a private call this is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// This side placed the call.
    Caller,
    /// This side was called.
    Callee,
}

impl Role {
    /// The other side.
    #[must_use]
    pub fn peer(self) -> Self {
        match self {
            Self::Caller => Self::Callee,
            Self::Callee => Self::Caller,
        }
    }
}

/// A private call's key. It never shows in `Debug` output and is wiped from memory when
/// dropped.
#[derive(Clone)]
pub struct CallKey {
    // On the heap, so moving the key doesn't leave copies of it on the stack. Always
    // `KEY_LEN` long.
    bytes: Zeroizing<Vec<u8>>,
    role: Role,
}

impl CallKey {
    /// The key `bytes`, as seen from `role`.
    ///
    /// # Errors
    ///
    /// [`Error::KeyLength`] if `bytes` isn't [`KEY_LEN`] long.
    pub fn new(bytes: &[u8], role: Role) -> Result<Self> {
        if bytes.len() != KEY_LEN {
            return Err(Error::KeyLength { len: bytes.len() });
        }
        Ok(Self {
            bytes: Zeroizing::new(bytes.to_vec()),
            role,
        })
    }

    /// Which side of the call this is.
    #[must_use]
    pub fn role(&self) -> Role {
        self.role
    }

    /// `N` bytes of the key from `offset`. The offsets are the protocol's constants.
    pub(crate) fn part<const N: usize>(&self, offset: usize) -> [u8; N] {
        std::array::from_fn(|i| self.bytes[offset + i])
    }
}

impl fmt::Debug for CallKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CallKey")
            .field("role", &self.role)
            .finish_non_exhaustive()
    }
}
