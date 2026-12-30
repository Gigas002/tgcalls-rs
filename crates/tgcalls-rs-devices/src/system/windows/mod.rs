//! WASAPI: the devices of Windows, from Windows 10 version 1607 on.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::thread;

use tgcalls_rs_app::SAMPLE_RATE;
use tokio::sync::oneshot;
use wasapi::{
    AudioClient, AudioClientProperties, DeviceEnumerator, Role, SampleType, StreamCategory,
    StreamMode, WasapiError, WaveFormat,
};

use super::System;
use crate::cushion::{Cushion, SAMPLE_LEN};
use crate::device::{Device, Direction};
use crate::{Error, Result};

type WasapiResult<T> = std::result::Result<T, WasapiError>;

/// A device that hasn't come for sound or brought any for this long is gone.
const SILENCE_MS: u32 = 2000;

/// The sound system of Windows.
#[derive(Debug, Default)]
pub(crate) struct Wasapi {}

impl System for Wasapi {
    async fn devices(&self, direction: Direction) -> Result<Vec<Device>> {
        // It may take a while.
        match tokio::task::spawn_blocking(move || list(direction)).await {
            Ok(devices) => Ok(devices?),
            Err(_) => Err(Error::Stopped),
        }
    }

    async fn run(
        &self,
        direction: Direction,
        id: Option<&str>,
        cushion: Cushion,
        opened: impl FnOnce() + Send,
    ) -> Error {
        let (starts, started) = oneshot::channel();
        let (ends, ended) = oneshot::channel();
        let id = id.map(str::to_owned);
        let wanted = Wanted(Arc::new(AtomicBool::new(true)));
        let still = Arc::clone(&wanted.0);
        // What Windows gives out for a stream has to stay on its thread.
        let thread = thread::Builder::new().name("sound".into()).spawn(move || {
            let done = stream(direction, id.as_deref(), &cushion, starts, &still);
            let _ = ends.send(done.err().map_or(Error::Stopped, Error::from));
        });
        if let Err(e) = thread {
            return Error::System {
                reason: e.to_string(),
            };
        }
        if started.await.is_ok() {
            opened();
        }
        ended.await.unwrap_or(Error::Stopped)
    }
}

/// Tells a stream's thread to end when nobody waits for it any more.
struct Wanted(Arc<AtomicBool>);

impl Drop for Wanted {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Relaxed);
    }
}

impl From<WasapiError> for Error {
    fn from(error: WasapiError) -> Self {
        match error {
            WasapiError::EventTimeout => Self::Stopped,
            error => Self::System {
                reason: error.to_string(),
            },
        }
    }
}

/// Windows' objects live in an apartment, which this opens once for the whole process.
fn open_apartment() -> WasapiResult<()> {
    static OPEN: OnceLock<windows_core::Result<()>> = OnceLock::new();
    Ok(OPEN.get_or_init(windows_core::init_mta).clone()?)
}

fn way(direction: Direction) -> wasapi::Direction {
    match direction {
        Direction::Record => wasapi::Direction::Capture,
        Direction::Play => wasapi::Direction::Render,
    }
}

fn list(direction: Direction) -> WasapiResult<Vec<Device>> {
    open_apartment()?;
    let enumerator = DeviceEnumerator::new()?;
    // There is none without any devices.
    let default = enumerator
        .get_default_device_for_role(way(direction), Role::Communications)
        .and_then(|device| device.get_id())
        .ok();
    let devices = enumerator.get_device_collection(way(direction))?;
    let mut list = Vec::new();
    for device in &devices {
        let device = device?;
        let id = device.get_id()?;
        list.push(Device {
            is_default: default.as_ref() == Some(&id),
            // A headset says itself what it is called.
            name: device.get_friendlyname()?.replace(char::is_control, " "),
            id,
        });
    }
    Ok(list)
}

/// Moves sound until it isn't wanted any more.
fn stream(
    direction: Direction,
    id: Option<&str>,
    cushion: &Cushion,
    opened: oneshot::Sender<()>,
    wanted: &AtomicBool,
) -> WasapiResult<()> {
    open_apartment()?;
    let mut client = match id {
        Some(id) => DeviceEnumerator::new()?
            .get_device(id)?
            .get_iaudioclient()?,
        // Windows moves this one along when the user sets another default device.
        None => AudioClient::new_default_device_client(way(direction)).join()?,
    };
    // Windows lowers other sound during a call.
    let call = AudioClientProperties::new().set_category(StreamCategory::Communications);
    client.set_properties(call)?;
    let format = WaveFormat::new(16, 16, SampleType::Int, SAMPLE_RATE as usize, 1, None);
    let mode = StreamMode::EventsShared {
        autoconvert: true,
        // The shortest one there is.
        buffer_duration_hns: 0,
    };
    client.initialize_client(&format, way(direction), mode, None)?;
    let ready = client.set_get_eventhandle()?;
    let mut bytes = Vec::new();
    match direction {
        Direction::Record => {
            let capture = client.get_audiocaptureclient()?;
            client.start_stream()?;
            let _ = opened.send(());
            while wanted.load(Ordering::Relaxed) {
                ready.wait_for_event(SILENCE_MS)?;
                while let Some(samples @ 1..) = capture.get_next_packet_size()? {
                    bytes.resize(samples as usize * SAMPLE_LEN, 0);
                    let (samples, _) = capture.read_from_device(&mut bytes)?;
                    cushion.recorded_bytes(&bytes[..samples as usize * SAMPLE_LEN]);
                }
            }
        }
        Direction::Play => {
            let render = client.get_audiorenderclient()?;
            let mut fill = || {
                let samples = client.get_available_space_in_frames()?;
                bytes.resize(samples as usize * SAMPLE_LEN, 0);
                cushion.bytes_to_play(&mut bytes);
                render.write_to_device(&bytes, None)
            };
            fill()?;
            client.start_stream()?;
            let _ = opened.send(());
            while wanted.load(Ordering::Relaxed) {
                ready.wait_for_event(SILENCE_MS)?;
                fill()?;
            }
        }
    }
    client.stop_stream()
}
