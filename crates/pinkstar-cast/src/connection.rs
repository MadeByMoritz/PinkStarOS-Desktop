// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The connection to a display, whichever way it takes pictures: agreeing on
//! the stream, keeping in touch, letting go.

use std::net::{SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use aes::cipher::{Array, BlockCipherEncrypt, KeyInit};
use pinkstar_cast::control::{self, Control, Error, Kind, Stream};
use pinkstar_cast::mice::{Knock, Source};
use pinkstar_cast::rtp::Secret;
use pinkstar_cast::wfd::{self, Talk};

use crate::media::{self, Encoder};
use crate::run::Way;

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

/// Why there is no connection.
pub enum Failure {
    Display(Error),
    Here(String),
}

impl From<Error> for Failure {
    fn from(e: Error) -> Self {
        Failure::Display(e)
    }
}

impl From<String> for Failure {
    fn from(e: String) -> Self {
        Failure::Here(e)
    }
}

pub enum Connection {
    Cast {
        control: Control,
        address: SocketAddr,
    },
    Miracast {
        talk: Talk,
        knock: Knock,
        /// Tells the encoder to make a key frame.
        key: Arc<AtomicBool>,
    },
}

pub fn cast(
    address: SocketAddr,
    encoders: &[Encoder],
    sound: bool,
) -> Result<(Connection, Way), Failure> {
    let offered = offers(encoders, sound && media::has_sound())?;
    let link = control::connect(address)?;
    let (control, answer) = Control::start(link, &offered)?;
    let streams: Vec<Stream> = answer
        .streams
        .iter()
        .filter_map(|i| offered.get(*i).cloned())
        .collect();
    if !streams.iter().any(|s| matches!(s.kind, Kind::Video { .. })) {
        control.stop();
        return Err(Error::Unsupported.into());
    }
    let to = SocketAddr::new(address.ip(), answer.port);
    Ok((
        Connection::Cast { control, address },
        Way::Cast { to, streams },
    ))
}

/// The name of this computer and a number that stays the same, so a display
/// may remember us. It does not give away the number of the system.
fn ourselves() -> Result<Source, String> {
    let read = |p: &str| std::fs::read_to_string(p).map(|t| t.trim().to_owned());
    let name = read("/proc/sys/kernel/hostname").unwrap_or_else(|_| "PinkStarOS".into());
    let system = read("/etc/machine-id").ok();
    let system = system.and_then(|t| u128::from_str_radix(&t, 16).ok());
    let id = match system {
        Some(key) => {
            let mut block = Array::from(*b"pinkstar-cast id");
            aes::Aes128::new(&Array::from(key.to_be_bytes())).encrypt_block(&mut block);
            block.into()
        }
        None => random()?,
    };
    Ok(Source { name, id })
}

pub fn miracast(
    address: SocketAddr,
    encoders: &[Encoder],
    sound: bool,
    stop: &AtomicBool,
) -> Result<(Connection, Way), Failure> {
    if !encoders.iter().any(|e| e.codec == "h264") {
        return Err(Failure::Here("no encoder for H.264".into()));
    }
    let asked = || stop.load(Ordering::Relaxed);
    let (knock, tv) = Knock::wait(address, ourselves()?, wfd::PORT, asked)?;
    let here = tv.local_addr().map_err(|e| e.to_string())?.ip();
    // Free now; the stream takes it in a moment.
    let from = UdpSocket::bind((here, 0))
        .and_then(|s| s.local_addr())
        .map_err(|e| e.to_string())?
        .port();
    let session = u32::from_be_bytes(random()?);
    let sound = sound && media::has_transport_sound();
    let (talk, agreement) = match Talk::start(Box::new(tv), here, from, session, sound) {
        Ok(x) => x,
        Err(e) => {
            knock.stop();
            return Err(e.into());
        }
    };
    tracing::info!(?agreement, "miracast");
    let key = Arc::new(AtomicBool::new(false));
    let way = Way::Miracast {
        to: SocketAddr::new(address.ip(), agreement.port),
        from,
        agreement,
        key: Arc::clone(&key),
    };
    Ok((Connection::Miracast { talk, knock, key }, way))
}

impl Connection {
    /// Waits a moment for news; true once the display ended it.
    pub fn poll(&mut self) -> Result<bool, Error> {
        match self {
            Connection::Cast { control, .. } => Ok(control.poll()?.is_some()),
            Connection::Miracast { talk, key, .. } => match talk.poll()? {
                Some(wfd::Event::Ended) => Ok(true),
                Some(wfd::Event::KeyFrame) => {
                    key.store(true, Ordering::Relaxed);
                    Ok(false)
                }
                None => Ok(false),
            },
        }
    }

    /// Lets the display go back to what it was. `ended` if it wanted that.
    pub fn stop(self, ended: bool) {
        match self {
            Connection::Cast { control, address } => {
                let session = control.session().to_owned();
                if control.stop() || ended {
                    return;
                }
                let again =
                    control::connect(address).and_then(|l| control::stop_session(l, &session));
                if let Err(e) = again {
                    tracing::warn!(error = %e, "the display did not confirm the end");
                }
            }
            Connection::Miracast { talk, knock, .. } => {
                if !talk.stop() && !ended {
                    tracing::warn!("the display did not confirm the end");
                }
                knock.stop();
            }
        }
    }
}
