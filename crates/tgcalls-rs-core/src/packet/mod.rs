//! Encryption of the packets two peers exchange outside of DTLS: every signaling message.
//!
//! A packet is a 16-byte message key and the AES-256-CTR ciphertext of a 4-byte counter
//! and the data. The message key is the middle of a SHA-256 over part of the call's key and
//! the plaintext, so it authenticates the packet; the AES key and IV are derived from it.
//! Each direction, and signaling apart from media, uses other parts of the call's key. The
//! counter refuses packets that were received before.

mod replay;

use aes::Aes256;
use constant_time_eq::constant_time_eq_16;
use ctr::Ctr128BE;
use ctr::cipher::{KeyIvInit, StreamCipher};
use sha2::{Digest, Sha256};
use zeroize::{Zeroize, ZeroizeOnDrop};

use crate::key::{CallKey, Role};
use crate::{Error, Result};
use replay::ReplayWindow;

#[cfg(test)]
mod tests;

const MSG_KEY_LEN: usize = 16;
const SEQ_LEN: usize = 4;
/// The message key, the counter and one byte of data.
const MIN_PACKET_LEN: usize = MSG_KEY_LEN + SEQ_LEN + 1;
const MAX_PACKET_LEN: usize = 128 * 1024;
/// The two highest bits of the counter's field are flags of the framing with
/// acknowledgements.
pub(crate) const COUNTER_MASK: u32 = (1 << 30) - 1;

/// What a cipher's packets are for: each uses its own parts of the call's key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Channel {
    /// Messages sent through Telegram's servers.
    Signaling,
    /// Packets sent directly to the peer.
    Transport,
}

/// Encrypts and decrypts one channel of a call.
pub struct PacketCipher {
    seal: DirectionKey,
    open: DirectionKey,
    sent: u32,
    received: ReplayWindow,
}

impl PacketCipher {
    /// The cipher of `channel` for a call.
    #[must_use]
    pub fn new(key: &CallKey, channel: Channel) -> Self {
        Self {
            seal: DirectionKey::new(key, key.role(), channel),
            open: DirectionKey::new(key, key.role().peer(), channel),
            sent: 0,
            received: ReplayWindow::default(),
        }
    }

    /// Encrypts `data` as the next packet.
    ///
    /// # Errors
    ///
    /// [`Error::PacketSize`] if `data` is empty or the packet would be longer than the peer
    /// accepts, [`Error::PacketsExhausted`] once the counter reaches its limit.
    pub fn seal(&mut self, data: &[u8]) -> Result<Vec<u8>> {
        check_len(data.len().saturating_add(MSG_KEY_LEN + SEQ_LEN))?;
        let counter = self.next_counter()?;
        self.seal_as(counter, data)
    }

    /// The next number for a packet, or for a message in one.
    pub(crate) fn next_counter(&mut self) -> Result<u32> {
        if self.sent == COUNTER_MASK {
            return Err(Error::PacketsExhausted);
        }
        self.sent += 1;
        Ok(self.sent)
    }

    /// Encrypts `data` under a number of [`next_counter`](Self::next_counter), with or without
    /// flags. No two packets may have the same.
    pub(crate) fn seal_as(&self, seq: u32, data: &[u8]) -> Result<Vec<u8>> {
        let len = data.len().saturating_add(MSG_KEY_LEN + SEQ_LEN);
        check_len(len)?;
        let mut packet = Vec::with_capacity(len);
        packet.extend_from_slice(&[0; MSG_KEY_LEN]);
        packet.extend_from_slice(&seq.to_be_bytes());
        packet.extend_from_slice(data);
        let (head, body) = packet.split_at_mut(MSG_KEY_LEN);
        let msg_key = self.seal.msg_key(body);
        head.copy_from_slice(&msg_key);
        self.seal.apply(&msg_key, body);
        Ok(packet)
    }

    /// Decrypts a packet from the peer and returns its data.
    ///
    /// # Errors
    ///
    /// [`Error::PacketSize`] for a length no packet has, [`Error::PacketForged`] if it wasn't
    /// made with this call's key for this channel and direction, [`Error::PacketReplayed`] if
    /// it was received before.
    pub fn open(&mut self, packet: &[u8]) -> Result<Vec<u8>> {
        self.open_with_seq(packet).map(|(_, data)| data)
    }

    /// Decrypts a packet; its number with the flags, and its data.
    pub(crate) fn open_with_seq(&mut self, packet: &[u8]) -> Result<(u32, Vec<u8>)> {
        check_len(packet.len())?;
        let Some((msg_key, body)) = packet.split_first_chunk::<MSG_KEY_LEN>() else {
            return Err(Error::PacketSize { len: packet.len() });
        };
        let mut plain = body.to_vec();
        self.open.apply(msg_key, &mut plain);
        if !constant_time_eq_16(&self.open.msg_key(&plain), msg_key) {
            return Err(Error::PacketForged);
        }
        let Some((seq, _)) = plain.split_first_chunk::<SEQ_LEN>() else {
            return Err(Error::PacketSize { len: packet.len() });
        };
        let seq = u32::from_be_bytes(*seq);
        let counter = seq & COUNTER_MASK;
        if !self.received.accept(counter) {
            return Err(Error::PacketReplayed { counter });
        }
        plain.drain(..SEQ_LEN);
        Ok((seq, plain))
    }
}

impl std::fmt::Debug for PacketCipher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PacketCipher")
            .field("sent", &self.sent)
            .finish_non_exhaustive()
    }
}

fn check_len(len: usize) -> Result<()> {
    if (MIN_PACKET_LEN..=MAX_PACKET_LEN).contains(&len) {
        Ok(())
    } else {
        Err(Error::PacketSize { len })
    }
}

/// The parts of the call's key that one direction of one channel uses.
#[derive(Zeroize, ZeroizeOnDrop)]
struct DirectionKey {
    a: [u8; 36],
    b: [u8; 36],
    mac: [u8; 32],
}

impl DirectionKey {
    /// The key of what `sender` sends on `channel`.
    fn new(key: &CallKey, sender: Role, channel: Channel) -> Self {
        let x = match sender {
            Role::Caller => 0,
            Role::Callee => 8,
        } + match channel {
            Channel::Signaling => 128,
            Channel::Transport => 0,
        };
        Self {
            a: key.part(x),
            b: key.part(40 + x),
            mac: key.part(88 + x),
        }
    }

    fn msg_key(&self, plain: &[u8]) -> [u8; MSG_KEY_LEN] {
        let large = Sha256::new()
            .chain_update(self.mac)
            .chain_update(plain)
            .finalize();
        std::array::from_fn(|i| large[8 + i])
    }

    /// Encrypts or decrypts `body` in place: with CTR they are the same.
    fn apply(&self, msg_key: &[u8; MSG_KEY_LEN], body: &mut [u8]) {
        let mut a: [u8; 32] = Sha256::new()
            .chain_update(msg_key)
            .chain_update(self.a)
            .finalize()
            .into();
        let mut b: [u8; 32] = Sha256::new()
            .chain_update(self.b)
            .chain_update(msg_key)
            .finalize()
            .into();
        let mut key = [0; 32];
        key[..8].copy_from_slice(&a[..8]);
        key[8..24].copy_from_slice(&b[8..24]);
        key[24..].copy_from_slice(&a[24..]);
        let mut iv = [0; 16];
        iv[..4].copy_from_slice(&b[..4]);
        iv[4..12].copy_from_slice(&a[8..16]);
        iv[12..].copy_from_slice(&b[24..28]);
        Ctr128BE::<Aes256>::new(&key.into(), &iv.into()).apply_keystream(body);
        a.zeroize();
        b.zeroize();
        key.zeroize();
        iv.zeroize();
    }
}
