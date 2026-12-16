// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! A display for tests without a television: takes a stream like the real
//! ones and writes the picture into a file.
//!
//! ```text
//! openssl req -x509 -newkey rsa:2048 -nodes -subj /CN=tv -keyout key.pem -out cert.pem
//! cargo run -p pinkstar-cast --example display -- cert.pem key.pem out.h264 8009
//! pinkstar-cast show 127.0.0.1:8009 screen:eDP-1
//! ```
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeMap;
use std::io::{ErrorKind, Read, Write};
use std::net::{TcpListener, UdpSocket};
use std::sync::Arc;
use std::time::{Duration, Instant};

use pinkstar_cast::message::Message;
use pinkstar_cast::rtp::Secret;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use serde_json::{json, Value};

const APP: &str = "0F5096E8";

struct Lane {
    ssrc: u32,
    video: bool,
    secret: Secret,
    parts: BTreeMap<u32, (u16, BTreeMap<u16, Vec<u8>>)>,
    done: u32,
    highest: u32,
    frames: u32,
    bytes: usize,
    keys: u32,
}

fn bytes(v: &Value) -> [u8; 16] {
    let text = v.as_str().unwrap();
    std::array::from_fn(|i| u8::from_str_radix(&text[2 * i..2 * i + 2], 16).unwrap())
}

#[allow(deprecated)]
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [cert, key, out, port] = args.as_slice() else {
        panic!("display CERT KEY OUT PORT");
    };
    let cert = CertificateDer::from_pem_file(cert).unwrap();
    let key = PrivateKeyDer::from_pem_file(key).unwrap();
    let config = rustls::ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_no_client_auth()
    .with_single_cert(vec![cert], key)
    .unwrap();
    let listener = TcpListener::bind(("0.0.0.0", port.parse::<u16>().unwrap())).unwrap();
    let (tcp, from) = listener.accept().unwrap();
    println!("connection from {from}");
    tcp.set_read_timeout(Some(Duration::from_millis(5)))
        .unwrap();
    let mut tls = rustls::StreamOwned::new(
        rustls::ServerConnection::new(Arc::new(config)).unwrap(),
        tcp,
    );
    let udp = UdpSocket::bind("0.0.0.0:0").unwrap();
    udp.set_nonblocking(true).unwrap();
    let mut file = std::fs::File::create(out).unwrap();
    let mut lanes: Vec<Lane> = Vec::new();
    let mut buf = Vec::new();
    let (mut spoke, mut told) = (Instant::now(), Instant::now());
    let mut back = None;
    loop {
        let mut chunk = [0u8; 4096];
        match tls.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
            Err(_) => break,
        }
        while let Some(m) = Message::take(&mut buf).unwrap() {
            let v: Value = serde_json::from_str(&m.text).unwrap_or_default();
            let mut say = |source: &str, namespace: &str, v: Value| {
                let m = Message {
                    source: source.into(),
                    destination: "sender-0".into(),
                    namespace: format!("urn:x-cast:com.google.cast.{namespace}"),
                    text: v.to_string(),
                };
                tls.write_all(&m.encode()).unwrap();
                tls.flush().unwrap();
            };
            match v["type"].as_str().unwrap_or_default() {
                "PING" => say("receiver-0", "tp.heartbeat", json!({"type": "PONG"})),
                "LAUNCH" => say(
                    "receiver-0",
                    "receiver",
                    json!({"type": "RECEIVER_STATUS", "status": {"applications":
                        [{"appId": APP, "transportId": "t", "sessionId": "s"}]}}),
                ),
                "OFFER" => {
                    println!("offer {}", v["offer"]);
                    let offered = v["offer"]["supportedStreams"].as_array().unwrap();
                    let first = |kind| offered.iter().position(|s| s["type"] == kind);
                    let taken: Vec<usize> = [first("audio_source"), first("video_source")]
                        .into_iter()
                        .flatten()
                        .collect();
                    for i in &taken {
                        let s = &offered[*i];
                        lanes.push(Lane {
                            ssrc: s["ssrc"].as_u64().unwrap() as u32,
                            video: s["type"] == "video_source",
                            secret: Secret {
                                key: bytes(&s["aesKey"]),
                                mask: bytes(&s["aesIvMask"]),
                            },
                            parts: BTreeMap::new(),
                            done: 0,
                            highest: 0,
                            frames: 0,
                            bytes: 0,
                            keys: 0,
                        });
                    }
                    let port = udp.local_addr().unwrap().port();
                    say(
                        "t",
                        "webrtc",
                        json!({"type": "ANSWER", "seqNum": v["seqNum"], "result": "ok",
                            "answer": {"udpPort": port, "sendIndexes": taken, "ssrcs": [1, 2]}}),
                    );
                }
                "STOP" => {
                    println!("stopped by the sender");
                    say(
                        "receiver-0",
                        "receiver",
                        json!({"type": "RECEIVER_STATUS", "status": {}}),
                    );
                }
                _ => {}
            }
        }
        let mut p = [0u8; 2000];
        while let Ok((n, from)) = udp.recv_from(&mut p) {
            back = Some(from);
            if p[1] == 200 {
                continue;
            }
            let ssrc = u32::from_be_bytes(p[8..12].try_into().unwrap());
            let Some(lane) = lanes.iter_mut().find(|l| l.ssrc == ssrc) else {
                continue;
            };
            let id = lane.done + u32::from(p[13].wrapping_sub(lane.done as u8));
            if id >= lane.done + 128 {
                continue;
            }
            lane.highest = lane.highest.max(id);
            let last = u16::from_be_bytes([p[16], p[17]]);
            let number = u16::from_be_bytes([p[14], p[15]]);
            if number == 0 && p[12] & 0x80 != 0 {
                lane.keys += 1;
            }
            lane.parts
                .entry(id)
                .or_insert_with(|| (last, BTreeMap::new()))
                .1
                .insert(number, p[19..n].to_vec());
            while let Some((last, parts)) = lane.parts.get(&lane.done) {
                if parts.len() <= usize::from(*last) {
                    break;
                }
                let mut data: Vec<u8> = parts.values().flatten().copied().collect();
                lane.secret.apply(lane.done, &mut data);
                if lane.video {
                    file.write_all(&data).unwrap();
                }
                lane.parts.remove(&lane.done);
                lane.done += 1;
                lane.frames += 1;
                lane.bytes += data.len();
            }
        }
        if let Some(to) = back.filter(|_| spoke.elapsed() > Duration::from_millis(20)) {
            spoke = Instant::now();
            for lane in lanes.iter().filter(|l| l.done > 0) {
                let mut losses = Vec::new();
                for id in lane.done..=lane.highest {
                    match lane.parts.get(&id) {
                        None if id < lane.highest => losses.push([id as u8, 255, 255, 0]),
                        None => {}
                        Some((last, parts)) => {
                            for n in (0..=*last).filter(|n| !parts.contains_key(n)) {
                                let [a, b] = n.to_be_bytes();
                                losses.push([id as u8, a, b, 0]);
                            }
                        }
                    }
                }
                losses.truncate(100);
                let mut p = vec![0x8F, 206, 0, 0, 0, 0, 0, 1];
                p.extend_from_slice(&lane.ssrc.to_be_bytes());
                p.extend_from_slice(b"CAST");
                p.extend_from_slice(&[
                    (lane.done as u8).wrapping_sub(1),
                    losses.len() as u8,
                    1,
                    0x90,
                ]);
                losses.iter().for_each(|l| p.extend_from_slice(l));
                let words = (p.len() / 4 - 1) as u16;
                p[2..4].copy_from_slice(&words.to_be_bytes());
                let _ = udp.send_to(&p, to);
            }
        }
        if told.elapsed() > Duration::from_secs(2) {
            told = Instant::now();
            for l in &lanes {
                println!(
                    "video={} frames={} keys={} bytes={}",
                    l.video, l.frames, l.keys, l.bytes
                );
            }
        }
    }
    println!("sender gone");
}
