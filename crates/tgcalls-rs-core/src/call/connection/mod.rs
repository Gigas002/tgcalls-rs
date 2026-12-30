//! Whether the peers are connected, as the user should see it: with tgcalls' patience, so
//! both sides of a call show the same.

use std::time::{Duration, Instant};

#[cfg(test)]
mod tests;

/// A connection that comes back within this time was never reported as lost.
const REPORT_AFTER: Duration = Duration::from_secs(2);
/// Without a connection for this long the call has failed.
const FAIL_AFTER: Duration = Duration::from_secs(20);
/// How often a lost connection is negotiated anew, after the first time when it is reported.
const RESTART_EVERY: Duration = Duration::from_secs(5);

/// The state of a call's connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// It has never been connected.
    Connecting,
    /// Sound goes through.
    Connected,
    /// It was connected and tries to be again.
    Reconnecting,
    /// It gave up. Nothing changes this any more.
    Failed,
}

/// Follows a connection.
#[derive(Debug)]
pub(super) struct Connection {
    state: State,
    connected: bool,
    /// When it was connected or lost last, or started.
    since: Instant,
    /// When it was negotiated anew last.
    restarted: Option<Instant>,
}

impl Connection {
    pub(super) fn new(now: Instant) -> Self {
        Self {
            state: State::Connecting,
            connected: false,
            since: now,
            restarted: None,
        }
    }

    pub(super) fn state(&self) -> State {
        self.state
    }

    /// Whether packets went through at the last [`update`](Self::update).
    pub(super) fn is_connected(&self) -> bool {
        self.connected
    }

    /// Takes in whether packets go through now; the new state, if it changed.
    pub(super) fn update(&mut self, now: Instant, connected: bool) -> Option<State> {
        if connected != self.connected {
            self.connected = connected;
            self.since = now;
            self.restarted = None;
        }
        let lasted = now.saturating_duration_since(self.since);
        let state = match self.state {
            State::Failed => State::Failed,
            _ if connected => State::Connected,
            _ if lasted >= FAIL_AFTER => State::Failed,
            State::Connected if lasted >= REPORT_AFTER => State::Reconnecting,
            state => state,
        };
        let changed = state != self.state;
        self.state = state;
        changed.then_some(state)
    }

    /// Whether a lost connection should be negotiated anew now; counts it as done.
    pub(super) fn restart(&mut self, now: Instant) -> bool {
        let due = self.restart_at().is_some_and(|at| at <= now);
        if due {
            self.restarted = Some(now);
        }
        due
    }

    fn restart_at(&self) -> Option<Instant> {
        let lost = !self.connected && matches!(self.state, State::Connected | State::Reconnecting);
        let again = self.restarted.map(|last| last + RESTART_EVERY);
        lost.then(|| again.unwrap_or(self.since + REPORT_AFTER))
    }

    /// When [`update`](Self::update) or [`restart`](Self::restart) may have something new, if
    /// nothing else happens.
    pub(super) fn poll_timeout(&self) -> Option<Instant> {
        if self.connected || self.state == State::Failed {
            return None;
        }
        let report = (self.state == State::Connected).then(|| self.since + REPORT_AFTER);
        [report, self.restart_at(), Some(self.since + FAIL_AFTER)]
            .into_iter()
            .flatten()
            .min()
    }
}
