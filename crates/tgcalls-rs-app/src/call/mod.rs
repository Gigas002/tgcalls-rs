//! A private call that runs: the protocol of [`tgcalls_rs_core::Call`] with real sockets, a
//! real clock, a microphone and a speaker.

use std::time::{Duration, Instant};

use tgcalls_rs_core::audio::FRAME_LEN;
#[cfg(feature = "audio-processing")]
use tgcalls_rs_core::audio::cleaning::{Cleaner, Cleaning};
use tgcalls_rs_core::audio::jitter::JitterStats;
use tgcalls_rs_core::call::{Event, Output, Settings, State};
use tgcalls_rs_core::key::CallKey;
use tgcalls_rs_core::signaling::MediaState;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use crate::network::{Arrival, Conditions, Interfaces, MAX_DATAGRAM, Sockets, SystemInterfaces};
use crate::{Error, Result, clock};

#[cfg(test)]
mod tests;

/// The length of a frame.
const FRAME: Duration = Duration::from_millis(20);
/// After a pause longer than this (a suspended device) the frames that were due are left out.
const MAX_BACKLOG: Duration = Duration::from_millis(200);
/// How often to look whether the device is in another network.
const NETWORK_CHECK: Duration = Duration::from_secs(2);
/// Commands that wait until the call gets to them. More make the caller wait.
const COMMANDS: usize = 64;

/// Where the sound to send comes from.
pub trait Microphone: Send {
    /// Fills in the next 20 ms. Called every 20 ms, and must not wait: what isn't there yet is
    /// silence.
    fn record(&mut self, frame: &mut [i16; FRAME_LEN]);
}

/// Where the peer's sound goes.
pub trait Speaker: Send {
    /// Takes the next 20 ms. Called every 20 ms, and must not wait.
    fn play(&mut self, frame: &[i16; FRAME_LEN]);
}

/// What a call needs from the outside.
pub struct Ports {
    /// The microphone.
    pub microphone: Box<dyn Microphone>,
    /// The speaker.
    pub speaker: Box<dyn Speaker>,
    /// The device's addresses.
    pub interfaces: Box<dyn Interfaces>,
    /// What the network does to what is sent, apart from what it does anyway.
    pub conditions: Conditions,
    /// What to do with the microphone's sound; nothing if the system does it already.
    #[cfg(feature = "audio-processing")]
    pub cleaning: Option<Cleaning>,
}

impl Ports {
    /// A microphone and a speaker, on this system's network.
    pub fn new(microphone: impl Microphone + 'static, speaker: impl Speaker + 'static) -> Self {
        Self {
            microphone: Box::new(microphone),
            speaker: Box::new(speaker),
            interfaces: Box::new(SystemInterfaces),
            conditions: Conditions::PERFECT,
            #[cfg(feature = "audio-processing")]
            cleaning: Some(Cleaning::default()),
        }
    }
}

/// What a running call has to say.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CallEvent {
    /// Send this to the peer with `phone.sendSignalingData`.
    Signaling(Vec<u8>),
    /// The connection changed. After [`State::Failed`] the call should be stopped.
    State(State),
    /// The peer changed what it sends.
    PeerMedia(MediaState),
}

/// What a call did, for `phone.saveCallDebug` and the curious.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Statistics {
    /// Packets sent and received.
    pub packets: (u64, u64),
    /// Bytes sent and received.
    pub bytes: (u64, u64),
    /// What the network did to the peer's sound.
    pub hearing: JitterStats,
}

#[derive(Debug)]
enum Command {
    Signaling(Vec<u8>),
    Muted(bool),
    LowBattery(bool),
}

/// A call in progress. Dropping it ends the call.
#[derive(Debug)]
pub struct Call {
    commands: mpsc::Sender<Command>,
    task: JoinHandle<Statistics>,
}

impl Call {
    /// Starts a call with the key both sides agreed on and what the server says of it; must be
    /// called in a tokio runtime. What the call has to say comes out of the receiver.
    ///
    /// # Errors
    ///
    /// [`Error::Call`] if it can't be set up.
    pub fn start(
        key: &CallKey,
        settings: &Settings,
        ports: Ports,
    ) -> Result<(Self, mpsc::UnboundedReceiver<CallEvent>)> {
        Self::start_checking(key, settings, ports, NETWORK_CHECK)
    }

    fn start_checking(
        key: &CallKey,
        settings: &Settings,
        ports: Ports,
        network_check: Duration,
    ) -> Result<(Self, mpsc::UnboundedReceiver<CallEvent>)> {
        let call = tgcalls_rs_core::Call::new(key, settings, clock::now())?;
        let (commands, inbox) = mpsc::channel(COMMANDS);
        // Not bounded, for a call can't wait: what it says is little, whoever sends it packets.
        let (events, receiver) = mpsc::unbounded_channel();
        let driver = Driver {
            call,
            #[cfg(feature = "audio-processing")]
            cleaner: ports.cleaning.map(Cleaner::new),
            sockets: Sockets::new(ports.conditions),
            ports,
            network_check,
            events,
            statistics: Statistics::default(),
        };
        let task = tokio::spawn(driver.run(inbox));
        Ok((Self { commands, task }, receiver))
    }

    /// Takes the content of an `updatePhoneCallSignalingData`.
    ///
    /// # Errors
    ///
    /// [`Error::Over`] if the call has ended.
    pub async fn receive_signaling(&self, data: Vec<u8>) -> Result<()> {
        self.command(Command::Signaling(data)).await
    }

    /// Turns the microphone off or on, and tells the peer.
    ///
    /// # Errors
    ///
    /// [`Error::Over`] if the call has ended.
    pub async fn set_muted(&self, muted: bool) -> Result<()> {
        self.command(Command::Muted(muted)).await
    }

    /// Tells the peer whether this device is running out of battery.
    ///
    /// # Errors
    ///
    /// [`Error::Over`] if the call has ended.
    pub async fn set_low_battery(&self, low_battery: bool) -> Result<()> {
        self.command(Command::LowBattery(low_battery)).await
    }

    async fn command(&self, command: Command) -> Result<()> {
        let sent = self.commands.send(command).await;
        sent.map_err(|_| Error::Over)
    }

    /// Ends the call and says what it did.
    ///
    /// # Errors
    ///
    /// [`Error::Over`] if it ended before, because a port panicked.
    pub async fn stop(self) -> Result<Statistics> {
        drop(self.commands);
        self.task.await.map_err(|_| Error::Over)
    }
}

/// The task that runs a call.
struct Driver {
    call: tgcalls_rs_core::Call,
    ports: Ports,
    #[cfg(feature = "audio-processing")]
    cleaner: Option<Cleaner>,
    network_check: Duration,
    events: mpsc::UnboundedSender<CallEvent>,
    sockets: Sockets,
    statistics: Statistics,
}

impl Driver {
    async fn run(mut self, mut inbox: mpsc::Receiver<Command>) -> Statistics {
        let mut buffer = vec![0; MAX_DATAGRAM];
        let mut next_frame = clock::now();
        let mut next_check = next_frame;
        let sleep = tokio::time::sleep(Duration::ZERO);
        tokio::pin!(sleep);
        loop {
            let now = clock::now();
            if now >= next_check {
                next_check = now + self.network_check;
                self.follow_network(now).await;
            }
            if now >= next_frame {
                next_frame += FRAME;
                if now > next_frame + MAX_BACKLOG {
                    next_frame = now + FRAME;
                }
                self.pass_sound(now);
            }
            let timeout = self.flush(now);
            let late = self.sockets.send_late(now).unwrap_or(timeout);
            let wake = timeout.min(late).min(next_frame).min(next_check);
            sleep.as_mut().reset(wake.into());
            tokio::select! {
                command = inbox.recv() => match command {
                    Some(command) => self.obey(command),
                    None => break,
                },
                arrival = self.sockets.receive(&mut buffer) => self.take(arrival),
                () = &mut sleep => {}
            }
            let now = clock::now();
            if now >= timeout {
                self.call.handle_timeout(now);
            }
        }
        self.statistics.hearing = self.call.hearing_stats();
        let now = clock::now();
        for packet in self.call.end(now) {
            self.sockets.send(now, packet);
        }
        self.statistics
    }

    fn take(&mut self, arrival: Arrival) {
        let now = clock::now();
        match arrival {
            Arrival::Packet(packet) => {
                self.statistics.packets.1 += 1;
                self.statistics.bytes.1 += packet.data.len() as u64;
                self.call.receive_packet(now, &packet);
            }
            Arrival::Disconnected { local, server } => self.call.disconnected(now, local, server),
        }
    }

    fn obey(&mut self, command: Command) {
        match command {
            Command::Signaling(data) => self.call.receive_signaling(clock::now(), &data),
            Command::Muted(muted) => self.call.set_muted(muted),
            Command::LowBattery(low_battery) => self.call.set_low_battery(low_battery),
        }
    }

    async fn follow_network(&mut self, now: Instant) {
        let addresses = self.ports.interfaces.addresses();
        let changes = self.sockets.update(&addresses).await;
        for address in changes.lost {
            self.call.remove_host(address);
        }
        for address in changes.new {
            if let Err(e) = self.call.add_host(now, address) {
                tracing::warn!("an address of this device is of no use: {e}");
            }
        }
    }

    fn pass_sound(&mut self, now: Instant) {
        let mut frame = [0; FRAME_LEN];
        self.ports.microphone.record(&mut frame);
        #[cfg(feature = "audio-processing")]
        if let Some(Err(e)) = self.cleaner.as_mut().map(|c| c.clean(&mut frame)) {
            tracing::warn!("20 ms of sound stay as they are: {e}");
        }
        if let Err(e) = self.call.send_audio(now, &frame) {
            tracing::warn!("20 ms of sound can't be sent: {e}");
        }
        let heard = self.call.receive_audio();
        #[cfg(feature = "audio-processing")]
        if let Some(Err(e)) = self.cleaner.as_mut().map(|c| c.play(&heard)) {
            tracing::warn!("20 ms of sound may come back as an echo: {e}");
        }
        self.ports.speaker.play(&heard);
    }

    /// Does what the call wants done, and returns when it has to be called again.
    fn flush(&mut self, now: Instant) -> Instant {
        loop {
            let event = match self.call.poll(now) {
                Output::Timeout(at) => return at,
                Output::Packet(packet) => {
                    self.statistics.packets.0 += 1;
                    self.statistics.bytes.0 += packet.data.len() as u64;
                    self.sockets.send(now, packet);
                    continue;
                }
                Output::Signaling(data) => CallEvent::Signaling(data),
                Output::Event(Event::State(state)) => CallEvent::State(state),
                Output::Event(Event::PeerMedia(media)) => CallEvent::PeerMedia(media),
            };
            // Whoever started the call may not want to hear from it.
            let _ = self.events.send(event);
        }
    }
}
