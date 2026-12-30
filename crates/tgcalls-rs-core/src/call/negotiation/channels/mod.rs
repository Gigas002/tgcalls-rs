//! Negotiation of streams: versions 7.0.0 to 9.0.0, 12.0.0 and 13.0.0.
//!
//! Each side says once how to connect to it. The data channel is there without a word. Then
//! each side offers the streams it wants to send, all of them every time, and the other one
//! answers with those it takes. The caller begins; the callee offers its streams after the
//! caller's. A stream is known by the number in its packets alone.

use std::collections::{BTreeSet, VecDeque};

use str0m::channel::ChannelConfig;
use str0m::config::Fingerprint;
use str0m::media::{MediaKind, Mid, Pt};
use str0m::{IceCreds, Rtc};

use super::{CHANNEL_LABEL, MAX_HELD_CANDIDATES, Negotiation};
use crate::key::Role;
use crate::signaling::Message;
use crate::signaling::message::channels::{
    self as say, Candidate, Content, ContentKind, InitialSetup, Number, PayloadType,
};

#[cfg(test)]
mod tests;

/// The codec of every voice, with the number all of Telegram's apps give it.
const OPUS: &str = "opus";
const OPUS_TYPE: u8 = 111;
const OPUS_CLOCK: u32 = 48_000;
/// The only hash that is taken for a certificate's.
const HASH: &str = "sha-256";
/// The most streams that are taken from a peer.
const MAX_STREAMS: usize = 4;

/// One side of the negotiation.
pub(super) struct Channels {
    role: Role,
    /// Our stream, and whether the peer takes it.
    voice: u32,
    taken: bool,
    /// The number of our offer that has no answer yet.
    offered: Option<u32>,
    /// The number of an offer that was given up for one of the peer.
    given_up: Option<u32>,
    wants_offer: bool,
    /// The callee's first offer comes after the caller's.
    may_offer: bool,
    /// The peer's streams.
    heard: BTreeSet<u32>,
    /// How to connect to this side, and whether the peer knows.
    setup: InitialSetup,
    described: bool,
    /// The peer's certificate, once it said how to connect to it.
    peer: Option<Fingerprint>,
    messages: VecDeque<Message>,
    /// The peer's addresses that weren't used yet.
    candidates: VecDeque<String>,
}

impl Channels {
    /// The caller's side has something to say at once.
    pub(super) fn new(role: Role, rtc: &mut Rtc) -> Self {
        let mut api = rtc.direct_api();
        api.set_ice_controlling(role == Role::Caller);
        let voice = *api.new_ssrc();
        api.declare_media(voice_mid(), MediaKind::Audio);
        api.declare_stream_tx(voice.into(), None, voice_mid(), None);
        let credentials = api.local_ice_credentials();
        let certificate = api.local_dtls_fingerprint().to_string();
        let (hash, fingerprint) = certificate.split_once(' ').unwrap_or_default();
        let setup = match role {
            Role::Caller => "actpass",
            Role::Callee => "passive",
        };
        let mut side = Self {
            role,
            voice,
            taken: false,
            offered: None,
            given_up: None,
            wants_offer: true,
            may_offer: role == Role::Caller,
            heard: BTreeSet::new(),
            setup: InitialSetup {
                ufrag: credentials.ufrag,
                pwd: credentials.pass,
                renomination: false,
                fingerprints: vec![say::Fingerprint {
                    hash: hash.to_owned(),
                    setup: setup.to_owned(),
                    fingerprint: fingerprint.to_owned(),
                }],
            },
            described: false,
            peer: None,
            messages: VecDeque::new(),
            candidates: VecDeque::new(),
        };
        if role == Role::Caller {
            side.describe();
        }
        side
    }

    /// Says how to connect to this side.
    fn describe(&mut self) {
        self.described = true;
        self.messages
            .push_back(Message::InitialSetup(self.setup.clone()));
    }

    fn handle_setup(&mut self, rtc: &mut Rtc, setup: InitialSetup) {
        let Some(certificate) = setup.fingerprints.first().and_then(read) else {
            tracing::warn!("the peer doesn't say how to know it");
            return;
        };
        let mut api = rtc.direct_api();
        match &self.peer {
            Some(known) if *known != certificate => {
                tracing::warn!("the peer has another certificate all of a sudden");
                return;
            }
            Some(_) => {}
            None => {
                let begins = self.role == Role::Caller;
                api.set_remote_fingerprint(certificate.clone());
                if let Err(e) = api.start_dtls(begins) {
                    tracing::warn!("the connection can't be encrypted: {e}");
                    return;
                }
                api.start_sctp(begins);
                if begins {
                    api.create_data_channel(ChannelConfig {
                        label: CHANNEL_LABEL.into(),
                        ..ChannelConfig::default()
                    });
                }
                self.peer = Some(certificate);
            }
        }
        api.set_remote_ice_credentials(IceCreds {
            ufrag: setup.ufrag,
            pass: setup.pwd,
        });
        if self.role == Role::Callee {
            self.describe();
        }
    }

    fn handle_channels(&mut self, rtc: &mut Rtc, channels: say::Channels) {
        let Number(id) = channels.exchange_id;
        if self.offered == Some(id) {
            self.offered = None;
            let ours = |content: &Content| content.ssrc == Number(self.voice);
            self.taken = channels.contents.iter().any(ours);
            return;
        }
        if self.given_up == Some(id) {
            return;
        }
        if self.offered.is_some() && self.role == Role::Caller {
            // Both sides offered at once: the callee answers ours.
            return;
        }
        if let Some(ours) = self.offered.take() {
            // The other half of the rule. tgcalls' callee doesn't offer its streams again.
            self.given_up = Some(ours);
            self.wants_offer = true;
        }
        self.may_offer = true;
        self.answer(rtc, channels);
    }

    /// Takes the streams of an offer that are sound, and only them.
    fn answer(&mut self, rtc: &mut Rtc, offer: say::Channels) {
        let contents: Vec<Content> = offer
            .contents
            .into_iter()
            .filter_map(voice_of)
            .take(MAX_STREAMS)
            .collect();
        let wanted: BTreeSet<u32> = contents.iter().map(|content| content.ssrc.0).collect();
        let mut api = rtc.direct_api();
        for gone in self.heard.difference(&wanted) {
            api.remove_media(peer_mid(*gone));
        }
        for new in wanted.difference(&self.heard) {
            api.declare_media(peer_mid(*new), MediaKind::Audio);
            // Nobody sends sound again.
            api.expect_stream_rx((*new).into(), None, peer_mid(*new), None)
                .suppress_nack(true);
        }
        self.heard = wanted;
        self.messages
            .push_back(Message::NegotiateChannels(say::Channels {
                exchange_id: offer.exchange_id,
                contents,
            }));
    }
}

impl Negotiation for Channels {
    fn poll_message(&mut self) -> Option<Message> {
        self.messages.pop_front()
    }

    fn poll_candidate(&mut self) -> Option<String> {
        self.peer.as_ref()?;
        self.candidates.pop_front()
    }

    fn tag(&self) -> Option<&str> {
        self.described.then_some(&self.setup.ufrag)
    }

    fn announce(&mut self, lines: &[&str]) {
        let candidates: Vec<Candidate> = lines
            .iter()
            .map(|line| Candidate {
                sdp_string: format!("{line} ufrag {}", self.setup.ufrag),
            })
            .collect();
        if !candidates.is_empty() {
            self.messages.push_back(Message::Candidates { candidates });
        }
    }

    fn handle(&mut self, rtc: &mut Rtc, message: Message) {
        match message {
            Message::InitialSetup(setup) => self.handle_setup(rtc, setup),
            Message::NegotiateChannels(channels) => self.handle_channels(rtc, channels),
            Message::Candidates { candidates } => {
                for candidate in candidates {
                    if self.candidates.len() == MAX_HELD_CANDIDATES {
                        self.candidates.pop_front();
                    }
                    self.candidates.push_back(candidate.sdp_string);
                }
            }
            _ => tracing::debug!("a message of another version is ignored"),
        }
    }

    fn added_audio(&mut self, _mid: Mid) {}

    // Another way to the peer is found without a word. New credentials would tell it to look for
    // one, but tgcalls never takes them from an address that it uses already.
    fn moved(&mut self) {}

    fn lost(&mut self) {}

    fn negotiate(&mut self, rtc: &mut Rtc) -> bool {
        if !self.wants_offer || !self.may_offer || self.offered.is_some() {
            return false;
        }
        self.wants_offer = false;
        // Any random number will do.
        let id = *rtc.direct_api().new_ssrc();
        self.offered = Some(id);
        self.messages
            .push_back(Message::NegotiateChannels(say::Channels {
                exchange_id: Number(id),
                contents: vec![Content {
                    kind: ContentKind::Audio,
                    ssrc: Number(self.voice),
                    ssrc_groups: Vec::new(),
                    payload_types: vec![opus()],
                    rtp_extensions: Vec::new(),
                }],
            }));
        true
    }

    fn outgoing_audio(&self, _rtc: &Rtc) -> Option<(Mid, Pt)> {
        self.taken.then(|| (voice_mid(), OPUS_TYPE.into()))
    }
}

/// The name of our stream, which only this side uses.
fn voice_mid() -> Mid {
    Mid::from("voice")
}

/// The name of a stream of the peer, which only this side uses.
fn peer_mid(ssrc: u32) -> Mid {
    Mid::from(&format!("p{ssrc}")[..])
}

fn opus() -> PayloadType {
    PayloadType {
        id: OPUS_TYPE.into(),
        name: OPUS.into(),
        clockrate: OPUS_CLOCK,
        channels: 2,
        feedback_types: Vec::new(),
        parameters: [("minptime", "10"), ("useinbandfec", "1")]
            .map(|(name, value)| (name.into(), value.into()))
            .into(),
    }
}

/// What is taken of an offered stream: a voice without any extras.
fn voice_of(offered: Content) -> Option<Content> {
    let is_opus = |kind: &PayloadType| {
        kind.id == u32::from(OPUS_TYPE)
            && kind.name.eq_ignore_ascii_case(OPUS)
            && kind.clockrate == OPUS_CLOCK
    };
    let opus = offered.payload_types.iter().find(|kind| is_opus(kind))?;
    let usable = offered.kind == ContentKind::Audio && offered.ssrc != Number(0);
    usable.then(|| Content {
        kind: offered.kind,
        ssrc: offered.ssrc,
        ssrc_groups: offered.ssrc_groups.clone(),
        payload_types: vec![PayloadType {
            feedback_types: Vec::new(),
            ..opus.clone()
        }],
        rtp_extensions: Vec::new(),
    })
}

/// A certificate's hash, if it is a good one.
fn read(said: &say::Fingerprint) -> Option<Fingerprint> {
    let hash = said.hash.to_ascii_lowercase();
    let read = format!("{hash} {}", said.fingerprint).parse::<Fingerprint>();
    read.ok()
        .filter(|read| hash == HASH && read.bytes.len() == 32)
}
