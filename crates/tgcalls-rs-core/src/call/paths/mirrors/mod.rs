//! What the addresses of this device look like from outside. A router that hides a network
//! puts its own in their place, and only a server outside can say which.

use std::collections::VecDeque;
use std::net::SocketAddr;
use std::time::{Duration, Instant};

use turn_client_proto::types::stun::attribute::XorMappedAddress;
use turn_client_proto::types::stun::message::{
    BINDING, Message, MessageClass, MessageType, MessageWriteVec, TransactionId,
};
use turn_client_proto::types::stun::prelude::*;

use super::Packet;
use crate::reflector::Transport;

#[cfg(test)]
mod tests;

/// How long to wait for an answer before asking again. It doubles each time (RFC 8489).
const FIRST_WAIT: Duration = Duration::from_millis(500);
/// How often to ask in the end, also after an answer: a router forgets an address that isn't
/// used, and with it what the peer was told.
const KEEP_INTERVAL: Duration = Duration::from_secs(10);

/// The STUN servers of a call.
#[derive(Debug)]
pub(super) struct Mirrors {
    servers: Vec<SocketAddr>,
    questions: Vec<Question>,
    /// Nothing has to be kept open while a connection does that.
    connected: bool,
    found: VecDeque<Mirrored>,
}

/// An address of this device, and the server that is asked about it.
#[derive(Debug)]
struct Question {
    local: SocketAddr,
    server: SocketAddr,
    id: TransactionId,
    next: Instant,
    wait: Duration,
    /// The last answer.
    outside: Option<SocketAddr>,
}

/// An address of this device, and what it looks like from outside.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Mirrored {
    pub(super) local: SocketAddr,
    pub(super) outside: SocketAddr,
}

impl Mirrors {
    pub(super) fn new(servers: Vec<SocketAddr>) -> Self {
        Self {
            servers,
            questions: Vec::new(),
            connected: false,
            found: VecDeque::new(),
        }
    }

    pub(super) fn add_host(&mut self, now: Instant, local: SocketAddr) {
        let servers = self.servers.iter();
        let reachable = servers.filter(|server| server.is_ipv4() == local.is_ipv4());
        self.questions.extend(reachable.map(|server| Question {
            local,
            server: *server,
            id: TransactionId::generate(),
            next: now,
            wait: FIRST_WAIT,
            outside: None,
        }));
    }

    pub(super) fn remove_host(&mut self, local: SocketAddr) {
        self.questions.retain(|question| question.local != local);
        self.found.retain(|found| found.local != local);
    }

    pub(super) fn set_connected(&mut self, connected: bool) {
        self.connected = connected;
    }

    /// The next address that looks different from outside than before.
    pub(super) fn poll_found(&mut self) -> Option<Mirrored> {
        self.found.pop_front()
    }

    pub(super) fn poll_timeout(&self) -> Option<Instant> {
        let questions = self.questions.iter().filter(|_| !self.connected);
        questions.map(|question| question.next).min()
    }

    /// The next question that is due.
    pub(super) fn poll_question(&mut self, now: Instant) -> Option<Packet> {
        if self.connected {
            return None;
        }
        let question = self.questions.iter_mut().find(|q| q.next <= now)?;
        question.next = now + question.wait;
        question.wait = (question.wait * 2).min(KEEP_INTERVAL);
        let binding = MessageType::from_class_method(MessageClass::Request, BINDING);
        let mut message = Message::builder(binding, question.id, MessageWriteVec::new());
        message.add_fingerprint().ok()?;
        Some(Packet {
            source: question.local,
            destination: question.server,
            transport: Transport::Udp,
            data: message.finish(),
        })
    }

    /// Takes a packet that came in, if it is an answer to one of the questions; whether it is.
    pub(super) fn receive(&mut self, now: Instant, packet: &Packet) -> bool {
        let ends = (packet.destination, packet.source);
        let mut questions = self.questions.iter_mut();
        let Some(question) = questions.find(|q| (q.local, q.server) == ends) else {
            return false;
        };
        let Ok(message) = Message::from_bytes(&packet.data) else {
            return false;
        };
        if message.transaction_id() != question.id || !message.is_response() {
            return false;
        }
        let before = question.outside;
        // The next question is another one: whoever saw this answer could repeat it.
        question.id = TransactionId::generate();
        question.next = now + KEEP_INTERVAL;
        question.wait = KEEP_INTERVAL;
        let Ok(address) = message.attribute::<XorMappedAddress>() else {
            return true;
        };
        let local = question.local;
        let outside = address.addr(message.transaction_id());
        question.outside = Some(outside);
        let same = |q: &&Question| (q.local, q.outside) == (local, Some(outside));
        // Another server may have said the same.
        if outside != local
            && before != Some(outside)
            && self.questions.iter().filter(same).count() == 1
        {
            self.found.push_back(Mirrored { local, outside });
        }
        true
    }
}
