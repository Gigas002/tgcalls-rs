//! Signaling messages over Telegram's updates: compressed, encrypted with the call's key and
//! sent over the reliable channel.

use std::time::Instant;

use super::{Message, SctpChannel, compression};
use crate::Result;
use crate::key::CallKey;
use crate::packet::{Channel, PacketCipher};

#[cfg(test)]
mod tests;

/// One side of a call's signaling. What Telegram delivers goes in with
/// [`receive`](Self::receive); what [`poll_packet`](Self::poll_packet) returns goes out with
/// `phone.sendSignalingData`.
#[derive(Debug)]
pub struct SignalingLink {
    cipher: PacketCipher,
    channel: SctpChannel,
}

impl SignalingLink {
    /// The signaling of the call with this key.
    ///
    /// # Errors
    ///
    /// [`Error::Channel`](crate::Error::Channel) if the channel can't be opened.
    pub fn new(key: &CallKey, now: Instant) -> Result<Self> {
        Ok(Self {
            cipher: PacketCipher::new(key, Channel::Signaling),
            channel: SctpChannel::new(key.role(), now)?,
        })
    }

    /// Sends a message.
    ///
    /// # Errors
    ///
    /// [`Error::MessageSize`](crate::Error::MessageSize) or [`Error::PacketSize`](crate::Error::PacketSize) if it is too long for the peer,
    /// [`Error::PacketsExhausted`](crate::Error::PacketsExhausted) if the key was used up.
    pub fn send(&mut self, now: Instant, message: &Message) -> Result<()> {
        let packed = compression::compress(&message.to_json()?)?;
        let sealed = self.cipher.seal(&packed)?;
        self.channel.send(now, sealed)
    }

    /// Takes the content of an `updatePhoneCallSignalingData`.
    pub fn receive(&mut self, now: Instant, packet: &[u8]) {
        self.channel.receive(now, packet);
    }

    /// The next message from the peer. What can't be decrypted or read is left out: anyone on
    /// the way could have put it there.
    pub fn poll_message(&mut self) -> Option<Message> {
        while let Some(sealed) = self.channel.poll_message() {
            match self.open(&sealed) {
                Ok(message) => return Some(message),
                Err(e) => tracing::warn!("a signaling message is ignored: {e}"),
            }
        }
        None
    }

    fn open(&mut self, sealed: &[u8]) -> Result<Message> {
        let packed = self.cipher.open(sealed)?;
        Message::from_json(&compression::decompress(&packed)?)
    }

    /// The next packet for the peer.
    pub fn poll_packet(&mut self) -> Option<Vec<u8>> {
        self.channel.poll_packet()
    }

    /// When to call [`handle_timeout`](Self::handle_timeout), if nothing else happens.
    #[must_use]
    pub fn poll_timeout(&self) -> Option<Instant> {
        self.channel.poll_timeout()
    }

    /// The time passed what [`poll_timeout`](Self::poll_timeout) returned.
    pub fn handle_timeout(&mut self, now: Instant) {
        self.channel.handle_timeout(now);
    }
}
