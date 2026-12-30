//! A reliable, ordered channel over Telegram's signaling updates for versions 8.0.0 to 10.0.0:
//! each message is sent until the peer acknowledges it.
//!
//! Messages, acknowledgements and packets share one row of numbers. A packet holds every
//! message that isn't acknowledged yet, from the oldest on, so nothing can arrive before what
//! was sent earlier. It is encrypted as a whole: here a packet is what
//! `phone.sendSignalingData` takes.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use crate::key::CallKey;
use crate::packet::{COUNTER_MASK, Channel, PacketCipher};
use crate::{Error, Result};

#[cfg(test)]
mod tests;

/// Flags in a number: the packet has nothing but this message; the message wants to be
/// acknowledged.
pub(crate) const ALONE: u32 = 1 << 31;
const WANTS_ACK: u32 = 1 << 30;

/// What a number is followed by.
const EMPTY: u8 = 0xfe;
const ACK: u8 = 0xff;
pub(crate) const MESSAGE: u8 = 127;

/// The largest packet tgcalls sends, without the message key, the packet's own number and its
/// type.
const ROOM: usize = 16 * 1024 - 16 - ACK_LEN;
const ACK_LEN: usize = 5;
/// A message's number, type and length.
const MESSAGE_HEADER: usize = 9;
/// The largest message: it must fit into a packet.
const MAX_MESSAGE_LEN: usize = ROOM - MESSAGE_HEADER;
/// The most messages kept for a peer that acknowledges none.
const MAX_WAITING: usize = 256;
/// The most acknowledgements kept until the next packet. The peer sends a message again if its
/// acknowledgement is left out.
const MAX_ACKS: usize = 1024;

/// The first wait before messages are sent again, and the longest. tgcalls always waits for 5
/// seconds, which a lost offer adds to the time until a call is connected.
const FIRST_RESEND: Duration = Duration::from_secs(1);
const LONGEST_RESEND: Duration = Duration::from_secs(5);

/// One side of the channel. Messages, packets and the time go in through its methods; what to
/// send, what arrived and when to call again are read from the `poll` ones.
pub struct AckedChannel {
    cipher: PacketCipher,
    /// The messages the peer hasn't acknowledged, oldest first, and how many of them were sent.
    waiting: VecDeque<Frame>,
    sent: usize,
    resend_at: Option<Instant>,
    /// How long the last wait was.
    wait: Duration,
    /// The numbers to acknowledge.
    acks: VecDeque<u32>,
    /// The number of the last message that was handed out. The peer sends them in order, so an
    /// earlier one is a repetition.
    delivered: u32,
    messages: VecDeque<Vec<u8>>,
}

/// A message as it stands in a packet.
struct Frame {
    seq: u32,
    bytes: Vec<u8>,
}

/// What a packet is made of.
#[derive(Debug, PartialEq, Eq)]
enum Part<'a> {
    Ack(u32),
    Message(u32, &'a [u8]),
}

impl AckedChannel {
    /// The channel of the call with this key.
    #[must_use]
    pub fn new(key: &CallKey) -> Self {
        Self {
            cipher: PacketCipher::new(key, Channel::Signaling),
            waiting: VecDeque::new(),
            sent: 0,
            resend_at: None,
            wait: FIRST_RESEND,
            acks: VecDeque::new(),
            delivered: 0,
            messages: VecDeque::new(),
        }
    }

    /// Sends a message.
    ///
    /// # Errors
    ///
    /// [`Error::MessageSize`] if it doesn't fit into a packet, [`Error::Channel`] if the peer
    /// has acknowledged nothing for too long, [`Error::PacketsExhausted`] if the key was used
    /// up.
    pub fn send(&mut self, message: &[u8]) -> Result<()> {
        if message.len() > MAX_MESSAGE_LEN {
            return Err(Error::MessageSize);
        }
        if self.waiting.len() == MAX_WAITING {
            return Err(Error::Channel {
                reason: "the peer acknowledges nothing".into(),
            });
        }
        let seq = self.cipher.next_counter()? | WANTS_ACK;
        let mut bytes = Vec::with_capacity(MESSAGE_HEADER + message.len());
        bytes.extend_from_slice(&seq.to_be_bytes());
        bytes.push(MESSAGE);
        bytes.extend_from_slice(&(message.len() as u32).to_be_bytes());
        bytes.extend_from_slice(message);
        self.waiting.push_back(Frame { seq, bytes });
        Ok(())
    }

    /// Takes a packet that came from the peer.
    ///
    /// # Errors
    ///
    /// What is wrong with it, if it can't be used.
    pub fn receive(&mut self, packet: &[u8]) -> Result<()> {
        let (seq, data) = self.cipher.open_with_seq(packet)?;
        let parts = read(seq, &data).ok_or_else(|| Error::Message {
            reason: "a packet has something else than messages in it".into(),
        })?;
        for part in parts {
            match part {
                Part::Ack(seq) => self.acknowledged(seq),
                Part::Message(seq, message) => self.deliver(seq, message),
            }
        }
        Ok(())
    }

    fn acknowledged(&mut self, seq: u32) {
        let Some(at) = self.waiting.iter().position(|frame| frame.seq == seq) else {
            return;
        };
        self.waiting.remove(at);
        if at < self.sent {
            self.sent -= 1;
        }
        if self.sent == 0 {
            self.resend_at = None;
        }
    }

    fn deliver(&mut self, seq: u32, message: &[u8]) {
        if seq & WANTS_ACK != 0 && self.acks.len() < MAX_ACKS && !self.acks.contains(&seq) {
            self.acks.push_back(seq);
        }
        let counter = seq & COUNTER_MASK;
        if counter > self.delivered {
            self.delivered = counter;
            self.messages.push_back(message.to_vec());
        }
    }

    /// The next message from the peer.
    pub fn poll_message(&mut self) -> Option<Vec<u8>> {
        self.messages.pop_front()
    }

    /// The next packet for the peer.
    pub fn poll_packet(&mut self, now: Instant) -> Option<Vec<u8>> {
        let due = self.resend_at.is_some_and(|at| at <= now);
        let fitting = self.fitting();
        let news = self.sent < fitting;
        let mut data = vec![EMPTY];
        if due || news {
            for frame in self.waiting.iter().take(fitting) {
                data.extend_from_slice(&frame.bytes);
            }
            self.wait = if news {
                FIRST_RESEND
            } else {
                (self.wait * 2).min(LONGEST_RESEND)
            };
            self.sent = fitting;
            self.resend_at = Some(now + self.wait);
        }
        while data.len() + ACK_LEN <= ROOM {
            let Some(seq) = self.acks.pop_front() else {
                break;
            };
            data.extend_from_slice(&seq.to_be_bytes());
            data.push(ACK);
        }
        if data.len() == 1 {
            return None;
        }
        let packet = self
            .cipher
            .next_counter()
            .and_then(|counter| self.cipher.seal_as(counter, &data));
        packet
            .inspect_err(|e| tracing::error!("a signaling packet can't be sent: {e}"))
            .ok()
    }

    /// How many of the waiting messages fit into one packet.
    fn fitting(&self) -> usize {
        let mut len = 0;
        let fits = |frame: &&Frame| {
            len += frame.bytes.len();
            len <= ROOM
        };
        self.waiting.iter().take_while(fits).count()
    }

    /// When to call [`poll_packet`](Self::poll_packet) again, if nothing else happens.
    #[must_use]
    pub fn poll_timeout(&self) -> Option<Instant> {
        self.resend_at
    }
}

impl std::fmt::Debug for AckedChannel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AckedChannel")
            .field("waiting", &self.waiting.len())
            .field("sent", &self.sent)
            .field("delivered", &self.delivered)
            .finish_non_exhaustive()
    }
}

/// The parts of a packet with this number; `None` if it isn't made of parts.
fn read(mut seq: u32, mut data: &[u8]) -> Option<Vec<Part<'_>>> {
    let mut parts = Vec::new();
    let mut first = true;
    loop {
        let (kind, rest) = data.split_first()?;
        data = match *kind {
            EMPTY if first => rest,
            ACK if !first => {
                parts.push(Part::Ack(seq));
                rest
            }
            // Only the first may do without an acknowledgement: nothing else tells whether it
            // came before.
            MESSAGE if first || seq & WANTS_ACK != 0 => {
                let (len, rest) = rest.split_first_chunk()?;
                let len = usize::try_from(u32::from_be_bytes(*len)).ok()?;
                let (message, rest) = rest.split_at_checked(len)?;
                parts.push(Part::Message(seq, message));
                rest
            }
            _ => return None,
        };
        if data.is_empty() {
            return Some(parts);
        }
        let (next, rest) = data.split_first_chunk()?;
        let next = u32::from_be_bytes(*next);
        if (seq | next) & ALONE != 0 {
            return None;
        }
        (seq, data, first) = (next, rest, false);
    }
}
