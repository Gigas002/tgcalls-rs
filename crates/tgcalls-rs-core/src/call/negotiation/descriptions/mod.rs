//! Negotiation by WebRTC's session descriptions: versions 10.0.0 and 11.0.0.

use std::collections::VecDeque;

use str0m::change::{SdpAnswer, SdpOffer, SdpPendingOffer};
use str0m::format::Codec;
use str0m::media::{Direction, MediaKind, Mid, Pt};
use str0m::{Rtc, RtcError};

use super::{CHANNEL_LABEL, MAX_HELD_CANDIDATES, Restart, sdp};
use crate::key::Role;
use crate::signaling::Message;

#[cfg(test)]
mod tests;

/// The name of our streams.
const STREAM_ID: &str = "0";

/// One side of the negotiation. Its methods take in what happens and change the connection;
/// what to tell the peer and where to find it are read from the `poll` ones.
pub(in crate::call) struct Descriptions {
    role: Role,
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
    audio: Vec<Mid>,
    messages: VecDeque<Message>,
    /// The peer's addresses that weren't used yet.
    candidates: VecDeque<String>,
}

/// What is needed from a description that was sent.
#[derive(Debug, PartialEq, Eq)]
struct Described {
    /// The name of its first section, which candidates have to give.
    mid: String,
    /// Changes when the addresses have to be announced again.
    ufrag: String,
}

impl Descriptions {
    /// The caller's side has something to say at once.
    pub(in crate::call) fn new(role: Role) -> Self {
        Self {
            role,
            offered: None,
            wants_offer: (role == Role::Caller).then_some(Restart::No),
            wants_channel: role == Role::Caller,
            described: None,
            peer_described: false,
            audio: Vec::new(),
            messages: VecDeque::new(),
            candidates: VecDeque::new(),
        }
    }

    /// The next message for the peer.
    pub(in crate::call) fn poll_message(&mut self) -> Option<Message> {
        self.messages.pop_front()
    }

    /// The next address of the peer, once they can be used.
    pub(in crate::call) fn poll_candidate(&mut self) -> Option<String> {
        if !self.peer_described {
            return None;
        }
        self.candidates.pop_front()
    }

    /// What our addresses belong to, once they may be told. When it changes, the peer has to
    /// hear them again.
    pub(in crate::call) fn tag(&self) -> Option<&str> {
        self.described
            .as_ref()
            .map(|described| &described.ufrag[..])
    }

    /// Tells the peer addresses of ours.
    pub(in crate::call) fn announce<'a>(&mut self, lines: impl Iterator<Item = &'a str>) {
        let Some(described) = &self.described else {
            return;
        };
        self.messages.extend(lines.map(|line| Message::Candidate {
            // The peer ignores an address with the tag of an earlier description.
            sdp: format!("{line} ufrag {}", described.ufrag),
            mid: described.mid.clone(),
            mline: 0,
        }));
    }

    /// Takes a message of the peer that is about this.
    pub(in crate::call) fn handle(&mut self, rtc: &mut Rtc, message: Message) {
        match message {
            Message::Offer { sdp } => self.handle_offer(rtc, &sdp),
            Message::Answer { sdp } => self.handle_answer(rtc, &sdp),
            Message::Candidate { sdp, .. } => self.hold_candidate(&sdp),
            _ => tracing::debug!("a message of another version is ignored"),
        }
    }

    fn handle_offer(&mut self, rtc: &mut Rtc, sdp: &str) {
        if self.offered.is_some() && self.role == Role::Callee {
            // Both sides offered at once: the caller answers ours.
            return;
        }
        if self.offered.take().is_some() {
            // The other half of the rule: ours is forgotten, and made again later.
            self.audio.retain(|mid| rtc.media(*mid).is_some());
            self.want_offer(Restart::No);
        }
        let answer = SdpOffer::from_sdp_string(&sdp::without_candidates(sdp))
            .map_err(RtcError::from)
            .and_then(|offer| rtc.sdp_api().accept_offer(offer));
        match answer {
            Ok(answer) => {
                self.peer_described = true;
                let sdp = answer.to_sdp_string();
                self.describe(&sdp, |sdp| Message::Answer { sdp });
            }
            Err(e) => tracing::warn!("an offer can't be accepted: {e}"),
        }
        self.hold_candidates_of(sdp);
    }

    fn handle_answer(&mut self, rtc: &mut Rtc, sdp: &str) {
        let Some(offered) = self.offered.take() else {
            tracing::debug!("an answer to nothing is ignored");
            return;
        };
        let accepted = SdpAnswer::from_sdp_string(&sdp::without_candidates(sdp))
            .map_err(RtcError::from)
            .and_then(|answer| rtc.sdp_api().accept_answer(offered, answer));
        match accepted {
            Ok(()) => {
                self.peer_described = true;
                self.wants_channel = false;
            }
            Err(e) => tracing::warn!("an answer can't be accepted: {e}"),
        }
        self.hold_candidates_of(sdp);
        self.negotiate(rtc);
    }

    fn hold_candidates_of(&mut self, sdp: &str) {
        for line in sdp::candidates(sdp) {
            self.hold_candidate(line);
        }
    }

    fn hold_candidate(&mut self, line: &str) {
        if self.candidates.len() < MAX_HELD_CANDIDATES {
            self.candidates.push_back(line.to_owned());
        }
    }

    /// The peer added a stream.
    pub(in crate::call) fn added_audio(&mut self, mid: Mid) {
        self.audio.push(mid);
    }

    /// This device has another address: only this side knows that the connection is gone.
    pub(in crate::call) fn moved(&mut self) {
        self.want_offer(Restart::Yes);
    }

    /// The connection is lost. Only the caller offers to connect anew: both sides notice, and
    /// two offers at once would collide.
    pub(in crate::call) fn lost(&mut self) {
        if self.role == Role::Caller {
            self.want_offer(Restart::Yes);
        }
    }

    fn want_offer(&mut self, restart: Restart) {
        if self.wants_offer != Some(Restart::Yes) {
            self.wants_offer = Some(restart);
        }
    }

    /// Makes the offer that is wanted, if nothing else is being negotiated; whether it did.
    pub(in crate::call) fn negotiate(&mut self, rtc: &mut Rtc) -> bool {
        // The callee's first offer would collide with the caller's.
        let may_offer = self.role == Role::Caller || self.peer_described;
        if self.offered.is_some() || !may_offer {
            return false;
        }
        let Some(restart) = self.wants_offer.take() else {
            return false;
        };
        let mut changes = rtc.sdp_api();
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
        self.describe(&sdp, |sdp| Message::Offer { sdp });
        true
    }

    /// Sends our description.
    fn describe(&mut self, sdp: &str, message: impl FnOnce(String) -> Message) {
        let value = |name| sdp::attribute(sdp, name).unwrap_or_default().to_owned();
        self.described = Some(Described {
            mid: value("mid"),
            ufrag: value("ice-ufrag"),
        });
        self.messages
            .push_back(message(sdp::without_candidates(sdp)));
    }

    /// Where the voice goes, and as which type, once the peer takes it.
    pub(in crate::call) fn outgoing_audio(&self, rtc: &Rtc) -> Option<(Mid, Pt)> {
        self.audio.iter().find_map(|mid| {
            let media = rtc.media(*mid)?;
            let opus = rtc.codec_config().params().iter().find(|params| {
                params.spec().codec == Codec::Opus && media.remote_pts().contains(&params.pt())
            })?;
            media.direction().is_sending().then_some((*mid, opus.pt()))
        })
    }
}
