//! Signaling messages over Telegram's updates, encrypted with the call's key: how they travel
//! depends on the protocol version.

use std::collections::VecDeque;
use std::time::Instant;

use super::{AckedChannel, Message, SctpChannel, compression};
use crate::Result;
use crate::key::CallKey;
use crate::packet::{Channel, PacketCipher};
use crate::parameters::Parameters;
use crate::version::Version;

#[cfg(test)]
mod tests;

/// One side of a call's signaling. What Telegram delivers goes in with
/// [`receive`](Self::receive); what [`poll_packet`](Self::poll_packet) returns goes out with
/// `phone.sendSignalingData`.
#[derive(Debug)]
pub struct SignalingLink {
    carrier: Carrier,
}

/// What makes up for updates that get lost.
#[derive(Debug)]
enum Carrier {
    /// Nothing does; the messages are encrypted, and compressed first if the peer expects it.
    Plain(Box<Plain>),
    /// Acknowledgements; the packets are encrypted.
    Acked(AckedChannel),
    /// SCTP; the messages are compressed and encrypted.
    Sctp(PacketCipher, Box<SctpChannel>),
}

/// Messages that are packets.
#[derive(Debug)]
struct Plain {
    cipher: PacketCipher,
    compressed: bool,
    packets: VecDeque<Vec<u8>>,
    messages: VecDeque<Vec<u8>>,
}

impl Carrier {
    fn plain(cipher: PacketCipher, compressed: bool) -> Self {
        Self::Plain(Box::new(Plain {
            cipher,
            compressed,
            packets: VecDeque::new(),
            messages: VecDeque::new(),
        }))
    }
}

impl SignalingLink {
    /// The signaling of the call with this key.
    ///
    /// # Errors
    ///
    /// [`Error::Channel`](crate::Error::Channel) if the channel can't be opened.
    pub fn new(
        key: &CallKey,
        version: Version,
        parameters: Parameters,
        now: Instant,
    ) -> Result<Self> {
        let cipher = PacketCipher::new(key, Channel::Signaling);
        let has_channels = !version.has_descriptions();
        let version = match has_channels && parameters.newest_signaling {
            true => Version::V13,
            false => version,
        };
        let carrier = match version {
            Version::V7 => Carrier::plain(cipher, false),
            Version::V8 | Version::V9 | Version::V10 => Carrier::Acked(AckedChannel::new(key)),
            Version::V12 | Version::V13 if parameters.signaling_without_sctp => {
                Carrier::plain(cipher, true)
            }
            Version::V11 | Version::V12 | Version::V13 => {
                Carrier::Sctp(cipher, Box::new(SctpChannel::new(key.role(), now)?))
            }
        };
        Ok(Self { carrier })
    }

    /// Sends a message.
    ///
    /// # Errors
    ///
    /// [`Error::MessageSize`](crate::Error::MessageSize) or
    /// [`Error::PacketSize`](crate::Error::PacketSize) if it is too long for the peer,
    /// [`Error::PacketsExhausted`](crate::Error::PacketsExhausted) if the key was used up,
    /// [`Error::Channel`](crate::Error::Channel) if the peer acknowledges nothing.
    pub fn send(&mut self, now: Instant, message: &Message) -> Result<()> {
        let json = message.to_json()?;
        match &mut self.carrier {
            Carrier::Plain(plain) => {
                let message = match plain.compressed {
                    true => compression::compress(&json)?,
                    false => json,
                };
                plain.packets.push_back(plain.cipher.seal(&message)?);
                Ok(())
            }
            Carrier::Acked(channel) => channel.send(&json),
            Carrier::Sctp(cipher, channel) => {
                let sealed = cipher.seal(&compression::compress(&json)?)?;
                channel.send(now, sealed)
            }
        }
    }

    /// Takes the content of an `updatePhoneCallSignalingData`.
    pub fn receive(&mut self, now: Instant, packet: &[u8]) {
        let received = match &mut self.carrier {
            Carrier::Plain(plain) => {
                let message = plain.cipher.open(packet);
                message.map(|message| plain.messages.push_back(message))
            }
            Carrier::Acked(channel) => channel.receive(packet),
            Carrier::Sctp(_, channel) => {
                channel.receive(now, packet);
                Ok(())
            }
        };
        if let Err(e) = received {
            tracing::warn!("a signaling packet is ignored: {e}");
        }
    }

    /// The next message from the peer. What can't be decrypted or read is left out: anyone on
    /// the way could have put it there.
    pub fn poll_message(&mut self) -> Option<Message> {
        loop {
            let json = match &mut self.carrier {
                Carrier::Plain(plain) => Ok(plain.messages.pop_front()?),
                Carrier::Acked(channel) => Ok(channel.poll_message()?),
                Carrier::Sctp(cipher, channel) => {
                    let sealed = channel.poll_message()?;
                    cipher.open(&sealed)
                }
            };
            let message =
                json.and_then(|json| Message::from_json(&compression::decompress(&json)?));
            match message {
                Ok(message) => return Some(message),
                Err(e) => tracing::warn!("a signaling message is ignored: {e}"),
            }
        }
    }

    /// The next packet for the peer.
    pub fn poll_packet(&mut self, now: Instant) -> Option<Vec<u8>> {
        match &mut self.carrier {
            Carrier::Plain(plain) => plain.packets.pop_front(),
            Carrier::Acked(channel) => channel.poll_packet(now),
            Carrier::Sctp(_, channel) => channel.poll_packet(),
        }
    }

    /// When to call [`handle_timeout`](Self::handle_timeout), if nothing else happens.
    #[must_use]
    pub fn poll_timeout(&self) -> Option<Instant> {
        match &self.carrier {
            Carrier::Plain(_) => None,
            Carrier::Acked(channel) => channel.poll_timeout(),
            Carrier::Sctp(_, channel) => channel.poll_timeout(),
        }
    }

    /// The time passed what [`poll_timeout`](Self::poll_timeout) returned.
    pub fn handle_timeout(&mut self, now: Instant) {
        match &mut self.carrier {
            Carrier::Plain(_) => {}
            // It looks at the time when it is asked for packets.
            Carrier::Acked(_) => {}
            Carrier::Sctp(_, channel) => channel.handle_timeout(now),
        }
    }
}
