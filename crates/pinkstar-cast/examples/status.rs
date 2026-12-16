// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Asks a display what it is doing, without changing anything there.
#![allow(clippy::unwrap_used)]

use std::time::{Duration, Instant};

use pinkstar_cast::control::connect;
use pinkstar_cast::message::Message;

fn main() {
    let address = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut link = connect(address).unwrap();
    for (namespace, text) in [
        ("tp.connection", r#"{"type":"CONNECT"}"#),
        ("receiver", r#"{"type":"GET_STATUS","requestId":1}"#),
        (
            "receiver",
            r#"{"type":"GET_APP_AVAILABILITY","requestId":2,"appId":["0F5096E8"]}"#,
        ),
    ] {
        let m = Message {
            source: "sender-0".into(),
            destination: "receiver-0".into(),
            namespace: format!("urn:x-cast:com.google.cast.{namespace}"),
            text: text.into(),
        };
        link.write_all(&m.encode()).unwrap();
    }
    let (end, mut buf) = (Instant::now() + Duration::from_secs(3), Vec::new());
    while Instant::now() < end {
        let mut chunk = [0u8; 4096];
        if let Ok(n) = link.read(&mut chunk) {
            buf.extend_from_slice(&chunk[..n]);
        }
        while let Some(m) = Message::take(&mut buf).unwrap() {
            println!("{}", m.text);
        }
    }
}
