//! A private call between two peers on this device, over real sockets and a network as bad as
//! wanted: to try the whole of it without Telegram, a second person or a sound card.
//!
//! Each side says a syllable twice a second, and listens for the other's: that shows how long
//! sound takes from one's mouth to the other's ear.

use std::net::{IpAddr, Ipv4Addr};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use tgcalls_rs_core::audio::{FRAME_LEN, SAMPLE_RATE};
use tgcalls_rs_core::call::{Settings, State};
use tgcalls_rs_core::key::{CallKey, KEY_LEN, Role};
use tgcalls_rs_core::parameters::Parameters;
use tgcalls_rs_core::reflector::Transport;
use tgcalls_rs_core::version::Version;
use tokio::sync::mpsc;

use crate::call::{Call, CallEvent, Microphone, Ports, Speaker, Statistics};
use crate::network::{Conditions, Dice, Interfaces};
use crate::{Error, Result, clock};
use relay::LocalRelay;

mod relay;

#[cfg(test)]
mod tests;

/// The samples of a syllable, and of the silence after it: 250 ms.
const SYLLABLE: usize = SAMPLE_RATE as usize / 4;
/// Sound louder than this is heard as the start of a syllable, after a silence this long.
const LOUD: u16 = 1500;
const SILENCE: usize = SYLLABLE / 2;
/// Sound that takes longer than this can't be told from the syllable after it.
const MAX_DELAY: Duration = Duration::from_millis(450);

/// The call to try.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Trial {
    /// The version of the protocol.
    pub version: Version,
    /// How long to talk once both sides are connected.
    pub talk: Duration,
    /// What happens to the datagrams of both sides.
    pub conditions: Conditions,
    /// The share of signaling packets that get lost, from 0 to 1.
    pub signaling_loss: f64,
    /// Only through a relay on this device, as a call goes whose sides don't trust each other
    /// with their addresses. With one that is reached by TCP, it takes a second longer: calls
    /// try to do without.
    pub relay: Option<Transport>,
    /// What the server asks of both sides.
    pub parameters: Parameters,
}

/// How it went.
#[derive(Debug, Clone, PartialEq)]
pub struct Report {
    /// How long it took until both sides were connected; `None` if they never were.
    pub connected_after: Option<Duration>,
    /// How often the connection was lost.
    pub losses: usize,
    /// How many packets the relay passed on, if there was one.
    pub relayed: Option<u64>,
    /// How it was for the caller.
    pub caller: Experience,
    /// How it was for the callee.
    pub callee: Experience,
}

/// How a call was for one side.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Experience {
    /// The syllables of the other side it heard.
    pub syllables: usize,
    /// How long they took from the other's mouth, for half of them at most.
    pub delay: Option<Duration>,
    /// What the call counted.
    pub statistics: Statistics,
}

/// Makes a call and reports how it went.
///
/// # Errors
///
/// [`Error`] if the calls can't be set up or break down.
pub async fn try_call(trial: Trial) -> Result<Report> {
    let start = clock::now();
    let relay = match trial.relay {
        Some(transport) => Some(LocalRelay::start(transport).await.map_err(Error::Relay)?),
        None => None,
    };
    let settings = Settings {
        version: trial.version,
        peer_to_peer: relay.is_none(),
        servers: relay.iter().map(|relay| relay.server().clone()).collect(),
        parameters: trial.parameters,
    };
    let lines = [Line::default(), Line::default()];
    let mut caller = Peer::new(Role::Caller, &settings, trial.conditions, &lines)?;
    let mut callee = Peer::new(Role::Callee, &settings, trial.conditions, &lines)?;
    let mut dice = Dice::new(trial.signaling_loss, trial.conditions.seed);
    let mut connected_after = None;
    let mut end: Option<tokio::time::Instant> = None;
    let mut losses = 0;
    loop {
        let over = async {
            match end {
                Some(end) => tokio::time::sleep_until(end).await,
                None => std::future::pending().await,
            }
        };
        let (event, from, to) = tokio::select! {
            () = over => break,
            Some(event) = caller.events.recv() => (event, &mut caller.state, &callee.call),
            Some(event) = callee.events.recv() => (event, &mut callee.state, &caller.call),
            else => break,
        };
        match event {
            CallEvent::Signaling(data) => {
                if !dice.loses() {
                    to.receive_signaling(data).await?;
                }
            }
            CallEvent::State(State::Failed) => break,
            CallEvent::State(state) => {
                losses += usize::from(state == State::Reconnecting);
                *from = state;
                let connected = [caller.state, callee.state] == [State::Connected; 2];
                if connected && connected_after.is_none() {
                    connected_after = Some(start.elapsed());
                    end = Some(tokio::time::Instant::now() + trial.talk);
                }
            }
            CallEvent::PeerMedia(_) => {}
        }
    }
    Ok(Report {
        connected_after,
        losses,
        relayed: relay.map(|relay| relay.passed()),
        caller: caller.stop().await?,
        callee: callee.stop().await?,
    })
}

struct Peer {
    call: Call,
    events: mpsc::UnboundedReceiver<CallEvent>,
    state: State,
    incoming: Line,
}

impl Peer {
    /// `lines` are the caller's and the callee's to the other.
    fn new(
        role: Role,
        settings: &Settings,
        conditions: Conditions,
        lines: &[Line; 2],
    ) -> Result<Self> {
        let (outgoing, incoming) = match role {
            Role::Caller => (&lines[0], &lines[1]),
            Role::Callee => (&lines[1], &lines[0]),
        };
        let ports = Ports {
            microphone: Box::new(Mouth {
                sample: 0,
                line: outgoing.clone(),
            }),
            speaker: Box::new(Ear {
                quiet: 0,
                line: incoming.clone(),
            }),
            interfaces: Box::new(Loopback),
            conditions: Conditions {
                // Not the same packets on both sides.
                seed: conditions.seed ^ u64::from(role == Role::Caller),
                ..conditions
            },
            // It has none to remove, and is measured by its syllables.
            #[cfg(feature = "audio-processing")]
            cleaning: None,
        };
        // Both sides are here: the key protects nothing.
        let key = CallKey::new(&[1; KEY_LEN], role)?;
        let (call, events) = Call::start(&key, settings, ports)?;
        Ok(Self {
            call,
            events,
            state: State::Connecting,
            incoming: incoming.clone(),
        })
    }

    async fn stop(self) -> Result<Experience> {
        let statistics = self.call.stop().await?;
        let mut delays = std::mem::take(&mut lock(&self.incoming).delays);
        delays.sort_unstable();
        Ok(Experience {
            syllables: delays.len(),
            delay: delays.get(delays.len() / 2).copied(),
            statistics,
        })
    }
}

/// This device and nothing else.
struct Loopback;

impl Interfaces for Loopback {
    fn addresses(&mut self) -> Vec<IpAddr> {
        vec![Ipv4Addr::LOCALHOST.into()]
    }
}

/// From one side's mouth to the other's ear.
type Line = Arc<Mutex<Syllables>>;

#[derive(Debug, Default)]
struct Syllables {
    /// When the last one was said.
    said: Option<Instant>,
    /// How long those that were heard took.
    delays: Vec<Duration>,
}

fn lock(line: &Line) -> MutexGuard<'_, Syllables> {
    line.lock().unwrap_or_else(PoisonError::into_inner)
}

fn samples(count: usize) -> Duration {
    Duration::from_secs(count as u64) / SAMPLE_RATE
}

/// Says a syllable, is silent as long, and so on.
struct Mouth {
    sample: usize,
    line: Line,
}

impl Microphone for Mouth {
    fn record(&mut self, frame: &mut [i16; FRAME_LEN]) {
        // A frame is what was said until now.
        let start = clock::now().checked_sub(samples(FRAME_LEN));
        for (i, sample) in frame.iter_mut().enumerate() {
            let position = self.sample % (2 * SYLLABLE);
            if position == 0 {
                lock(&self.line).said = start.map(|start| start + samples(i));
            }
            *sample = if position < SYLLABLE {
                voice(position)
            } else {
                0
            };
            self.sample += 1;
        }
    }
}

/// Something like a voice, with a pitch that moves: the codec takes a steady one for music,
/// and only speech is protected against loss.
fn voice(n: usize) -> i16 {
    let turns = |frequency: f64| {
        (n as f64 * frequency / f64::from(SAMPLE_RATE)).fract() * std::f64::consts::TAU
    };
    let pitch = turns(140.0) + turns(2.0).sin() * 7.5;
    let buzz: f64 = (1..=20_u8)
        .map(f64::from)
        .map(|harmonic| (pitch * harmonic).sin() / harmonic)
        .sum();
    (buzz * 5000.0) as i16
}

/// Notes when a syllable starts.
struct Ear {
    /// For how many samples nothing was heard.
    quiet: usize,
    line: Line,
}

impl Speaker for Ear {
    fn play(&mut self, frame: &[i16; FRAME_LEN]) {
        let now = clock::now();
        for (i, sample) in frame.iter().enumerate() {
            if sample.unsigned_abs() < LOUD {
                self.quiet += 1;
                continue;
            }
            if self.quiet >= SILENCE {
                let mut line = lock(&self.line);
                let heard = now + samples(i);
                let delay = line
                    .said
                    .and_then(|said| heard.checked_duration_since(said));
                line.delays.extend(delay.filter(|delay| *delay < MAX_DELAY));
            }
            self.quiet = 0;
        }
    }
}
