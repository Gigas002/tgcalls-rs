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
    /// A signaling message isn't one this version understands.
    #[error("cannot read a signaling message: {reason}")]
    Message {
        /// What is wrong with it, with nothing in it that could control a terminal.
        reason: String,
    },
    /// A signaling message is longer than any real one.
    #[error("a signaling message is too long")]
    MessageSize,
    /// A signaling message's compressed data is damaged.
    #[error("cannot decompress a signaling message")]
    Compression,
    /// A frame of sound doesn't last 20 ms.
    #[error("a frame of sound has {len} samples, not 960")]
    FrameLength {
        /// The samples it has.
        len: usize,
    },
    /// The voice codec failed, or was given something that isn't its packet.
    #[error("the voice codec failed: {reason}")]
    Audio {
        /// The codec's complaint.
        reason: String,
    },
    /// The signaling channel can't be opened or used.
    #[error("the signaling channel failed: {reason}")]
    Channel {
        /// What went wrong.
        reason: String,
    },
    /// An address isn't one a peer could reach.
    #[error("no peer can reach {address}")]
    Address {
        /// The address.
        address: std::net::SocketAddr,
    },
    /// A protocol version isn't one of [`SUPPORTED_VERSIONS`](crate::version::SUPPORTED_VERSIONS).
    #[error("this protocol version isn't supported")]
    Version,
    /// The system gives no random numbers.
    #[error("the system gives no random numbers")]
    Randomness,
}

/// The crate's result type.
pub type Result<T> = std::result::Result<T, Error>;
