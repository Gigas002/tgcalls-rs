//! PulseAudio's protocol, which PipeWire speaks too: the devices of a Linux desktop.

use std::ffi::CString;
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::Duration;
use std::{fs, io};

use pulseaudio::protocol::stream::{BufferAttr, StreamFlags};
use pulseaudio::protocol::{
    ChannelMap, DEFAULT_SINK, DEFAULT_SOURCE, PlaybackStreamParams, Prop, Props,
    RecordStreamParams, SampleFormat, SampleSpec, ServerInfo,
};
use pulseaudio::{AsPlaybackSource, Client, ClientError};
use tgcalls_rs_app::SAMPLE_RATE;

use super::System;
use crate::cushion::Cushion;
use crate::device::{Device, Direction};
use crate::{Error, Result};

#[cfg(test)]
mod tests;

const SAMPLE_LEN: usize = size_of::<i16>();
/// The samples of the pieces in which a device hands over what it recorded, or asks for more:
/// 10 ms.
const PIECE: u32 = SAMPLE_RATE / 100;
/// How much sound the server and the device may hold together before it is heard: 40 ms.
const LATENCY: u32 = 4 * PIECE;
/// How long the server may take to answer.
const PATIENCE: Duration = Duration::from_secs(5);
/// A device that hasn't come for sound or brought any for this long is gone. The server may
/// end a stream without a word that reaches us.
const SILENCE: Duration = Duration::from_secs(2);

/// The sound server of the user's session.
#[derive(Debug, Default)]
pub(crate) struct Pulse {
    /// Where it listens, if not where the environment says.
    socket: Option<PathBuf>,
}

/// A connection to it.
struct Connection {
    client: Client,
    socket: UnixStream,
}

impl Pulse {
    async fn connect(&self) -> Result<Connection> {
        let here = self.socket.clone();
        let connecting = tokio::task::spawn_blocking(move || {
            let (socket, cookie) = match here {
                Some(socket) => (Some(socket), None),
                None => (
                    pulseaudio::socket_path_from_env(),
                    pulseaudio::cookie_path_from_env(),
                ),
            };
            let socket = UnixStream::connect(socket.ok_or(ClientError::ServerUnavailable)?)?;
            socket.set_read_timeout(Some(PATIENCE))?;
            let cookie = cookie.and_then(|path| fs::read(path).ok());
            let client = Client::new_unix(program(), socket.try_clone()?, cookie)?;
            Ok(Connection { client, socket })
        });
        answer(async { connecting.await.map_err(io::Error::from)? }).await
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        // The client's thread would wait for the server's next word otherwise.
        let _ = self.socket.shutdown(Shutdown::Both);
    }
}

/// What the server answers, if it does in time.
async fn answer<T>(asked: impl Future<Output = pulseaudio::Result<T>>) -> Result<T> {
    let failed = |reason: String| Error::System { reason };
    match tokio::time::timeout(PATIENCE, asked).await {
        Ok(answered) => answered.map_err(|e| {
            let cause = std::error::Error::source(&e).map(|cause| format!(": {cause}"));
            failed(format!("{e}{}", cause.unwrap_or_default()))
        }),
        Err(_) => Err(failed("it doesn't answer".into())),
    }
}

/// What the user sees in the system's volume control.
fn program() -> CString {
    let path = std::env::current_exe().unwrap_or_default();
    let name = path.file_stem().unwrap_or_default().to_string_lossy();
    match CString::new(name.as_bytes()) {
        Ok(name) if !name.is_empty() => name,
        _ => c"tgcalls-rs".into(),
    }
}

impl System for Pulse {
    async fn devices(&self, direction: Direction) -> Result<Vec<Device>> {
        let connection = self.connect().await?;
        let client = &connection.client;
        let ServerInfo {
            default_sink_name,
            default_source_name,
            ..
        } = answer(client.server_info()).await?;
        let device = |id: CString, name: Option<CString>, default: &Option<CString>| Device {
            is_default: default.as_ref() == Some(&id),
            // A headset says itself what it is called.
            name: text(name.as_ref().unwrap_or(&id)).replace(char::is_control, " "),
            id: text(&id),
        };
        Ok(match direction {
            Direction::Play => answer(client.list_sinks())
                .await?
                .into_iter()
                .map(|sink| device(sink.name, sink.description, &default_sink_name))
                .collect(),
            Direction::Record => answer(client.list_sources())
                .await?
                .into_iter()
                // What a speaker plays can be recorded as well, but not as a microphone.
                .filter(|source| source.monitor_of_sink_index.is_none())
                .map(|source| device(source.name, source.description, &default_source_name))
                .collect(),
        })
    }

    async fn run(
        &self,
        direction: Direction,
        id: Option<&str>,
        cushion: Cushion,
        opened: impl FnOnce() + Send,
    ) -> Error {
        let run = async {
            let connection = self.connect().await?;
            let client = &connection.client;
            let id = id
                .map(CString::new)
                .transpose()
                .map_err(|_| Error::System {
                    reason: "no device has such an id".into(),
                })?;
            match direction {
                Direction::Record => {
                    let sink = {
                        let cushion = cushion.clone();
                        move |bytes: &[u8]| {
                            let (samples, _) = bytes.as_chunks::<SAMPLE_LEN>();
                            cushion.recorded(samples.iter().copied().map(i16::from_le_bytes));
                        }
                    };
                    let stream = client.create_record_stream(recording(id), sink);
                    let _stream = answer(stream).await?;
                    opened();
                    silent(&cushion).await;
                }
                Direction::Play => {
                    let source = {
                        let cushion = cushion.clone();
                        move |bytes: &mut [u8]| fill(&cushion, bytes)
                    };
                    let source = source.as_playback_source();
                    let stream = client.create_playback_stream(playing(id), source);
                    let _stream = answer(stream).await?;
                    opened();
                    silent(&cushion).await;
                }
            }
            Err(Error::Stopped)
        };
        match run.await {
            Err(error) => error,
            Ok(never) => never,
        }
    }
}

/// Plays into what the server asked for. It takes whole samples only.
fn fill(cushion: &Cushion, bytes: &mut [u8]) -> usize {
    let (chunks, _) = bytes.as_chunks_mut::<SAMPLE_LEN>();
    let mut samples = vec![0; chunks.len()];
    cushion.to_play(&mut samples);
    for (chunk, sample) in chunks.iter_mut().zip(&samples) {
        *chunk = sample.to_le_bytes();
    }
    samples.len() * SAMPLE_LEN
}

/// Waits until the device doesn't come any more.
async fn silent(cushion: &Cushion) {
    let mut seen = cushion.visits();
    loop {
        tokio::time::sleep(SILENCE).await;
        let now = cushion.visits();
        if now == seen {
            return;
        }
        seen = now;
    }
}

fn spec() -> SampleSpec {
    SampleSpec {
        format: SampleFormat::S16Le,
        channels: 1,
        sample_rate: SAMPLE_RATE,
    }
}

fn bytes(samples: u32) -> u32 {
    samples * SAMPLE_LEN as u32
}

/// So that the system can lower music during a call, and take the headset's microphone.
fn call() -> Props {
    let mut props = Props::new();
    props.set(Prop::MediaRole, c"phone");
    props.set(Prop::MediaName, c"Call");
    props
}

fn recording(id: Option<CString>) -> RecordStreamParams {
    RecordStreamParams {
        sample_spec: spec(),
        channel_map: ChannelMap::mono(),
        source_name: Some(id.unwrap_or_else(|| DEFAULT_SOURCE.into())),
        buffer_attr: BufferAttr {
            max_length: u32::MAX,
            fragment_size: bytes(PIECE),
            ..BufferAttr::default()
        },
        flags: StreamFlags {
            adjust_latency: true,
            ..StreamFlags::default()
        },
        props: call(),
        ..RecordStreamParams::default()
    }
}

fn playing(id: Option<CString>) -> PlaybackStreamParams {
    PlaybackStreamParams {
        sample_spec: spec(),
        channel_map: ChannelMap::mono(),
        sink_name: Some(id.unwrap_or_else(|| DEFAULT_SINK.into())),
        buffer_attr: BufferAttr {
            max_length: u32::MAX,
            target_length: bytes(LATENCY),
            pre_buffering: u32::MAX,
            minimum_request_length: bytes(PIECE),
            ..BufferAttr::default()
        },
        flags: StreamFlags {
            adjust_latency: true,
            ..StreamFlags::default()
        },
        props: call(),
        ..PlaybackStreamParams::default()
    }
}

fn text(name: &CString) -> String {
    name.to_string_lossy().into_owned()
}
