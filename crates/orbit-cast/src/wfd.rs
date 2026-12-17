// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Wi-Fi Display, better known as Miracast: the talk with the display about
//! what it can show. The protocol is RTSP with the roles of both sides mixed:
//! the display connects to us, then each side asks the other.
//!
//! The same talk happens whether the display is reached over Wi-Fi Direct or
//! over the network both are in.

use std::io::ErrorKind;
use std::net::IpAddr;
use std::time::{Duration, Instant};

use crate::control::{Error, Link};

/// Port the display connects to; what we tell it may differ, but this one
/// passes the firewalls that know Miracast.
pub const PORT: u16 = 7236;

const FEATURE: &str = "org.wfa.wfd1.0";
const TARGET: &str = "rtsp://localhost/wfd1.0";
const METHODS: &str = "org.wfa.wfd1.0, SETUP, TEARDOWN, PLAY, PAUSE, GET_PARAMETER, SET_PARAMETER";

/// For every single answer, and for the display to start playing.
const ANSWER: Duration = Duration::from_secs(8);
/// The display gives up when it hears nothing for this long.
const TIMEOUT: Duration = Duration::from_secs(30);
/// Well before that.
const ALIVE: Duration = Duration::from_secs(12);
const FAREWELL: Duration = Duration::from_secs(2);

/// Larger messages are nonsense.
const LIMIT: usize = 64 * 1024;

/// A picture size with its rate, and how Miracast calls it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Format {
    pub width: u32,
    pub height: u32,
    pub rate: u32,
    /// Bit in the table of CEA resolutions.
    cea: u32,
    /// Bit of the H.264 level it needs.
    level: u8,
}

/// What we send, best first. Every display has the last one.
const FORMATS: [Format; 5] = [
    Format::new(1920, 1080, 30, 7, 0x04),
    Format::new(1920, 1080, 25, 12, 0x04),
    Format::new(1280, 720, 30, 5, 0x01),
    Format::new(1280, 720, 25, 10, 0x01),
    Format::new(640, 480, 60, 0, 0x01),
];

impl Format {
    const fn new(width: u32, height: u32, rate: u32, cea: u32, level: u8) -> Self {
        Self {
            width,
            height,
            rate,
            cea,
            level,
        }
    }

    /// As we tell the display: this one format, constrained baseline.
    fn chosen(self) -> String {
        format!(
            "00 00 01 {:02X} {:08X} 00000000 00000000 00 0000 0000 00 none none",
            self.level,
            1u32 << self.cea
        )
    }
}

/// The best of our formats in the display's `wfd_video_formats`.
fn pick(text: &str) -> Option<Format> {
    // Two leading fields, then one group for each codec profile.
    let mut fields = text.split_whitespace().skip(2);
    let all: Vec<&str> = fields.by_ref().collect();
    let all = all.join(" ");
    let resolutions = all
        .split(',')
        .filter_map(|group| {
            let mut f = group.split_whitespace();
            let _profile = f.next()?;
            let level = u8::from_str_radix(f.next()?, 16).ok()?;
            Some((level, u32::from_str_radix(f.next()?, 16).ok()?))
        })
        .collect::<Vec<_>>();
    // The level names one bit; a display also plays what is below.
    FORMATS.into_iter().find(|format| {
        resolutions
            .iter()
            .any(|(level, cea)| cea & (1 << format.cea) != 0 && *level >= format.level)
    })
}

/// What both sides agreed on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Agreement {
    pub format: Format,
    /// AAC with two channels at 48 kHz; some displays only take raw sound.
    pub sound: bool,
    /// Where the display wants the stream.
    pub port: u16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// The display ended it.
    Ended,
    /// It lost something and needs a key frame.
    KeyFrame,
}

/// A request or an answer.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct Message {
    /// `OPTIONS * RTSP/1.0` or `RTSP/1.0 200 OK`.
    start: String,
    headers: Vec<(String, String)>,
    body: String,
}

impl Message {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    fn method(&self) -> &str {
        self.start.split_whitespace().next().unwrap_or_default()
    }

    /// The status of an answer; `None` for requests.
    fn status(&self) -> Option<u16> {
        let rest = self.start.strip_prefix("RTSP/1.0 ")?;
        rest.split_whitespace().next()?.parse().ok()
    }

    /// The value of a `name: value` line in the body.
    fn parameter(&self, name: &str) -> Option<&str> {
        self.body.lines().find_map(|l| {
            let (n, v) = l.split_once(':')?;
            n.trim().eq_ignore_ascii_case(name).then(|| v.trim())
        })
    }

    /// Takes a whole message off the front of `buf`.
    fn take(buf: &mut Vec<u8>) -> Result<Option<Self>, String> {
        // Some send empty lines between messages.
        let blank = buf.iter().take_while(|b| b"\r\n".contains(b)).count();
        buf.drain(..blank);
        let Some(end) = buf.windows(4).position(|w| w == b"\r\n\r\n") else {
            return if buf.len() > LIMIT {
                Err("endless header".into())
            } else {
                Ok(None)
            };
        };
        let head = String::from_utf8_lossy(&buf[..end]).into_owned();
        let mut lines = head.split("\r\n");
        let mut message = Message {
            start: lines.next().unwrap_or_default().to_owned(),
            headers: lines
                .filter_map(|l| l.split_once(':'))
                .map(|(n, v)| (n.trim().to_owned(), v.trim().to_owned()))
                .collect(),
            body: String::new(),
        };
        let length = match message.header("Content-Length") {
            Some(n) => n.parse::<usize>().map_err(|_| "bad length")?,
            None => 0,
        };
        if length > LIMIT {
            return Err("message too long".into());
        }
        let total = end + 4 + length;
        if buf.len() < total {
            return Ok(None);
        }
        message.body = String::from_utf8_lossy(&buf[end + 4..total]).into_owned();
        buf.drain(..total);
        Ok(Some(message))
    }

    fn encode(&self) -> Vec<u8> {
        let mut out = format!("{}\r\n", self.start);
        for (n, v) in &self.headers {
            out.push_str(&format!("{n}: {v}\r\n"));
        }
        if !self.body.is_empty() {
            out.push_str("Content-Type: text/parameters\r\n");
            out.push_str(&format!("Content-Length: {}\r\n", self.body.len()));
        }
        out.push_str("\r\n");
        out.push_str(&self.body);
        out.into_bytes()
    }
}

/// A display that plays our stream.
pub struct Talk {
    link: Box<dyn Link>,
    buf: Vec<u8>,
    number: u32,
    session: String,
    /// Our own port for the stream, which some displays want to know.
    from: u16,
    port: Option<u16>,
    playing: bool,
    ended: bool,
    key_wanted: bool,
    spoke: Instant,
    /// The last question is still open since then.
    asked: Option<Instant>,
}

impl Talk {
    /// Agrees with a display that just connected, until it wants to play.
    /// `here` is our address as the display sees it, `from` the port the
    /// stream will leave from.
    pub fn start(
        link: Box<dyn Link>,
        here: IpAddr,
        from: u16,
        session: u32,
        sound: bool,
    ) -> Result<(Self, Agreement), Error> {
        let mut me = Self {
            link,
            buf: Vec::new(),
            number: 0,
            session: format!("{session:08X}"),
            from,
            port: None,
            playing: false,
            ended: false,
            key_wanted: false,
            spoke: Instant::now(),
            asked: None,
        };
        me.ask("OPTIONS", "*", &[("Require", FEATURE)], "")?;
        let asked = "wfd_video_formats\r\nwfd_audio_codecs\r\nwfd_client_rtp_ports\r\n";
        let can = me.ask("GET_PARAMETER", TARGET, &[], asked)?;
        let format = can
            .parameter("wfd_video_formats")
            .and_then(pick)
            .ok_or(Error::Unsupported)?;
        let sound = sound
            && can.parameter("wfd_audio_codecs").is_some_and(|c| {
                c.split(',').any(|c| {
                    let mut f = c.split_whitespace();
                    f.next() == Some("AAC")
                        && f.next()
                            .and_then(|m| u32::from_str_radix(m, 16).ok())
                            .is_some_and(|m| m & 1 != 0)
                })
            });
        let ports = can
            .parameter("wfd_client_rtp_ports")
            .ok_or(Error::Unsupported)?
            .to_owned();
        let port = ports
            .split_whitespace()
            .nth(1)
            .and_then(|p| p.parse().ok())
            .filter(|p| *p != 0)
            .ok_or_else(|| Error::Refused("no port".into()))?;
        let host = match here {
            IpAddr::V4(a) => a.to_string(),
            IpAddr::V6(a) => format!("[{a}]"),
        };
        let mut body = format!("wfd_video_formats: {}\r\n", format.chosen());
        if sound {
            body.push_str("wfd_audio_codecs: AAC 00000001 00\r\n");
        }
        body.push_str(&format!(
            "wfd_presentation_URL: rtsp://{host}/wfd1.0/streamid=0 none\r\n\
             wfd_client_rtp_ports: {ports}\r\n"
        ));
        me.ask("SET_PARAMETER", TARGET, &[], &body)?;
        me.ask(
            "SET_PARAMETER",
            TARGET,
            &[],
            "wfd_trigger_method: SETUP\r\n",
        )?;
        let end = Instant::now() + ANSWER;
        while !me.playing {
            if me.ended {
                return Err(Error::Refused("the display went away".into()));
            }
            if Instant::now() > end {
                return Err(Error::Timeout);
            }
            me.listen()?;
        }
        let port = me.port.unwrap_or(port);
        Ok((
            me,
            Agreement {
                format,
                sound,
                port,
            },
        ))
    }

    fn send(&mut self, m: &Message) -> Result<(), Error> {
        tracing::debug!(start = m.start, body = m.body, "to the display");
        self.spoke = Instant::now();
        self.link
            .write_all(&m.encode())
            .and_then(|()| self.link.flush())
            .map_err(|e| Error::Lost(e.to_string()))
    }

    fn request(
        &mut self,
        method: &str,
        target: &str,
        more: &[(&str, &str)],
        body: &str,
    ) -> Result<(), Error> {
        self.number += 1;
        let mut headers = vec![("CSeq".to_owned(), self.number.to_string())];
        headers.extend(more.iter().map(|(n, v)| ((*n).to_owned(), (*v).to_owned())));
        self.send(&Message {
            start: format!("{method} {target} RTSP/1.0"),
            headers,
            body: body.to_owned(),
        })?;
        self.asked = Some(Instant::now());
        Ok(())
    }

    /// Asks and waits for the answer, serving the display meanwhile.
    fn ask(
        &mut self,
        method: &str,
        target: &str,
        more: &[(&str, &str)],
        body: &str,
    ) -> Result<Message, Error> {
        self.request(method, target, more, body)?;
        let end = Instant::now() + ANSWER;
        while Instant::now() < end {
            if let Some(answer) = self.listen()? {
                return match answer.status() {
                    Some(200) => Ok(answer),
                    _ => Err(Error::Refused(format!("{method}: {}", answer.start))),
                };
            }
            if self.ended {
                return Err(Error::Refused("the display went away".into()));
            }
        }
        Err(Error::Timeout)
    }

    /// Reads for a moment. Requests are served, an answer is returned.
    fn listen(&mut self) -> Result<Option<Message>, Error> {
        loop {
            if let Some(m) = Message::take(&mut self.buf).map_err(Error::Lost)? {
                tracing::debug!(start = m.start, body = m.body, "from the display");
                if m.status().is_some() {
                    // Answers to older questions are of no use any more.
                    let ours = m
                        .header("CSeq")
                        .is_none_or(|n| n.trim() == self.number.to_string());
                    if ours {
                        self.asked = None;
                        return Ok(Some(m));
                    }
                    continue;
                }
                self.serve(&m)?;
                return Ok(None);
            }
            let mut chunk = [0u8; 4096];
            match self.link.read(&mut chunk) {
                Ok(0) => {
                    if self.playing {
                        self.ended = true;
                        return Ok(None);
                    }
                    return Err(Error::Lost("closed".into()));
                }
                Ok(n) => self.buf.extend_from_slice(&chunk[..n]),
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                    return Ok(None)
                }
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) => return Err(Error::Lost(e.to_string())),
            }
        }
    }

    fn serve(&mut self, m: &Message) -> Result<(), Error> {
        let mut headers = vec![(
            "CSeq".to_owned(),
            m.header("CSeq").unwrap_or("0").to_owned(),
        )];
        let session = format!("{};timeout={}", self.session, TIMEOUT.as_secs());
        let mut status = "200 OK";
        match m.method() {
            "OPTIONS" => headers.push(("Public".into(), METHODS.into())),
            "SETUP" => {
                let transport = m.header("Transport").unwrap_or_default();
                let port = transport
                    .split(';')
                    .find_map(|p| p.trim().strip_prefix("client_port="))
                    .and_then(|p| p.split('-').next()?.parse().ok())
                    .filter(|p| *p != 0);
                match port {
                    Some(port) => {
                        self.port = Some(port);
                        headers.push(("Session".into(), session));
                        headers.push((
                            "Transport".into(),
                            format!(
                                "RTP/AVP/UDP;unicast;client_port={port};server_port={}",
                                self.from
                            ),
                        ));
                    }
                    None => status = "461 Unsupported Transport",
                }
            }
            "PLAY" => {
                self.playing = true;
                self.key_wanted = true;
                headers.push(("Session".into(), session));
                headers.push(("Range".into(), "npt=now-".into()));
            }
            "PAUSE" => headers.push(("Session".into(), session)),
            "TEARDOWN" => {
                self.ended = true;
                headers.push(("Session".into(), session));
            }
            // Either a sign of life or the wish for a key frame.
            "GET_PARAMETER" => {}
            "SET_PARAMETER" => self.key_wanted |= m.body.contains("wfd_idr_request"),
            _ => status = "501 Not Implemented",
        }
        self.send(&Message {
            start: format!("RTSP/1.0 {status}"),
            headers,
            body: String::new(),
        })
    }

    /// Waits a moment for news. To be called all the time while the stream
    /// runs, since this also keeps the connection alive.
    pub fn poll(&mut self) -> Result<Option<Event>, Error> {
        if self.asked.is_some_and(|t| t.elapsed() > TIMEOUT) {
            return Err(Error::Lost("silence".into()));
        }
        if self.asked.is_none() && self.spoke.elapsed() > ALIVE {
            self.request("GET_PARAMETER", TARGET, &[], "")?;
        }
        self.listen()?;
        if self.ended {
            return Ok(Some(Event::Ended));
        }
        Ok(std::mem::take(&mut self.key_wanted).then_some(Event::KeyFrame))
    }

    /// Lets the display go. Returns whether it confirmed.
    pub fn stop(mut self) -> bool {
        let body = "wfd_trigger_method: TEARDOWN\r\n";
        if self.ended || self.request("SET_PARAMETER", TARGET, &[], body).is_err() {
            return self.ended;
        }
        let end = Instant::now() + FAREWELL;
        while !self.ended && Instant::now() < end {
            if self.listen().is_err() {
                // Hanging up is an answer, too.
                return true;
            }
        }
        self.ended
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_best_common_format_wins() {
        let size = |t: &str| pick(t).map(|f| (f.width, f.height, f.rate));
        // A television, with both profiles.
        let tv = "40 00 02 04 0001DEFF 053C7FFF 00000FFF 00 0000 0000 11 none none, \
                  01 04 0001DEFF 053C7FFF 00000FFF 00 0000 0000 11 none none";
        assert_eq!(size(tv), Some((1920, 1080, 30)));
        // An older stick that ends at 720 lines.
        let stick = "28 00 01 01 00000CAF 00000000 00000000 00 0000 0000 00 none none";
        assert_eq!(size(stick), Some((1280, 720, 30)));
        assert_eq!(
            size("00 00 01 01 00000001 00000000 00000000 00 0000 0000 00 none none"),
            Some((640, 480, 60))
        );
        assert_eq!(size("none"), None);
    }

    #[test]
    fn the_chosen_format_is_written_as_one_bit() {
        assert_eq!(
            FORMATS[0].chosen(),
            "00 00 01 04 00000080 00000000 00000000 00 0000 0000 00 none none"
        );
    }

    #[test]
    fn messages_come_in_pieces() {
        let m = Message {
            start: "SET_PARAMETER rtsp://localhost/wfd1.0 RTSP/1.0".into(),
            headers: vec![("CSeq".into(), "4".into())],
            body: "wfd_idr_request\r\n".into(),
        };
        let bytes = m.encode();
        let mut buf = b"\r\n".to_vec();
        buf.extend_from_slice(&bytes[..bytes.len() - 3]);
        assert_eq!(Message::take(&mut buf), Ok(None));
        buf.extend_from_slice(&bytes[bytes.len() - 3..]);
        let back = Message::take(&mut buf);
        let Ok(Some(back)) = back else {
            panic!("{back:?}");
        };
        assert_eq!(
            (back.method(), back.body.as_str()),
            ("SET_PARAMETER", m.body.as_str())
        );
        assert_eq!(back.header("cseq"), Some("4"));
        assert!(buf.is_empty());
        let mut bad = b"X\r\nContent-Length: 99999999\r\n\r\n".to_vec();
        assert!(Message::take(&mut bad).is_err());
    }
}
