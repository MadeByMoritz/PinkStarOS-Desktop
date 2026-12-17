// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Hands words to the speech service (speech-dispatcher).

use std::process::{Command, Stdio};
use std::sync::mpsc::{channel, Sender};

use orbit_i18n::{language, Language};

/// Speaks on a thread of its own, so that a slow service never holds up a
/// window.
pub(super) struct Voice {
    words: Sender<(String, Language)>,
}

impl Voice {
    pub(super) fn start() -> std::io::Result<Self> {
        let (words, queue) = channel::<(String, Language)>();
        std::thread::Builder::new()
            .name("voice".into())
            .spawn(move || {
                while let Ok(mut next) = queue.recv() {
                    // Only the newest counts for somebody who moves fast.
                    while let Ok(newer) = queue.try_recv() {
                        next = newer;
                    }
                    say(&next.0, next.1);
                }
            })?;
        Ok(Self { words })
    }

    pub(super) fn say(&self, text: String) {
        if !text.is_empty() {
            let _ = self.words.send((text, language()));
        }
    }
}

/// A new text of the same priority ends the one being spoken.
fn say(text: &str, language: Language) {
    let code = match language {
        Language::German => "de",
        Language::English => "en",
    };
    let result = Command::new("spd-say")
        .args([
            "--application-name",
            "orbit",
            "--language",
            code,
            "--",
            text,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    match result {
        Ok(status) if status.success() => {}
        Ok(status) => eprintln!("orbit-kit: spd-say: {status}"),
        Err(e) => eprintln!("orbit-kit: spd-say: {e}"),
    }
}
