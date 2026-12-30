//! What a relay does, to try calls without one of Telegram's. How those answer a hello isn't
//! known, only that anything with the call's tag counts.

use std::collections::VecDeque;
use std::net::SocketAddr;

use super::{PEER_TAG_LEN, PREFIX_LEN, RELAYS_OWN, STREAM_HELLO};

#[cfg(test)]
mod tests;

/// The most sides that are remembered.
const MAX_SIDES: usize = 64;

/// A relay that passes on packets between the sides that said hello to it.
#[derive(Debug, Default)]
pub struct Switchboard {
    /// The tags of each side, and where it is; the oldest first.
    sides: VecDeque<([u8; PEER_TAG_LEN], SocketAddr)>,
}

impl Switchboard {
    /// Takes a packet that came from `source`, and returns the one to send, and where to.
    pub fn receive(&mut self, source: SocketAddr, packet: &[u8]) -> Option<(SocketAddr, Vec<u8>)> {
        let (tags, rest) = packet.split_first_chunk::<PEER_TAG_LEN>()?;
        if rest.starts_with(&RELAYS_OWN) {
            self.remember(*tags, source);
            return Some((source, [&tags[..], &RELAYS_OWN, &[0; 4]].concat()));
        }
        if rest == STREAM_HELLO {
            self.remember(*tags, source);
            return None;
        }
        let mut senders = *tags;
        senders[PREFIX_LEN..].copy_from_slice(rest.get(..4)?);
        if self.find(&senders) != Some(source) {
            return None;
        }
        Some((self.find(tags)?, packet.to_vec()))
    }

    fn find(&self, tags: &[u8; PEER_TAG_LEN]) -> Option<SocketAddr> {
        let side = self.sides.iter().find(|(known, _)| known == tags);
        side.map(|(_, address)| *address)
    }

    fn remember(&mut self, tags: [u8; PEER_TAG_LEN], address: SocketAddr) {
        self.sides.retain(|(known, _)| *known != tags);
        if self.sides.len() == MAX_SIDES {
            self.sides.pop_front();
        }
        self.sides.push_back((tags, address));
    }
}
