//! A private call, from the first signaling packet to the last sample: WebRTC with its
//! descriptions sent through Telegram.
//!
//! [`Call`] does no IO. Give it what happens (packets, signaling, sound, the time) and after
//! each, call [`Call::poll`] until it returns [`Output::Timeout`].

mod connection;
mod crypto;
mod handshake;
mod negotiation;
mod paths;
mod pulse;
mod rate;
mod shield;
mod voice;

use std::collections::VecDeque;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use str0m::channel::ChannelId;
use str0m::media::MediaKind;
use str0m::net::Receive;
use str0m::rtp::{Extension, RtpWrite, SeqNo};
use str0m::{Candidate, Input, Rtc};

use crate::audio::FRAME_LEN;
use crate::audio::jitter::JitterStats;
use crate::key::CallKey;
use crate::parameters::Parameters;
use crate::reflector::Transport;
use crate::server::Server;
use crate::signaling::{MediaState, Message, SignalingLink};
use crate::version::Version;
use crate::{Error, Result};
use connection::Connection;
use negotiation::{CHANNEL_LABEL, Negotiation};
use paths::{Paths, Told};
use pulse::Pulse;
use rate::Rate;
use shield::Shield;
use voice::{Hearing, Speaking};

pub use connection::State;

#[cfg(test)]
mod tests;
#[cfg(test)]
mod world;

/// The number of the header extension that says which stream a packet belongs to.
const MID_EXTENSION: u8 = 4;
/// How soon an address is tried a second time; the wait doubles from there. As WebRTC does while
/// it isn't connected: on a bad network most of the wait for a connection was for these.
const CHECK_AGAIN_AFTER: Duration = Duration::from_millis(50);
const STATS_INTERVAL: Duration = Duration::from_secs(1);
/// How often the peer hears how much of its sound gets lost, so it can protect it. WebRTC
/// takes 5 s, in which a call is hard to understand.
const REPORT_INTERVAL: Duration = Duration::from_secs(1);
/// The most packets of the handshake that are kept until there is a way to answer them.
const MAX_HELD_HANDSHAKE: usize = 16;
/// The largest datagram peers send: what fits into an Ethernet frame.
const MAX_DATAGRAM: usize = 1500;

/// What Telegram says about a call, apart from its key.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Settings {
    /// The version of the protocol: `phoneCall.protocol`.
    pub version: Version,
    /// Both sides may tell each other their addresses: `phoneCall.p2p_allowed`. If not, all
    /// goes through a server.
    pub peer_to_peer: bool,
    /// The servers that help: `phoneCall.connections`.
    pub servers: Vec<Server>,
    /// What else both sides have to do: `phoneCall.custom_parameters`.
    pub parameters: Parameters,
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
    link: SignalingLink,
    rtc: Rtc,
    /// Every packet of `rtc` goes through this.
    shield: Shield,
    connection: Connection,
    pulse: Pulse,
    /// It has been connected.
    opened: bool,
    /// It was, and has no address any more.
    cut_off: bool,
    negotiation: Box<dyn Negotiation>,
    paths: Paths,
    /// Where the peer can reach us, how many of these addresses it knows, and as what.
    addresses: Vec<Address>,
    announced: usize,
    announced_as: String,
    /// There is a way to reach the peer.
    reachable: bool,
    /// Parts of the peer's handshake that came before that. They would be dropped, and the peer
    /// says them again only after seconds.
    held_handshake: VecDeque<((SocketAddr, SocketAddr), Vec<u8>)>,
    sequence: SeqNo,
    speaking: Speaking,
    rate: Rate,
    hearing: Hearing,
    channel: Option<ChannelId>,
    media: MediaState,
    events: VecDeque<Event>,
}

/// An address the peer can reach us at.
#[derive(Debug)]
struct Address {
    /// The address of this device it leads to.
    local: SocketAddr,
    /// What WebRTC was told.
    candidate: Candidate,
    /// What the peer is told, if it doesn't know.
    line: Option<String>,
}

impl Call {
    /// A call with the key both sides agreed on. The caller's side starts negotiating at once.
    ///
    /// # Errors
    ///
    /// [`Error::Channel`] or [`Error::Audio`] if its parts can't be set up.
    pub fn new(key: &CallKey, settings: &Settings, now: Instant) -> Result<Self> {
        let shield = Shield::new(key, settings.parameters);
        let mut config = Rtc::builder()
            .clear_codecs()
            .enable_opus(true, false)
            // The others are for estimates of the bandwidth, which cost a voice call a quarter
            // of what it sends: twelve bytes in each packet, and reports on the peer's packets.
            .clear_extension_map()
            .set_rtp_mode(true)
            .set_stats_interval(Some(STATS_INTERVAL))
            .set_rtcp_report_interval_audio(REPORT_INTERVAL)
            .set_crypto_provider(Arc::new(shield.crypto()));
        config.set_initial_stun_rto(CHECK_AGAIN_AFTER);
        if settings.version.has_descriptions() {
            config = config.set_extension(MID_EXTENSION, Extension::RtpMid);
        }
        let mut rtc = config.build(now);
        let negotiation = negotiation::begin(settings.version, key.role(), &mut rtc);
        let mut call = Self {
            link: SignalingLink::new(key, settings.version, settings.parameters, now)?,
            rtc,
            shield,
            connection: Connection::new(now),
            pulse: Pulse::new(now),
            opened: false,
            cut_off: false,
            negotiation,
            paths: Paths::new(now, settings, key.role()),
            addresses: Vec::new(),
            announced: 0,
            announced_as: String::new(),
            reachable: false,
            held_handshake: VecDeque::new(),
            sequence: SeqNo::default(),
            speaking: Speaking::new()?,
            rate: Rate::new(),
            hearing: Hearing::default(),
            channel: None,
            media: MediaState::default(),
            events: VecDeque::new(),
        };
        call.negotiate(now);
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
        self.paths.add_host(now, address)?;
        if std::mem::take(&mut self.cut_off) {
            // The peer would only find out after a while that the old address is gone.
            self.negotiation.moved();
        }
        self.use_found(now);
        Ok(())
    }

    /// Takes back an address this device doesn't have any more. The call goes on over another
    /// one, if it has any, or gets one.
    pub fn remove_host(&mut self, address: SocketAddr) {
        self.paths.remove_host(address);
        self.forget(|known| known.local == address);
        self.cut_off = self.paths.is_empty() && self.opened;
    }

    /// Takes back what WebRTC knows about addresses.
    fn forget(&mut self, gone: impl Fn(&Address) -> bool) {
        let known = &self.addresses[..self.announced];
        self.announced = known.iter().filter(|known| !gone(known)).count();
        for known in self.addresses.extract_if(.., |known| gone(known)) {
            self.rtc.direct_api().invalidate_candidate(&known.candidate);
        }
    }

    /// Tells WebRTC and the peer of the addresses that were found.
    fn use_found(&mut self, now: Instant) {
        while let Some(found) = self.paths.poll_found() {
            let candidate = self.rtc.add_local_candidate(found.candidate.clone());
            let candidate = candidate.cloned().unwrap_or(found.candidate);
            let line = match found.told {
                Told::Peer(line) => Some(line),
                Told::Us(peer) => {
                    self.rtc.add_remote_candidate(peer);
                    None
                }
            };
            self.addresses.push(Address {
                local: found.local,
                candidate,
                line,
            });
            self.announce(now);
        }
        while let Some(lost) = self.paths.poll_lost() {
            self.forget(|known| known.candidate.addr() == lost);
        }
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
        self.paths.disconnected(now, host, server);
    }

    /// Takes a packet that came in. One that isn't part of the call is ignored.
    pub fn receive_packet(&mut self, now: Instant, packet: &Packet) {
        let content = self.paths.unwrap(now, packet);
        self.use_found(now);
        if let Some(packet) = content {
            self.receive_content(now, &packet);
        }
    }

    /// Takes what the peer sent, whichever way it came.
    fn receive_content(&mut self, now: Instant, packet: &Packet) {
        if packet.data.len() > MAX_DATAGRAM {
            return;
        }
        let Some(data) = self.shield.open(&packet.data) else {
            return;
        };
        let way = (packet.destination, packet.source);
        if !self.reachable && is_handshake(&data) {
            if self.held_handshake.len() == MAX_HELD_HANDSHAKE {
                self.held_handshake.pop_front();
            }
            self.held_handshake.push_back((way, data.into_owned()));
            return;
        }
        self.receive_opened(now, way, &data);
    }

    /// Takes what the peer sent, as WebRTC knows it: which way it came, from this device's
    /// address on, and what it is.
    fn receive_opened(&mut self, now: Instant, way: (SocketAddr, SocketAddr), data: &[u8]) {
        let (local, remote) = way;
        let received = Receive::new(paths::protocol(remote), remote, local, data);
        let Ok(received) = received else {
            return;
        };
        let input = Input::Receive(now, received);
        if !self.rtc.accepts(&input) {
            return;
        }
        if let Err(e) = self.rtc.handle_input(input) {
            tracing::debug!("a packet is ignored: {e}");
            return;
        }
        self.pulse.received(now, way, is_check(data));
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
        // it would be late by as much. Later there is always a way it goes, dead or not.
        if !self.opened {
            return Ok(());
        }
        let Some((mid, pt)) = self.negotiation.outgoing_audio(&self.rtc) else {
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

    /// Ends the call, and returns what still has to be sent so that the servers don't keep
    /// anything for it. The peer isn't told: that is what `phone.discardCall` does.
    #[must_use]
    pub fn end(mut self, now: Instant) -> Vec<Packet> {
        self.paths.end(now)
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
            if let Some(data) = self.link.poll_packet(now) {
                return Output::Signaling(data);
            }
            if let Some(packet) = self.paths.poll_packet(now) {
                return Output::Packet(packet);
            }
            match self.rtc.poll_output() {
                Ok(str0m::Output::Transmit(transmit)) => {
                    if !is_check(&transmit.contents) {
                        self.pulse.sent((transmit.source, transmit.destination));
                    }
                    let Some(data) = self.shield.seal(transmit.contents.into()) else {
                        continue;
                    };
                    let way = Packet {
                        source: transmit.source,
                        destination: transmit.destination,
                        transport: Transport::Udp,
                        data,
                    };
                    if let Some(packet) = self.paths.wrap(now, way) {
                        return Output::Packet(packet);
                    }
                }
                Ok(str0m::Output::Event(event)) => self.handle_event(now, event),
                Ok(str0m::Output::Timeout(at)) => {
                    if self.reachable && !self.held_handshake.is_empty() {
                        for (way, data) in std::mem::take(&mut self.held_handshake) {
                            self.receive_opened(now, way, &data);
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
        let gone = self.pulse.gone_at();
        [
            self.link.poll_timeout(),
            self.paths.poll_timeout(),
            self.connection.poll_timeout(),
            gone.filter(|_| self.connection.is_connected()),
            self.pulse.look_at().filter(|_| self.opened),
        ]
        .into_iter()
        .flatten()
        .fold(rtc, Instant::min)
    }

    fn watch_connection(&mut self, now: Instant) {
        let there = self.pulse.gone_at().is_some_and(|at| now < at);
        // Once connected, WebRTC may look for another way while sound goes the old one.
        self.opened |= self.rtc.is_connected();
        let connected = self.opened && there;
        if let Err(e) = self.paths.handle_timeout(now, connected) {
            tracing::warn!("not every server can be used: {e}");
        }
        self.use_found(now);
        if let Some(state) = self.connection.update(now, connected) {
            self.events.push_back(Event::State(state));
        }
        if self.connection.restart(now) {
            self.negotiation.lost();
            self.look_again(now);
        } else if self.opened && self.pulse.look_at().is_some_and(|at| at <= now) {
            self.look_again(now);
        }
    }

    fn handle_event(&mut self, now: Instant, event: str0m::Event) {
        match event {
            str0m::Event::IceConnectionStateChange(state) => {
                self.reachable = state.is_connected();
            }
            // Only what the peer added is announced here.
            str0m::Event::MediaAdded(media) if media.kind == MediaKind::Audio => {
                self.negotiation.added_audio(media.mid);
            }
            str0m::Event::RtpPacket(packet) => {
                let time = i64::try_from(packet.time.numer()).unwrap_or(i64::MAX);
                let id = *packet.header.ssrc;
                self.rate.heard(now, id, time);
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
                if let (Some(loss), Some(trip)) = (stats.loss, stats.rtt) {
                    self.speaking.set_loss(loss);
                    self.speaking.set_bitrate(self.rate.update(now, trip, loss));
                }
            }
            _ => {}
        }
    }

    fn handle_message(&mut self, now: Instant, message: Message) {
        if let Message::MediaState(media) = message {
            self.events.push_back(Event::PeerMedia(media));
        } else {
            self.negotiation.handle(&mut self.rtc, message);
            self.follow_negotiation(now);
        }
    }

    /// Makes the offer that is wanted, if there is one and it may be made; whether it did.
    fn negotiate(&mut self, now: Instant) -> bool {
        let offered = self.negotiation.negotiate(&mut self.rtc);
        if offered {
            self.follow_negotiation(now);
        }
        offered
    }

    /// Tells the peer what the negotiation has to say, and tries the addresses it brought.
    fn follow_negotiation(&mut self, now: Instant) {
        self.announce(now);
        while let Some(line) = self.negotiation.poll_candidate() {
            match self.paths.remote(&line) {
                Some(candidate) => {
                    self.rtc.add_remote_candidate(candidate);
                    self.pulse.doubt();
                }
                None => tracing::debug!("an address of the peer is of no use"),
            }
        }
    }

    /// Finds out anew which of the peer's addresses can be reached.
    fn look_again(&mut self, now: Instant) {
        self.pulse.looked(now);
        for address in &mut self.addresses {
            // Without the address nothing found out about it is left.
            let candidate = &mut address.candidate;
            self.rtc.direct_api().invalidate_candidate(candidate);
            if let Some(again) = self.rtc.add_local_candidate(candidate.clone()) {
                candidate.clone_from(again);
            }
        }
    }

    /// Tells the peer the addresses it doesn't know yet, after what they belong to.
    fn announce(&mut self, now: Instant) {
        if let Some(tag) = self.negotiation.tag() {
            if self.announced_as != tag {
                tag.clone_into(&mut self.announced_as);
                self.announced = 0;
            }
            let unknown = self.addresses[self.announced..].iter();
            let lines: Vec<&str> = unknown
                .filter_map(|address| address.line.as_deref())
                .collect();
            self.negotiation.announce(&lines);
            self.announced = self.addresses.len();
        }
        while let Some(message) = self.negotiation.poll_message() {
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
            .field("state", &self.state())
            .field("media", &self.media)
            .finish_non_exhaustive()
    }
}
