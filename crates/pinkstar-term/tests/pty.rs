// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Real child processes on a pseudo terminal.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::time::{Duration, Instant};

use pinkstar_term::{Config, Event, ExitInfo, Key, KeyEvent, Modifiers, PtyCommand, Session, Size};
use rustix::event::{poll, PollFd, PollFlags};

/// Pumps the session until `done` holds or the PTY closes.
fn run_until(s: &mut Session, timeout: Duration, done: impl Fn(&Session) -> bool) {
    let end = Instant::now() + timeout;
    while Instant::now() < end && !s.is_closed() && !done(s) {
        let ready = {
            let fd = s.pty_fd();
            let mut fds = [PollFd::new(&fd, PollFlags::IN)];
            let ts = rustix::event::Timespec {
                tv_sec: 0,
                tv_nsec: 50_000_000,
            };
            poll(&mut fds, Some(&ts)).unwrap() > 0
        };
        if ready {
            s.on_readable().unwrap();
        }
    }
}

fn wait_exit(s: &mut Session) -> ExitInfo {
    let end = Instant::now() + Duration::from_secs(10);
    loop {
        run_until(s, Duration::from_millis(50), |_| false);
        if let Some(info) = s.check_child() {
            return info;
        }
        assert!(Instant::now() < end, "child did not exit");
    }
}

#[test]
fn runs_command_with_size_and_exit_code() {
    let cmd = PtyCommand::program(
        "/bin/sh",
        &[
            "-c",
            "printf 'hi\\033[31mred\\033[0m\\n'; stty size; echo $TERM $COLORTERM; exit 3",
        ],
    );
    let mut s = Session::spawn(Config::default(), &cmd, Size::new(30, 7)).unwrap();
    let info = wait_exit(&mut s);
    assert_eq!(info, ExitInfo::Code(3));
    let text = s.terminal().screen_text();
    assert!(text.contains("hired"), "{text}");
    assert!(text.contains("7 30"), "{text}");
    assert!(text.contains("xterm-256color truecolor"), "{text}");
    let row = s.terminal().view_row(0);
    assert_eq!(row.cell(2).fg, pinkstar_term::Color::indexed(1));
    let ev = s.terminal_mut().take_events();
    assert!(ev.contains(&Event::ChildExited(ExitInfo::Code(3))));
}

#[test]
fn input_reaches_the_child_and_resize_is_seen() {
    let cmd = PtyCommand::program("/bin/sh", &["-c", "read a; stty size; echo got:$a"]);
    let mut s = Session::spawn(Config::default(), &cmd, Size::new(40, 10)).unwrap();
    s.resize(Size {
        cols: 50,
        rows: 12,
        cell_width: 8,
        cell_height: 16,
    })
    .unwrap();
    for c in "hello".chars() {
        s.key_input(&KeyEvent::new(
            Key::Char(c),
            Modifiers::NONE,
            &c.to_string(),
        ))
        .unwrap();
    }
    s.key_input(&KeyEvent::key(Key::Enter, Modifiers::NONE))
        .unwrap();
    wait_exit(&mut s);
    let text = s.terminal().screen_text();
    assert!(text.contains("got:hello"), "{text}");
    assert!(text.contains("12 50"), "{text}");
}

#[test]
fn child_is_session_leader_with_controlling_tty() {
    // `ps -o` output parsing would depend on procps; read /proc instead:
    // field 6 of /proc/self/stat is the session id, field 7 the tty.
    let cmd = PtyCommand::program("/bin/sh", &["-c", "cut -d' ' -f1,6,7 /proc/$$/stat; tty"]);
    let mut s = Session::spawn(Config::default(), &cmd, Size::new(60, 5)).unwrap();
    wait_exit(&mut s);
    let text = s.terminal().screen_text();
    let first = text.lines().next().unwrap().to_string();
    let parts: Vec<&str> = first.split(' ').collect();
    assert_eq!(parts[0], parts[1], "not a session leader: {text}");
    assert_ne!(parts[2], "0", "no controlling tty: {text}");
    assert!(text.contains("/dev/pts/"), "{text}");
}

#[test]
fn paste_is_bounded_by_backpressure() {
    // The child never reads: the queue fills up and paste is refused.
    let cmd = PtyCommand::program("/bin/sh", &["-c", "sleep 5"]);
    let mut s = Session::spawn(Config::default(), &cmd, Size::new(40, 5)).unwrap();
    let chunk = "x".repeat(1024 * 1024);
    let mut refused = false;
    for _ in 0..20 {
        if s.paste(&chunk).is_err() {
            refused = true;
            break;
        }
    }
    assert!(refused);
    assert!(s.pty().queued() <= pinkstar_term::pty::MAX_WRITE_QUEUE);
}

#[test]
fn login_shell_starts() {
    let mut s = Session::spawn(
        Config::default(),
        &PtyCommand::login_shell(),
        Size::new(80, 24),
    )
    .unwrap();
    for c in "exit 7".chars() {
        s.key_input(&KeyEvent::new(
            Key::Char(c),
            Modifiers::NONE,
            &c.to_string(),
        ))
        .unwrap();
    }
    s.key_input(&KeyEvent::key(Key::Enter, Modifiers::NONE))
        .unwrap();
    assert_eq!(wait_exit(&mut s), ExitInfo::Code(7));
}

#[test]
fn child_starts_with_default_signal_dispositions() {
    // Like a terminal started from a script with `&`: SIGINT is ignored
    // in the parent. The child must not inherit that.
    // SAFETY: changing the disposition of SIGINT only affects this test
    // process, which does not rely on it.
    let old = unsafe { libc::signal(libc::SIGINT, libc::SIG_IGN) };
    let cmd = PtyCommand::program("/bin/sh", &["-c", "kill -INT $$; echo überlebt; exit 0"]);
    let spawned = Session::spawn(Config::default(), &cmd, Size::new(30, 7));
    // SAFETY: restores the disposition saved above.
    unsafe { libc::signal(libc::SIGINT, old) };
    let mut s = spawned.unwrap();
    assert_eq!(wait_exit(&mut s), ExitInfo::Signal(libc::SIGINT));
}

#[test]
fn programs_that_spin_on_after_the_hangup_are_ended() {
    let cmd = PtyCommand::program(
        "/bin/sh",
        &["-c", "trap : HUP; echo bereit; while :; do :; done"],
    );
    let mut s = Session::spawn(Config::default(), &cmd, Size::new(30, 7)).unwrap();
    run_until(&mut s, Duration::from_secs(10), |s| {
        s.terminal().screen_text().contains("bereit")
    });
    let process = format!("/proc/{}", s.pty().pid());
    assert!(std::path::Path::new(&process).exists());
    drop(s);
    pinkstar_term::hangup::finish();
    assert!(!std::path::Path::new(&process).exists());
}
