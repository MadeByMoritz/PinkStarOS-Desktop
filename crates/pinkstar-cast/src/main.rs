// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! `pinkstar-cast`: finds wireless displays and shows a screen or a window
//! on one of them. The panel runs it and reads its reports, one JSON object
//! per line; closing its input ends it.
//!
//! ```text
//! pinkstar-cast find
//! pinkstar-cast show ADDRESS screen:eDP-1 | window:12 [--sound NAME]
//! ```

mod media;

use std::io::{Read, Write};
use std::net::SocketAddr;
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use media::{Encoder, Media};
use pinkstar_cast::control::{self, Control, Error, Event, Kind, Stream};
use pinkstar_cast::mdns;
use pinkstar_cast::rtp::Secret;
use pinkstar_cast::sender::Sender;
use pinkstar_screencast::Source;
use serde_json::{json, Value};
use tracing_subscriber::EnvFilter;

const USAGE: &str = "usage: pinkstar-cast find | show ADDRESS screen:NAME|window:ID [--sound NAME]";
/// As long as the list in the panel is open.
const SEARCH: Duration = Duration::from_secs(120);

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

fn source(text: &str) -> Option<Source> {
    match text.split_once(':')? {
        ("screen", name) if !name.is_empty() => Some(Source::Screen(name.to_owned())),
        ("window", id) => id.parse().ok().map(Source::Window),
        _ => None,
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

fn show(address: SocketAddr, what: Source, sound: Option<&str>) -> Result<End, String> {
    let stop = watch_input();
    gstreamer::init().map_err(|e| e.to_string())?;
    let encoders = media::encoders();
    if encoders.is_empty() {
        return Err("no encoder installed".into());
    }
    let streams = offers(&encoders, sound.is_some() && media::has_sound())?;
    say(&json!({"state": "connecting"}));
    let started = control::connect(address).and_then(|l| Control::start(l, &streams));
    let (mut control, answer) = match started {
        Ok(x) => x,
        Err(e) => return Ok(End::Failed(e)),
    };
    let taken: Vec<Stream> = answer
        .streams
        .iter()
        .filter_map(|i| streams.get(*i).cloned())
        .collect();
    let picture = taken
        .iter()
        .position(|s| matches!(s.kind, Kind::Video { .. }));
    let Some(picture) = picture else {
        control.stop();
        return Ok(End::Failed(Error::Unsupported));
    };
    let gone = Arc::new(AtomicBool::new(false));
    let result = (|| {
        let to = SocketAddr::new(address.ip(), answer.port);
        let sender = Sender::start(to, &taken).map_err(|e| e.to_string())?;
        let input = sender.input().ok_or("no input")?;
        let ended = Arc::clone(&gone);
        let cast = pinkstar_screencast::start(what, true, move || {
            ended.store(true, Ordering::Relaxed);
        })?;
        let feedback = sender.feedback();
        // The graphics card may refuse at the last moment; the processor
        // does it then.
        let mut video = Err("no encoder for the display".to_owned());
        for e in encoders.iter().filter(|e| e.codec == taken[picture].codec) {
            video = Media::picture(
                cast.info.node,
                *e,
                picture,
                sender.started(),
                input.clone(),
                &feedback,
            );
            match &video {
                Ok(_) => break,
                Err(why) => tracing::warn!(encoder = ?e, why, "does not start"),
            }
        }
        let video = video?;
        let audio = taken
            .iter()
            .position(|s| matches!(s.kind, Kind::Audio { .. }))
            .and_then(|i| {
                Media::sound(sound?, i, sender.started(), input.clone())
                    .inspect_err(|e| tracing::warn!(error = %e, "no sound"))
                    .ok()
            });
        drop(input);
        say(&json!({"state": "showing"}));
        let mut told = Instant::now();
        loop {
            if stop.load(Ordering::Relaxed) {
                return Ok(End::Asked);
            }
            if gone.load(Ordering::Relaxed) {
                return Ok(End::Here);
            }
            match control.poll() {
                Ok(None) => {}
                Ok(Some(Event::Ended)) => return Ok(End::There),
                Err(e) => return Ok(End::Failed(e)),
            }
            if let Some(e) = video.error() {
                return Ok(End::Broken(e));
            }
            if let Some(e) = audio.as_ref().and_then(Media::error) {
                tracing::warn!(error = %e, "sound ended");
            }
            if told.elapsed() > Duration::from_secs(10) {
                told = Instant::now();
                let (sent, again) = feedback.packets();
                tracing::info!(sent, again, flying = feedback.flying(picture), "streaming");
            }
        }
    })();
    control.stop();
    result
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
        ["show", address, what, rest @ ..] => match (address.parse(), source(what), rest) {
            (Ok(address), Some(what), []) => show(address, what, None).map(Some),
            (Ok(address), Some(what), ["--sound", name]) => {
                show(address, what, Some(name)).map(Some)
            }
            _ => {
                eprintln!("{USAGE}");
                return ExitCode::from(2);
            }
        },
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
    fn sources_are_named_by_kind() {
        assert_eq!(source("screen:eDP-1"), Some(Source::Screen("eDP-1".into())));
        assert_eq!(source("window:12"), Some(Source::Window(12)));
        for bad in ["", "screen:", "window:x", "eDP-1"] {
            assert_eq!(source(bad), None, "{bad}");
        }
    }
}
