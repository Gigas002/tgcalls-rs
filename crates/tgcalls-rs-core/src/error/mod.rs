//! The crate's error type.

/// What can go wrong in the protocol. Input that a peer or a server sent is never trusted:
/// anything wrong with it is one of these, and the call goes on without it.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// The key isn't 256 bytes long.
    #[error("the call key has {len} bytes, not 256")]
    KeyLength {
        /// The length it has.
        len: usize,
    },
    /// A packet is too short to hold anything, or too long to be one of ours.
    #[error("a packet of {len} bytes is outside the allowed 21 to 131072")]
    PacketSize {
        /// The length of the encrypted packet.
        len: usize,
    },
    /// A packet wasn't encrypted with this call's key, or was changed on the way.
    #[error("a packet failed authentication")]
    PacketForged,
    /// A packet was received before, or is too old to tell.
    #[error("packet {counter} was received before or is too old")]
    PacketReplayed {
        /// The packet's counter.
        counter: u32,
    },
    /// The counter of sent packets reached its limit: the key can't be used any longer.
    #[error("this call has sent as many packets as its key allows")]
    PacketsExhausted,
}

/// The crate's result type.
pub type Result<T> = std::result::Result<T, Error>;
