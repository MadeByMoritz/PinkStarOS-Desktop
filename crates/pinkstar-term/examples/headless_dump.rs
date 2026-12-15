// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Runs a program in a PTY without any window and prints the screen.
//!
//! ```text
//! headless_dump [--size 80x24] [--timeout SECS] [STEP ...] -- PROGRAM [ARGS ...]
//! ```
//!
//! Steps run in order:
//! - `wait:MS`            let the program run for MS milliseconds
//! - `wait-for:TEXT`      until TEXT is on the screen (5 s at most)
//! - `type:KEYS`          send keys; `<Esc>`, `<Enter>`, `<Tab>`, `<BS>`,
//!   `<Up>`, `<Down>`, `<Left>`, `<Right>`, `<Home>`, `<End>`, `<PgUp>`,
//!   `<PgDn>`, `<Del>`, `<Ins>`, `<F1>`..`<F12>`, `<C-x>`, `<A-x>`,
//!   `<S-Right>`, `<C-S-Left>` and `<lt>` for `<`
//! - `paste:TEXT`         paste (bracketed if the program asked for it)
//! - `click:COL:ROW`      left click (press and release), 0-based
//! - `drag:C1:R1:C2:R2`   left button drag
//! - `wheel-up:COL:ROW`, `wheel-down:COL:ROW`
//! - `resize:COLSxROWS`
//! - `dump`               print the screen
//! - `colors`             print colour and attribute runs of non-empty rows
//! - `expect:TEXT`        fail (exit code 1) unless TEXT is on the screen
//! - `expect-not:TEXT`    fail if TEXT is on the screen
//!
//! At the end the program gets `--timeout` seconds (default 5) to exit, then
//! the final screen is printed. `--log FILE` writes the raw program output
//! to FILE for debugging.

use std::process::ExitCode;
use std::time::{Duration, Instant};

use std::io::Write;

use pinkstar_term::{
    Config, Event, ExitInfo, Key, KeyEvent, Modifiers, MouseAction, MouseButton, MouseEvent, Pty,
    PtyCommand, ReadStatus, Size, Terminal,
};
use rustix::event::{poll, PollFd, PollFlags, Timespec};

/// A terminal and its program, driven by `poll`.
struct Runner {
    term: Terminal,
    pty: Pty,
    log: Option<std::fs::File>,
    closed: bool,
    exit: Option<ExitInfo>,
}

impl Runner {
    fn terminal(&self) -> &Terminal {
        &self.term
    }

    fn send(&mut self) {
        let out = self.term.take_output();
        if self.pty.write(&out).is_err() {
            eprintln!("input queue full");
        }
    }

    fn check_child(&mut self) -> Option<ExitInfo> {
        if self.exit.is_none() {
            if let Ok(Some(info)) = self.pty.try_wait() {
                self.exit = Some(info);
                self.term.child_exited(info);
            }
        }
        self.exit
    }
}

fn pump(s: &mut Runner, dur: Duration) {
    let end = Instant::now() + dur;
    let mut buf = vec![0u8; 65536];
    loop {
        let now = Instant::now();
        if now >= end || s.closed {
            break;
        }
        let left = end - now;
        let ts = Timespec {
            tv_sec: 0,
            tv_nsec: left.as_nanos().min(20_000_000) as i64,
        };
        let want_write = s.pty.wants_write();
        let ready = {
            let fd = s.pty.fd();
            let mut flags = PollFlags::IN;
            if want_write {
                flags |= PollFlags::OUT;
            }
            let mut fds = [PollFd::new(&fd, flags)];
            match poll(&mut fds, Some(&ts)) {
                Ok(n) if n > 0 => fds[0].revents(),
                _ => PollFlags::empty(),
            }
        };
        if ready.intersects(PollFlags::OUT) {
            let _ = s.pty.flush();
        }
        if ready.intersects(PollFlags::IN | PollFlags::HUP | PollFlags::ERR) {
            loop {
                match s.pty.read(&mut buf) {
                    Ok(ReadStatus::Data(n)) => {
                        if let Some(f) = &mut s.log {
                            let _ = f.write_all(&buf[..n]);
                        }
                        s.term.feed(&buf[..n]);
                    }
                    Ok(ReadStatus::WouldBlock) => break,
                    Ok(ReadStatus::Closed) => {
                        s.closed = true;
                        break;
                    }
                    Err(e) => {
                        eprintln!("read error: {e}");
                        s.closed = true;
                        break;
                    }
                }
            }
            s.send();
        }
    }
    s.check_child();
}

fn screen_has(s: &Runner, text: &str) -> bool {
    s.terminal().screen_text().contains(text)
}

fn dump(s: &Runner, label: &str) {
    let t = s.terminal();
    let size = t.size();
    println!(
        "----- {label} ({}x{}{}) -----",
        size.cols,
        size.rows,
        if t.is_alt_screen() { ", alt" } else { "" }
    );
    for r in 0..size.rows {
        println!("{:3}|{}", r, t.view_text(r));
    }
    match t.cursor() {
        Some(c) => println!("cursor {},{} {:?}", c.row, c.col, c.shape),
        None => println!("cursor hidden"),
    }
    if !t.title().is_empty() {
        println!("title: {}", t.title());
    }
}

fn colors(s: &Runner) {
    let t = s.terminal();
    for r in 0..t.size().rows {
        let row = t.view_row(r);
        if row.text().is_empty() {
            continue;
        }
        let mut runs: Vec<String> = Vec::new();
        let mut last = None;
        for col in 0..t.size().cols {
            let c = row.cell(col);
            let key = (c.fg, c.bg, c.flags.and(pinkstar_term::Flags::STYLE_MASK));
            if last != Some(key) {
                runs.push(format!(
                    "{col}:{:?}/{:?}/{:#x}",
                    c.fg.kind(),
                    c.bg.kind(),
                    key.2.bits()
                ));
                last = Some(key);
            }
        }
        println!("{r:3}| {}", runs.join(" "));
    }
}

fn parse_keys(spec: &str) -> Vec<KeyEvent> {
    let mut out = Vec::new();
    let mut rest = spec;
    while let Some(c) = rest.chars().next() {
        if c == '<' {
            if let Some(end) = rest.find('>') {
                let name = &rest[1..end];
                if let Some(ev) = named_key(name) {
                    out.push(ev);
                    rest = &rest[end + 1..];
                    continue;
                }
            }
        }
        out.push(KeyEvent::new(
            Key::Char(c.to_ascii_lowercase()),
            shift_for(c),
            &c.to_string(),
        ));
        rest = &rest[c.len_utf8()..];
    }
    out
}

fn shift_for(c: char) -> Modifiers {
    if c.is_ascii_uppercase() {
        Modifiers::SHIFT
    } else {
        Modifiers::NONE
    }
}

fn named_key(name: &str) -> Option<KeyEvent> {
    let mut mods = Modifiers::NONE;
    let mut base = name;
    while base.len() > 2 && base.as_bytes()[1] == b'-' {
        match base.as_bytes()[0] {
            b'C' => mods.ctrl = true,
            b'A' | b'M' => mods.alt = true,
            b'S' => mods.shift = true,
            _ => return None,
        }
        base = &base[2..];
    }
    let key = match base {
        "Esc" => Key::Escape,
        "Enter" | "CR" => Key::Enter,
        "Tab" => Key::Tab,
        "BS" => Key::Backspace,
        "Up" => Key::Up,
        "Down" => Key::Down,
        "Left" => Key::Left,
        "Right" => Key::Right,
        "Home" => Key::Home,
        "End" => Key::End,
        "PgUp" => Key::PageUp,
        "PgDn" => Key::PageDown,
        "Del" => Key::Delete,
        "Ins" => Key::Insert,
        "lt" => return Some(KeyEvent::new(Key::Char('<'), mods, "<")),
        "Space" => {
            return Some(KeyEvent::new(
                Key::Char(' '),
                mods,
                if mods.ctrl { "" } else { " " },
            ))
        }
        f if f.starts_with('F') && f.len() > 1 => Key::F(f[1..].parse().ok()?),
        c if c.chars().count() == 1 => {
            let ch = c.chars().next()?;
            let text = if mods.ctrl {
                String::new()
            } else {
                ch.to_string()
            };
            if ch.is_ascii_uppercase() {
                mods.shift = true;
            }
            return Some(KeyEvent::new(
                Key::Char(ch.to_ascii_lowercase()),
                mods,
                &text,
            ));
        }
        _ => return None,
    };
    Some(KeyEvent::key(key, mods))
}

fn mouse(s: &mut Runner, action: MouseAction, button: MouseButton, col: usize, row: usize) {
    let ev = MouseEvent {
        action,
        button,
        col,
        row,
        x: col as u32 * 8,
        y: row as u32 * 16,
        mods: Modifiers::NONE,
    };
    s.term.mouse_input(&ev);
    s.send();
}

fn nums(spec: &str) -> Vec<usize> {
    spec.split(':').filter_map(|v| v.parse().ok()).collect()
}

fn parse_size(spec: &str) -> Option<Size> {
    let (c, r) = spec.split_once('x')?;
    Some(Size {
        cols: c.parse().ok()?,
        rows: r.parse().ok()?,
        cell_width: 8,
        cell_height: 16,
    })
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(sep) = args.iter().position(|a| a == "--") else {
        eprintln!(
            "usage: headless_dump [--size CxR] [--timeout S] [STEP ...] -- PROGRAM [ARGS ...]"
        );
        return ExitCode::from(2);
    };
    let (opts, cmd) = (&args[..sep], &args[sep + 1..]);
    let Some(program) = cmd.first() else {
        eprintln!("no program given");
        return ExitCode::from(2);
    };
    let mut size = Size {
        cols: 80,
        rows: 24,
        cell_width: 8,
        cell_height: 16,
    };
    let mut timeout = 5u64;
    let mut log = None;
    let mut steps = Vec::new();
    let mut i = 0;
    while i < opts.len() {
        match opts[i].as_str() {
            "--size" => {
                i += 1;
                size = opts.get(i).and_then(|s| parse_size(s)).unwrap_or(size);
            }
            "--log" => {
                i += 1;
                log = opts.get(i).and_then(|p| std::fs::File::create(p).ok());
            }
            "--timeout" => {
                i += 1;
                timeout = opts.get(i).and_then(|s| s.parse().ok()).unwrap_or(timeout);
            }
            s => steps.push(s.to_string()),
        }
        i += 1;
    }
    let args: Vec<&str> = cmd[1..].iter().map(String::as_str).collect();
    let pcmd = PtyCommand::program(program, &args);
    let term = Terminal::new(Config::default(), size);
    let mut s = match Pty::spawn(&pcmd, size) {
        Ok(pty) => Runner {
            term,
            pty,
            log,
            closed: false,
            exit: None,
        },
        Err(e) => {
            eprintln!("cannot start {program}: {e}");
            return ExitCode::from(2);
        }
    };
    let mut ok = true;
    let mut dumps = 0;
    for step in &steps {
        let (cmd, arg) = step.split_once(':').unwrap_or((step.as_str(), ""));
        match cmd {
            "wait" => pump(&mut s, Duration::from_millis(arg.parse().unwrap_or(100))),
            "wait-for" => {
                let end = Instant::now() + Duration::from_secs(5);
                while !screen_has(&s, arg) && Instant::now() < end && !s.closed {
                    pump(&mut s, Duration::from_millis(30));
                }
                if !screen_has(&s, arg) {
                    eprintln!("wait-for timed out: {arg:?}");
                    ok = false;
                }
            }
            "type" => {
                for ev in parse_keys(arg) {
                    s.term.key_input(&ev);
                    s.send();
                    pump(&mut s, Duration::from_millis(15));
                }
            }
            "paste" => {
                s.term.paste(arg);
                s.send();
            }
            "click" => {
                let n = nums(arg);
                if n.len() == 2 {
                    mouse(&mut s, MouseAction::Press, MouseButton::Left, n[0], n[1]);
                    pump(&mut s, Duration::from_millis(30));
                    mouse(&mut s, MouseAction::Release, MouseButton::Left, n[0], n[1]);
                }
            }
            "drag" => {
                let n = nums(arg);
                if n.len() == 4 {
                    mouse(&mut s, MouseAction::Press, MouseButton::Left, n[0], n[1]);
                    pump(&mut s, Duration::from_millis(30));
                    mouse(&mut s, MouseAction::Motion, MouseButton::Left, n[2], n[3]);
                    pump(&mut s, Duration::from_millis(30));
                    mouse(&mut s, MouseAction::Release, MouseButton::Left, n[2], n[3]);
                }
            }
            "wheel-up" | "wheel-down" => {
                let n = nums(arg);
                if n.len() == 2 {
                    let b = if cmd == "wheel-up" {
                        MouseButton::WheelUp
                    } else {
                        MouseButton::WheelDown
                    };
                    mouse(&mut s, MouseAction::Press, b, n[0], n[1]);
                }
            }
            "resize" => {
                if let Some(sz) = parse_size(arg) {
                    s.term.resize(sz);
                    let _ = s.pty.resize(sz);
                }
            }
            "dump" => {
                pump(&mut s, Duration::from_millis(100));
                dumps += 1;
                dump(&s, &format!("dump {dumps}"));
            }
            "colors" => colors(&s),
            "expect" => {
                pump(&mut s, Duration::from_millis(100));
                if !screen_has(&s, arg) {
                    eprintln!("expected on screen: {arg:?}");
                    ok = false;
                }
            }
            "expect-not" => {
                pump(&mut s, Duration::from_millis(100));
                if screen_has(&s, arg) {
                    eprintln!("not expected on screen: {arg:?}");
                    ok = false;
                }
            }
            _ => {
                eprintln!("unknown step {step:?}");
                return ExitCode::from(2);
            }
        }
        pump(&mut s, Duration::from_millis(20));
    }
    let end = Instant::now() + Duration::from_secs(timeout);
    while s.check_child().is_none() && Instant::now() < end {
        pump(&mut s, Duration::from_millis(50));
    }
    dump(&s, "final");
    for ev in s.term.take_events() {
        match ev {
            Event::ChildExited(info) => println!("exit: {info:?}"),
            Event::Title(_) | Event::Bell => {}
            other => println!("event: {other:?}"),
        }
    }
    if s.check_child().is_none() {
        println!("still running after {timeout}s");
    }
    if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}
