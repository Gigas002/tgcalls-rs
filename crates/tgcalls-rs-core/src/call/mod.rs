//! A private call, from the first signaling packet to the last sample: protocol version
//! 11.0.0, which is WebRTC with its descriptions sent through Telegram.
//!
//! [`Call`] does no IO. Give it what happens (packets, signaling, sound, the time) and after
//! each, call [`Call::poll`] until it returns [`Output::Timeout`].

mod candidate;
mod connection;
mod relays;
mod sdp;
mod voice;

use std::collections::VecDeque;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use str0m::change::{SdpAnswer, SdpOffer, SdpPendingOffer};
use str0m::channel::ChannelId;
use str0m::format::Codec;
use str0m::media::{Direction, MediaKind, Mid, Pt};
use str0m::net::{Protocol, Receive};
use str0m::rtp::{RtpWrite, SeqNo};
use str0m::{Candidate, Input, Rtc, RtcError};

use crate::audio::FRAME_LEN;
use crate::audio::jitter::JitterStats;
use crate::key::{CallKey, Role};
use crate::reflector::{Name, Transport};
use crate::server::{self, Server};
use crate::signaling::{MediaState, Message, SignalingLink};
use crate::{Error, Result};
use candidate::CandidateLine;
use connection::Connection;
use relays::{Found, Received, Relays};
use voice::{Hearing, Speaking};

pub use connection::State;

#[cfg(test)]
mod tests;

/// The versions of the protocol a call can use, newest first: what a client may put into
/// `phoneCallProtocol.library_versions`.
pub const SUPPORTED_VERSIONS: [&str; 1] = ["11.0.0"];

/// The name of the data channel peers tell each other their state on, and of their streams.
const CHANNEL_LABEL: &str = "data";
const STREAM_ID: &str = "0";
/// A connection on which nothing came for this long is lost: the peer sends sound all the time,
/// silence included.
const RECEIVE_TIMEOUT: Duration = Duration::from_millis(2500);
const STATS_INTERVAL: Duration = Duration::from_secs(1);
/// How often the peer hears how much of its sound gets lost, so it can protect it. WebRTC
/// takes 5 s, in which a call is hard to understand.
const REPORT_INTERVAL: Duration = Duration::from_secs(1);
/// The most addresses of the peer that are kept until they can be used.
const MAX_HELD_CANDIDATES: usize = 100;
/// The most packets of the handshake that are kept until there is a way to answer them.
const MAX_HELD_HANDSHAKE: usize = 16;
/// The largest datagram peers send: what fits into an Ethernet frame.
const MAX_DATAGRAM: usize = 1500;

/// How a call may reach the peer.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Settings {
    /// Both sides may tell each other their addresses: `phoneCall.p2p_allowed`. If not, all
    /// goes through a server.
    pub peer_to_peer: bool,
    /// The servers that help: `phoneCall.connections`.
    pub servers: Vec<Server>,
}

/// What a [`Call`] wants done.
#[derive(Debug)]
pub enum Output {
    /// Nothing until this time: then call [`Call::handle_timeout`].
    Timeout(Instant),
    /// Send this to the peer with `phone.sendSignalingData`.
    Signaling(Vec<u8>),
    /// Send this.
    Packet(Packet),
    /// Something to tell the user.
    Event(Event),
}

/// A packet on its way.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Packet {
    /// Where it comes from. When it is sent, one of the addresses that were given to
    /// [`Call::add_host`], also by TCP.
    pub source: SocketAddr,
    /// Where it goes to.
    pub destination: SocketAddr,
    /// What carries it. By TCP, connect first if there is no connection yet, and tell
    /// [`Call::disconnected`] when there isn't any more.
    pub transport: Transport,
    /// The content.
    pub data: Vec<u8>,
}

/// Something that happened in a call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// The connection changed.
    State(State),
    /// The peer changed what it sends.
    PeerMedia(MediaState),
}

/// One side of a private call.
pub struct Call {
    role: Role,
    link: SignalingLink,
    rtc: Rtc,
    connection: Connection,
    /// Where our sound goes, and when something came the same way last.
    path: Option<SocketAddr>,
    last_received: Option<Instant>,
    /// It was connected and has no address any more.
    cut_off: bool,
    /// Our offer that has no answer yet.
    offered: Option<SdpPendingOffer>,
    /// An offer has to be made once nothing else is being negotiated; whether it should find
    /// new ways to connect.
    wants_offer: Option<Restart>,
    /// The peer hasn't agreed to our data channel yet.
    wants_channel: bool,
    /// What our last description said.
    described: Option<Described>,
    peer_described: bool,
    peer_to_peer: bool,
    relays: Relays,
    hosts: Vec<Host>,
    /// Where the peer can reach us, and how many of these addresses it knows.
    addresses: Vec<Address>,
    announced: usize,
    /// The peer's addresses that came before its description.
    held_candidates: Vec<String>,
    /// There is a way to reach the peer.
    reachable: bool,
    /// Parts of the peer's handshake that came before that. They would be dropped, and the peer
    /// says them again only after seconds.
    held_handshake: VecDeque<Packet>,
    audio: Vec<Mid>,
    sequence: SeqNo,
    speaking: Speaking,
    hearing: Hearing,
    channel: Option<ChannelId>,
    media: MediaState,
    events: VecDeque<Event>,
}

/// An address of this device.
#[derive(Debug)]
struct Host {
    local: SocketAddr,
    /// What WebRTC knows it as.
    candidates: Vec<Candidate>,
}

/// An address the peer can reach us at.
#[derive(Debug)]
struct Address {
    /// The address of this device it leads to.
    local: SocketAddr,
    /// How the peer is told.
    line: String,
}

/// Whether an offer asks to connect anew.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Restart {
    No,
    Yes,
}

/// What is needed from a description that was sent.
#[derive(Debug, PartialEq, Eq)]
struct Described {
    /// The name of its first section, which candidates have to give.
    mid: String,
    /// Changes when the addresses have to be announced again.
    ufrag: String,
}

impl Call {
    /// A call with the key both sides agreed on. The caller's side starts negotiating at once.
    ///
    /// # Errors
    ///
    /// [`Error::Channel`] or [`Error::Audio`] if its parts can't be set up.
    pub fn new(key: &CallKey, settings: &Settings, now: Instant) -> Result<Self> {
        let rtc = Rtc::builder()
            .clear_codecs()
            .enable_opus(true, false)
            .set_rtp_mode(true)
            .set_stats_interval(Some(STATS_INTERVAL))
            .set_rtcp_report_interval_audio(REPORT_INTERVAL)
            .set_crypto_provider(Arc::new(str0m::crypto::from_feature_flags()))
            .build(now);
        let mut call = Self {
            role: key.role(),
            link: SignalingLink::new(key, now)?,
            rtc,
            connection: Connection::new(now),
            path: None,
            last_received: None,
            cut_off: false,
            offered: None,
            wants_offer: None,
            wants_channel: key.role() == Role::Caller,
            described: None,
            peer_described: false,
            peer_to_peer: settings.peer_to_peer,
            relays: Relays::new(now, server::relays(&settings.servers)),
            hosts: Vec::new(),
            addresses: Vec::new(),
            announced: 0,
            held_candidates: Vec::new(),
            reachable: false,
            held_handshake: VecDeque::new(),
            audio: Vec::new(),
            sequence: SeqNo::default(),
            speaking: Speaking::new()?,
            hearing: Hearing::default(),
            channel: None,
            media: MediaState::default(),
            events: VecDeque::new(),
        };
        if call.role == Role::Caller {
            call.want_offer(Restart::No);
            call.negotiate(now);
        }
        Ok(call)
    }

    /// The state of the connection.
    #[must_use]
    pub fn state(&self) -> State {
        self.connection.state()
    }

    /// What the network did to the peer's sound.
    #[must_use]
    pub fn hearing_stats(&self) -> JitterStats {
        self.hearing.stats()
    }

    /// Adds a UDP address of this device, from which it can reach the peer or a server.
    ///
    /// # Errors
    ///
    /// [`Error::Address`] if nobody could answer to it, [`Error::Randomness`] if the system
    /// fails.
    pub fn add_host(&mut self, now: Instant, address: SocketAddr) -> Result<()> {
        if self.hosts.iter().any(|host| host.local == address) {
            return Ok(());
        }
        let candidate =
            Candidate::host(address, Protocol::Udp).map_err(|_| Error::Address { address })?;
        self.relays.add_host(now, address)?;
        self.hosts.push(Host {
            local: address,
            candidates: Vec::new(),
        });
        self.use_found(now);
        if self.peer_to_peer {
            let line = CandidateLine::parse(&candidate.to_sdp_string());
            self.add_candidate(address, candidate);
            self.addresses.extend(line.map(|line| Address {
                local: address,
                line: line.plain(address, Protocol::Udp),
            }));
            self.announce(now);
        }
        if std::mem::take(&mut self.cut_off) {
            // The peer would only find out after a while that the old address is gone.
            self.want_offer(Restart::Yes);
        }
        Ok(())
    }

    /// Takes back an address this device doesn't have any more. The call goes on over another
    /// one, if it has any, or gets one.
    pub fn remove_host(&mut self, address: SocketAddr) {
        let Some(index) = self.hosts.iter().position(|host| host.local == address) else {
            return;
        };
        for candidate in self.hosts.remove(index).candidates {
            self.rtc.direct_api().invalidate_candidate(&candidate);
        }
        self.relays.remove_host(address);
        let known = &self.addresses[..self.announced];
        self.announced = known.iter().filter(|known| known.local != address).count();
        self.addresses.retain(|known| known.local != address);
        self.cut_off = self.hosts.is_empty() && self.state() != State::Connecting;
    }

    fn add_candidate(&mut self, local: SocketAddr, candidate: Candidate) {
        let host = self.hosts.iter_mut().find(|host| host.local == local);
        if let Some(host) = host.filter(|host| !host.candidates.contains(&candidate)) {
            host.candidates
                .extend(self.rtc.add_local_candidate(candidate).cloned());
        }
    }

    fn use_found(&mut self, now: Instant) {
        while let Some(found) = self.relays.poll_found() {
            self.add_found(now, &found);
        }
    }

    /// The peer can reach us at one more relay.
    fn add_found(&mut self, now: Instant, found: &Found) {
        let Found {
            local,
            stand_in,
            name,
            port,
            transport,
        } = *found;
        let candidate = Candidate::relayed(stand_in, local, relays::PROTOCOL);
        match candidate {
            Ok(candidate) => self.add_candidate(local, candidate),
            Err(e) => tracing::warn!("relays can't be used: {e}"),
        }
        // As RFC 8445 computes it, with the preferences WebRTC has for relays.
        let preference = match transport {
            Transport::Udp => 2_u32,
            Transport::Tcp => 1,
        };
        let place = 65535 - u32::from(name.number);
        let priority = (preference << 24) + (place << 8) + 255;
        self.addresses.push(Address {
            local,
            line: format!(
                "candidate:{} 1 udp {priority} {name} {port} typ relay raddr 0.0.0.0 rport 0",
                name.number
            ),
        });
        self.announce(now);
    }

    /// Takes the content of an `updatePhoneCallSignalingData`.
    pub fn receive_signaling(&mut self, now: Instant, data: &[u8]) {
        self.link.receive(now, data);
        while let Some(message) = self.link.poll_message() {
            self.handle_message(now, message);
        }
    }

    /// The connection by TCP from one of this device's addresses to a server can't be made or
    /// is lost. It is tried again.
    pub fn disconnected(&mut self, now: Instant, host: SocketAddr, server: SocketAddr) {
        self.relays.disconnected(now, host, server);
    }

    /// Takes a packet that came in. One that isn't part of the call is ignored.
    pub fn receive_packet(&mut self, now: Instant, packet: &Packet) {
        let received = self.relays.receive(packet);
        self.use_found(now);
        match received {
            Received::Direct => self.receive_content(now, packet),
            Received::Relayed(packet) => self.receive_content(now, &packet),
            Received::Nothing => {}
        }
    }

    /// Takes what the peer sent, whichever way it came.
    fn receive_content(&mut self, now: Instant, packet: &Packet) {
        if packet.data.len() > MAX_DATAGRAM {
            return;
        }
        if !self.reachable && is_handshake(&packet.data) {
            if self.held_handshake.len() == MAX_HELD_HANDSHAKE {
                self.held_handshake.pop_front();
            }
            self.held_handshake.push_back(packet.clone());
            return;
        }
        let protocol = match Name::of(packet.source) {
            Some(_) => relays::PROTOCOL,
            None => Protocol::Udp,
        };
        let received = Receive::new(protocol, packet.source, packet.destination, &packet.data);
        let Ok(received) = received else {
            return;
        };
        let input = Input::Receive(now, received);
        if !self.rtc.accepts(&input) {
            return;
        }
        match self.rtc.handle_input(input) {
            // Checks come from every address the peer has, also when nothing it says does.
            Ok(()) if !is_check(&packet.data) || self.path == Some(packet.source) => {
                self.last_received = Some(now);
            }
            Ok(()) => {}
            Err(e) => tracing::debug!("a packet is ignored: {e}"),
        }
    }

    /// Sends the 20 ms the microphone recorded until `now`, if there is a connection to send
    /// them over. Call it all the time, muted or not: the peer takes a stream that stops for a
    /// lost connection.
    ///
    /// # Errors
    ///
    /// [`Error::FrameLength`] if the frame doesn't have [`FRAME_LEN`] samples,
    /// [`Error::Audio`] if it can't be encoded.
    pub fn send_audio(&mut self, now: Instant, frame: &[i16]) -> Result<()> {
        if frame.len() != FRAME_LEN {
            return Err(Error::FrameLength { len: frame.len() });
        }
        // What is written before there is a connection would wait for it, and everything after
        // it would be late by as much.
        if !self.rtc.is_connected() {
            return Ok(());
        }
        let Some((mid, pt)) = self.outgoing_audio() else {
            return Ok(());
        };
        let silence = [0; FRAME_LEN];
        let frame = if self.media.muted { &silence } else { frame };
        let spoken = self.speaking.encode(now, frame)?;
        let mut api = self.rtc.direct_api();
        if let Some(stream) = api.stream_tx_by_mid(mid, None) {
            let sequence = self.sequence.inc();
            stream.write_rtp(RtpWrite::new(pt, sequence, spoken.time, now, spoken.packet));
        }
        Ok(())
    }

    /// The next 20 ms for the speaker. Call it once for every 20 ms that are played.
    pub fn receive_audio(&mut self) -> [i16; FRAME_LEN] {
        self.hearing.pull()
    }

    /// Turns the microphone off or on, and tells the peer.
    pub fn set_muted(&mut self, muted: bool) {
        self.set_media(MediaState {
            muted,
            ..self.media
        });
    }

    /// Tells the peer whether this device is running out of battery.
    pub fn set_low_battery(&mut self, low_battery: bool) {
        self.set_media(MediaState {
            low_battery,
            ..self.media
        });
    }

    fn set_media(&mut self, media: MediaState) {
        if media != self.media {
            self.media = media;
            self.send_media();
        }
    }

    /// The time passed what the last [`Output::Timeout`] said.
    pub fn handle_timeout(&mut self, now: Instant) {
        self.link.handle_timeout(now);
        if let Err(e) = self.rtc.handle_input(Input::Timeout(now)) {
            tracing::warn!("the connection failed: {e}");
        }
        self.watch_connection(now);
    }

    /// What to do next. Call it until it returns [`Output::Timeout`], after anything that was
    /// given to the call.
    pub fn poll(&mut self, now: Instant) -> Output {
        loop {
            if let Some(event) = self.events.pop_front() {
                return Output::Event(event);
            }
            if let Some(data) = self.link.poll_packet() {
                return Output::Signaling(data);
            }
            if let Some(hello) = self.relays.poll_hello(now) {
                return Output::Packet(hello);
            }
            match self.rtc.poll_output() {
                Ok(str0m::Output::Transmit(transmit)) => {
                    if !is_check(&transmit.contents) {
                        self.path = Some(transmit.destination);
                    }
                    let packet = self.relays.wrap(Packet {
                        source: transmit.source,
                        destination: transmit.destination,
                        transport: Transport::Udp,
                        data: transmit.contents.into(),
                    });
                    if let Some(packet) = packet {
                        return Output::Packet(packet);
                    }
                }
                Ok(str0m::Output::Event(event)) => self.handle_event(now, event),
                Ok(str0m::Output::Timeout(at)) => {
                    if self.reachable && !self.held_handshake.is_empty() {
                        for packet in std::mem::take(&mut self.held_handshake) {
                            self.receive_content(now, &packet);
                        }
                        continue;
                    }
                    self.watch_connection(now);
                    if self.events.is_empty() && !self.negotiate(now) {
                        return Output::Timeout(self.next_timeout(at));
                    }
                }
                Err(e) => {
                    tracing::warn!("the connection failed: {e}");
                    self.rtc.disconnect();
                }
            }
        }
    }

    fn next_timeout(&self, rtc: Instant) -> Instant {
        let silence = self
            .last_received
            .filter(|_| self.connection.is_connected())
            .map(|last| last + RECEIVE_TIMEOUT);
        [
            self.link.poll_timeout(),
            self.relays.poll_timeout(),
            self.connection.poll_timeout(),
            silence,
        ]
        .into_iter()
        .flatten()
        .fold(rtc, Instant::min)
    }

    fn watch_connection(&mut self, now: Instant) {
        let heard = self
            .last_received
            .is_some_and(|last| now.saturating_duration_since(last) < RECEIVE_TIMEOUT);
        let connected = self.rtc.is_connected() && heard;
        if let Err(e) = self.relays.handle_timeout(now, connected) {
            tracing::warn!("TCP can't be used: {e}");
        }
        self.use_found(now);
        if let Some(state) = self.connection.update(now, connected) {
            self.events.push_back(Event::State(state));
        }
        // Only the caller: both sides notice, and two offers at once would collide.
        if self.connection.restart(now) && self.role == Role::Caller {
            self.want_offer(Restart::Yes);
        }
    }

    fn handle_event(&mut self, now: Instant, event: str0m::Event) {
        match event {
            str0m::Event::IceConnectionStateChange(state) => {
                self.reachable = state.is_connected();
            }
            // Only what the peer added is announced here.
            str0m::Event::MediaAdded(media) if media.kind == MediaKind::Audio => {
                self.audio.push(media.mid);
            }
            str0m::Event::RtpPacket(packet) => {
                let time = i64::try_from(packet.time.numer()).unwrap_or(i64::MAX);
                let id = *packet.header.ssrc;
                let heard = self.hearing.insert(now, id, time, packet.payload.to_vec());
                if let Err(e) = heard {
                    tracing::warn!("a stream can't be heard: {e}");
                }
            }
            str0m::Event::ChannelOpen(id, label) if label == CHANNEL_LABEL => {
                self.channel = Some(id);
                self.send_media();
            }
            str0m::Event::ChannelClose(id) if self.channel == Some(id) => self.channel = None,
            str0m::Event::ChannelData(data) if !data.binary => {
                match Message::from_json(&data.data) {
                    Ok(message) => self.handle_message(now, message),
                    Err(e) => tracing::warn!("a message of the peer is ignored: {e}"),
                }
            }
            str0m::Event::MediaEgressStats(stats) => {
                if let Some(loss) = stats.loss {
                    self.speaking.set_loss(loss);
                }
            }
            _ => {}
        }
    }

    fn handle_message(&mut self, now: Instant, message: Message) {
        match message {
            Message::Offer { sdp } => self.handle_offer(now, &sdp),
            Message::Answer { sdp } => self.handle_answer(now, &sdp),
            Message::Candidate { sdp, .. } => self.handle_candidate(&sdp),
            Message::MediaState(media) => self.events.push_back(Event::PeerMedia(media)),
        }
    }

    fn handle_offer(&mut self, now: Instant, sdp: &str) {
        if self.offered.is_some() && self.role == Role::Callee {
            // Both sides offered at once: the caller answers ours.
            return;
        }
        if self.offered.take().is_some() {
            // The other half of the rule: ours is forgotten, and made again later.
            self.audio.retain(|mid| self.rtc.media(*mid).is_some());
            self.want_offer(Restart::No);
        }
        let answer = SdpOffer::from_sdp_string(&sdp::without_candidates(sdp))
            .map_err(RtcError::from)
            .and_then(|offer| self.rtc.sdp_api().accept_offer(offer));
        match answer {
            Ok(answer) => {
                self.peer_described = true;
                let sdp = answer.to_sdp_string();
                self.describe(now, &sdp, |sdp| Message::Answer { sdp });
            }
            Err(e) => tracing::warn!("an offer can't be accepted: {e}"),
        }
        self.take_candidates_of(sdp);
    }

    fn handle_answer(&mut self, now: Instant, sdp: &str) {
        let Some(offered) = self.offered.take() else {
            tracing::debug!("an answer to nothing is ignored");
            return;
        };
        let accepted = SdpAnswer::from_sdp_string(&sdp::without_candidates(sdp))
            .map_err(RtcError::from)
            .and_then(|answer| self.rtc.sdp_api().accept_answer(offered, answer));
        match accepted {
            Ok(()) => {
                self.peer_described = true;
                self.wants_channel = false;
            }
            Err(e) => tracing::warn!("an answer can't be accepted: {e}"),
        }
        self.take_candidates_of(sdp);
        self.negotiate(now);
    }

    fn take_candidates_of(&mut self, sdp: &str) {
        for line in std::mem::take(&mut self.held_candidates) {
            self.handle_candidate(&line);
        }
        for line in sdp::candidates(sdp) {
            self.handle_candidate(line);
        }
    }

    fn handle_candidate(&mut self, line: &str) {
        if !self.peer_described {
            if self.held_candidates.len() < MAX_HELD_CANDIDATES {
                self.held_candidates.push(line.to_owned());
            }
            return;
        }
        let Some(candidate) = CandidateLine::parse(line) else {
            return;
        };
        let plain = match (candidate.address(), candidate.name()) {
            (Some(address), _) => candidate.plain(address, Protocol::Udp),
            (None, Some((name, port))) if self.relays.serve(name, port) => {
                candidate.plain(name.address(port), relays::PROTOCOL)
            }
            _ => return,
        };
        match Candidate::from_sdp_string(&plain) {
            Ok(candidate) => self.rtc.add_remote_candidate(candidate),
            Err(e) => tracing::debug!("an address of the peer is ignored: {e}"),
        }
    }

    fn want_offer(&mut self, restart: Restart) {
        if self.wants_offer != Some(Restart::Yes) {
            self.wants_offer = Some(restart);
        }
    }

    /// Makes the offer that is wanted, if nothing else is being negotiated; whether it did.
    fn negotiate(&mut self, now: Instant) -> bool {
        // The callee's first offer would collide with the caller's.
        let may_offer = self.role == Role::Caller || self.peer_described;
        if self.offered.is_some() || !may_offer {
            return false;
        }
        let Some(restart) = self.wants_offer.take() else {
            return false;
        };
        let mut changes = self.rtc.sdp_api();
        if self.wants_channel {
            changes.add_channel(CHANNEL_LABEL.into());
        }
        if self.audio.is_empty() {
            let stream = Some(STREAM_ID.into());
            let audio =
                changes.add_media(MediaKind::Audio, Direction::SendRecv, stream, None, None);
            self.audio.push(audio);
        }
        if restart == Restart::Yes {
            changes.ice_restart(true);
        }
        let Some((offer, offered)) = changes.apply() else {
            return false;
        };
        self.offered = Some(offered);
        let sdp = offer.to_sdp_string();
        self.describe(now, &sdp, |sdp| Message::Offer { sdp });
        true
    }

    /// Sends our description, and our addresses if the peer has to hear them again.
    fn describe(&mut self, now: Instant, sdp: &str, message: impl FnOnce(String) -> Message) {
        let described = Described {
            mid: sdp::attribute(sdp, "mid").unwrap_or_default().to_owned(),
            ufrag: sdp::attribute(sdp, "ice-ufrag")
                .unwrap_or_default()
                .to_owned(),
        };
        let known = self.described.as_ref().map(|described| &described.ufrag);
        if known != Some(&described.ufrag) {
            self.announced = 0;
        }
        self.described = Some(described);
        self.send(now, &message(sdp::without_candidates(sdp)));
        self.announce(now);
    }

    /// Tells the peer the addresses it doesn't know yet.
    fn announce(&mut self, now: Instant) {
        let Some(described) = &self.described else {
            return;
        };
        let messages: Vec<Message> = self.addresses[self.announced..]
            .iter()
            .map(|address| Message::Candidate {
                // The peer ignores an address with the tag of an earlier description.
                sdp: format!("{} ufrag {}", address.line, described.ufrag),
                mid: described.mid.clone(),
                mline: 0,
            })
            .collect();
        self.announced = self.addresses.len();
        for message in messages {
            self.send(now, &message);
        }
    }

    fn send(&mut self, now: Instant, message: &Message) {
        if let Err(e) = self.link.send(now, message) {
            tracing::error!("a signaling message can't be sent: {e}");
        }
    }

    fn send_media(&mut self) {
        let Some(mut channel) = self.channel.and_then(|id| self.rtc.channel(id)) else {
            return;
        };
        let sent = Message::MediaState(self.media)
            .to_json()
            .map(|json| channel.write(false, &json));
        if !matches!(sent, Ok(Ok(true))) {
            tracing::warn!("the peer wasn't told what is being sent");
        }
    }

    /// Where the voice goes, and as which type, once the peer takes it.
    fn outgoing_audio(&self) -> Option<(Mid, Pt)> {
        self.audio.iter().find_map(|mid| {
            let media = self.rtc.media(*mid)?;
            let opus = self.rtc.codec_config().params().iter().find(|params| {
                params.spec().codec == Codec::Opus && media.remote_pts().contains(&params.pt())
            })?;
            media.direction().is_sending().then_some((*mid, opus.pt()))
        })
    }
}

/// Whether a datagram only finds out if an address can be reached: STUN, by RFC 7983.
fn is_check(data: &[u8]) -> bool {
    matches!(data.first(), Some(0..=3))
}

/// Whether a datagram belongs to the handshake or the data channel: DTLS, by RFC 7983.
fn is_handshake(data: &[u8]) -> bool {
    matches!(data.first(), Some(20..=63))
}

impl std::fmt::Debug for Call {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Call")
            .field("role", &self.role)
            .field("state", &self.state())
            .field("media", &self.media)
            .finish_non_exhaustive()
    }
}
