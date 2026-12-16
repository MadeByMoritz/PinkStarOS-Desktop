// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The control connection: starts the mirroring receiver on a display,
//! offers the streams, and keeps the connection alive until one side ends.
//!
//! Displays identify themselves with certificates of their own making, so
//! the connection is encrypted but does not prove which device answers.

use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::message::Message;
use crate::rtp::{hex, Secret};

const US: &str = "sender-0";
const PLATFORM: &str = "receiver-0";
const CONNECTION: &str = "urn:x-cast:com.google.cast.tp.connection";
const HEARTBEAT: &str = "urn:x-cast:com.google.cast.tp.heartbeat";
const RECEIVER: &str = "urn:x-cast:com.google.cast.receiver";
const STREAMING: &str = "urn:x-cast:com.google.cast.webrtc";

/// The program for mirroring every display brings along.
const APP: &str = "0F5096E8";

/// How long single steps may take. Starting the program on the display is
/// the slow one.
const CONNECT: Duration = Duration::from_secs(5);
const LAUNCH: Duration = Duration::from_secs(20);
const ANSWER: Duration = Duration::from_secs(8);
/// Long enough for the display to say that it ended.
const FAREWELL: Duration = Duration::from_secs(3);
/// A read gives up after this, so nothing waits longer for its turn.
const TICK: Duration = Duration::from_millis(100);
const PING: Duration = Duration::from_secs(5);
/// Nothing heard for this long: the display is gone.
const SILENCE: Duration = Duration::from_secs(16);

/// Why a display did not take the picture, or stopped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// It does not answer.
    Unreachable(String),
    /// It cannot show the picture of a computer.
    Unsupported,
    /// It said no, in its own words.
    Refused(String),
    Timeout,
    /// The connection broke.
    Lost(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Unreachable(e) => write!(f, "not reachable: {e}"),
            Error::Unsupported => f.write_str("no mirroring receiver"),
            Error::Refused(e) => write!(f, "refused: {e}"),
            Error::Timeout => f.write_str("no answer in time"),
            Error::Lost(e) => write!(f, "connection lost: {e}"),
        }
    }
}

impl std::error::Error for Error {}

/// Any two-way connection whose reads give up after a while.
pub trait Link: Read + Write + Send {}
impl<T: Read + Write + Send> Link for T {}

/// Takes whatever certificate a display shows, see the module's text.
#[derive(Debug)]
struct AnyDevice(Arc<rustls::crypto::CryptoProvider>);

impl rustls::client::danger::ServerCertVerifier for AnyDevice {
    fn verify_server_cert(
        &self,
        _: &rustls::pki_types::CertificateDer<'_>,
        _: &[rustls::pki_types::CertificateDer<'_>],
        _: &rustls::pki_types::ServerName<'_>,
        _: &[u8],
        _: rustls::pki_types::UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

/// Opens the encrypted connection to a display.
pub fn connect(address: SocketAddr) -> Result<Box<dyn Link>, Error> {
    let unreachable = |e: &dyn std::fmt::Display| Error::Unreachable(e.to_string());
    let tcp = TcpStream::connect_timeout(&address, CONNECT).map_err(|e| unreachable(&e))?;
    tcp.set_nodelay(true).map_err(|e| unreachable(&e))?;
    // Displays know nothing of post-quantum key exchange; the larger
    // library for it would bring nothing here.
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = rustls::ClientConfig::builder_with_provider(Arc::clone(&provider))
        .with_safe_default_protocol_versions()
        .map_err(|e| unreachable(&e))?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(AnyDevice(provider)))
        .with_no_client_auth();
    let mut tls = rustls::ClientConnection::new(Arc::new(config), address.ip().into())
        .map_err(|e| unreachable(&e))?;
    let mut tcp = tcp;
    tcp.set_read_timeout(Some(CONNECT))
        .map_err(|e| unreachable(&e))?;
    while tls.is_handshaking() {
        tls.complete_io(&mut tcp).map_err(|e| unreachable(&e))?;
    }
    tcp.set_read_timeout(Some(TICK))
        .map_err(|e| unreachable(&e))?;
    Ok(Box::new(rustls::StreamOwned::new(tls, tcp)))
}

/// One stream of an offer.
#[derive(Clone)]
pub struct Stream {
    pub kind: Kind,
    /// Name in the offer, such as `h264` or `opus`.
    pub codec: &'static str,
    pub ssrc: u32,
    pub secret: Secret,
    pub bit_rate: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Video { width: u32, height: u32, rate: u32 },
    Audio { channels: u32 },
}

impl Kind {
    /// Payload types as every receiver takes them, whatever the codec.
    pub fn payload_type(self) -> u8 {
        match self {
            Kind::Video { .. } => 96,
            Kind::Audio { .. } => 127,
        }
    }

    /// Units of time in a second.
    pub fn clock(self) -> u32 {
        match self {
            Kind::Video { .. } => 90_000,
            Kind::Audio { .. } => 48_000,
        }
    }
}

/// How long the display holds frames back to play them evenly.
pub const DELAY: Duration = Duration::from_millis(400);

fn offer(streams: &[Stream], sequence: u32) -> Value {
    let streams: Vec<Value> = streams
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let mut v = json!({
                "index": i,
                "codecName": s.codec,
                "rtpProfile": "cast",
                "rtpPayloadType": s.kind.payload_type(),
                "ssrc": s.ssrc,
                "targetDelay": DELAY.as_millis() as u64,
                "aesKey": hex(&s.secret.key),
                "aesIvMask": hex(&s.secret.mask),
                "timeBase": format!("1/{}", s.kind.clock()),
                "receiverRtcpEventLog": false,
            });
            let more = match s.kind {
                Kind::Video {
                    width,
                    height,
                    rate,
                } => json!({
                    "type": "video_source",
                    "maxFrameRate": rate.to_string(),
                    "maxBitRate": s.bit_rate,
                    "errorRecoveryMode": "castv2",
                    "resolutions": [{"width": width, "height": height}],
                }),
                Kind::Audio { channels } => json!({
                    "type": "audio_source",
                    "bitRate": s.bit_rate,
                    "channels": channels,
                }),
            };
            if let (Value::Object(v), Value::Object(more)) = (&mut v, more) {
                v.extend(more);
            }
            v
        })
        .collect();
    json!({
        "type": "OFFER",
        "seqNum": sequence,
        "offer": {"castMode": "mirroring", "supportedStreams": streams},
    })
}

/// Which streams the display takes, and where they go.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer {
    pub port: u16,
    /// Numbers of the offered streams.
    pub streams: Vec<usize>,
}

fn answer(v: &Value) -> Result<Answer, Error> {
    if v["result"] != "ok" {
        let why = v["error"]["description"]
            .as_str()
            .map_or_else(|| v["error"].to_string(), str::to_owned);
        return Err(Error::Refused(why));
    }
    let a = &v["answer"];
    let port = a["udpPort"]
        .as_u64()
        .and_then(|p| u16::try_from(p).ok())
        .filter(|p| *p != 0)
        .ok_or_else(|| Error::Refused("no port".into()))?;
    let streams = a["sendIndexes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|i| usize::try_from(i.as_u64()?).ok())
        .collect();
    Ok(Answer { port, streams })
}

/// What the display tells later on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// Somebody ended the mirroring on the display.
    Ended,
}

/// A display that runs the mirroring receiver.
pub struct Control {
    link: Box<dyn Link>,
    buf: Vec<u8>,
    transport: String,
    session: String,
    heard: Instant,
    pinged: Instant,
    number: u32,
}

impl Control {
    fn new(link: Box<dyn Link>) -> Self {
        let now = Instant::now();
        Self {
            link,
            buf: Vec::new(),
            transport: String::new(),
            session: String::new(),
            heard: now,
            pinged: now,
            number: 0,
        }
    }

    /// Starts the receiver on the display and agrees on streams.
    pub fn start(link: Box<dyn Link>, streams: &[Stream]) -> Result<(Self, Answer), Error> {
        let mut me = Self::new(link);
        me.send(PLATFORM, CONNECTION, &json!({"type": "CONNECT"}))?;
        let id = me.next_number();
        me.send(
            PLATFORM,
            RECEIVER,
            &json!({"type": "LAUNCH", "requestId": id, "appId": APP}),
        )?;
        let (transport, session) = me.wait(LAUNCH, |m, v| {
            if m.namespace != RECEIVER {
                return None;
            }
            match v["type"].as_str()? {
                "LAUNCH_ERROR" => Some(Err(match v["reason"].as_str() {
                    Some("NOT_FOUND" | "NOT_ALLOWED") => Error::Unsupported,
                    why => Error::Refused(why.unwrap_or("launch error").to_owned()),
                })),
                "RECEIVER_STATUS" => running(v).map(Ok),
                _ => None,
            }
        })?;
        me.transport = transport;
        me.session = session;
        let to = me.transport.clone();
        me.send(&to, CONNECTION, &json!({"type": "CONNECT"}))?;
        let number = me.next_number();
        me.send(&to, STREAMING, &offer(streams, number))?;
        let answer = me.wait(ANSWER, |m, v| {
            let ours = m.namespace == STREAMING
                && v["type"] == "ANSWER"
                && v["seqNum"].as_u64().is_none_or(|n| n == u64::from(number));
            ours.then(|| answer(v))
        })?;
        Ok((me, answer))
    }

    fn next_number(&mut self) -> u32 {
        self.number += 1;
        self.number
    }

    fn send(&mut self, to: &str, namespace: &str, v: &Value) -> Result<(), Error> {
        let m = Message {
            source: US.into(),
            destination: to.into(),
            namespace: namespace.into(),
            text: v.to_string(),
        };
        self.link
            .write_all(&m.encode())
            .and_then(|()| self.link.flush())
            .map_err(|e| Error::Lost(e.to_string()))
    }

    /// The next message, or `None` after a moment without one. Keeps the
    /// connection alive on the way.
    fn receive(&mut self) -> Result<Option<(Message, Value)>, Error> {
        loop {
            if let Some(m) = Message::take(&mut self.buf).map_err(Error::Lost)? {
                self.heard = Instant::now();
                let v: Value = serde_json::from_str(&m.text).unwrap_or_default();
                if m.namespace == HEARTBEAT {
                    if v["type"] == "PING" {
                        self.send(&m.source.clone(), HEARTBEAT, &json!({"type": "PONG"}))?;
                    }
                    continue;
                }
                return Ok(Some((m, v)));
            }
            if self.heard.elapsed() > SILENCE {
                return Err(Error::Lost("silence".into()));
            }
            if self.pinged.elapsed() > PING {
                self.pinged = Instant::now();
                self.send(PLATFORM, HEARTBEAT, &json!({"type": "PING"}))?;
            }
            let mut chunk = [0u8; 4096];
            match self.link.read(&mut chunk) {
                Ok(0) => return Err(Error::Lost("closed".into())),
                Ok(n) => self.buf.extend_from_slice(&chunk[..n]),
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                    return Ok(None)
                }
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) => return Err(Error::Lost(e.to_string())),
            }
        }
    }

    fn wait<T>(
        &mut self,
        time: Duration,
        mut pick: impl FnMut(&Message, &Value) -> Option<Result<T, Error>>,
    ) -> Result<T, Error> {
        let end = Instant::now() + time;
        while Instant::now() < end {
            if let Some((m, v)) = self.receive()? {
                if let Some(done) = pick(&m, &v) {
                    return done;
                }
            }
        }
        Err(Error::Timeout)
    }

    /// Waits a moment for news. To be called all the time while the streams
    /// run, since this also answers the display's questions.
    pub fn poll(&mut self) -> Result<Option<Event>, Error> {
        let Some((m, v)) = self.receive()? else {
            return Ok(None);
        };
        let closed = m.namespace == CONNECTION && v["type"] == "CLOSE";
        let replaced = m.namespace == RECEIVER
            && v["type"] == "RECEIVER_STATUS"
            && running(&v).is_none_or(|(_, session)| session != self.session);
        Ok((closed || replaced).then_some(Event::Ended))
    }

    /// Ends the receiver, so the display goes back to what it was. Waits a
    /// moment for the display to confirm; false if it did not.
    pub fn stop(mut self) -> bool {
        let session = self.session.clone();
        self.end_session(&session)
    }

    fn end_session(&mut self, session: &str) -> bool {
        let id = self.next_number();
        let order = json!({"type": "STOP", "requestId": id, "sessionId": session});
        let done = self.send(PLATFORM, RECEIVER, &order).is_ok()
            && self
                .wait(FAREWELL, |m, v| {
                    let over = m.namespace == RECEIVER
                        && v["type"] == "RECEIVER_STATUS"
                        && running(v).is_none_or(|(_, s)| s != session);
                    over.then_some(Ok(()))
                })
                .is_ok();
        if !self.transport.is_empty() {
            let to = self.transport.clone();
            let _ = self.send(&to, CONNECTION, &json!({"type": "CLOSE"}));
        }
        let _ = self.send(PLATFORM, CONNECTION, &json!({"type": "CLOSE"}));
        done
    }

    /// Name of the session on the display, see [`stop_session`].
    pub fn session(&self) -> &str {
        &self.session
    }
}

/// Ends a session over a new connection, for when the old one broke and the
/// display still shows the last picture. Others' sessions are left alone.
pub fn stop_session(link: Box<dyn Link>, session: &str) -> Result<(), Error> {
    let mut c = Control::new(link);
    c.send(PLATFORM, CONNECTION, &json!({"type": "CONNECT"}))?;
    let id = c.next_number();
    c.send(
        PLATFORM,
        RECEIVER,
        &json!({"type": "GET_STATUS", "requestId": id}),
    )?;
    let there = c.wait(ANSWER, |m, v| {
        (m.namespace == RECEIVER && v["type"] == "RECEIVER_STATUS")
            .then(|| Ok(running(v).is_some_and(|(_, s)| s == session)))
    })?;
    if there && !c.end_session(session) {
        return Err(Error::Timeout);
    }
    Ok(())
}

/// Address and session of the receiver in a status message.
fn running(status: &Value) -> Option<(String, String)> {
    status["status"]["applications"]
        .as_array()?
        .iter()
        .find(|a| a["appId"] == APP)
        .and_then(|a| {
            Some((
                a["transportId"].as_str()?.to_owned(),
                a["sessionId"].as_str()?.to_owned(),
            ))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_are_taken_apart() {
        let v = json!({"type": "ANSWER", "result": "ok", "seqNum": 1,
            "answer": {"udpPort": 2345, "sendIndexes": [0, 1], "ssrcs": [3, 4]}});
        assert_eq!(
            answer(&v),
            Ok(Answer {
                port: 2345,
                streams: vec![0, 1]
            })
        );
        let v = json!({"type": "ANSWER", "result": "error",
            "error": {"code": 1, "description": "busy"}});
        assert_eq!(answer(&v), Err(Error::Refused("busy".into())));
        let v = json!({"result": "ok", "answer": {"udpPort": 0}});
        assert!(answer(&v).is_err());
    }

    #[test]
    fn offers_name_all_a_receiver_needs() {
        let secret = Secret {
            key: [1; 16],
            mask: [2; 16],
        };
        let v = offer(
            &[
                Stream {
                    kind: Kind::Audio { channels: 2 },
                    codec: "opus",
                    ssrc: 5,
                    secret,
                    bit_rate: 128_000,
                },
                Stream {
                    kind: Kind::Video {
                        width: 1920,
                        height: 1080,
                        rate: 30,
                    },
                    codec: "h264",
                    ssrc: 6,
                    secret,
                    bit_rate: 5_000_000,
                },
            ],
            7,
        );
        let s = &v["offer"]["supportedStreams"];
        assert_eq!(v["seqNum"], 7);
        assert_eq!(s[0]["type"], "audio_source");
        assert_eq!(s[0]["timeBase"], "1/48000");
        assert_eq!(s[1]["index"], 1);
        assert_eq!(s[1]["aesKey"], "01".repeat(16));
        assert_eq!(s[1]["resolutions"][0]["height"], 1080);
    }
}
