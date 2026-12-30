//! A reliable, ordered channel over Telegram's signaling updates, which may be lost, come
//! twice or out of order: an SCTP association whose packets are the updates' contents.
//!
//! The caller starts the association. tgcalls' callee starts one as well, once the first
//! packet reaches it; ours only answers, and as a caller ignores the callee's attempt, so
//! there is always exactly one.

use std::collections::VecDeque;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, Instant};

use bytes::Bytes;
use sctp_proto::{
    Association, AssociationHandle, ClientConfig, DatagramEvent, Endpoint, EndpointConfig, Event,
    Payload, PayloadProtocolIdentifier, ServerConfig, StreamEvent, Transmit, TransportConfig,
};

use crate::key::Role;
use crate::{Error, Result};

#[cfg(test)]
mod tests;

/// The stream every message is sent on.
const STREAM: u16 = 0;
/// The largest message either side accepts.
const MAX_MESSAGE_LEN: u32 = 256 * 1024;
/// The first wait before a packet is sent again, and the longest: tgcalls' values. The
/// longest is short because a call that isn't set up within seconds is given up.
const FIRST_RESEND: Duration = Duration::from_millis(400);
const LONGEST_RESEND: Duration = Duration::from_millis(750);

/// SCTP's packet header, and where the first chunk's type and an INIT's tag are in it.
const FIRST_CHUNK_TYPE: usize = 12;
const INIT_TAG: std::ops::Range<usize> = 16..20;
const CHUNK_INIT: u8 = 1;

/// One side of the channel. Packets, messages and the time go in through its methods; what to
/// send, what arrived and when to call again are read from the `poll` ones.
pub struct SctpChannel {
    role: Role,
    link: Option<Link>,
    /// When the caller tries again, after an association was lost.
    retry_at: Option<Instant>,
    /// Messages waiting for the association.
    waiting: VecDeque<Vec<u8>>,
    packets: VecDeque<Vec<u8>>,
    messages: VecDeque<Vec<u8>>,
}

/// An association and the endpoint that routes packets to it.
struct Link {
    endpoint: Endpoint,
    handle: AssociationHandle,
    association: Association,
    connected: bool,
    /// The tag of the INIT that started it, on the callee's side: the same INIT may come again.
    init_tag: Option<[u8; 4]>,
}

impl SctpChannel {
    /// A channel. The caller's starts connecting at once.
    ///
    /// # Errors
    ///
    /// [`Error::Channel`] if the association can't be started.
    pub fn new(role: Role, now: Instant) -> Result<Self> {
        let mut channel = Self {
            role,
            link: None,
            retry_at: None,
            waiting: VecDeque::new(),
            packets: VecDeque::new(),
            messages: VecDeque::new(),
        };
        if role == Role::Caller {
            channel.link = Some(Link::connect(now)?);
            channel.pump(now);
        }
        Ok(channel)
    }

    /// Whether the peer has answered.
    #[must_use]
    pub fn is_connected(&self) -> bool {
        self.link.as_ref().is_some_and(|link| link.connected)
    }

    /// Sends a message, once the channel is connected if it isn't yet.
    ///
    /// # Errors
    ///
    /// [`Error::MessageSize`] if the peer wouldn't accept a message this long.
    pub fn send(&mut self, now: Instant, message: Vec<u8>) -> Result<()> {
        if message.len() > MAX_MESSAGE_LEN as usize {
            return Err(Error::MessageSize);
        }
        self.waiting.push_back(message);
        self.pump(now);
        Ok(())
    }

    /// Takes a packet that came from the peer. Packets that make no sense are ignored.
    pub fn receive(&mut self, now: Instant, packet: &[u8]) {
        if packet.get(FIRST_CHUNK_TYPE) == Some(&CHUNK_INIT) {
            // An INIT must never reach the endpoint of the caller: it has no answer to it, and
            // sctp-proto panics.
            if self.role == Role::Callee {
                self.receive_init(now, packet);
            }
        } else if let Some(link) = &mut self.link {
            link.receive(now, packet);
        }
        self.pump(now);
    }

    fn receive_init(&mut self, now: Instant, packet: &[u8]) {
        let Some(tag) = packet
            .get(INIT_TAG)
            .and_then(|tag| <[u8; 4]>::try_from(tag).ok())
        else {
            return;
        };
        match &mut self.link {
            Some(link) if link.init_tag == Some(tag) => link.receive(now, packet),
            // An association in use isn't given up for another INIT; one that never got
            // anywhere is.
            Some(link) if link.connected => {}
            _ => self.link = Link::accept(now, packet, tag).or(self.link.take()),
        }
    }

    /// The time passed what [`poll_timeout`](Self::poll_timeout) returned.
    pub fn handle_timeout(&mut self, now: Instant) {
        if let Some(link) = &mut self.link {
            link.association.handle_timeout(now);
        } else if self.retry_at.is_some_and(|at| at <= now) {
            self.retry_at = None;
            self.link = Link::connect(now).ok();
        }
        self.pump(now);
    }

    /// When to call [`handle_timeout`](Self::handle_timeout), if nothing else happens.
    #[must_use]
    pub fn poll_timeout(&self) -> Option<Instant> {
        match &self.link {
            Some(link) => link.association.poll_timeout(),
            None => self.retry_at,
        }
    }

    /// The next packet to give to the peer.
    pub fn poll_packet(&mut self) -> Option<Vec<u8>> {
        self.packets.pop_front()
    }

    /// The next message the peer sent.
    pub fn poll_message(&mut self) -> Option<Vec<u8>> {
        self.messages.pop_front()
    }

    /// Moves everything the association produced to the queues, and what waits for it in.
    fn pump(&mut self, now: Instant) {
        let Some(link) = &mut self.link else {
            return;
        };
        let alive = link.pump_events(&mut self.messages);
        if alive && link.connected {
            while let Some(message) = self.waiting.pop_front() {
                if let Err(e) = link.send(&message) {
                    tracing::warn!("a signaling message waits: {e}");
                    self.waiting.push_front(message);
                    break;
                }
            }
        }
        link.pump_packets(now, &mut self.packets);
        if !alive {
            tracing::debug!("the signaling association was lost");
            self.link = None;
            if self.role == Role::Caller {
                self.retry_at = Some(now + LONGEST_RESEND);
            }
        }
    }
}

impl std::fmt::Debug for SctpChannel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SctpChannel")
            .field("role", &self.role)
            .field("connected", &self.is_connected())
            .finish_non_exhaustive()
    }
}

impl Link {
    fn connect(now: Instant) -> Result<Self> {
        let mut endpoint = Endpoint::new(Arc::new(EndpointConfig::new()), None);
        let mut config = ClientConfig::new();
        config.transport = Arc::new(transport_config());
        let (handle, association) =
            endpoint
                .connect(now, config, peer_address())
                .map_err(|e| Error::Channel {
                    reason: e.to_string(),
                })?;
        Ok(Self {
            endpoint,
            handle,
            association,
            connected: false,
            init_tag: None,
        })
    }

    fn accept(now: Instant, packet: &[u8], tag: [u8; 4]) -> Option<Self> {
        let mut config = ServerConfig::new();
        config.transport = Arc::new(transport_config());
        let mut endpoint = Endpoint::new(Arc::new(EndpointConfig::new()), Some(Arc::new(config)));
        let event = endpoint.handle(now, peer_address(), None, None, packet.to_vec().into());
        let Some((handle, DatagramEvent::NewAssociation(association))) = event else {
            return None;
        };
        Some(Self {
            endpoint,
            handle,
            association,
            connected: false,
            init_tag: Some(tag),
        })
    }

    fn receive(&mut self, now: Instant, packet: &[u8]) {
        let packet = Bytes::copy_from_slice(packet);
        if let Some((handle, DatagramEvent::AssociationEvent(event))) =
            self.endpoint
                .handle(now, peer_address(), None, None, packet)
            && handle == self.handle
        {
            self.association.handle_event(event);
        }
    }

    fn send(&mut self, message: &[u8]) -> std::result::Result<(), sctp_proto::Error> {
        let mut stream = match self.association.stream(STREAM) {
            Ok(stream) => stream,
            Err(_) => self
                .association
                .open_stream(STREAM, PayloadProtocolIdentifier::Binary)?,
        };
        stream.write_with_ppi(message, PayloadProtocolIdentifier::Binary)?;
        Ok(())
    }

    /// Handles what happened to the association; whether it is still alive.
    fn pump_events(&mut self, messages: &mut VecDeque<Vec<u8>>) -> bool {
        while let Some(event) = self.association.poll_endpoint_event() {
            if let Some(event) = self.endpoint.handle_event(self.handle, event) {
                self.association.handle_event(event);
            }
        }
        let mut alive = true;
        while let Some(event) = self.association.poll() {
            match event {
                Event::Connected => self.connected = true,
                Event::HandshakeFailed { .. } | Event::AssociationLost { .. } => alive = false,
                Event::Stream(StreamEvent::Readable { id }) => self.read(id, messages),
                _ => {}
            }
        }
        // Before the handshake ends, the callee's side counts as closed too.
        alive && !(self.connected && self.association.is_closed())
    }

    fn read(&mut self, id: u16, messages: &mut VecDeque<Vec<u8>>) {
        let Ok(mut stream) = self.association.stream(id) else {
            return;
        };
        while let Ok(Some(chunks)) = stream.read() {
            let mut message = vec![0; chunks.len()];
            if chunks.read(&mut message).is_ok() {
                messages.push_back(message);
            }
        }
    }

    fn pump_packets(&mut self, now: Instant, packets: &mut VecDeque<Vec<u8>>) {
        while let Some(transmit) = self.endpoint.poll_transmit() {
            take_packets(transmit, packets);
        }
        while let Some(transmit) = self.association.poll_transmit(now) {
            take_packets(transmit, packets);
        }
    }
}

fn take_packets(transmit: Transmit, packets: &mut VecDeque<Vec<u8>>) {
    if let Payload::RawEncode(datagrams) = transmit.payload {
        packets.extend(datagrams.into_iter().map(Vec::from));
    }
}

fn transport_config() -> TransportConfig {
    let first = FIRST_RESEND.as_millis() as u64;
    TransportConfig::default()
        .with_local_port(sctp_proto::DEFAULT_SCTP_PORT)
        .with_remote_port(sctp_proto::DEFAULT_SCTP_PORT)
        .with_max_send_message_size(MAX_MESSAGE_LEN)
        .with_max_receive_message_size(MAX_MESSAGE_LEN)
        .with_max_init_retransmits(None)
        .with_max_data_retransmits(None)
        .with_rto_initial_ms(first)
        .with_rto_min_ms(first)
        .with_rto_max_ms(LONGEST_RESEND.as_millis() as u64)
}

/// sctp-proto routes by address; here there is one peer, reached without one.
fn peer_address() -> SocketAddr {
    SocketAddr::new(
        IpAddr::V4(Ipv4Addr::LOCALHOST),
        sctp_proto::DEFAULT_SCTP_PORT,
    )
}
