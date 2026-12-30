//! What the two sides of a call agree on: how to connect, and which streams they send. In
//! which words depends on the version.

mod channels;
mod descriptions;
pub(super) mod sdp;

use str0m::Rtc;
use str0m::media::{Mid, Pt};

use crate::key::Role;
use crate::signaling::Message;
use crate::version::Version;
use channels::Channels;
use descriptions::Descriptions;

/// The name of the data channel peers tell each other their state on, and of their streams.
pub(super) const CHANNEL_LABEL: &str = "data";
/// The most addresses of the peer that are kept until they can be used.
const MAX_HELD_CANDIDATES: usize = 100;

/// One side of the negotiation. What happens goes in and changes the connection; what to tell
/// the peer and where to find it are read from the `poll` ones.
pub(super) trait Negotiation: Send {
    /// The next message for the peer.
    fn poll_message(&mut self) -> Option<Message>;

    /// The next address of the peer, once they can be used.
    fn poll_candidate(&mut self) -> Option<String>;

    /// What our addresses belong to, once they may be told. When it changes, the peer has to
    /// hear them again.
    fn tag(&self) -> Option<&str>;

    /// Tells the peer addresses of ours.
    fn announce(&mut self, lines: &[&str]);

    /// Takes a message of the peer that is about this.
    fn handle(&mut self, rtc: &mut Rtc, message: Message);

    /// The peer added a stream.
    fn added_audio(&mut self, mid: Mid);

    /// This device has another address: only this side knows that the connection is gone.
    fn moved(&mut self);

    /// The connection is lost, as both sides notice.
    fn lost(&mut self);

    /// Makes the offer that is wanted, if nothing else is being negotiated; whether it did.
    fn negotiate(&mut self, rtc: &mut Rtc) -> bool;

    /// Where the voice goes, and as which type, once the peer takes it.
    fn outgoing_audio(&self, rtc: &Rtc) -> Option<(Mid, Pt)>;
}

/// The negotiation of a call in this version. The caller's side has something to say at once.
pub(super) fn begin(version: Version, role: Role, rtc: &mut Rtc) -> Box<dyn Negotiation> {
    if version.has_descriptions() {
        Box::new(Descriptions::new(role))
    } else {
        Box::new(Channels::new(role, rtc))
    }
}
