//! Signs of life: whether the peer is still there, and whether what is sent to it arrives by
//! the way it goes.

use std::net::SocketAddr;
use std::time::{Duration, Instant};

#[cfg(test)]
mod tests;

/// Without a sign of the peer for this long the connection is lost: most peers send sound all
/// the time, silence included.
const RECEIVE_TIMEOUT: Duration = Duration::from_millis(2500);
/// In some versions a muted peer sends nothing. Then only the checks of the connection come, one
/// in up to 3 s, and one or the other gets lost.
const QUIET_TIMEOUT: Duration = Duration::from_secs(5);
/// A peer that said nothing for this long before its last check is quiet.
const QUIET_AFTER: Duration = Duration::from_secs(1);
/// If there may be a better way, ours is given up when nothing came over it for this long. It
/// may well turn out to be the best one again.
const DOUBT_AFTER: Duration = Duration::from_millis(500);

/// From an address of this device to one of the peer.
pub(super) type Way = (SocketAddr, SocketAddr);

/// Follows what goes to the peer and comes from it.
#[derive(Debug)]
pub(super) struct Pulse {
    /// The way our sound goes, and when something came the same way last.
    way: Option<Way>,
    way_alive: Instant,
    /// There may be a better one.
    doubt: bool,
    /// The last sign of the peer, and the last that was more than a check.
    seen: Option<Instant>,
    heard: Option<Instant>,
}

impl Pulse {
    pub(super) fn new(now: Instant) -> Self {
        Self {
            way: None,
            way_alive: now,
            doubt: false,
            seen: None,
            heard: None,
        }
    }

    /// Something other than a check went to the peer.
    pub(super) fn sent(&mut self, way: Way) {
        self.way = Some(way);
    }

    /// Something came from the peer: a check, or more.
    pub(super) fn received(&mut self, now: Instant, way: Way, is_check: bool) {
        let ours = self.way == Some(way);
        if ours {
            self.way_alive = now;
        }
        if !is_check {
            self.heard = Some(now);
            // It has moved, or found something better.
            self.doubt |= !ours;
        }
        // Checks come every way there is, also when our sound goes one that is dead.
        if ours || !is_check {
            self.seen = Some(now);
        }
    }

    /// The peer has another address.
    pub(super) fn doubt(&mut self) {
        self.doubt = true;
    }

    /// When the peer counts as gone, if nothing more comes; `None` if it never was there.
    pub(super) fn gone_at(&self) -> Option<Instant> {
        let seen = self.seen?;
        let quiet = |heard| seen.saturating_duration_since(heard) >= QUIET_AFTER;
        let timeout = if self.heard.is_none_or(quiet) {
            QUIET_TIMEOUT
        } else {
            RECEIVE_TIMEOUT
        };
        Some(seen + timeout)
    }

    /// When to look for another way to the peer, if nothing comes over ours until then.
    pub(super) fn look_at(&self) -> Option<Instant> {
        self.doubt.then(|| self.way_alive + DOUBT_AFTER)
    }

    /// Every way is being tried.
    pub(super) fn looked(&mut self, now: Instant) {
        self.doubt = false;
        self.way_alive = now;
    }
}
