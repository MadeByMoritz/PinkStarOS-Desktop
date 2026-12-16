// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! `pinkstar-cast`: finds wireless displays and shows a screen or a window
//! on one of them. The panel runs it and reads its reports, one JSON object
//! per line; closing its input ends it.
//!
//! ```text
//! pinkstar-cast find
//! pinkstar-cast show ADDRESS screen:eDP-1 | window:12 | extend [--name NAME] [--sound]
//! ```

mod media;
mod speaker;

use std::io::{Read, Write};
use std::net::SocketAddr;
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::Arc;
use std::time::{Duration, Instant};

use media::{Encoder, Media};
use pinkstar_cast::control::{self, Control, Error, Event, Kind, Stream};
use pinkstar_cast::mdns;
use pinkstar_cast::rtp::Secret;
use pinkstar_cast::sender::Sender;
use pinkstar_ipc::client::Client;
use pinkstar_ipc::Request;
use pinkstar_screencast::Source;
use serde_json::{json, Value};
use tracing_subscriber::EnvFilter;

const USAGE: &str =
    "usage: pinkstar-cast find | show ADDRESS screen:NAME|window:ID|extend [--name NAME] [--sound]";
/// As long as the list in the panel is open.
const SEARCH: Duration = Duration::from_secs(120);
/// A run before this one is done by then.
const TURN: Duration = Duration::from_secs(12);
/// The streams get this long to end before the program leaves anyway.
const CLEANING: Duration = Duration::from_secs(2);

fn say(v: &Value) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{v}");
    let _ = out.flush();
}

/// True once the other side closed our input, which means: stop.
fn watch_input() -> Arc<AtomicBool> {
    let stop = Arc::new(AtomicBool::new(false));
    let told = Arc::clone(&stop);
    let spawned = std::thread::Builder::new()
        .name("cast-input".into())
        .spawn(move || {
            let mut buf = [0u8; 64];
            let mut input = std::io::stdin().lock();
            while input.read(&mut buf).is_ok_and(|n| n > 0) {}
            told.store(true, Ordering::Relaxed);
        });
    if let Err(e) = spawned {
        tracing::warn!(error = %e, "ends only with the display");
    }
    stop
}

fn find() -> Result<(), String> {
    let stop = watch_input();
    let end = Instant::now() + SEARCH;
    let mut known = Vec::new();
    while Instant::now() < end && !stop.load(Ordering::Relaxed) {
        mdns::search(Duration::from_secs(3), |d| {
            if d.video && !known.contains(&d.id) {
                say(&json!({"found": {
                    "id": d.id, "name": d.name, "model": d.model,
                    "address": d.address.to_string(),
                }}));
                known.push(d.id);
            }
            !stop.load(Ordering::Relaxed)
        })
        .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// What goes to the display.
#[derive(Debug, Clone, PartialEq)]
enum Picture {
    Of(Source),
    /// A screen of its own, next to those that are there.
    Extend,
}

fn picture(text: &str) -> Option<Picture> {
    if text == "extend" {
        return Some(Picture::Extend);
    }
    match text.split_once(':')? {
        ("screen", name) if !name.is_empty() => Some(Picture::Of(Source::Screen(name.to_owned()))),
        ("window", id) => id.parse().ok().map(|id| Picture::Of(Source::Window(id))),
        _ => None,
    }
}

/// The compositor, asked to keep the screens on; it does so, and keeps the
/// additional screen, until this connection ends.
fn compositor() -> Result<Client, String> {
    let path = pinkstar_ipc::socket_path().ok_or("no compositor")?;
    let mut client = Client::connect(&path).map_err(|e| e.to_string())?;
    ask(&mut client, &Request::KeepAwake)?;
    Ok(client)
}

fn ask(client: &mut Client, request: &Request) -> Result<Option<Value>, String> {
    let answer = client.request(request).map_err(|e| e.to_string())?;
    if answer.ok {
        Ok(answer.data)
    } else {
        Err(answer.error.unwrap_or_else(|| "refused".into()))
    }
}

fn add_screen(client: &mut Client, label: &str) -> Result<Source, String> {
    let request = Request::VirtualOutput {
        label: label.to_owned(),
        width: media::WIDTH,
        height: media::HEIGHT,
    };
    match ask(client, &request)? {
        Some(Value::String(name)) => Ok(Source::Screen(name)),
        other => Err(format!("unexpected answer {other:?}")),
    }
}

fn random<const N: usize>() -> Result<[u8; N], String> {
    let mut out = [0u8; N];
    getrandom::fill(&mut out).map_err(|e| e.to_string())?;
    Ok(out)
}

fn stream(kind: Kind, codec: &'static str, bit_rate: u32) -> Result<Stream, String> {
    Ok(Stream {
        kind,
        codec,
        ssrc: u32::from_be_bytes(random()?),
        secret: Secret {
            key: random()?,
            mask: random()?,
        },
        bit_rate,
    })
}

/// Streams to offer: every encoder we have in order of preference, so the
/// display takes the first it knows, then the sound.
fn offers(encoders: &[Encoder], sound: bool) -> Result<Vec<Stream>, String> {
    let mut out = Vec::new();
    let mut codecs: Vec<&str> = Vec::new();
    for e in encoders {
        if !codecs.contains(&e.codec) {
            codecs.push(e.codec);
            out.push(stream(
                Kind::Video {
                    width: media::WIDTH,
                    height: media::HEIGHT,
                    rate: media::RATE,
                },
                e.codec,
                media::BIT_RATE,
            )?);
        }
    }
    if sound {
        out.push(stream(
            Kind::Audio { channels: 2 },
            "opus",
            media::SOUND_RATE,
        )?);
    }
    Ok(out)
}

/// The reason as a word for the panel, which has the sentences.
fn word(e: &Error) -> &'static str {
    match e {
        Error::Unreachable(_) | Error::Timeout => "unreachable",
        Error::Unsupported => "unsupported",
        Error::Refused(_) => "refused",
        Error::Lost(_) => "lost",
    }
}

enum End {
    Asked,
    /// Ended on the display.
    There,
    /// The window closed or somebody stopped the sharing here.
    Here,
    Failed(Error),
    Broken(String),
}

/// Everything that runs while a display shows us. The parts end in this
/// order: first the encoders, then what they read from and write to.
struct Running {
    video: Media,
    audio: Option<Media>,
    cast: pinkstar_screencast::Cast,
    sender: Sender,
    /// Keeps the screens on, and the additional one there.
    _compositor: Option<Client>,
}

/// What [`Running`] needs, agreed on with the display.
struct Plan {
    to: SocketAddr,
    streams: Vec<Stream>,
    encoders: Vec<Encoder>,
    what: Picture,
    name: String,
    sound: bool,
}

impl Plan {
    fn place(&self, want: fn(&Kind) -> bool) -> Option<usize> {
        self.streams.iter().position(|s| want(&s.kind))
    }

    fn run(self, gone: Arc<AtomicBool>) -> Result<Running, String> {
        let picture = self
            .place(|k| matches!(k, Kind::Video { .. }))
            .ok_or("no picture")?;
        let sender = Sender::start(self.to, &self.streams).map_err(|e| e.to_string())?;
        let input = sender.input().ok_or("no input")?;
        let heard = self.place(|k| matches!(k, Kind::Audio { .. }));
        let mut compositor = compositor()
            .inspect_err(|e| tracing::warn!(error = %e, "the screens may go off"))
            .ok();
        let what = match self.what {
            Picture::Of(source) => source,
            Picture::Extend => add_screen(compositor.as_mut().ok_or("no compositor")?, &self.name)?,
        };
        let cast = pinkstar_screencast::start(what, true, move || {
            gone.store(true, Ordering::Relaxed);
        })?;
        // The graphics card may refuse at the last moment; the processor
        // does it then.
        let mut video = Err("no encoder for the display".to_owned());
        let codec = self.streams[picture].codec;
        for e in self.encoders.iter().filter(|e| e.codec == codec) {
            video = Media::picture(
                cast.info.node,
                *e,
                picture,
                sender.started(),
                input.clone(),
                &sender.feedback(),
            );
            match &video {
                Ok(_) => break,
                Err(why) => tracing::warn!(encoder = ?e, why, "does not start"),
            }
        }
        let audio = heard.filter(|_| self.sound).and_then(|i| {
            Media::sound(&self.name, i, sender.started(), input)
                .inspect_err(|e| tracing::warn!(error = %e, "no sound"))
                .ok()
        });
        Ok(Running {
            video: video?,
            audio,
            cast,
            sender,
            _compositor: compositor,
        })
    }
}

/// The streams run, or why they do not.
type News = Result<(), String>;

/// Runs the streams until `over` is dropped. They have a thread of their
/// own, because starting and ending them may take as long as it likes: the
/// connection to the display has to stay alive, and ending has to work.
fn streams(
    plan: Plan,
    gone: Arc<AtomicBool>,
) -> Result<(Receiver<News>, mpsc::Sender<()>), String> {
    let (tell, told) = mpsc::channel();
    let (over, ended) = mpsc::channel::<()>();
    std::thread::Builder::new()
        .name("cast-streams".into())
        .spawn(move || {
            let running = match plan.run(gone) {
                Ok(r) => r,
                Err(e) => {
                    let _ = tell.send(Err(e));
                    return;
                }
            };
            let _ = tell.send(Ok(()));
            let feedback = running.sender.feedback();
            let mut told = Instant::now();
            let mut silent = false;
            while let Err(RecvTimeoutError::Timeout) =
                ended.recv_timeout(Duration::from_millis(200))
            {
                if let Some(e) = running.video.error() {
                    let _ = tell.send(Err(e));
                    break;
                }
                if let Some(e) = running.audio.as_ref().and_then(Media::error) {
                    if !std::mem::replace(&mut silent, true) {
                        tracing::warn!(error = %e, "sound ended");
                    }
                }
                if told.elapsed() > Duration::from_secs(10) {
                    told = Instant::now();
                    let (sent, again) = feedback.packets();
                    tracing::info!(sent, again, node = running.cast.info.node, "streaming");
                }
            }
            drop(running);
        })
        .map_err(|e| e.to_string())?;
    Ok((told, over))
}

/// One picture at a time: a run that is just ending would otherwise end the
/// receiver the next one has started.
fn wait_for_turn() -> Option<std::fs::File> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR")?;
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(std::path::Path::new(&dir).join("pinkstar-cast.lock"))
        .ok()?;
    let end = Instant::now() + TURN;
    while file.try_lock().is_err() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(50));
    }
    Some(file)
}

fn show(address: SocketAddr, what: Picture, name: &str, sound: bool) -> Result<End, String> {
    let stop = watch_input();
    let _turn = wait_for_turn();
    gstreamer::init().map_err(|e| e.to_string())?;
    let encoders = media::encoders();
    if encoders.is_empty() {
        return Err("no encoder installed".into());
    }
    let offered = offers(&encoders, sound && media::has_sound())?;
    if stop.load(Ordering::Relaxed) {
        return Ok(End::Asked);
    }
    say(&json!({"state": "connecting"}));
    let started = control::connect(address).and_then(|l| Control::start(l, &offered));
    let (mut control, answer) = match started {
        Ok(x) => x,
        Err(e) => return Ok(End::Failed(e)),
    };
    let taken: Vec<Stream> = answer
        .streams
        .iter()
        .filter_map(|i| offered.get(*i).cloned())
        .collect();
    if !taken.iter().any(|s| matches!(s.kind, Kind::Video { .. })) {
        control.stop();
        return Ok(End::Failed(Error::Unsupported));
    }
    let gone = Arc::new(AtomicBool::new(false));
    let plan = Plan {
        to: SocketAddr::new(address.ip(), answer.port),
        streams: taken,
        encoders,
        what,
        name: name.to_owned(),
        sound,
    };
    let (told, over) = streams(plan, Arc::clone(&gone))?;
    let end = loop {
        if stop.load(Ordering::Relaxed) {
            break End::Asked;
        }
        if gone.load(Ordering::Relaxed) {
            break End::Here;
        }
        match told.try_recv() {
            Ok(Ok(())) => say(&json!({"state": "showing"})),
            Ok(Err(e)) => break End::Broken(e),
            Err(_) => {}
        }
        match control.poll() {
            Ok(None) => {}
            Ok(Some(Event::Ended)) => break End::There,
            Err(e) => break End::Failed(e),
        }
    };
    // The display first, so it lets go even if something here does not.
    let session = control.session().to_owned();
    if !control.stop() && !matches!(end, End::There) {
        let again = control::connect(address).and_then(|l| control::stop_session(l, &session));
        if let Err(e) = again {
            tracing::warn!(error = %e, "the display did not confirm the end");
        }
    }
    drop(over);
    let cleaned = Instant::now() + CLEANING;
    while let Ok(r) = told.recv_timeout(cleaned.saturating_duration_since(Instant::now())) {
        if let Err(e) = r {
            tracing::warn!(error = %e, "while ending");
        }
    }
    Ok(end)
}

fn main() -> ExitCode {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_env("PINKSTAR_LOG").unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .with_writer(std::io::stderr)
        .init();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let done = match args.as_slice() {
        ["find"] => find().map(|()| None),
        ["show", address, what, rest @ ..] => {
            let (name, rest) = match rest {
                ["--name", name, rest @ ..] => (*name, rest),
                _ => (*address, rest),
            };
            match (address.parse(), picture(what), rest) {
                (Ok(address), Some(what), [] | ["--sound"]) => {
                    show(address, what, name, !rest.is_empty()).map(Some)
                }
                _ => {
                    eprintln!("{USAGE}");
                    return ExitCode::from(2);
                }
            }
        }
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    let reason = match done {
        Ok(None) => return ExitCode::SUCCESS,
        Ok(Some(End::Asked | End::Here)) => "stopped",
        Ok(Some(End::There)) => "display",
        Ok(Some(End::Failed(e))) => {
            tracing::warn!(error = %e, "display");
            word(&e)
        }
        Ok(Some(End::Broken(e))) | Err(e) => {
            tracing::error!(error = %e, "ended");
            "broken"
        }
    };
    say(&json!({"ended": reason}));
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_are_named_by_kind() {
        let screen = Picture::Of(Source::Screen("eDP-1".into()));
        assert_eq!(picture("screen:eDP-1"), Some(screen));
        assert_eq!(picture("window:12"), Some(Picture::Of(Source::Window(12))));
        assert_eq!(picture("extend"), Some(Picture::Extend));
        for bad in ["", "screen:", "window:x", "eDP-1"] {
            assert_eq!(picture(bad), None, "{bad}");
        }
    }
}
