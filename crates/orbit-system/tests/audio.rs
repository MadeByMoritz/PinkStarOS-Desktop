// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Audio module against a mock sound server speaking the PulseAudio
//! native protocol, including server restarts.

mod common;

use std::{
    ffi::CString,
    io::BufReader,
    os::unix::net::{UnixListener, UnixStream},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread,
};

use common::*;
use orbit_system::{
    audio::{AudioConfig, Direction},
    Availability, System,
};
use pulseaudio::protocol::{self as pa, ChannelVolume, Command, SubscriptionEventFacility as Fac};

const V: u16 = pa::MAX_VERSION;

struct ServerState {
    sinks: Vec<pa::SinkInfo>,
    sources: Vec<pa::SourceInfo>,
    inputs: Vec<pa::SinkInputInfo>,
    default_sink: String,
}

fn initial() -> ServerState {
    let mut speakers = pa::SinkInfo::new_dummy(0);
    speakers.name = c"speakers".to_owned();
    speakers.description = Some(c"Speakers".to_owned());
    speakers.cvolume = ChannelVolume::norm(2);
    let mut hdmi = pa::SinkInfo::new_dummy(1);
    hdmi.name = c"hdmi".to_owned();
    hdmi.description = Some(c"HDMI".to_owned());
    hdmi.cvolume = ChannelVolume::norm(2);
    let mut mic = pa::SourceInfo {
        index: 2,
        name: c"mic".to_owned(),
        description: Some(c"Microphone".to_owned()),
        cvolume: ChannelVolume::norm(1),
        ..Default::default()
    };
    mic.sample_spec = speakers.sample_spec;
    mic.channel_map = speakers.channel_map;
    let monitor = pa::SourceInfo {
        index: 3,
        name: c"speakers.monitor".to_owned(),
        monitor_of_sink_index: Some(0),
        cvolume: ChannelVolume::norm(2),
        sample_spec: speakers.sample_spec,
        channel_map: speakers.channel_map,
        ..Default::default()
    };
    let mut props = pa::Props::new();
    props.set(pa::Prop::ApplicationName, c"Player");
    props.set(pa::Prop::ApplicationIconName, c"player");
    let input = pa::SinkInputInfo {
        index: 7,
        name: c"music".to_owned(),
        sink_index: 0,
        cvolume: ChannelVolume::norm(2),
        props,
        has_volume: true,
        volume_writable: true,
        sample_spec: speakers.sample_spec,
        channel_map: speakers.channel_map,
        ..Default::default()
    };
    ServerState {
        sinks: vec![speakers, hdmi],
        sources: vec![mic, monitor],
        inputs: vec![input],
        default_sink: "speakers".into(),
    }
}

struct MockServer {
    path: PathBuf,
    stop: Arc<AtomicBool>,
    clients: Arc<Mutex<Vec<UnixStream>>>,
    thread: Option<thread::JoinHandle<()>>,
}

fn event(w: &mut UnixStream, facility: Fac, index: u32) -> std::io::Result<()> {
    let ev = Command::SubscribeEvent(pa::SubscriptionEvent {
        event_facility: facility,
        event_type: pa::SubscriptionEventType::Changed,
        index: Some(index),
    });
    pa::write_command_message(w, u32::MAX, &ev, V).map_err(std::io::Error::other)
}

fn serve_client(stream: UnixStream, state: Arc<Mutex<ServerState>>) -> std::io::Result<()> {
    let mut w = stream.try_clone()?;
    let mut r = BufReader::new(stream);
    loop {
        let (seq, cmd) = pa::read_command_message(&mut r, V).map_err(std::io::Error::other)?;
        let mut st = state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let res = match cmd {
            Command::Auth(_) => pa::write_reply_message(
                &mut w,
                seq,
                &pa::AuthReply {
                    version: V,
                    ..Default::default()
                },
                V,
            ),
            Command::SetClientName(_) => {
                pa::write_reply_message(&mut w, seq, &pa::SetClientNameReply { client_id: 1 }, V)
            }
            Command::Subscribe(_) => pa::write_ack_message(&mut w, seq),
            Command::GetServerInfo => {
                let info = pa::ServerInfo {
                    server_name: Some(c"mock".to_owned()),
                    server_version: Some(c"1.0".to_owned()),
                    default_sink_name: CString::new(st.default_sink.clone()).ok(),
                    default_source_name: Some(c"mic".to_owned()),
                    sample_spec: st.sinks[0].sample_spec,
                    channel_map: st.sinks[0].channel_map,
                    ..Default::default()
                };
                pa::write_reply_message(&mut w, seq, &info, V)
            }
            Command::GetSinkInfoList => pa::write_reply_message(&mut w, seq, &st.sinks, V),
            Command::GetSourceInfoList => pa::write_reply_message(&mut w, seq, &st.sources, V),
            Command::GetSinkInputInfoList => pa::write_reply_message(&mut w, seq, &st.inputs, V),
            Command::GetSourceOutputInfoList => {
                pa::write_reply_message(&mut w, seq, &Vec::<pa::SourceOutputInfo>::new(), V)
            }
            Command::GetCardInfoList => {
                pa::write_reply_message(&mut w, seq, &Vec::<pa::CardInfo>::new(), V)
            }
            Command::SetSinkVolume(p) => {
                let i = p.device_index.unwrap_or(0);
                if let Some(s) = st.sinks.iter_mut().find(|s| s.index == i) {
                    s.cvolume = p.volume;
                }
                pa::write_ack_message(&mut w, seq).map_err(std::io::Error::other)?;
                event(&mut w, Fac::Sink, i).map_err(|e| pa::ProtocolError::Invalid(e.to_string()))
            }
            Command::SetSinkMute(p) => {
                let i = p.device_index.unwrap_or(0);
                if let Some(s) = st.sinks.iter_mut().find(|s| s.index == i) {
                    s.muted = p.mute;
                }
                pa::write_ack_message(&mut w, seq).map_err(std::io::Error::other)?;
                event(&mut w, Fac::Sink, i).map_err(|e| pa::ProtocolError::Invalid(e.to_string()))
            }
            Command::SetSinkInputVolume(p) => {
                if let Some(s) = st.inputs.iter_mut().find(|s| s.index == p.index) {
                    s.cvolume = p.volume;
                }
                pa::write_ack_message(&mut w, seq).map_err(std::io::Error::other)?;
                event(&mut w, Fac::SinkInput, p.index)
                    .map_err(|e| pa::ProtocolError::Invalid(e.to_string()))
            }
            Command::SetDefaultSink(name) => {
                st.default_sink = name.to_string_lossy().into_owned();
                pa::write_ack_message(&mut w, seq).map_err(std::io::Error::other)?;
                event(&mut w, Fac::Server, 0).map_err(|e| pa::ProtocolError::Invalid(e.to_string()))
            }
            _ => pa::write_error(&mut w, seq, &pa::PulseError::NotImplemented),
        };
        res.map_err(std::io::Error::other)?;
    }
}

impl MockServer {
    fn start(path: &Path, state: Arc<Mutex<ServerState>>) -> Self {
        let _ = std::fs::remove_file(path);
        let listener = UnixListener::bind(path).unwrap_or_else(|e| panic!("bind: {e}"));
        let stop = Arc::new(AtomicBool::new(false));
        let clients: Arc<Mutex<Vec<UnixStream>>> = Arc::default();
        let (s, c) = (stop.clone(), clients.clone());
        let thread = thread::spawn(move || {
            for stream in listener.incoming() {
                if s.load(Ordering::SeqCst) {
                    break;
                }
                let Ok(stream) = stream else { continue };
                if let Ok(clone) = stream.try_clone() {
                    c.lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .push(clone);
                }
                let st = state.clone();
                thread::spawn(move || {
                    let _ = serve_client(stream, st);
                });
            }
        });
        Self {
            path: path.to_owned(),
            stop,
            clients,
            thread: Some(thread),
        }
    }
}

impl Drop for MockServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        for c in self
            .clients
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .drain(..)
        {
            let _ = c.shutdown(std::net::Shutdown::Both);
        }
        // Wakes the accept loop so it sees the stop flag.
        let _ = UnixStream::connect(&self.path);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        let _ = std::fs::remove_file(&self.path);
    }
}

#[test]
fn audio_devices_volume_and_restart() {
    init_log();
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let socket = dir.path().join("pulse").join("native");
    let state = Arc::new(Mutex::new(initial()));
    // The server is not there yet: the module waits for the socket.
    let (sys, rx) = System::start(orbit_system::Config {
        audio: Some(AudioConfig {
            socket: socket.clone(),
            cookie: None,
        }),
        ..no_bus_config()
    })
    .unwrap_or_else(|e| panic!("{e}"));
    let audio = sys.audio();
    assert_eq!(audio.state().available, Availability::Unavailable);

    std::fs::create_dir_all(dir.path().join("pulse")).unwrap_or_else(|e| panic!("{e}"));
    let server = MockServer::start(&socket, state.clone());
    wait_until(&rx, "audio available", || {
        audio.state().available.is_available()
    });
    let s = audio.state();
    assert_eq!(s.server, "mock 1.0");
    assert_eq!(s.sinks.len(), 2);
    assert_eq!(s.sources.len(), 1, "monitor sources are hidden");
    assert_eq!(s.output().map(|d| d.description.as_str()), Some("Speakers"));
    assert_eq!(s.input().map(|d| d.name.as_str()), Some("mic"));
    assert_eq!(s.playback.len(), 1);
    assert_eq!(s.playback[0].app_name, "Player");
    assert_eq!(s.playback[0].icon_name, "player");

    assert_eq!(action_result(&rx, audio.set_output_volume(0.5)), Ok(()));
    wait_until(&rx, "volume", || {
        audio
            .state()
            .output()
            .is_some_and(|d| (d.volume - 0.5).abs() < 0.001)
    });
    assert_eq!(action_result(&rx, audio.set_output_mute(true)), Ok(()));
    wait_until(&rx, "mute", || {
        audio.state().output().is_some_and(|d| d.muted)
    });
    assert_eq!(
        action_result(&rx, audio.set_stream_volume(Direction::Output, 7, 0.25)),
        Ok(())
    );
    wait_until(&rx, "stream volume", || {
        audio
            .state()
            .playback
            .first()
            .is_some_and(|p| (p.volume - 0.25).abs() < 0.001)
    });
    assert_eq!(
        action_result(&rx, audio.set_default(Direction::Output, "hdmi")),
        Ok(())
    );
    wait_until(&rx, "default", || {
        audio.state().output().is_some_and(|d| d.name == "hdmi")
    });
    assert!(matches!(
        action_result(&rx, audio.set_port(Direction::Output, 0, "x")),
        Err(orbit_system::Error::Failed(_))
    ));

    // The server goes away and comes back at the same path.
    drop(server);
    wait_until(&rx, "audio gone", || {
        !audio.state().available.is_available()
    });
    assert_eq!(
        action_result(&rx, audio.set_output_volume(0.3)),
        Err(orbit_system::Error::Unavailable)
    );
    let _server = MockServer::start(&socket, state);
    wait_until(&rx, "audio back", || audio.state().available.is_available());
    assert_eq!(
        audio.state().output().map(|d| d.name.as_str()),
        Some("hdmi")
    );
}
