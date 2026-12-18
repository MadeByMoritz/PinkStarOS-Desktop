// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The whole way against a receiver of our own: it speaks the control
//! connection, loses every seventh packet, asks for it again and puts the
//! frames back together.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream, UdpSocket};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use orbit_cast::control::{stop_session, Control, Event, Kind, Stream};
use orbit_cast::message::Message;
use orbit_cast::rtp::Secret;
use orbit_cast::sender::{Encoded, Sender};

const SECRET: Secret = Secret {
    key: [3; 16],
    mask: [5; 16],
};

fn streams() -> Vec<Stream> {
    vec![Stream {
        kind: Kind::Video {
            width: 640,
            height: 360,
            rate: 30,
        },
        codec: "h264",
        ssrc: 77,
        secret: SECRET,
        bit_rate: 1_000_000,
    }]
}

struct Tv {
    link: TcpStream,
    buf: Vec<u8>,
}

impl Tv {
    fn next(&mut self) -> Message {
        loop {
            if let Ok(Some(m)) = Message::take(&mut self.buf) {
                return m;
            }
            let mut chunk = [0u8; 1024];
            let n = self.link.read(&mut chunk).unwrap_or(0);
            assert!(n > 0, "sender gone");
            self.buf.extend_from_slice(&chunk[..n]);
        }
    }

    fn say(&mut self, source: &str, namespace: &str, text: &str) {
        let m = Message {
            source: source.into(),
            destination: "sender-0".into(),
            namespace: format!("urn:x-cast:com.google.cast.{namespace}"),
            text: text.into(),
        };
        self.link
            .write_all(&m.encode())
            .unwrap_or_else(|e| panic!("{e}"));
    }
}

const STATUS: &str = r#"{"type":"RECEIVER_STATUS","status":{"applications":[
    {"appId":"0F5096E8","transportId":"t-1","sessionId":"s-1"}]}}"#;

#[test]
fn a_display_is_started_fed_and_stopped() {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap_or_else(|e| panic!("{e}"));
    let address = listener.local_addr().unwrap_or_else(|e| panic!("{e}"));
    let udp = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap_or_else(|e| panic!("{e}"));
    let port = udp.local_addr().map(|a| a.port()).unwrap_or_default();
    let (seen, log) = mpsc::channel();
    let tv = std::thread::spawn(move || {
        let (link, _) = listener.accept().unwrap_or_else(|e| panic!("{e}"));
        let mut tv = Tv {
            link,
            buf: Vec::new(),
        };
        assert!(tv.next().text.contains("CONNECT"));
        assert!(tv.next().text.contains("LAUNCH"));
        tv.say("receiver-0", "tp.heartbeat", r#"{"type":"PING"}"#);
        // Another program still runs first.
        tv.say(
            "receiver-0",
            "receiver",
            r#"{"type":"RECEIVER_STATUS","status":{"applications":[{"appId":"X"}]}}"#,
        );
        tv.say("receiver-0", "receiver", STATUS);
        assert!(tv.next().text.contains("PONG"));
        let hello = tv.next();
        assert_eq!(hello.destination, "t-1");
        assert!(tv.next().text.contains("OFFER"));
        tv.say(
            "t-1",
            "webrtc",
            &format!(
                r#"{{"type":"ANSWER","result":"ok","seqNum":2,"answer":{{"udpPort":{port},"sendIndexes":[0],"ssrcs":[78]}}}}"#
            ),
        );
        let _ = seen.send(tv.next().text);
        // Somebody else's status says nothing about ours.
        tv.say("receiver-0", "receiver", STATUS);
        tv.say(
            "receiver-0",
            "receiver",
            r#"{"type":"RECEIVER_STATUS","status":{}}"#,
        );
        let _ = seen.send(tv.next().text);
        let _ = seen.send(tv.next().text);
    });

    let link = TcpStream::connect(address).unwrap_or_else(|e| panic!("{e}"));
    let _ = link.set_read_timeout(Some(Duration::from_millis(50)));
    let (mut control, answer) =
        Control::start(Box::new(link), &streams()).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!((answer.port, answer.streams.as_slice()), (port, &[0][..]));
    assert_eq!(control.poll(), Ok(None));

    let sender = Sender::start((Ipv4Addr::LOCALHOST, port).into(), &streams())
        .unwrap_or_else(|e| panic!("{e}"));
    let input = sender.input().unwrap_or_else(|| panic!("no input"));
    let wanted: Vec<Vec<u8>> = (0..300usize)
        .map(|n| (0..(n * 97) % 9000).map(|i| (i * n) as u8).collect())
        .collect();
    let frames = wanted.clone();
    std::thread::spawn(move || {
        for (n, data) in frames.into_iter().enumerate() {
            let _ = input.send(Encoded {
                stream: 0,
                key: n == 0,
                at: Duration::from_millis(33 * n as u64),
                data,
            });
            std::thread::sleep(Duration::from_millis(2));
        }
        // The thread of the sender ends when nobody can feed it any more.
        std::thread::sleep(Duration::from_secs(3));
    });
    let got = receive(&udp, wanted.len());
    for (n, (a, b)) in got.iter().zip(&wanted).enumerate() {
        assert!(a == b, "frame {n} differs");
    }
    assert!(sender.feedback().packets().1 > 50, "nothing was sent again");
    assert!(control.stop());
    let last: Vec<String> = log.iter().collect();
    assert!(last[0].contains("STOP") && last[0].contains("s-1"));
    assert!(last[1].contains("CLOSE") && last[2].contains("CLOSE"));
    tv.join().unwrap_or_else(|_| panic!("display failed"));
}

/// A display that tells which session runs, then takes `orders` messages.
fn status_display(session: &'static str, orders: usize) -> (TcpStream, mpsc::Receiver<String>) {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap_or_else(|e| panic!("{e}"));
    let address = listener.local_addr().unwrap_or_else(|e| panic!("{e}"));
    let (seen, log) = mpsc::channel();
    std::thread::spawn(move || {
        let (link, _) = listener.accept().unwrap_or_else(|e| panic!("{e}"));
        let mut tv = Tv {
            link,
            buf: Vec::new(),
        };
        assert!(tv.next().text.contains("CONNECT"));
        assert!(tv.next().text.contains("GET_STATUS"));
        tv.say("receiver-0", "receiver", &STATUS.replace("s-1", session));
        for _ in 0..orders {
            let _ = seen.send(tv.next().text);
            tv.say(
                "receiver-0",
                "receiver",
                r#"{"type":"RECEIVER_STATUS","status":{}}"#,
            );
        }
    });
    let link = TcpStream::connect(address).unwrap_or_else(|e| panic!("{e}"));
    let _ = link.set_read_timeout(Some(Duration::from_millis(50)));
    (link, log)
}

#[test]
fn a_session_left_behind_is_ended_but_not_that_of_others() {
    let (link, log) = status_display("s-1", 1);
    assert_eq!(stop_session(Box::new(link), "s-1"), Ok(()));
    assert!(log.recv().is_ok_and(|t| t.contains("STOP")));
    let (link, log) = status_display("s-2", 0);
    assert_eq!(stop_session(Box::new(link), "s-1"), Ok(()));
    assert!(log.recv().is_err());
}

/// Plays a receiver behind a bad connection until `count` frames are whole.
fn receive(udp: &UdpSocket, count: usize) -> Vec<Vec<u8>> {
    let _ = udp.set_read_timeout(Some(Duration::from_millis(10)));
    let mut frames: BTreeMap<u32, BTreeMap<u16, Vec<u8>>> = BTreeMap::new();
    let mut sizes: BTreeMap<u32, u16> = BTreeMap::new();
    let (mut done, mut highest, mut arrived) = (0u32, 0u32, 0u32);
    let mut clock = false;
    let mut back = None;
    let mut spoke = Instant::now();
    let end = Instant::now() + Duration::from_secs(20);
    while (done as usize) < count {
        assert!(Instant::now() < end, "only {done} frames");
        let mut buf = [0u8; 2000];
        if let Ok((n, from)) = udp.recv_from(&mut buf) {
            back = Some(from);
            let p = &buf[..n];
            if p[1] == 200 {
                clock = true;
            } else {
                assert!(clock, "frames before the clock");
                arrived += 1;
                if arrived % 7 != 0 {
                    // Back from 8 bits, looking ahead from what is done.
                    let id = done + u32::from(p[13].wrapping_sub(done as u8));
                    if id < done + 128 {
                        highest = highest.max(id);
                        sizes.insert(id, u16::from_be_bytes([p[16], p[17]]));
                        frames
                            .entry(id)
                            .or_default()
                            .insert(u16::from_be_bytes([p[14], p[15]]), p[19..].to_vec());
                    }
                }
            }
        }
        while frames
            .get(&done)
            .is_some_and(|f| f.len() == usize::from(sizes[&done]) + 1)
        {
            done += 1;
        }
        let Some(to) = back.filter(|_| spoke.elapsed() > Duration::from_millis(15)) else {
            continue;
        };
        spoke = Instant::now();
        let mut losses = Vec::new();
        for id in done..=highest {
            match frames.get(&id) {
                None => losses.push([id as u8, 0xFF, 0xFF, 0]),
                Some(f) => {
                    for n in (0..=sizes[&id]).filter(|n| !f.contains_key(n)) {
                        let [a, b] = n.to_be_bytes();
                        losses.push([id as u8, a, b, 0]);
                    }
                }
            }
        }
        losses.truncate(200);
        let mut p = vec![0x8F, 206, 0, 0];
        p.extend_from_slice(&78u32.to_be_bytes());
        p.extend_from_slice(&77u32.to_be_bytes());
        p.extend_from_slice(b"CAST");
        p.extend_from_slice(&[(done as u8).wrapping_sub(1), losses.len() as u8, 1, 0x90]);
        for l in losses {
            p.extend_from_slice(&l);
        }
        let words = (p.len() / 4 - 1) as u16;
        p[2..4].copy_from_slice(&words.to_be_bytes());
        // Before the first frame there is nothing to confirm.
        if done > 0 {
            let _ = udp.send_to(&p, to);
        }
    }
    frames
        .into_iter()
        .map(|(id, parts)| {
            let mut data: Vec<u8> = parts.into_values().flatten().collect();
            SECRET.apply(id, &mut data);
            data
        })
        .collect()
}

#[test]
fn somebody_else_takes_the_display() {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap_or_else(|e| panic!("{e}"));
    let address = listener.local_addr().unwrap_or_else(|e| panic!("{e}"));
    std::thread::spawn(move || {
        let (link, _) = listener.accept().unwrap_or_else(|e| panic!("{e}"));
        let mut tv = Tv {
            link,
            buf: Vec::new(),
        };
        tv.next();
        tv.next();
        tv.say("receiver-0", "receiver", STATUS);
        tv.next();
        tv.next();
        tv.say(
            "t-1",
            "webrtc",
            r#"{"type":"ANSWER","result":"ok","answer":{"udpPort":9,"sendIndexes":[0]}}"#,
        );
        tv.say(
            "receiver-0",
            "receiver",
            r#"{"type":"RECEIVER_STATUS","status":{"applications":[{"appId":"X"}]}}"#,
        );
        std::thread::sleep(Duration::from_secs(2));
    });
    let link = TcpStream::connect(address).unwrap_or_else(|e| panic!("{e}"));
    let _ = link.set_read_timeout(Some(Duration::from_millis(50)));
    let (mut control, _) =
        Control::start(Box::new(link), &streams()).unwrap_or_else(|e| panic!("{e}"));
    let end = Instant::now() + Duration::from_secs(2);
    while Instant::now() < end {
        if control.poll() == Ok(Some(Event::Ended)) {
            return;
        }
    }
    panic!("not noticed");
}

#[test]
fn silent_display_reopens_the_picture_gate_and_requests_a_keyframe() {
    let udp = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap_or_else(|e| panic!("{e}"));
    let sender = Sender::start(
        udp.local_addr().unwrap_or_else(|e| panic!("{e}")),
        &streams(),
    )
    .unwrap_or_else(|e| panic!("{e}"));
    let input = sender.input().unwrap_or_else(|| panic!("no input"));
    let limit = orbit_cast::sender::picture_limit(30);
    for id in 0..limit {
        assert!(input
            .send(Encoded {
                stream: 0,
                key: id == 0,
                at: Duration::ZERO,
                data: vec![0; 64]
            })
            .is_ok());
    }
    let feedback = sender.feedback();
    let deadline = Instant::now() + Duration::from_secs(3);
    while feedback.flying(0) != limit && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(feedback.flying(0), limit);
    while feedback.flying(0) != 0 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(feedback.flying(0), 0);
    assert!(feedback.take_key_wanted());
    assert!(!feedback.take_key_wanted());
}
