// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Changing the own password with `passwd(1)` on a pseudo terminal.
//!
//! AccountsService only sets password hashes and asks polkit for an
//! administrator; `passwd` checks the current password through PAM like
//! every other tool and applies the distribution's password rules. So the
//! application answers its prompts. [`Dialogue`] is the pure part that
//! reads the output and decides what to answer; [`run`] connects it to a
//! terminal. Neither ever logs what `passwd` prints, because the terminal
//! could echo a password.

use std::io;
use std::os::fd::OwnedFd;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use rustix::event::{poll, PollFd, PollFlags, Timespec};
use rustix::fs::{Mode, OFlags};
use rustix::io::Errno;
use rustix::pty::{grantpt, openpt, ptsname, unlockpt, OpenptFlags};
use rustix::termios::{tcgetattr, LocalModes};

/// How long the whole change may take; PAM waits a few seconds after a
/// wrong password, so this is generous.
const TIMEOUT: Duration = Duration::from_secs(20);

/// How long to wait for `passwd` to switch off echo after a prompt.
const ECHO_WAIT: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Changed,
    WrongCurrent,
    /// The new password broke a rule; the reason is German.
    Rejected(String),
    Mismatch,
    TooSoon,
    Failed,
}

impl Outcome {
    /// What the page shows.
    pub fn message(&self) -> String {
        match self {
            Outcome::Changed => "Das Passwort wurde geändert.".into(),
            Outcome::WrongCurrent => "Das aktuelle Passwort ist falsch.".into(),
            Outcome::Rejected(reason) => reason.clone(),
            Outcome::Mismatch => "Die Passwörter stimmen nicht überein.".into(),
            Outcome::TooSoon => "Das Passwort darf noch nicht wieder geändert werden.".into(),
            Outcome::Failed => "Das Passwort konnte nicht geändert werden.".into(),
        }
    }

    pub fn is_success(&self) -> bool {
        matches!(self, Outcome::Changed)
    }
}

/// What to do after a piece of output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    Wait,
    SendCurrent,
    SendNew,
    Done(Outcome),
}

/// The state of one conversation with `passwd`, running under `LC_ALL=C`.
#[derive(Debug, Default)]
pub struct Dialogue {
    /// Output after the last complete line.
    partial: String,
    new_prompts: u32,
    reason: Option<String>,
    mismatch: bool,
}

const GENERIC_REJECTION: &str = "Das neue Passwort wurde abgelehnt.";

impl Dialogue {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feed output as it arrives; chunks may split lines anywhere.
    pub fn feed(&mut self, chunk: &str) -> Step {
        self.partial.push_str(chunk);
        while let Some(end) = self.partial.find('\n') {
            let line: String = self.partial.drain(..=end).collect();
            if let Some(outcome) = self.line(line.trim()) {
                return Step::Done(outcome);
            }
        }
        let prompt = self.partial.trim().to_ascii_lowercase();
        if !prompt.ends_with(':') {
            return Step::Wait;
        }
        self.partial.clear();
        if prompt.ends_with("retype new password:")
            || prompt.ends_with("retype new unix password:")
            || prompt.ends_with("re-enter new password:")
        {
            return Step::SendNew;
        }
        if prompt.ends_with("new password:") || prompt.ends_with("new unix password:") {
            self.new_prompts += 1;
            if self.new_prompts > 1 {
                // A second prompt means the first answer was refused; the
                // user should pick another password instead of PAM retrying.
                return Step::Done(self.refused());
            }
            return Step::SendNew;
        }
        if prompt.ends_with("password:") && self.new_prompts == 0 {
            return Step::SendCurrent;
        }
        Step::Wait
    }

    /// The terminal closed without a clear result.
    pub fn finish(&self) -> Outcome {
        if self.mismatch {
            Outcome::Mismatch
        } else if let Some(reason) = &self.reason {
            Outcome::Rejected(reason.clone())
        } else {
            Outcome::Failed
        }
    }

    fn refused(&self) -> Outcome {
        if self.mismatch {
            Outcome::Mismatch
        } else {
            Outcome::Rejected(
                self.reason
                    .clone()
                    .unwrap_or_else(|| GENERIC_REJECTION.into()),
            )
        }
    }

    fn line(&mut self, line: &str) -> Option<Outcome> {
        let lower = line.to_ascii_lowercase();
        if lower.contains("updated successfully") {
            return Some(Outcome::Changed);
        }
        if lower.contains("you must wait longer") {
            return Some(Outcome::TooSoon);
        }
        if lower.contains("do not match") {
            self.mismatch = true;
            return None;
        }
        if let Some(rest) = lower
            .strip_prefix("bad password:")
            .or_else(|| lower.strip_prefix("bad:"))
        {
            self.reason = Some(reason(rest.trim()));
            return None;
        }
        if lower.contains("you must choose a longer password") {
            self.reason = Some(reason("too short"));
            return None;
        }
        if lower == "password unchanged" {
            // pam_unix says this when the new password is the old one;
            // passwd's own final line carries a "passwd:" prefix.
            self.reason = Some(reason("same as the old one"));
            return None;
        }
        if lower.contains("exhausted maximum number of retries") {
            return Some(self.refused());
        }
        if lower.contains("authentication token manipulation error")
            || lower.contains("authentication failure")
        {
            if self.mismatch {
                return Some(Outcome::Mismatch);
            }
            if self.new_prompts == 0 {
                return Some(Outcome::WrongCurrent);
            }
            return Some(self.refused());
        }
        None
    }
}

/// German text for the reasons pam_unix and pam_pwquality give.
fn reason(english: &str) -> String {
    let e = english.to_ascii_lowercase();
    if let Some(n) = e
        .strip_prefix("the password is shorter than ")
        .and_then(|r| r.split_whitespace().next())
        .and_then(|n| n.parse::<u32>().ok())
    {
        return format!("Das Passwort muss mindestens {n} Zeichen lang sein.");
    }
    let table: &[(&str, &str)] = &[
        ("short", "Das Passwort ist zu kurz."),
        ("palindrome", "Das Passwort ist ein Palindrom."),
        ("dictionary", "Das Passwort steht in einem Wörterbuch."),
        ("user name", "Das Passwort enthält den Benutzernamen."),
        ("username", "Das Passwort enthält den Benutzernamen."),
        ("similar", "Das neue Passwort ähnelt dem alten zu sehr."),
        ("same as the old", "Das neue Passwort ist das bisherige."),
        (
            "case changes only",
            "Das neue Passwort unterscheidet sich nur in der Groß- und Kleinschreibung.",
        ),
        (
            "rotated",
            "Das neue Passwort ist das alte in anderer Reihenfolge.",
        ),
        (
            "character classes",
            "Das Passwort braucht mehr verschiedene Zeichenarten.",
        ),
        ("monotonic", "Das Passwort enthält zu lange Zeichenfolgen."),
        (
            "same character",
            "Das Passwort wiederholt zu oft dasselbe Zeichen.",
        ),
        ("simple", "Das Passwort ist zu einfach."),
        ("simplistic", "Das Passwort ist zu einfach."),
        ("systematic", "Das Passwort ist zu einfach."),
        ("already used", "Das Passwort wurde schon einmal verwendet."),
    ];
    for (needle, german) in table {
        if e.contains(needle) {
            return (*german).into();
        }
    }
    GENERIC_REJECTION.into()
}

/// Change the password of the user running the application.
pub fn run(current: &str, new: &str) -> Outcome {
    match converse(current, new) {
        Ok(outcome) => outcome,
        Err(e) => {
            tracing::warn!("passwd konnte nicht laufen: {e}");
            Outcome::Failed
        }
    }
}

fn converse(current: &str, new: &str) -> io::Result<Outcome> {
    let master = openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY | OpenptFlags::CLOEXEC)?;
    grantpt(&master)?;
    unlockpt(&master)?;
    let name = ptsname(&master, Vec::new())?;
    let terminal = rustix::fs::open(
        name.as_c_str(),
        OFlags::RDWR | OFlags::NOCTTY | OFlags::CLOEXEC,
        Mode::empty(),
    )?;
    let mut child = spawn(terminal)?;
    let result = talk(&master, current, new);
    stop(&mut child);
    result
}

/// Start `passwd` with English messages, so [`Dialogue`] understands them.
/// The command and with it the parent's copies of the terminal are dropped
/// here, so reading the master sees the end when `passwd` exits.
fn spawn(terminal: OwnedFd) -> io::Result<Child> {
    let mut command = Command::new("passwd");
    command
        .env("LC_ALL", "C")
        .env("LANG", "C")
        .env_remove("LANGUAGE")
        .stdin(Stdio::from(terminal.try_clone()?))
        .stdout(Stdio::from(terminal.try_clone()?))
        .stderr(Stdio::from(terminal));
    command.spawn()
}

fn talk(master: &OwnedFd, current: &str, new: &str) -> io::Result<Outcome> {
    let deadline = Instant::now() + TIMEOUT;
    let mut dialogue = Dialogue::new();
    let mut buf = [0u8; 1024];
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Ok(Outcome::Failed);
        }
        let timeout = Timespec::try_from(left).map_err(io::Error::other)?;
        let mut fds = [PollFd::new(master, PollFlags::IN)];
        match poll(&mut fds, Some(&timeout)) {
            Ok(0) | Err(Errno::INTR) => continue,
            Ok(_) => {}
            Err(e) => return Err(e.into()),
        }
        let n = match rustix::io::read(master, &mut buf) {
            Ok(n) => n,
            Err(Errno::INTR) | Err(Errno::AGAIN) => continue,
            // Linux reports EIO on the master once the last terminal fd closed.
            Err(Errno::IO) => 0,
            Err(e) => return Err(e.into()),
        };
        if n == 0 {
            return Ok(dialogue.finish());
        }
        let text = String::from_utf8_lossy(buf.get(..n).unwrap_or_default()).into_owned();
        match dialogue.feed(&text) {
            Step::Wait => {}
            Step::SendCurrent => answer(master, current)?,
            Step::SendNew => answer(master, new)?,
            Step::Done(outcome) => return Ok(outcome),
        }
    }
}

/// Write one answer once the prompt switched echo off. PAM flushes pending
/// input when it changes the terminal mode, so writing earlier could lose
/// the answer.
fn answer(master: &OwnedFd, secret: &str) -> io::Result<()> {
    let until = Instant::now() + ECHO_WAIT;
    while Instant::now() < until {
        match tcgetattr(master) {
            Ok(t) if !t.local_modes.contains(LocalModes::ECHO) => break,
            Ok(_) => std::thread::sleep(Duration::from_millis(5)),
            Err(_) => break,
        }
    }
    let mut line = Vec::with_capacity(secret.len() + 1);
    line.extend_from_slice(secret.as_bytes());
    line.push(b'\n');
    let mut rest = line.as_slice();
    while !rest.is_empty() {
        match rustix::io::write(master, rest) {
            Ok(n) => rest = rest.get(n..).unwrap_or_default(),
            Err(Errno::INTR) | Err(Errno::AGAIN) => {}
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}

/// Let `passwd` finish on its own, or end it when it still waits for input
/// after a refused password. It is our own child, so killing it is safe.
fn stop(child: &mut Child) {
    let until = Instant::now() + Duration::from_secs(1);
    while Instant::now() < until {
        if let Ok(Some(_)) = child.try_wait() {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn steps(chunks: &[&str]) -> Vec<Step> {
        let mut d = Dialogue::new();
        chunks.iter().map(|c| d.feed(c)).collect()
    }

    #[test]
    fn successful_change() {
        assert_eq!(
            steps(&[
                "Changing password for kim.\nCurrent password: ",
                "\nNew password: ",
                "\nRetype new password: ",
                "\npasswd: password updated successfully\n",
            ]),
            vec![
                Step::SendCurrent,
                Step::SendNew,
                Step::SendNew,
                Step::Done(Outcome::Changed)
            ]
        );
    }

    #[test]
    fn old_style_prompts() {
        assert_eq!(
            steps(&[
                "(current) UNIX password: ",
                "Enter new UNIX password: ",
                "Retype new UNIX password: ",
                "passwd: all authentication tokens updated successfully.\n",
            ]),
            vec![
                Step::SendCurrent,
                Step::SendNew,
                Step::SendNew,
                Step::Done(Outcome::Changed)
            ]
        );
    }

    #[test]
    fn prompts_split_across_chunks() {
        assert_eq!(
            steps(&["Current pass", "word: "]),
            vec![Step::Wait, Step::SendCurrent]
        );
    }

    #[test]
    fn wrong_current_password() {
        assert_eq!(
            steps(&[
                "Current password: ",
                "\npasswd: Authentication token manipulation error\npasswd: password unchanged\n",
            ]),
            vec![Step::SendCurrent, Step::Done(Outcome::WrongCurrent)]
        );
    }

    #[test]
    fn weak_password_stops_at_the_second_prompt() {
        let out = steps(&[
            "Current password: ",
            "New password: ",
            "BAD PASSWORD: The password is shorter than 8 characters\nNew password: ",
        ]);
        assert_eq!(
            out.last(),
            Some(&Step::Done(Outcome::Rejected(
                "Das Passwort muss mindestens 8 Zeichen lang sein.".into()
            )))
        );
    }

    #[test]
    fn pam_unix_reasons() {
        let mut d = Dialogue::new();
        d.feed("Current password: New password: ");
        assert_eq!(d.feed("You must choose a longer password.\n"), Step::Wait);
        assert_eq!(
            d.feed("New password: "),
            Step::Done(Outcome::Rejected("Das Passwort ist zu kurz.".into()))
        );
        let mut d = Dialogue::new();
        for prompt in [
            "Current password: ",
            "New password: ",
            "Retype new password: ",
        ] {
            d.feed(prompt);
        }
        d.feed("Password unchanged\n");
        assert_eq!(
            d.feed("New password: "),
            Step::Done(Outcome::Rejected(
                "Das neue Passwort ist das bisherige.".into()
            ))
        );
    }

    #[test]
    fn mismatch_is_reported() {
        let mut d = Dialogue::new();
        d.feed("Current password: New password: Retype new password: ");
        assert_eq!(
            d.feed(
                "Sorry, passwords do not match.\npasswd: Authentication token manipulation error\n"
            ),
            Step::Done(Outcome::Mismatch)
        );
    }

    #[test]
    fn waiting_period() {
        assert_eq!(
            steps(&["You must wait longer to change your password.\n"]),
            vec![Step::Done(Outcome::TooSoon)]
        );
    }

    #[test]
    fn unknown_end_is_a_failure() {
        let mut d = Dialogue::new();
        d.feed("Current password: ");
        assert_eq!(d.finish(), Outcome::Failed);
    }

    #[test]
    fn reasons_are_translated() {
        assert_eq!(
            reason("it is too simplistic/systematic"),
            "Das Passwort ist zu einfach."
        );
        assert_eq!(reason("is a palindrome"), "Das Passwort ist ein Palindrom.");
        assert_eq!(
            reason("The password fails the dictionary check - it is based on a dictionary word"),
            "Das Passwort steht in einem Wörterbuch."
        );
        assert_eq!(reason("something new"), GENERIC_REJECTION);
    }

    #[test]
    fn messages_are_german() {
        assert!(Outcome::Changed.is_success());
        assert!(!Outcome::Failed.is_success());
        assert_eq!(
            Outcome::WrongCurrent.message(),
            "Das aktuelle Passwort ist falsch."
        );
    }
}
