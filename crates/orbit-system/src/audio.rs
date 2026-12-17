// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Volume and devices over the PulseAudio native protocol, which PipeWire
//! serves through pipewire-pulse (the Debian 13 default) and PulseAudio
//! itself serves natively. The wire format comes from the pure Rust crate
//! `pulseaudio`; the connection runs on this crate's runtime so no extra
//! thread is needed. A subscription delivers every change; the module never
//! polls. When the server goes away the module waits with inotify for its
//! socket to reappear.

use std::{
    collections::BTreeSet,
    ffi::CString,
    io::Cursor,
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    sync::Arc,
};

use futures_util::{
    future::{select, Either},
    io::{AsyncReadExt, AsyncWriteExt},
    pin_mut,
};
use pulseaudio::protocol::{
    self as pa, ChannelVolume, Command, CommandReply, Prop, Props, SubscriptionEventFacility,
    SubscriptionMask, Volume,
};
use rustix::fs::inotify;
use zruntime::{mpmc, AsyncIo, SharedRuntime};

use crate::{
    runtime::{Ctx, StateCell},
    ActionId, Availability, Error, Event,
};

/// Where to find the sound server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioConfig {
    /// Path of the native protocol socket.
    pub socket: PathBuf,
    /// Authentication cookie, if the server wants one.
    pub cookie: Option<PathBuf>,
}

impl AudioConfig {
    /// `PULSE_SERVER` (if it names a local socket) or
    /// `$XDG_RUNTIME_DIR/pulse/native`, and the standard cookie locations.
    pub fn from_env() -> Self {
        let socket = std::env::var("PULSE_SERVER")
            .ok()
            .and_then(|s| s.strip_prefix("unix:").map(PathBuf::from))
            .or_else(|| {
                std::env::var_os("XDG_RUNTIME_DIR").map(|d| PathBuf::from(d).join("pulse/native"))
            })
            .unwrap_or_else(|| {
                // systemd's standard runtime directory when the variable is
                // missing (e.g. a service started without the environment).
                let uid = rustix::process::getuid().as_raw();
                PathBuf::from(format!("/run/user/{uid}/pulse/native"))
            });
        Self {
            socket,
            cookie: pulseaudio::cookie_path_from_env(),
        }
    }
}

/// Whether a port is plugged in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PortAvailability {
    /// The hardware cannot tell.
    #[default]
    Unknown,
    /// Unplugged.
    No,
    /// Plugged in.
    Yes,
}

/// A port of a device (speakers, headphones, line out ...).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AudioPort {
    /// Port name, used in [`Audio::set_port`].
    pub name: String,
    /// Human readable description.
    pub description: String,
    /// Plugged state.
    pub available: PortAvailability,
    /// Priority; the server prefers higher values.
    pub priority: u32,
}

/// An output (sink) or input (source).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AudioDevice {
    /// Server index.
    pub index: u32,
    /// Unique name, used for default device selection.
    pub name: String,
    /// Human readable description.
    pub description: String,
    /// Loudest channel; 1.0 is 100 %.
    pub volume: f64,
    /// Per channel volume; 1.0 is 100 %.
    pub channel_volumes: Vec<f64>,
    /// Muted.
    pub muted: bool,
    /// Hardware volume that corresponds to 0 dB of the device.
    pub base_volume: f64,
    /// Ports.
    pub ports: Vec<AudioPort>,
    /// Name of the active port.
    pub active_port: Option<String>,
    /// Icon name proposed by the server.
    pub icon_name: String,
    /// Form factor such as `headset`, `internal`.
    pub form_factor: String,
    /// Bus such as `usb`, `bluetooth`, `pci`.
    pub bus: String,
    /// It is the default device of its direction.
    pub is_default: bool,
    /// Index of the sound card it belongs to.
    pub card: Option<u32>,
}

/// A way to run a sound card, like stereo, surround or HDMI only.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AudioProfile {
    /// Name, used in [`Audio::set_profile`].
    pub name: String,
    /// Human readable description.
    pub description: String,
    /// What it needs is plugged in.
    pub available: bool,
}

/// A sound card.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AudioCard {
    /// Server index.
    pub index: u32,
    /// Its profiles.
    pub profiles: Vec<AudioProfile>,
    /// Name of the profile in use.
    pub active_profile: Option<String>,
}

/// A playback or recording stream of an application.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AudioStream {
    /// Server index.
    pub index: u32,
    /// Index of the device it plays on or records from.
    pub device: u32,
    /// Application name.
    pub app_name: String,
    /// Application id or binary, to find its desktop entry.
    pub app_id: String,
    /// Icon name of the application.
    pub icon_name: String,
    /// What it plays.
    pub media_name: String,
    /// Loudest channel; 1.0 is 100 %.
    pub volume: f64,
    /// Per channel volume.
    pub channel_volumes: Vec<f64>,
    /// Muted.
    pub muted: bool,
    /// Paused.
    pub corked: bool,
    /// The volume may be changed.
    pub volume_writable: bool,
}

/// Snapshot of the audio module.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AudioState {
    /// Whether a sound server answers.
    pub available: Availability,
    /// Server name and version, e.g. `PulseAudio (on PipeWire 1.4.2)`.
    pub server: String,
    /// Name of the default output.
    pub default_sink: Option<String>,
    /// Name of the default input.
    pub default_source: Option<String>,
    /// Outputs.
    pub sinks: Vec<AudioDevice>,
    /// Inputs, without the monitor sources of outputs.
    pub sources: Vec<AudioDevice>,
    /// Playback streams.
    pub playback: Vec<AudioStream>,
    /// Recording streams.
    pub recording: Vec<AudioStream>,
    /// Sound cards.
    pub cards: Vec<AudioCard>,
}

impl AudioState {
    /// The default output.
    pub fn output(&self) -> Option<&AudioDevice> {
        self.sinks.iter().find(|d| d.is_default)
    }

    /// The default input (microphone).
    pub fn input(&self) -> Option<&AudioDevice> {
        self.sources.iter().find(|d| d.is_default)
    }

    /// True while some application records audio.
    pub fn microphone_in_use(&self) -> bool {
        self.recording.iter().any(|r| !r.corked)
    }
}

/// Which list a device or stream belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    /// Sinks and playback streams.
    Output,
    /// Sources and recording streams.
    Input,
}

struct Request {
    command: Command,
    reply: mpmc::Sender<crate::Result<()>>,
}

/// Handle of the audio module.
#[derive(Clone)]
pub struct Audio {
    ctx: Ctx,
    state: Arc<StateCell<AudioState>>,
    requests: Option<mpmc::Sender<Request>>,
}

/// Raw value of 100 %.
const NORM: f64 = 65536.0;

fn ratio(v: Volume) -> f64 {
    f64::from(v.as_u32()) / NORM
}

/// Scales a channel volume so its loudest channel becomes `target`,
/// keeping the balance between channels.
pub(crate) fn scaled(current: &[f64], target: f64) -> ChannelVolume {
    let target = target.clamp(0.0, 1.5);
    let max = current.iter().copied().fold(0.0, f64::max);
    let mut out = ChannelVolume::empty();
    let channels = if current.is_empty() {
        &[0.0][..]
    } else {
        current
    };
    for c in channels {
        let v = if max > 0.0 { c / max * target } else { target };
        out.push(Volume::from_u32_clamped((v * NORM).round() as u32));
    }
    out
}

/// The channels of `current` with their loudness moved to one side:
/// -1.0 is left only, 1.0 right only. The loudest channel stays.
pub(crate) fn balanced(current: &[f64], balance: f64) -> Vec<f64> {
    let top = current.iter().copied().fold(0.0, f64::max);
    let balance = balance.clamp(-1.0, 1.0);
    match current {
        [_, _] => vec![
            top * (1.0 - balance).min(1.0),
            top * (1.0 + balance).min(1.0),
        ],
        other => other.to_vec(),
    }
}

/// How far a pair of channels leans to one side, as in [`balanced`];
/// `None` for anything but a pair.
pub fn balance(channels: &[f64]) -> Option<f64> {
    let [left, right] = *channels else {
        return None;
    };
    let top = f64::max(left, right);
    Some(if top <= 0.0 {
        0.0
    } else {
        (right - left) / top
    })
}

fn prop(props: &Props, p: Prop) -> String {
    props
        .get(p)
        .map(|b| String::from_utf8_lossy(b.strip_suffix(&[0]).unwrap_or(b)).into_owned())
        .unwrap_or_default()
}

fn text(s: &Option<CString>) -> String {
    s.as_ref()
        .map(|c| c.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn ports(list: &[pa::port_info::PortInfo]) -> Vec<AudioPort> {
    list.iter()
        .map(|p| AudioPort {
            name: p.name.to_string_lossy().into_owned(),
            description: text(&p.description),
            available: match p.available {
                pa::port_info::PortAvailable::Yes => PortAvailability::Yes,
                pa::port_info::PortAvailable::No => PortAvailability::No,
                _ => PortAvailability::Unknown,
            },
            priority: p.priority,
        })
        .collect()
}

fn volumes(cv: &ChannelVolume) -> (f64, Vec<f64>) {
    let ch: Vec<f64> = cv.channels().iter().map(|v| ratio(*v)).collect();
    (ch.iter().copied().fold(0.0, f64::max), ch)
}

pub(crate) fn sink_device(s: &pa::SinkInfo, default: Option<&str>) -> AudioDevice {
    let (volume, channel_volumes) = volumes(&s.cvolume);
    let ports = ports(&s.ports);
    let name = s.name.to_string_lossy().into_owned();
    AudioDevice {
        index: s.index,
        is_default: default == Some(name.as_str()),
        description: text(&s.description),
        volume,
        channel_volumes,
        muted: s.muted,
        base_volume: ratio(s.base_volume),
        active_port: ports.get(s.active_port).map(|p| p.name.clone()),
        ports,
        icon_name: prop(&s.props, Prop::DeviceIconName),
        form_factor: prop(&s.props, Prop::DeviceFormFactor),
        bus: prop(&s.props, Prop::DeviceBus),
        card: s.card_index,
        name,
    }
}

pub(crate) fn source_device(s: &pa::SourceInfo, default: Option<&str>) -> AudioDevice {
    let (volume, channel_volumes) = volumes(&s.cvolume);
    let ports = ports(&s.ports);
    let name = s.name.to_string_lossy().into_owned();
    AudioDevice {
        index: s.index,
        is_default: default == Some(name.as_str()),
        description: text(&s.description),
        volume,
        channel_volumes,
        muted: s.muted,
        base_volume: ratio(s.base_volume),
        active_port: ports.get(s.active_port).map(|p| p.name.clone()),
        ports,
        icon_name: prop(&s.props, Prop::DeviceIconName),
        form_factor: prop(&s.props, Prop::DeviceFormFactor),
        bus: prop(&s.props, Prop::DeviceBus),
        card: s.card_index,
        name,
    }
}

fn stream(
    index: u32,
    device: u32,
    props: &Props,
    cv: &ChannelVolume,
    muted: bool,
    corked: bool,
    writable: bool,
) -> AudioStream {
    let (volume, channel_volumes) = volumes(cv);
    let app_id = Some(prop(props, Prop::ApplicationId))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| prop(props, Prop::ApplicationProcessBinary));
    AudioStream {
        index,
        device,
        app_name: prop(props, Prop::ApplicationName),
        app_id,
        icon_name: prop(props, Prop::ApplicationIconName),
        media_name: prop(props, Prop::MediaName),
        volume,
        channel_volumes,
        muted,
        corked,
        volume_writable: writable,
    }
}

impl Audio {
    pub(crate) fn start(ctx: &Ctx, config: Option<AudioConfig>) -> Self {
        let state = StateCell::new(AudioState::default(), ctx.events().clone(), Event::Audio);
        let requests = config.map(|config| {
            let (tx, rx) = mpmc::unbounded();
            let rt = ctx.rt().clone();
            let s = state.clone();
            ctx.spawn("audio", run(rt, config, s, rx));
            tx
        });
        Self {
            ctx: ctx.clone(),
            state,
            requests,
        }
    }

    /// Current snapshot.
    pub fn state(&self) -> AudioState {
        self.state.get()
    }

    fn send(&self, name: &'static str, command: crate::Result<Command>) -> ActionId {
        let tx = self.requests.clone();
        self.ctx.action(name, async move {
            let command = command?;
            let tx = tx.ok_or(Error::Unavailable)?;
            let (reply, rx) = mpmc::bounded(std::num::NonZeroUsize::MIN);
            tx.send(Request { command, reply })
                .await
                .map_err(|_| Error::Unavailable)?;
            rx.recv().await.map_err(|_| Error::Unavailable)?
        })
    }

    fn device(&self, dir: Direction, index: u32) -> crate::Result<AudioDevice> {
        self.state
            .with(|s| {
                let list = if dir == Direction::Output {
                    &s.sinks
                } else {
                    &s.sources
                };
                list.iter().find(|d| d.index == index).cloned()
            })
            .ok_or_else(|| Error::InvalidArgument(format!("no device {index}")))
    }

    fn stream(&self, dir: Direction, index: u32) -> crate::Result<AudioStream> {
        self.state
            .with(|s| {
                let list = if dir == Direction::Output {
                    &s.playback
                } else {
                    &s.recording
                };
                list.iter().find(|d| d.index == index).cloned()
            })
            .ok_or_else(|| Error::InvalidArgument(format!("no stream {index}")))
    }

    /// Sets a device's volume (1.0 = 100 %), keeping the channel balance.
    pub fn set_volume(&self, dir: Direction, device: u32, volume: f64) -> ActionId {
        let cmd = self.device(dir, device).map(|d| {
            let params = pa::SetDeviceVolumeParams {
                device_index: Some(d.index),
                device_name: None,
                volume: scaled(&d.channel_volumes, volume),
            };
            match dir {
                Direction::Output => Command::SetSinkVolume(params),
                Direction::Input => Command::SetSourceVolume(params),
            }
        });
        self.send("audio-volume", cmd)
    }

    /// Mutes or unmutes a device.
    pub fn set_mute(&self, dir: Direction, device: u32, mute: bool) -> ActionId {
        let params = pa::SetDeviceMuteParams {
            device_index: Some(device),
            device_name: None,
            mute,
        };
        let cmd = match dir {
            Direction::Output => Command::SetSinkMute(params),
            Direction::Input => Command::SetSourceMute(params),
        };
        self.send("audio-mute", Ok(cmd))
    }

    /// Volume of the default output.
    pub fn set_output_volume(&self, volume: f64) -> ActionId {
        match self.state.with(|s| s.output().map(|d| d.index)) {
            Some(i) => self.set_volume(Direction::Output, i, volume),
            None => self.send("audio-volume", Err(Error::Unavailable)),
        }
    }

    /// Mute of the default output.
    pub fn set_output_mute(&self, mute: bool) -> ActionId {
        match self.state.with(|s| s.output().map(|d| d.index)) {
            Some(i) => self.set_mute(Direction::Output, i, mute),
            None => self.send("audio-mute", Err(Error::Unavailable)),
        }
    }

    /// Mute of the default input (microphone).
    pub fn set_input_mute(&self, mute: bool) -> ActionId {
        match self.state.with(|s| s.input().map(|d| d.index)) {
            Some(i) => self.set_mute(Direction::Input, i, mute),
            None => self.send("audio-mute", Err(Error::Unavailable)),
        }
    }

    /// Makes a device the default of its direction.
    pub fn set_default(&self, dir: Direction, name: &str) -> ActionId {
        let cmd = CString::new(name)
            .map_err(|_| Error::InvalidArgument(name.to_owned()))
            .map(|n| match dir {
                Direction::Output => Command::SetDefaultSink(n),
                Direction::Input => Command::SetDefaultSource(n),
            });
        self.send("audio-default", cmd)
    }

    /// Moves the loudness of a stereo device between left (-1.0) and right
    /// (1.0).
    pub fn set_balance(&self, dir: Direction, device: u32, balance: f64) -> ActionId {
        let cmd = self.device(dir, device).map(|d| {
            let params = pa::SetDeviceVolumeParams {
                device_index: Some(d.index),
                device_name: None,
                volume: scaled(&balanced(&d.channel_volumes, balance), d.volume),
            };
            match dir {
                Direction::Output => Command::SetSinkVolume(params),
                Direction::Input => Command::SetSourceVolume(params),
            }
        });
        self.send("audio-balance", cmd)
    }

    /// Runs a sound card in another way.
    pub fn set_profile(&self, card: u32, profile: &str) -> ActionId {
        let cmd = CString::new(profile)
            .map_err(|_| Error::InvalidArgument(profile.to_owned()))
            .map(|profile_name| {
                Command::SetCardProfile(pa::SetCardProfileParams {
                    card_index: Some(card),
                    card_name: None,
                    profile_name,
                })
            });
        self.send("audio-profile", cmd)
    }

    /// Switches the active port of a device.
    pub fn set_port(&self, dir: Direction, device: u32, port: &str) -> ActionId {
        let cmd = CString::new(port)
            .map_err(|_| Error::InvalidArgument(port.to_owned()))
            .map(|port_name| {
                let params = pa::SetPortParams {
                    index: Some(device),
                    name: None,
                    port_name,
                };
                match dir {
                    Direction::Output => Command::SetSinkPort(params),
                    Direction::Input => Command::SetSourcePort(params),
                }
            });
        self.send("audio-port", cmd)
    }

    /// Sets an application stream's volume.
    pub fn set_stream_volume(&self, dir: Direction, stream: u32, volume: f64) -> ActionId {
        let cmd = self.stream(dir, stream).map(|s| {
            let params = pa::SetStreamVolumeParams {
                index: s.index,
                volume: scaled(&s.channel_volumes, volume),
            };
            match dir {
                Direction::Output => Command::SetSinkInputVolume(params),
                Direction::Input => Command::SetSourceOutputVolume(params),
            }
        });
        self.send("audio-stream-volume", cmd)
    }

    /// Mutes an application stream.
    pub fn set_stream_mute(&self, dir: Direction, stream: u32, mute: bool) -> ActionId {
        let params = pa::SetStreamMuteParams {
            index: stream,
            mute,
        };
        let cmd = match dir {
            Direction::Output => Command::SetSinkInputMute(params),
            Direction::Input => Command::SetSourceOutputMute(params),
        };
        self.send("audio-stream-mute", Ok(cmd))
    }

    /// Moves an application stream to another device.
    pub fn move_stream(&self, dir: Direction, stream: u32, device: u32) -> ActionId {
        let params = pa::MoveStreamParams {
            index: Some(stream),
            device_index: Some(device),
            device_name: None,
        };
        let cmd = match dir {
            Direction::Output => Command::MoveSinkInput(params),
            Direction::Input => Command::MoveSourceOutput(params),
        };
        self.send("audio-move-stream", Ok(cmd))
    }
}

/// What a frame from the server turned out to be.
enum Frame {
    Reply(u32, Vec<u8>),
    Error(u32, pa::PulseError),
    Event(SubscriptionEventFacility),
    Other,
}

/// One authenticated connection to the server.
struct PaConn {
    io: AsyncIo<UnixStream, zruntime::Shared>,
    version: u16,
    seq: u32,
    /// Facilities whose lists must be fetched again.
    dirty: BTreeSet<u8>,
}

fn proto(e: pa::ProtocolError) -> std::io::Error {
    std::io::Error::other(e.to_string())
}

fn facility_key(f: SubscriptionEventFacility) -> Option<u8> {
    match f {
        SubscriptionEventFacility::Sink => Some(0),
        SubscriptionEventFacility::Source => Some(1),
        SubscriptionEventFacility::SinkInput => Some(2),
        SubscriptionEventFacility::SourceOutput => Some(3),
        SubscriptionEventFacility::Server => Some(4),
        SubscriptionEventFacility::Card => Some(5),
        _ => None,
    }
}

impl PaConn {
    async fn open(rt: &SharedRuntime, config: &AudioConfig) -> std::io::Result<Self> {
        let stream = UnixStream::connect(&config.socket)?;
        let io = AsyncIo::new(rt, stream)?;
        let mut conn = Self {
            io,
            version: pa::MAX_VERSION,
            seq: 0,
            dirty: BTreeSet::new(),
        };
        // The server checks the cookie only if the peer credentials (which
        // the kernel attaches) do not already prove the same user. Its
        // length is fixed, so send zeros when there is no cookie file.
        let cookie = config
            .cookie
            .as_ref()
            .and_then(|p| std::fs::read(p).ok())
            .filter(|c| c.len() == 256)
            .unwrap_or_else(|| vec![0; 256]);
        let auth: pa::AuthReply = conn
            .request(Command::Auth(pa::AuthParams {
                version: pa::MAX_VERSION,
                supports_shm: false,
                supports_memfd: false,
                cookie,
            }))
            .await?;
        conn.version = pa::MAX_VERSION.min(auth.version);
        let mut props = Props::new();
        props.set(Prop::ApplicationName, c"PinkStarOS");
        props.set(Prop::ApplicationId, c"org.pinkstaros.desktop");
        let _: pa::SetClientNameReply = conn.request(Command::SetClientName(props)).await?;
        let mask = SubscriptionMask::SINK
            | SubscriptionMask::SOURCE
            | SubscriptionMask::SINK_INPUT
            | SubscriptionMask::SOURCE_OUTPUT
            | SubscriptionMask::SERVER
            | SubscriptionMask::CARD;
        conn.ack(Command::Subscribe(mask)).await?;
        Ok(conn)
    }

    async fn read_frame(&mut self) -> std::io::Result<Frame> {
        let mut desc = [0u8; pa::DESCRIPTOR_SIZE];
        self.io.read_exact(&mut desc).await?;
        let header = pa::read_descriptor(&mut &desc[..]).map_err(proto)?;
        let len = usize::try_from(header.length).map_err(std::io::Error::other)?;
        if len > pa::MAX_MEMBLOCKQ_LENGTH {
            return Err(std::io::Error::other("oversized frame"));
        }
        let mut frame = desc.to_vec();
        frame.resize(pa::DESCRIPTOR_SIZE + len, 0);
        self.io
            .read_exact(&mut frame[pa::DESCRIPTOR_SIZE..])
            .await?;
        if header.channel != u32::MAX {
            return Ok(Frame::Other);
        }
        let mut payload = Cursor::new(&frame[pa::DESCRIPTOR_SIZE..]);
        Ok(
            match Command::read_tag_prefixed(&mut payload, self.version) {
                Ok((seq, Command::Reply)) => Frame::Reply(seq, frame),
                Ok((seq, Command::Error(e))) => Frame::Error(seq, e),
                Ok((_, Command::SubscribeEvent(ev))) => Frame::Event(ev.event_facility),
                Ok(_) => Frame::Other,
                Err(e) => return Err(proto(e)),
            },
        )
    }

    async fn send(&mut self, command: &Command) -> std::io::Result<u32> {
        self.seq = self.seq.wrapping_add(1);
        let mut buf = Vec::new();
        pa::write_command_message(&mut buf, self.seq, command, self.version).map_err(proto)?;
        self.io.write_all(&buf).await?;
        Ok(self.seq)
    }

    /// Sends a command and waits for its reply frame; events that arrive in
    /// between are remembered.
    async fn exchange(
        &mut self,
        command: Command,
    ) -> std::io::Result<Result<Vec<u8>, pa::PulseError>> {
        let seq = self.send(&command).await?;
        loop {
            match self.read_frame().await? {
                Frame::Reply(s, frame) if s == seq => return Ok(Ok(frame)),
                Frame::Error(s, e) if s == seq => return Ok(Err(e)),
                Frame::Event(f) => {
                    if let Some(k) = facility_key(f) {
                        self.dirty.insert(k);
                    }
                }
                _ => {}
            }
        }
    }

    async fn request<R: CommandReply>(&mut self, command: Command) -> std::io::Result<R> {
        match self.exchange(command).await? {
            Ok(frame) => pa::read_reply_message::<R>(&mut Cursor::new(&frame[..]), self.version)
                .map(|(_, r)| r)
                .map_err(proto),
            Err(e) => Err(std::io::Error::other(format!("server error {e:?}"))),
        }
    }

    async fn ack(&mut self, command: Command) -> std::io::Result<()> {
        match self.exchange(command).await? {
            Ok(_) => Ok(()),
            Err(e) => Err(std::io::Error::other(format!("server error {e:?}"))),
        }
    }
}

fn pulse_error(e: pa::PulseError) -> Error {
    match e {
        pa::PulseError::AccessDenied => Error::Denied(format!("{e:?}")),
        pa::PulseError::NoEntity | pa::PulseError::Invalid => {
            Error::InvalidArgument(format!("{e:?}"))
        }
        other => Error::Failed(format!("{other:?}")),
    }
}

/// Fetches the facilities in `dirty` (all of them on `None`) into `state`.
async fn refresh(conn: &mut PaConn, state: &mut AudioState, all: bool) -> std::io::Result<()> {
    let dirty: BTreeSet<u8> = if all {
        (0..6).collect()
    } else {
        std::mem::take(&mut conn.dirty)
    };
    if all {
        conn.dirty.clear();
    }
    // The server facility carries the default device names, which the
    // device lists need, so it goes first.
    if dirty.contains(&4) || all {
        let info: pa::ServerInfo = conn.request(Command::GetServerInfo).await?;
        state.server = format!("{} {}", text(&info.server_name), text(&info.server_version))
            .trim()
            .to_owned();
        state.default_sink = info
            .default_sink_name
            .as_ref()
            .map(|c| c.to_string_lossy().into_owned());
        state.default_source = info
            .default_source_name
            .as_ref()
            .map(|c| c.to_string_lossy().into_owned());
    }
    if dirty.contains(&0) || dirty.contains(&4) {
        let sinks: pa::SinkInfoList = conn.request(Command::GetSinkInfoList).await?;
        state.sinks = sinks
            .iter()
            .map(|s| sink_device(s, state.default_sink.as_deref()))
            .collect();
    }
    if dirty.contains(&1) || dirty.contains(&4) {
        let sources: pa::SourceInfoList = conn.request(Command::GetSourceInfoList).await?;
        state.sources = sources
            .iter()
            .filter(|s| s.monitor_of_sink_index.is_none())
            .map(|s| source_device(s, state.default_source.as_deref()))
            .collect();
    }
    if dirty.contains(&2) {
        let list: pa::SinkInputInfoList = conn.request(Command::GetSinkInputInfoList).await?;
        state.playback = list
            .iter()
            .map(|i| {
                stream(
                    i.index,
                    i.sink_index,
                    &i.props,
                    &i.cvolume,
                    i.muted,
                    i.corked,
                    i.volume_writable,
                )
            })
            .collect();
    }
    if dirty.contains(&3) {
        let list: pa::SourceOutputInfoList = conn.request(Command::GetSourceOutputInfoList).await?;
        state.recording = list
            .iter()
            .map(|o| {
                stream(
                    o.index,
                    o.source_index,
                    &o.props,
                    &o.cvolume,
                    o.muted,
                    o.corked,
                    o.volume_writable,
                )
            })
            .collect();
    }
    if dirty.contains(&5) {
        let list: pa::CardInfoList = conn.request(Command::GetCardInfoList).await?;
        state.cards = list.iter().map(card).collect();
    }
    Ok(())
}

fn card(c: &pa::CardInfo) -> AudioCard {
    let string = |s: &CString| s.to_string_lossy().into_owned();
    AudioCard {
        index: c.index,
        profiles: c
            .profiles
            .iter()
            .map(|p| AudioProfile {
                name: string(&p.name),
                description: text(&p.description),
                available: p.available != 0,
            })
            .collect(),
        active_profile: c.active_profile.as_ref().map(string),
    }
}

async fn session(
    conn: &mut PaConn,
    state: &Arc<StateCell<AudioState>>,
    requests: &mpmc::Receiver<Request>,
) -> std::io::Result<()> {
    let mut snapshot = AudioState {
        available: Availability::Available,
        ..AudioState::default()
    };
    refresh(conn, &mut snapshot, true).await?;
    state.update(|s| *s = snapshot.clone());
    loop {
        // Waiting for readability (not reading) keeps the select cancel
        // safe: no frame is ever half consumed.
        let wait = {
            let readable = conn.io.readable();
            let request = requests.recv();
            pin_mut!(readable, request);
            match select(readable, request).await {
                Either::Left((r, _)) => {
                    r?;
                    None
                }
                Either::Right((Ok(req), _)) => Some(req),
                Either::Right((Err(_), _)) => return Ok(()),
            }
        };
        match wait {
            None => match conn.read_frame().await? {
                Frame::Event(f) => {
                    if let Some(k) = facility_key(f) {
                        conn.dirty.insert(k);
                    }
                }
                _ => continue,
            },
            Some(req) => {
                let result = conn
                    .exchange(req.command)
                    .await?
                    .map(|_| ())
                    .map_err(pulse_error);
                let _ = req.reply.try_send(result);
            }
        }
        while !conn.dirty.is_empty() {
            refresh(conn, &mut snapshot, false).await?;
        }
        state.update(|s| *s = snapshot.clone());
    }
}

async fn run(
    rt: SharedRuntime,
    config: AudioConfig,
    state: Arc<StateCell<AudioState>>,
    requests: mpmc::Receiver<Request>,
) {
    loop {
        match PaConn::open(&rt, &config).await {
            Ok(mut conn) => {
                tracing::debug!(socket = %config.socket.display(), "connected to sound server");
                match session(&mut conn, &state, &requests).await {
                    Ok(()) => return,
                    Err(e) => tracing::info!(error = %e, "sound server connection lost"),
                }
            }
            Err(e) => tracing::debug!(error = %e, "sound server not reachable"),
        }
        state.update(|s| *s = AudioState::default());
        // Requests while the server is away fail at once instead of piling up.
        while let Ok(req) = requests.try_recv() {
            let _ = req.reply.try_send(Err(Error::Unavailable));
        }
        if let Err(e) = wait_for_path(&rt, &config.socket).await {
            tracing::info!(error = %e, "cannot watch for the sound server socket");
            return;
        }
    }
}

/// Waits until something changes in the directory that holds `path` (or in
/// its nearest existing ancestor): a server that starts creates its socket
/// there.
pub(crate) async fn wait_for_path(rt: &SharedRuntime, path: &Path) -> std::io::Result<()> {
    let ino = inotify::init(inotify::CreateFlags::CLOEXEC | inotify::CreateFlags::NONBLOCK)?;
    let dir =
        nearest_dir(path).ok_or_else(|| std::io::Error::from(std::io::ErrorKind::NotFound))?;
    tracing::trace!(dir = %dir.display(), "waiting for the sound server socket");
    inotify::add_watch(
        &ino,
        &dir,
        inotify::WatchFlags::CREATE | inotify::WatchFlags::MOVED_TO | inotify::WatchFlags::ATTRIB,
    )?;
    // A deeper directory may have been created before the watch was in
    // place; then this watch would never see the socket. Look again.
    if nearest_dir(path).as_deref() != Some(dir.as_path()) {
        return Ok(());
    }
    // A server could have appeared between the failed connect and the
    // watch. If its socket exists it may also sit between bind() and
    // listen(), which no further inotify event would report; a few short
    // retries cover that window. A stale socket of a dead server costs
    // these retries once per change in the directory, nothing more.
    if path.exists() {
        for ms in [0, 20, 100, 400] {
            rt.sleep(std::time::Duration::from_millis(ms)).await;
            if UnixStream::connect(path).is_ok() {
                return Ok(());
            }
        }
    }
    let ino = AsyncIo::new(rt, ino)?;
    let mut buf = [0u8; 1024];
    ino.read_with(|fd| rustix::io::read(fd, &mut buf[..]).map_err(Into::into))
        .await?;
    Ok(())
}

/// The directory of `path`, or its nearest existing ancestor.
fn nearest_dir(path: &Path) -> Option<PathBuf> {
    let mut dir = path.parent();
    while let Some(d) = dir {
        if d.is_dir() {
            return Some(d.to_owned());
        }
        dir = d.parent();
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scaling_keeps_balance() {
        let v = scaled(&[1.0, 0.5], 0.5);
        let ch: Vec<f64> = v.channels().iter().map(|c| ratio(*c)).collect();
        assert!((ch[0] - 0.5).abs() < 1e-4);
        assert!((ch[1] - 0.25).abs() < 1e-4);
        let v = scaled(&[0.0, 0.0], 0.8);
        assert!(v.channels().iter().all(|c| (ratio(*c) - 0.8).abs() < 1e-4));
        let v = scaled(&[], 2.0);
        assert_eq!(v.channels().len(), 1);
        assert!((ratio(v.channels()[0]) - 1.5).abs() < 1e-4);
    }

    #[test]
    fn devices_from_sink_info() {
        let mut info = pa::SinkInfo::new_dummy(3);
        info.name = c"out".to_owned();
        info.description = Some(c"Speakers".to_owned());
        info.cvolume = ChannelVolume::norm(2);
        let d = sink_device(&info, Some("out"));
        assert!(d.is_default);
        assert_eq!(d.description, "Speakers");
        assert!((d.volume - 1.0).abs() < 1e-9);
        assert_eq!(d.channel_volumes.len(), 2);
    }

    #[test]
    fn balance_moves_between_the_sides() {
        assert_eq!(balanced(&[0.5, 0.5], 0.0), [0.5, 0.5]);
        assert_eq!(balanced(&[0.5, 0.5], -1.0), [0.5, 0.0]);
        assert_eq!(balanced(&[0.5, 0.0], 0.5), [0.25, 0.5]);
        assert_eq!(balanced(&[0.3], 1.0), [0.3]);
        assert_eq!(balance(&[0.25, 0.5]), Some(0.5));
        assert_eq!(balance(&[0.5, 0.5]), Some(0.0));
        assert_eq!(balance(&[0.0, 0.0]), Some(0.0));
        assert_eq!(balance(&[0.5]), None);
    }
}
