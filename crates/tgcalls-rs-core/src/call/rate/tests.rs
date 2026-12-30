use super::*;

const SECOND: Duration = Duration::from_secs(1);

/// A link on our way that carries this many bits per second.
struct Link {
    now: Instant,
    rate: Rate,
    width: u32,
    /// The bits that wait.
    queue: u32,
}

impl Link {
    fn new(width: u32) -> Self {
        Self {
            now: Instant::now(),
            rate: Rate::new(),
            width,
            queue: 0,
        }
    }

    /// Sends for some seconds; the bitrate and how long packets wait after each.
    fn run(&mut self, seconds: usize) -> Vec<(u32, Duration)> {
        let second = |_| {
            self.now += SECOND;
            let queue = (self.queue + self.rate.bitrate).saturating_sub(self.width);
            // It holds back half a second.
            self.queue = queue.min(self.width / 2);
            let wait = SECOND * self.queue / self.width;
            let trip = Duration::from_millis(60) + wait;
            (self.rate.update(self.now, trip, 0.0), wait)
        };
        (0..seconds).map(second).collect()
    }
}

#[test]
fn a_wide_link_gets_all() {
    let sent = Link::new(100_000).run(100);
    assert!(sent.iter().all(|(bitrate, _)| *bitrate == DEFAULT_BITRATE));
}

#[test]
fn a_narrow_link_gets_what_it_carries() {
    for width in [28_000, 20_000, 12_000] {
        let mut link = Link::new(100_000);
        link.run(10);
        link.width = width;
        let sent = link.run(120);
        let late = sent.iter().filter(|(_, wait)| *wait > QUEUES[1]);
        assert!(late.count() < 20, "{width}: {sent:?}");
        let mean = sent.iter().map(|(bitrate, _)| bitrate).sum::<u32>() / 120;
        assert!(mean > width / 2, "{width}: {mean}");
        // Once it is wide again, all comes back.
        link.width = 100_000;
        assert_eq!(link.run(120).last().unwrap().0, DEFAULT_BITRATE);
    }
}

#[test]
fn there_is_a_least() {
    let mut link = Link::new(100_000);
    link.run(10);
    link.width = 1_000;
    let sent = link.run(60);
    let least = sent.iter().map(|(bitrate, _)| *bitrate).min();
    assert_eq!(least, Some(MIN_BITRATE));
}

#[test]
fn heavy_losses_get_less_and_light_ones_all() {
    let trip = Duration::from_millis(60);
    for (loss, least) in [(0.09, DEFAULT_BITRATE), (0.5, MIN_LOSSY_BITRATE)] {
        let now = Instant::now();
        let mut rate = Rate::new();
        let bitrates = (0..30).map(|at| rate.update(now + SECOND * at, trip, loss));
        assert_eq!(bitrates.min(), Some(least));
    }
}

#[test]
fn what_the_peer_waits_for_is_not_our_fault() {
    let start = Instant::now();
    let mut rate = Rate::new();
    let samples = |time: Duration| i64::from(u32::MAX) + time.as_millis() as i64 * SAMPLES_PER_MS;
    for second in 0..20 {
        let time = SECOND * second;
        let queue = Duration::from_millis(if second < 5 { 0 } else { 400 });
        let now = start + time + queue;
        rate.heard(now, 7, samples(time));
        let trip = Duration::from_millis(60) + queue;
        assert_eq!(rate.update(now, trip, 0.0), DEFAULT_BITRATE);
    }
}

#[test]
fn another_stream_starts_over() {
    let now = Instant::now();
    let mut rate = Rate::new();
    let heard = [
        (1, 0),
        (2, -48_000_000),
        (2, i64::MIN),
        (2, i64::MAX),
        (3, 0),
    ];
    for (at, (stream, time)) in heard.into_iter().enumerate() {
        rate.heard(now + SECOND * at as u32, stream, time);
    }
    rate.heard(now + SECOND * 5, 3, 48_000 / 2);
    assert_eq!(rate.waited, SECOND / 2);
}
