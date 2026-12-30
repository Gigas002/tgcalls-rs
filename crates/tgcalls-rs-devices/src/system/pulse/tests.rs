use std::io::{BufReader, Read, Write};
use std::os::unix::net::UnixListener;

use pulseaudio::protocol::{self, Command, MAX_VERSION, PulseError, SinkInfo, SourceInfo};
use tgcalls_rs_app::FRAME_LEN;
use tgcalls_rs_app::call::{Microphone, Speaker};
use tokio::sync::mpsc;

use super::*;
use crate::{Player, Recorder};

const CHANNEL: u32 = 7;

/// What a client did.
#[derive(Debug)]
enum Seen {
    Asked(Box<Command>),
    Played(Vec<i16>),
    Left,
}

/// A sound server that has two speakers and a microphone, and plays 0, 1, 2, ... into it.
struct Server {
    pulse: Pulse,
    seen: mpsc::UnboundedReceiver<Seen>,
    _folder: tempfile::TempDir,
}

impl Server {
    fn start() -> Self {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("native");
        let listener = UnixListener::bind(&path).unwrap();
        let (told, seen) = mpsc::unbounded_channel();
        std::thread::spawn(move || {
            for client in listener.incoming() {
                // The client is gone when this fails.
                let _ = serve(client.unwrap(), &told);
                let _ = told.send(Seen::Left);
            }
        });
        Self {
            pulse: Pulse { socket: Some(path) },
            seen,
            _folder: folder,
        }
    }

    async fn seen(&mut self) -> Seen {
        self.seen.recv().await.unwrap()
    }

    /// Waits until the client has closed its connection.
    async fn left(&mut self) {
        while !matches!(self.seen().await, Seen::Left) {}
    }
}

fn serve(
    client: UnixStream,
    told: &mpsc::UnboundedSender<Seen>,
) -> std::result::Result<(), protocol::ProtocolError> {
    let mut output = client.try_clone()?;
    let mut input = BufReader::new(client);
    loop {
        let descriptor = protocol::read_descriptor(&mut input)?;
        let mut message = vec![0; descriptor.length as usize];
        input.read_exact(&mut message)?;
        if descriptor.channel == CHANNEL {
            let (samples, _) = message.as_chunks();
            let samples = samples.iter().copied().map(i16::from_le_bytes).collect();
            let _ = told.send(Seen::Played(samples));
            continue;
        }
        let (seq, command) = Command::read_tag_prefixed(&mut &message[..], MAX_VERSION)?;
        answer_to(&command, seq, &mut output)?;
        let _ = told.send(Seen::Asked(command.into()));
    }
}

fn answer_to(
    command: &Command,
    seq: u32,
    output: &mut impl Write,
) -> std::result::Result<(), protocol::ProtocolError> {
    let sink = |name: &str, description: Option<&str>| SinkInfo {
        name: CString::new(name).unwrap(),
        description: description.map(|text| CString::new(text).unwrap()),
        ..SinkInfo::new_dummy(1)
    };
    let source = |name: &str, monitor_of_sink_index| SourceInfo {
        name: CString::new(name).unwrap(),
        sample_spec: spec(),
        channel_map: ChannelMap::mono(),
        monitor_of_sink_index,
        ..SourceInfo::default()
    };
    macro_rules! reply {
        ($reply:expr) => {
            protocol::write_reply_message(output, seq, &$reply, MAX_VERSION)
        };
    }
    match command {
        Command::Auth(_) => reply!(protocol::AuthReply {
            version: MAX_VERSION,
            use_memfd: false,
            use_shm: false,
        }),
        Command::SetClientName(_) => reply!(protocol::SetClientNameReply { client_id: 1 }),
        Command::GetServerInfo => reply!(ServerInfo {
            sample_spec: spec(),
            channel_map: ChannelMap::mono(),
            default_sink_name: Some(c"headset".into()),
            default_source_name: Some(c"mic".into()),
            ..ServerInfo::default()
        }),
        Command::GetSinkInfoList => {
            reply!(vec![
                sink("speakers", Some("Built\x1bin")),
                sink("headset", None)
            ])
        }
        Command::GetSourceInfoList => {
            reply!(vec![
                source("speakers.monitor", Some(1)),
                source("mic", None)
            ])
        }
        Command::CreatePlaybackStream(params) if params.sink_name.as_deref() == Some(c"gone") => {
            protocol::write_error(output, seq, &PulseError::NoEntity)
        }
        Command::CreatePlaybackStream(_) => reply!(protocol::CreatePlaybackStreamReply {
            channel: CHANNEL,
            requested_bytes: bytes(2 * PIECE),
            sample_spec: spec(),
            channel_map: ChannelMap::mono(),
            ..protocol::CreatePlaybackStreamReply::default()
        }),
        Command::CreateRecordStream(_) => {
            reply!(protocol::CreateRecordStreamReply {
                channel: CHANNEL,
                sample_spec: spec(),
                channel_map: ChannelMap::mono(),
                ..protocol::CreateRecordStreamReply::default()
            })?;
            let sound: Vec<u8> = (0..4 * PIECE as i16).flat_map(i16::to_le_bytes).collect();
            for piece in sound.chunks(bytes(PIECE) as usize) {
                protocol::write_memblock(output, CHANNEL, piece, 0)?;
            }
            Ok(())
        }
        _ => protocol::write_ack_message(output, seq),
    }
}

#[tokio::test]
async fn speakers_are_listed_with_the_default_one() {
    let server = Server::start();
    let speakers = server.pulse.devices(Direction::Play).await.unwrap();
    let device = |id: &str, name: &str, is_default| Device {
        id: id.into(),
        name: name.into(),
        is_default,
    };
    assert_eq!(
        speakers,
        [
            device("speakers", "Built in", false),
            device("headset", "headset", true),
        ]
    );
}

#[tokio::test]
async fn what_a_speaker_plays_is_no_microphone() {
    let server = Server::start();
    let microphones = server.pulse.devices(Direction::Record).await.unwrap();
    let ids: Vec<_> = microphones.iter().map(|device| &device.id[..]).collect();
    assert_eq!(ids, ["mic"]);
    assert!(microphones[0].is_default);
}

#[tokio::test]
async fn a_call_is_heard_on_the_chosen_speaker() {
    let mut server = Server::start();
    let cushion = Cushion::default();
    let mut player = Player(cushion.clone());
    for first in [0, FRAME_LEN] {
        player.play(&std::array::from_fn(|at| (first + at) as i16));
    }
    let pulse = std::mem::take(&mut server.pulse);
    let (opened, open) = tokio::sync::oneshot::channel();
    let running = tokio::spawn(async move {
        let opened = || opened.send(()).unwrap();
        pulse
            .run(Direction::Play, Some("headset"), cushion, opened)
            .await
    });
    open.await.unwrap();
    let mut asked = None;
    let played = loop {
        match server.seen().await {
            Seen::Asked(command) => {
                if let Command::CreatePlaybackStream(params) = *command {
                    asked = Some(params);
                }
            }
            Seen::Played(samples) => break samples,
            Seen::Left => panic!("it wasn't told to"),
        }
    };
    let asked = asked.unwrap();
    assert_eq!(asked.sink_name.as_deref(), Some(c"headset"));
    assert_eq!(asked.sample_spec, spec());
    assert_eq!(asked.buffer_attr.target_length, bytes(LATENCY));
    let wanted: Vec<i16> = (0..2 * PIECE as i16).collect();
    assert_eq!(played, wanted);
    running.abort();
    server.left().await;
}

#[tokio::test]
async fn a_microphone_is_heard_in_the_call() {
    let mut server = Server::start();
    let cushion = Cushion::default();
    let mut recorder = Recorder(cushion.clone());
    let pulse = std::mem::take(&mut server.pulse);
    let all_of_it = async {
        while cushion.visits() < 4 {
            tokio::task::yield_now().await;
        }
    };
    tokio::select! {
        error = pulse.run(Direction::Record, None, cushion.clone(), || {}) => panic!("{error}"),
        () = all_of_it => {}
    }
    let mut frame = [0; FRAME_LEN];
    recorder.record(&mut frame);
    assert_eq!(frame, std::array::from_fn(|at| at as i16));
    let asked = loop {
        if let Seen::Asked(command) = server.seen().await
            && let Command::CreateRecordStream(params) = *command
        {
            break params;
        }
    };
    assert_eq!(asked.source_name.as_deref(), Some(DEFAULT_SOURCE));
    assert_eq!(asked.buffer_attr.fragment_size, bytes(PIECE));
    server.left().await;
}

#[tokio::test]
async fn a_speaker_that_is_gone_is_an_error() {
    let server = Server::start();
    let opened = || panic!("it can't be open");
    let run = server
        .pulse
        .run(Direction::Play, Some("gone"), Cushion::default(), opened);
    assert!(matches!(run.await, Error::System { .. }));
}

#[tokio::test]
async fn nothing_is_left_of_a_connection() {
    let mut server = Server::start();
    let connection = server.pulse.connect().await.unwrap();
    // Its thread has nothing to do any more while others are at work, and falls asleep.
    let another = Server::start();
    for _ in 0..10 {
        another.pulse.devices(Direction::Play).await.unwrap();
    }
    drop(connection);
    server.left().await;
}

#[tokio::test]
async fn no_sound_server_is_an_error() {
    let folder = tempfile::tempdir().unwrap();
    let pulse = Pulse {
        socket: Some(folder.path().join("nothing")),
    };
    let error = pulse.devices(Direction::Play).await.unwrap_err();
    // It says why.
    assert!(error.to_string().contains("No such file"), "{error}");
}

#[tokio::test(start_paused = true)]
async fn a_device_that_comes_no_more_is_noticed() {
    let cushion = Cushion::default();
    let start = tokio::time::Instant::now();
    let device = async {
        for _ in 0..50 {
            tokio::time::sleep(Duration::from_millis(100)).await;
            cushion.to_play(&mut [0; 10]);
        }
        std::future::pending().await
    };
    tokio::select! {
        () = silent(&cushion) => {}
        () = device => {}
    }
    let lived = start.elapsed();
    assert!(lived >= Duration::from_secs(5), "{lived:?}");
    assert!(lived <= Duration::from_secs(5) + 2 * SILENCE, "{lived:?}");
}

#[test]
fn an_odd_byte_isnt_filled() {
    let cushion = Cushion::default();
    let mut bytes = [1; 5];
    assert_eq!(fill(&cushion, &mut bytes), 4);
    assert_eq!(bytes, [0, 0, 0, 0, 1]);
}
