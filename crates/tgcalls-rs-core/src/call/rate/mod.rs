//! How much of the network the sound may take. A link that is too narrow for it holds packets
//! back until its queue is full, and then drops some: the sound is late all the time, and full
//! of gaps. The original sends the same whatever happens.

use std::time::{Duration, Instant};

use crate::audio::SAMPLE_RATE;
use crate::audio::codec::DEFAULT_BITRATE;

#[cfg(test)]
mod tests;

/// The least that is still understood well, and the least that leaves room for rebuilding
/// what got lost.
const MIN_BITRATE: u32 = 8_000;
const MIN_LOSSY_BITRATE: u32 = 16_000;
/// How much is added for each report without trouble.
const STEP: u32 = 1_000;
/// What packets wait on a link that is wide enough, and on one that isn't. A slow one takes
/// some 50 ms for the reports alone.
const QUEUES: [Duration; 2] = [Duration::from_millis(80), Duration::from_millis(150)];
/// Losses that may mean a narrow link without a queue. Fewer have other reasons, for which
/// sending less is no cure.
const HEAVY_LOSS: f32 = 0.1;
/// No packet waits as long as this.
const MAX_WAIT: Duration = Duration::from_secs(5);
const SAMPLES_PER_MS: i64 = SAMPLE_RATE as i64 / 1000;
/// How long to stay below what was too much.
const CAUTION: Duration = Duration::from_secs(60);
/// How long the shortest way is remembered: networks change.
const MEMORY: Duration = Duration::from_secs(30);

/// The bitrate for the microphone.
#[derive(Debug)]
pub(super) struct Rate {
    bitrate: u32,
    /// The most to try until some time, after more was too much.
    limit: Option<(u32, Instant)>,
    /// The way to the peer and back.
    trip: Detour,
    /// How long packets waited on our way at the last report.
    queue: Duration,
    /// The way from the peer, and how long its last packet waited.
    back: Option<Back>,
    waited: Duration,
}

/// The way from the peer, by what one of its streams took.
#[derive(Debug)]
struct Back {
    stream: u32,
    /// When a packet came in, and its first sample's number. The clocks have nothing in common
    /// but their speed, so this is what the others are measured against.
    origin: (Instant, i64),
    detour: Detour,
}

/// How much longer something takes than it did at best.
#[derive(Debug, Default)]
struct Detour {
    /// The least of this period and of the one before, in microseconds.
    least: [Option<i64>; 2],
    since: Option<Instant>,
}

impl Rate {
    pub(super) fn new() -> Self {
        Self {
            bitrate: DEFAULT_BITRATE,
            limit: None,
            trip: Detour::default(),
            queue: Duration::ZERO,
            back: None,
            waited: Duration::ZERO,
        }
    }

    /// Takes in that a packet of a stream came in which starts with the sample `time`.
    pub(super) fn heard(&mut self, now: Instant, stream: u32, time: i64) {
        let known = self.back.take().filter(|back| back.stream == stream);
        let mut back = known.unwrap_or_else(|| Back {
            stream,
            origin: (now, time),
            detour: Detour::default(),
        });
        let (first, start) = back.origin;
        let passed = now.saturating_duration_since(first).as_micros() as i64;
        let spoken = time.saturating_sub(start).saturating_mul(1000) / SAMPLES_PER_MS;
        self.waited = back.detour.measure(now, passed.saturating_sub(spoken));
        // After a jump in its numbers a stream is another one.
        self.back = (self.waited < MAX_WAIT).then_some(back);
    }

    /// Takes in what the peer reported of our sound, and returns the bitrate from now on.
    pub(super) fn update(&mut self, now: Instant, trip: Duration, loss: f32) -> u32 {
        let both = self.trip.measure(now, trip.as_micros() as i64);
        // Where the peer's sound waits isn't on our way.
        let queue = both.saturating_sub(self.waited);
        let [wide, narrow] = QUEUES;
        let grows = queue >= self.queue * 9 / 10;
        self.queue = queue;
        self.limit = self.limit.filter(|(_, until)| now < *until);
        if queue > narrow {
            // Unless sending less has helped already.
            if grows {
                self.reduce(now, MIN_BITRATE);
            }
        } else if loss > HEAVY_LOSS {
            self.reduce(now, MIN_LOSSY_BITRATE);
        } else if queue < wide {
            let most = self.limit.map_or(DEFAULT_BITRATE, |(limit, _)| limit);
            self.bitrate = (self.bitrate + STEP).min(most.max(self.bitrate));
        }
        self.bitrate
    }

    /// Sends less, but not less than `least`.
    fn reduce(&mut self, now: Instant, least: u32) {
        let less = self.bitrate * 3 / 4;
        self.limit.get_or_insert((less, now + CAUTION));
        self.bitrate = less.max(least).min(self.bitrate);
    }
}

impl Detour {
    /// Takes in how many microseconds it took this time, and returns how much longer that is
    /// than at best.
    fn measure(&mut self, now: Instant, took: i64) -> Duration {
        let since = *self.since.get_or_insert(now);
        if now.saturating_duration_since(since) > MEMORY {
            self.since = Some(now);
            self.least = [None, self.least[0]];
        }
        let current = self.least[0].map_or(took, |least| least.min(took));
        self.least[0] = Some(current);
        let least = self.least[1].map_or(current, |least| least.min(current));
        Duration::from_micros(took.saturating_sub(least).unsigned_abs())
    }
}
