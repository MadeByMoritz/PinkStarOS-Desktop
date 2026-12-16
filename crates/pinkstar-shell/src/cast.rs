// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Wireless displays for the panel. The work is done by the program
//! `pinkstar-cast`: one run looks for displays while the list is open,
//! another one shows the picture. Both report a line of JSON at a time and
//! end when their input closes, also when the panel is gone.

use std::io::{BufRead, BufReader};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use serde::Deserialize;

const PROGRAM: &str = "pinkstar-cast";
/// The sound output the program brings along while it shows something.
pub const OUTPUT: &str = "pinkstar-cast";

/// A display in the network.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Display {
    pub id: String,
    pub name: String,
    pub model: String,
    pub address: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CastCommand {
    /// Look for displays, or stop looking.
    Search(bool),
    Show {
        display: Display,
        /// `screen:NAME`, `window:ID` or `extend`.
        what: String,
        sound: bool,
    },
    Stop,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CastEvent {
    Found(Display),
    /// The picture is on the display.
    Showing,
    Ended(Reason),
}

/// Why showing ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Reason {
    /// Here, on purpose.
    Stopped,
    /// On the display, or somebody else took it.
    Display,
    Unreachable,
    Unsupported,
    Refused,
    Lost,
    Broken,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Line {
    Found(Display),
    State(String),
    Ended(Reason),
}

/// The event in a line of the program, if it is one for the panel.
pub fn read_line(line: &str) -> Option<CastEvent> {
    match serde_json::from_str(line).ok()? {
        Line::Found(d) => Some(CastEvent::Found(d)),
        Line::State(s) => (s == "showing").then_some(CastEvent::Showing),
        Line::Ended(r) => Some(CastEvent::Ended(r)),
    }
}

type Listener = Arc<Mutex<Option<Box<dyn Fn(CastEvent) -> bool + Send>>>>;

/// One kind of run. Reports of a run that was ended are not passed on.
#[derive(Default)]
struct Run {
    input: Option<ChildStdin>,
    number: Arc<AtomicU64>,
}

impl Run {
    fn end(&mut self) {
        self.number.fetch_add(1, Ordering::Relaxed);
        self.input = None;
    }

    fn start(&mut self, args: &[&str], listener: &Listener) -> std::io::Result<()> {
        self.end();
        let mut child = Command::new(PROGRAM)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        self.input = child.stdin.take();
        let mine = self.number.load(Ordering::Relaxed);
        let number = Arc::clone(&self.number);
        let listener = Arc::clone(listener);
        std::thread::Builder::new()
            .name("pinkstar-cast".into())
            .spawn(move || follow(child, mine, &number, &listener))?;
        Ok(())
    }
}

fn follow(mut child: Child, mine: u64, number: &AtomicU64, listener: &Listener) {
    let tell = |e: CastEvent| {
        if number.load(Ordering::Relaxed) == mine {
            if let Some(f) = listener
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .as_ref()
            {
                f(e);
            }
        }
    };
    let mut ended = false;
    if let Some(out) = child.stdout.take() {
        for line in BufReader::new(out).lines().map_while(Result::ok) {
            if let Some(e) = read_line(&line) {
                ended |= matches!(e, CastEvent::Ended(_));
                tell(e);
            }
        }
    }
    let status = child.wait();
    if !ended && !status.is_ok_and(|s| s.success()) {
        tell(CastEvent::Ended(Reason::Broken));
    }
}

/// Runs the program and listens to it.
#[derive(Default)]
pub struct CastLink {
    search: Run,
    show: Run,
    listener: Listener,
}

impl CastLink {
    /// Where the reports go, given before the panel exists.
    pub fn listener(&self) -> CastListener {
        CastListener(Arc::clone(&self.listener))
    }

    pub fn command(&mut self, c: CastCommand) {
        let started = match c {
            CastCommand::Search(true) => self.search.start(&["find"], &self.listener),
            CastCommand::Search(false) => {
                self.search.end();
                Ok(())
            }
            CastCommand::Show {
                display,
                what,
                sound,
            } => {
                let mut args = vec!["show", &display.address, &what, "--name", &display.name];
                if sound {
                    args.push("--sound");
                }
                self.show.start(&args, &self.listener)
            }
            CastCommand::Stop => {
                self.show.end();
                Ok(())
            }
        };
        if let Err(e) = started {
            tracing::warn!(error = %e, "wireless displays not available");
            if let Some(f) = self
                .listener
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .as_ref()
            {
                f(CastEvent::Ended(Reason::Broken));
            }
        }
    }
}

/// See [`CastLink::listener`].
pub struct CastListener(Listener);

impl CastListener {
    pub fn set(&self, f: impl Fn(CastEvent) -> bool + Send + 'static) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Some(Box::new(f));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_are_read() {
        let d = read_line(
            r#"{"found":{"id":"a","name":"Küche","model":"TV","address":"10.0.0.2:8009"}}"#,
        );
        assert!(matches!(d, Some(CastEvent::Found(d)) if d.name == "Küche"));
        assert_eq!(read_line(r#"{"state":"connecting"}"#), None);
        assert_eq!(
            read_line(r#"{"state":"showing"}"#),
            Some(CastEvent::Showing)
        );
        assert_eq!(
            read_line(r#"{"ended":"display"}"#),
            Some(CastEvent::Ended(Reason::Display))
        );
        assert_eq!(read_line("nonsense"), None);
    }
}
