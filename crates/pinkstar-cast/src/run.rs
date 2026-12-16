// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! What runs while a display shows us: the screen or window from the
//! compositor, the encoders, and the way out.

use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::Arc;
use std::time::{Duration, Instant};

use pinkstar_cast::control::{Kind, Stream};
use pinkstar_cast::sender::Sender;
use pinkstar_cast::wfd::Agreement;
use pinkstar_ipc::client::Client;
use pinkstar_ipc::Request;
use pinkstar_screencast::{Cast, Source};
use serde_json::Value;

use crate::media::{self, Encoder, Media};

/// What goes to the display.
#[derive(Debug, Clone, PartialEq)]
pub enum Picture {
    Of(Source),
    /// A screen of its own, next to those that are there.
    Extend,
}

/// The compositor, asked to keep the screens on; it does so, and keeps the
/// additional screen, until this connection ends.
fn compositor(desktop: bool) -> Result<Client, String> {
    let path = pinkstar_ipc::socket_path().ok_or("no compositor")?;
    let mut client = Client::connect(&path).map_err(|e| e.to_string())?;
    ask(&mut client, &Request::Present { desktop })?;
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

/// How the picture gets to the display, agreed on with it.
pub enum Way {
    /// Encrypted streams that are sent again when something got lost.
    Cast {
        to: SocketAddr,
        streams: Vec<Stream>,
    },
    /// One stream with everything in it.
    Miracast {
        to: SocketAddr,
        from: u16,
        agreement: Agreement,
        key: Arc<AtomicBool>,
    },
}

pub struct Plan {
    pub way: Way,
    pub encoders: Vec<Encoder>,
    pub what: Picture,
    /// What people call the display.
    pub name: String,
    pub sound: bool,
}

/// The parts end in this order: first the encoders, then what they read from
/// and write to.
struct Running {
    media: Vec<Media>,
    cast: Cast,
    sender: Option<Sender>,
    /// Keeps the screens on, and the additional one there.
    _compositor: Option<Client>,
}

/// Tries the encoders in turn: the graphics card may refuse at the last
/// moment, the processor does it then.
fn first(
    encoders: &[Encoder],
    codec: &str,
    start: impl Fn(Encoder) -> Result<Media, String>,
) -> Result<Media, String> {
    let mut result = Err("no encoder for the display".to_owned());
    for e in encoders.iter().filter(|e| e.codec == codec) {
        result = start(*e);
        match &result {
            Ok(_) => break,
            Err(why) => tracing::warn!(encoder = ?e, why, "does not start"),
        }
    }
    result
}

impl Plan {
    fn run(self, gone: Arc<AtomicBool>) -> Result<Running, String> {
        let desktop = !matches!(self.what, Picture::Of(Source::Window(_)));
        let mut compositor = compositor(desktop)
            .inspect_err(|e| tracing::warn!(error = %e, "the screens may go off"))
            .ok();
        let what = match self.what {
            Picture::Of(source) => source,
            Picture::Extend => add_screen(compositor.as_mut().ok_or("no compositor")?, &self.name)?,
        };
        let cast = pinkstar_screencast::start(what, true, move || {
            gone.store(true, Ordering::Relaxed);
        })?;
        let node = cast.info.node;
        let (media, sender) = match self.way {
            Way::Cast { to, streams } => {
                let place = |want: fn(&Kind) -> bool| streams.iter().position(|s| want(&s.kind));
                let picture = place(|k| matches!(k, Kind::Video { .. })).ok_or("no picture")?;
                let heard = place(|k| matches!(k, Kind::Audio { .. }));
                let sender = Sender::start(to, &streams).map_err(|e| e.to_string())?;
                let input = sender.input().ok_or("no input")?;
                let start = sender.started();
                let feedback = sender.feedback();
                let video = first(&self.encoders, streams[picture].codec, |e| {
                    Media::picture(node, e, picture, start, input.clone(), &feedback)
                })?;
                let mut media = vec![video];
                if let Some(i) = heard.filter(|_| self.sound) {
                    match Media::sound(&self.name, i, start, input) {
                        Ok(m) => media.push(m),
                        Err(e) => tracing::warn!(error = %e, "no sound"),
                    }
                }
                (media, Some(sender))
            }
            Way::Miracast {
                to,
                from,
                agreement,
                key,
            } => {
                let sound = agreement.sound.then_some(self.name.as_str());
                let video = first(&self.encoders, "h264", |e| {
                    let key = Arc::clone(&key);
                    Media::transport(node, e, agreement.format, sound, to, from, key)
                })?;
                (vec![video], None)
            }
        };
        Ok(Running {
            media,
            cast,
            sender,
            _compositor: compositor,
        })
    }
}

/// The streams run, or why they do not.
pub type News = Result<(), String>;

/// Runs the streams until `over` is dropped. They have a thread of their
/// own, because starting and ending them may take as long as it likes: the
/// connection to the display has to stay alive, and ending has to work.
pub fn start(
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
            let feedback = running.sender.as_ref().map(Sender::feedback);
            let mut told = Instant::now();
            let mut silent = false;
            while let Err(RecvTimeoutError::Timeout) =
                ended.recv_timeout(Duration::from_millis(200))
            {
                // The picture comes first; without sound it goes on.
                let mut errors = running.media.iter().map(Media::error);
                if let Some(e) = errors.next().flatten() {
                    let _ = tell.send(Err(e));
                    break;
                }
                if let Some(e) = errors.flatten().next() {
                    if !std::mem::replace(&mut silent, true) {
                        tracing::warn!(error = %e, "sound ended");
                    }
                }
                if told.elapsed() > Duration::from_secs(10) {
                    told = Instant::now();
                    let node = running.cast.info.node;
                    let packets = feedback.as_ref().map(|f| f.packets());
                    tracing::info!(?packets, node, "streaming");
                }
            }
            drop(running);
        })
        .map_err(|e| e.to_string())?;
    Ok((told, over))
}
