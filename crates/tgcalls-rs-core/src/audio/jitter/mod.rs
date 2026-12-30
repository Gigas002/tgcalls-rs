//! The jitter buffer: turns packets that arrive unevenly, out of order or not at all into an
//! even stream of sound, as late as the network makes necessary and no later.
//!
//! The buffer learns how unevenly packets arrive ([`delay`]) and keeps about that much sound
//! waiting. Too much of it is played slightly faster, too little slightly slower, without
//! changing the pitch ([`stretch`]). A missing packet is rebuilt from the next one if that is
//! here, and made up otherwise; while packets keep getting lost, one more is kept waiting so
//! that it is here.

mod delay;
mod stretch;

use std::collections::{BTreeMap, VecDeque};
use std::time::Instant;

use super::codec::{self, Decoder};
use super::{FRAME_LEN, MAX_PACKET_SAMPLES, SAMPLE_RATE};
use crate::Result;
use delay::DelayEstimator;

#[cfg(test)]
mod tests;

/// The most packets waiting: 4 s of the usual ones.
const MAX_PACKETS: usize = 200;
/// A packet this much older than what is playing starts the stream again: the sender's clock
/// was reset. In samples: 2 s.
const RESTART_AGE: i64 = 2 * SAMPLE_RATE as i64;
/// How many frames in a row are made up at full volume, and after how many there is silence:
/// the codec itself would hum on for ever.
const FADE: std::ops::Range<usize> = 5..15;
/// Above this many times the wanted level, sound is squeezed every time, not only where that
/// can't be heard.
const FAR_TOO_MUCH: usize = 4;
/// Of how many packets the share that is lost is measured.
const LOSS_WINDOW: f64 = 256.0;
/// At which share of lost packets one more starts to be kept waiting, and at which it stops.
const LOSS_ON: f64 = 0.015;
const LOSS_OFF: f64 = 0.005;

/// One incoming stream of sound.
#[derive(Debug)]
pub struct JitterBuffer {
    decoder: Decoder,
    delay: DelayEstimator,
    /// Packets by the time of their first sample, in samples of the sender's clock.
    packets: BTreeMap<i64, Vec<u8>>,
    /// How much sound one packet stands for, going by the last one that arrived. In samples.
    packet_len: usize,
    /// The sample to decode next; `None` until the stream has started.
    next: Option<i64>,
    /// Decoded and not played yet.
    samples: VecDeque<i16>,
    /// Samples made up because nothing had arrived. If what comes next is later than expected,
    /// they stood for what was lost.
    invented: usize,
    /// Frames made up since the last packet that was decoded.
    made_up_in_a_row: usize,
    /// How much was waiting, on average over the last frames, in samples.
    level: f64,
    /// The share of packets that are missing although the one after them could rebuild them.
    loss: f64,
    waits_for_next: bool,
    stats: JitterStats,
}

/// What a [`JitterBuffer`] has done so far.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct JitterStats {
    /// Packets decoded.
    pub played: u64,
    /// Packets rebuilt from the one after them.
    pub recovered: u64,
    /// Frames made up, because nothing was there to play.
    pub concealed: u64,
    /// Packets that came after their time.
    pub late: u64,
    /// Samples left out to catch up.
    pub squeezed: u64,
    /// Samples added to wait for the network.
    pub stretched: u64,
}

impl JitterBuffer {
    /// An empty buffer.
    ///
    /// # Errors
    ///
    /// [`Error::Audio`](crate::Error::Audio) if there is no decoder.
    pub fn new() -> Result<Self> {
        Ok(Self {
            decoder: Decoder::new()?,
            delay: DelayEstimator::default(),
            packets: BTreeMap::new(),
            packet_len: FRAME_LEN,
            next: None,
            samples: VecDeque::new(),
            invented: 0,
            made_up_in_a_row: 0,
            level: 0.0,
            loss: 0.0,
            waits_for_next: false,
            stats: JitterStats::default(),
        })
    }

    /// What the buffer has done so far.
    #[must_use]
    pub fn stats(&self) -> JitterStats {
        self.stats
    }

    /// How much sound the buffer means to keep waiting, in samples.
    #[must_use]
    pub fn target(&self) -> usize {
        let packets = if self.waits_for_next { 2 } else { 1 };
        self.packet_len * packets + self.delay.target()
    }

    /// Takes a packet that arrived at `now` and whose first sample is number `time` of the
    /// sender's. What isn't an Opus packet is ignored.
    pub fn insert(&mut self, now: Instant, time: i64, packet: Vec<u8>) {
        let Some(packet_len) = codec::duration(&packet) else {
            tracing::debug!("a packet that isn't Opus is ignored");
            return;
        };
        if let Some(next) = self.next {
            if time < next.saturating_sub(RESTART_AGE) {
                tracing::debug!("the sender's clock went back: starting again");
                self.restart();
            } else if time < next {
                self.delay.record(now, time);
                self.stats.late += 1;
                // It was taken for a lost one.
                self.loss = (self.loss - 1.0 / LOSS_WINDOW).max(0.0);
                return;
            }
        }
        self.delay.record(now, time);
        self.packet_len = packet_len;
        self.packets.insert(time, packet);
        while self.packets.len() > MAX_PACKETS {
            self.packets.pop_first();
        }
    }

    /// The next 20 ms of sound. Call it once for every 20 ms the speaker plays.
    pub fn pull(&mut self) -> [i16; FRAME_LEN] {
        if self.next.is_none() && !self.start() {
            return [0; FRAME_LEN];
        }
        self.adjust();
        while self.samples.len() < FRAME_LEN {
            self.decode_next();
        }
        let mut frame = [0; FRAME_LEN];
        for (to, from) in frame.iter_mut().zip(self.samples.drain(..FRAME_LEN)) {
            *to = from;
        }
        frame
    }

    fn restart(&mut self) {
        self.delay = DelayEstimator::default();
        self.packets.clear();
        self.next = None;
        self.samples.clear();
        self.invented = 0;
    }

    /// Starts playing if enough has arrived.
    fn start(&mut self) -> bool {
        let Some((first, _)) = self.packets.first_key_value() else {
            return false;
        };
        let first = *first;
        if self.waiting(first) < self.target() {
            return false;
        }
        self.next = Some(first);
        self.level = self.usual_level() as f64;
        true
    }

    /// How much sound waits, from the sample `next` on, whether or not all of it arrived.
    fn waiting(&self, next: i64) -> usize {
        let packets = self.packets.last_key_value().map_or(0, |(last, _)| {
            let span = last.saturating_sub(next).max(0);
            // A gap this long isn't sound that waits.
            usize::try_from(span).map_or(0, |span| {
                if span > MAX_PACKETS * FRAME_LEN {
                    0
                } else {
                    span + self.packet_len
                }
            })
        });
        packets + self.samples.len()
    }

    /// How much sound waits on average when all is well: the target is what waits after a
    /// packet arrived, and until the next one some of it is played.
    fn usual_level(&self) -> usize {
        self.target() - self.packet_len.saturating_sub(FRAME_LEN) / 2
    }

    /// Plays a little faster or slower if too much or too little sound waits.
    fn adjust(&mut self) {
        let Some(next) = self.next else {
            return;
        };
        let waiting = self.waiting(next);
        self.level += (waiting as f64 - self.level) / 8.0;
        let usual = self.usual_level();
        // Long packets make the level go up and down more.
        let ripple = self.packet_len.saturating_sub(FRAME_LEN) / 4;
        let low = (usual * 3 / 4).saturating_sub(ripple);
        let high = usual.max(usual * 3 / 4 + FRAME_LEN) + ripple;
        let level = self.level as usize;
        if level > high && waiting > FRAME_LEN + stretch::WINDOW {
            while self.samples.len() < stretch::WINDOW {
                self.decode_next();
            }
            let insist = level > high * FAR_TOO_MUCH;
            let removed = stretch::squeeze(&mut self.samples, insist);
            self.level -= removed as f64;
            self.stats.squeezed += removed as u64;
        } else if level < low && waiting >= stretch::WINDOW {
            while self.samples.len() < stretch::WINDOW {
                self.decode_next();
            }
            let added = stretch::stretch(&mut self.samples);
            self.level += added as f64;
            self.stats.stretched += added as u64;
        }
    }

    /// Adds at least one sample to the decoded ones.
    fn decode_next(&mut self) {
        let next = self.next.unwrap_or_default();
        let Some((&time, _)) = self.packets.first_key_value() else {
            // Nothing has arrived: what comes is played later than planned.
            self.invent();
            self.invented += FRAME_LEN;
            return;
        };
        let missing = usize::try_from(time.saturating_sub(next)).unwrap_or(0);
        if missing > 0 {
            if missing > MAX_PACKET_SAMPLES * 2 {
                // The sender was silent.
                self.invented = 0;
                self.next = Some(time);
                return self.decode_next();
            }
            // What was made up while nothing was here stands for what is missing, if enough
            // still waits without it.
            let skipped = missing.min(std::mem::take(&mut self.invented));
            if skipped > 0 && self.waiting(next) >= self.target() + skipped {
                self.next = Some(next.saturating_add(skipped as i64));
                if skipped == missing {
                    self.count_loss(missing);
                }
                return self.decode_next();
            }
            self.fill_gap(time, missing);
            return;
        }
        self.invented = 0;
        let Some((_, packet)) = self.packets.pop_first() else {
            return self.invent();
        };
        match self.decoder.decode(&packet) {
            Ok(samples) if !samples.is_empty() => {
                self.next = Some(time.saturating_add(samples.len() as i64));
                self.samples.extend(samples);
                self.stats.played += 1;
                self.made_up_in_a_row = 0;
                self.loss -= self.loss / LOSS_WINDOW;
                if self.loss < LOSS_OFF {
                    self.waits_for_next = false;
                }
            }
            _ => {
                self.next = Some(time.saturating_add(FRAME_LEN as i64));
                self.invent();
            }
        }
    }

    /// Takes in that the place before the first packet was empty.
    fn count_loss(&mut self, missing: usize) {
        let carried = self.packets.first_key_value();
        let carried = carried.map_or(0, |(_, packet)| codec::carried(packet));
        if carried > 0 && missing <= MAX_PACKET_SAMPLES {
            self.loss += 1.0 / LOSS_WINDOW;
            self.waits_for_next |= self.loss > LOSS_ON;
        }
    }

    /// Fills the place of a lost packet, when the one at `time` is there and `missing` samples
    /// before it aren't.
    fn fill_gap(&mut self, time: i64, missing: usize) {
        let first = self.packets.first_key_value();
        let carried = first.map_or(0, |(_, packet)| codec::carried(packet));
        if missing > carried {
            let filled = FRAME_LEN.min(missing - carried);
            self.next = Some(time.saturating_sub((missing - filled) as i64));
            self.invent();
            return;
        }
        self.count_loss(missing);
        self.next = Some(time);
        let first = self.packets.first_key_value();
        match first.map(|(_, packet)| self.decoder.recover(packet)) {
            Some(Ok(samples)) => {
                let known = samples.len().saturating_sub(missing);
                self.samples.extend(&samples[known..]);
                self.stats.recovered += 1;
            }
            _ => self.invent(),
        }
    }

    /// Adds a made-up frame, quieter the longer nothing real was heard.
    fn invent(&mut self) {
        let volume = FADE
            .end
            .saturating_sub(self.made_up_in_a_row)
            .min(FADE.len());
        self.made_up_in_a_row += 1;
        self.stats.concealed += 1;
        let made_up = match self.decoder.conceal() {
            Ok(samples) if volume > 0 => samples,
            _ => vec![0; FRAME_LEN],
        };
        let next_volume = FADE
            .end
            .saturating_sub(self.made_up_in_a_row)
            .min(FADE.len());
        let faded = made_up.iter().enumerate().map(|(i, sample)| {
            let gain = volume * (FRAME_LEN - i) + next_volume * i;
            (i32::from(*sample) * gain as i32 / (FADE.len() * FRAME_LEN) as i32) as i16
        });
        self.samples.extend(faded);
    }
}
