//! Which of the last packets were received, so none is accepted twice.

#[cfg(test)]
mod tests;

/// How far behind the newest packet one may arrive.
const WINDOW: u32 = u64::BITS;

/// The counters received among the last [`WINDOW`].
#[derive(Debug, Default)]
pub(super) struct ReplayWindow {
    newest: Option<u32>,
    /// Bit `n` is set when the packet `n` before the newest was received.
    seen: u64,
}

impl ReplayWindow {
    /// Whether the packet `counter` is new; remembers it if so.
    pub(super) fn accept(&mut self, counter: u32) -> bool {
        let Some(newest) = self.newest else {
            self.newest = Some(counter);
            self.seen = 1;
            return true;
        };
        if counter > newest {
            self.seen = self.seen.checked_shl(counter - newest).unwrap_or(0) | 1;
            self.newest = Some(counter);
            return true;
        }
        let age = newest - counter;
        if age >= WINDOW || self.seen & (1 << age) != 0 {
            return false;
        }
        self.seen |= 1 << age;
        true
    }
}
