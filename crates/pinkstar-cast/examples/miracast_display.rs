// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! A Miracast display for tests without one: takes the stream like the real
//! ones and writes it into a file.
//!
//! ```text
//! cargo run -p pinkstar-cast --example miracast_display -- out.ts 7250
//! pinkstar-cast show miracast:127.0.0.1:7250 screen:eDP-1
//! ```
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::io::{ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream, UdpSocket};
use std::time::{Duration, Instant};

use pinkstar_cast::mice::ready_port;

const CAN: &str = "wfd_video_formats: 40 00 02 04 0001DEFF 053C7FFF 00000FFF 00 0000 0000 11 \
     none none, 01 04 0001DEFF 053C7FFF 00000FFF 00 0000 0000 11 none none\r\n\
     wfd_audio_codecs: LPCM 00000003 00, AAC 00000001 00\r\n";

struct Rtsp {
    link: TcpStream,
    buf: Vec<u8>,
    number: u32,
}

impl Rtsp {
    fn ask(&mut self, text: &str) {
        self.number += 1;
        let m = text.replace("CSEQ", &format!("CSeq: {}", self.number));
        self.link.write_all(m.as_bytes()).unwrap();
    }

    fn answer(&mut self, number: &str, body: &str) {
        let mut m = format!("RTSP/1.0 200 OK\r\nCSeq: {number}\r\n");
        if !body.is_empty() {
            m += &format!(
                "Content-Type: text/parameters\r\nContent-Length: {}\r\n",
                body.len()
            );
        }
        m += "\r\n";
        m += body;
        self.link.write_all(m.as_bytes()).unwrap();
    }

    /// Head and body of the next message; an error once the other side went.
    fn next(&mut self) -> Result<Option<(String, String)>, ()> {
        let mut chunk = [0u8; 4096];
        match self.link.read(&mut chunk) {
            Ok(0) => return Err(()),
            Ok(n) => self.buf.extend_from_slice(&chunk[..n]),
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
            Err(_) => return Err(()),
        }
        let text = String::from_utf8_lossy(&self.buf).into_owned();
        let Some((head, rest)) = text.split_once("\r\n\r\n") else {
            return Ok(None);
        };
        let length = head
            .lines()
            .find_map(|l| l.strip_prefix("Content-Length: "))
            .map_or(0, |n| n.trim().parse().unwrap());
        if rest.len() < length {
            return Ok(None);
        }
        self.buf.drain(..head.len() + 4 + length);
        Ok(Some((head.to_owned(), rest[..length].to_owned())))
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [out, port] = args.as_slice() else {
        panic!("miracast_display OUT PORT");
    };
    let door = TcpListener::bind(("0.0.0.0", port.parse::<u16>().unwrap())).unwrap();
    let (mut knock, from) = door.accept().unwrap();
    let mut buf = [0u8; 512];
    let n = knock.read(&mut buf).unwrap();
    let back = ready_port(&buf[..n]).unwrap();
    println!("{from} waits at port {back}");
    let link = TcpStream::connect((from.ip(), back)).unwrap();
    link.set_read_timeout(Some(Duration::from_millis(5)))
        .unwrap();
    let mut rtsp = Rtsp {
        link,
        buf: Vec::new(),
        number: 0,
    };
    let udp = UdpSocket::bind("0.0.0.0:0").unwrap();
    udp.set_nonblocking(true).unwrap();
    let here = udp.local_addr().unwrap().port();
    let mut file = std::fs::File::create(out).unwrap();
    let (mut packets, mut lost, mut last) = (0u32, 0u32, None::<u16>);
    let mut told = Instant::now();
    let mut session = String::new();
    loop {
        match rtsp.next() {
            Err(()) => break,
            Ok(None) => {}
            Ok(Some((head, body))) => {
                println!("{}", head.lines().next().unwrap());
                let field = |name: &str| {
                    head.lines()
                        .find_map(|l| l.strip_prefix(name))
                        .unwrap_or("")
                        .trim()
                        .to_owned()
                };
                let number = field("CSeq:");
                let target = "rtsp://localhost/wfd1.0/streamid=0";
                if head.starts_with("RTSP/1.0") {
                    assert!(head.starts_with("RTSP/1.0 200"), "{head}");
                    let given = field("Session:");
                    if session.is_empty() && !given.is_empty() {
                        session = given.split(';').next().unwrap().to_owned();
                        rtsp.ask(&format!(
                            "PLAY {target} RTSP/1.0\r\nCSEQ\r\nSession: {session}\r\n\r\n"
                        ));
                    }
                } else if head.starts_with("OPTIONS") {
                    rtsp.answer(&number, "");
                    rtsp.ask("OPTIONS * RTSP/1.0\r\nCSEQ\r\nRequire: org.wfa.wfd1.0\r\n\r\n");
                } else if head.starts_with("GET_PARAMETER") && !body.is_empty() {
                    let ports =
                        format!("wfd_client_rtp_ports: RTP/AVP/UDP;unicast {here} 0 mode=play\r\n");
                    rtsp.answer(&number, &format!("{CAN}{ports}"));
                } else {
                    println!("{body}");
                    rtsp.answer(&number, "");
                }
                if body.contains("SETUP") {
                    rtsp.ask(&format!(
                        "SETUP {target} RTSP/1.0\r\nCSEQ\r\n\
                         Transport: RTP/AVP/UDP;unicast;client_port={here}\r\n\r\n"
                    ));
                } else if body.contains("TEARDOWN") {
                    println!("stopped by the sender");
                    rtsp.ask(&format!(
                        "TEARDOWN {target} RTSP/1.0\r\nCSEQ\r\nSession: {session}\r\n\r\n"
                    ));
                }
            }
        }
        let mut p = [0u8; 2000];
        while let Ok(n) = udp.recv(&mut p) {
            let number = u16::from_be_bytes([p[2], p[3]]);
            lost += last.map_or(0, |l: u16| {
                u32::from(number.wrapping_sub(l).wrapping_sub(1))
            });
            last = Some(number);
            packets += 1;
            file.write_all(&p[12..n]).unwrap();
        }
        if told.elapsed() > Duration::from_secs(2) {
            told = Instant::now();
            println!("packets={packets} lost={lost}");
        }
    }
    println!("sender gone, packets={packets} lost={lost}");
}
