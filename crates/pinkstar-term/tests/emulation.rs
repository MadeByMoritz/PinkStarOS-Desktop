// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Sequence tests: input bytes against expected screen content and
//! attributes, grouped by sequence family.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use pinkstar_term::{
    ClipboardKind, Color, Config, CursorShape, Damage, Event, Flags, Key, KeyEvent, Modifiers,
    MouseAction, MouseButton, MouseEvent, PromptMark, Rgb, Size, Terminal, Underline,
};

fn term(cols: usize, rows: usize) -> Terminal {
    Terminal::new(Config::default(), Size::new(cols, rows))
}

fn feed(t: &mut Terminal, s: &str) {
    t.feed(s.as_bytes());
}

fn lines(t: &Terminal) -> Vec<String> {
    (0..t.size().rows).map(|r| t.view_text(r)).collect()
}

fn cursor(t: &Terminal) -> (usize, usize) {
    let c = t.cursor().unwrap();
    (c.row, c.col)
}

fn out(t: &mut Terminal) -> String {
    String::from_utf8(t.take_output()).unwrap()
}

// ---- printing and wrapping ----

#[test]
fn autowrap_and_pending_wrap() {
    let mut t = term(4, 3);
    feed(&mut t, "abcdef");
    assert_eq!(lines(&t), ["abcd", "ef", ""]);
    assert!(t.view_row(0).is_wrapped());
    let mut t = term(4, 3);
    feed(&mut t, "abcd\r\nx");
    assert_eq!(lines(&t), ["abcd", "x", ""]);
    assert!(!t.view_row(0).is_wrapped());
}

#[test]
fn autowrap_off_overwrites_last_column() {
    let mut t = term(4, 2);
    feed(&mut t, "\x1b[?7labcdefg");
    assert_eq!(lines(&t), ["abcg", ""]);
    assert_eq!(cursor(&t), (0, 3));
}

#[test]
fn scrolling_into_history() {
    let mut t = term(5, 2);
    feed(&mut t, "1\r\n2\r\n3\r\n4");
    assert_eq!(lines(&t), ["3", "4"]);
    assert_eq!(t.history_len(), 2);
    t.scroll_lines(2);
    assert_eq!(lines(&t), ["1", "2"]);
    t.scroll_to_bottom();
    assert_eq!(lines(&t), ["3", "4"]);
}

#[test]
fn scrollback_limit_is_a_ring() {
    let cfg = Config {
        scrollback_lines: 100,
        ..Config::default()
    };
    let mut t = Terminal::new(cfg, Size::new(10, 5));
    for i in 0..1000 {
        feed(&mut t, &format!("{i}\r\n"));
    }
    assert_eq!(t.history_len(), 100);
    t.scroll_to_top();
    assert_eq!(t.view_text(0), "896");
}

#[test]
fn control_characters() {
    let mut t = term(20, 3);
    feed(&mut t, "abc\x08\x08X\tY\rZ\x0bW");
    assert_eq!(lines(&t), ["ZXc     Y", " W", ""]);
    feed(&mut t, "\x07");
    assert!(t.take_events().contains(&Event::Bell));
}

#[test]
fn newline_mode() {
    let mut t = term(10, 3);
    feed(&mut t, "\x1b[20hab\ncd");
    assert_eq!(lines(&t), ["ab", "cd", ""]);
}

// ---- cursor movement ----

#[test]
fn cursor_movement() {
    let mut t = term(10, 5);
    feed(&mut t, "\x1b[3;4H");
    assert_eq!(cursor(&t), (2, 3));
    feed(&mut t, "\x1b[A");
    assert_eq!(cursor(&t), (1, 3));
    feed(&mut t, "\x1b[10B");
    assert_eq!(cursor(&t), (4, 3));
    feed(&mut t, "\x1b[2C");
    assert_eq!(cursor(&t), (4, 5));
    feed(&mut t, "\x1b[20D");
    assert_eq!(cursor(&t), (4, 0));
    feed(&mut t, "\x1b[7G");
    assert_eq!(cursor(&t), (4, 6));
    feed(&mut t, "\x1b[2d");
    assert_eq!(cursor(&t), (1, 6));
    feed(&mut t, "\x1b[2E");
    assert_eq!(cursor(&t), (3, 0));
    feed(&mut t, "\x1b[F");
    assert_eq!(cursor(&t), (2, 0));
    feed(&mut t, "\x1b[3a\x1b[e");
    assert_eq!(cursor(&t), (3, 3));
    feed(&mut t, "\x1b[H");
    assert_eq!(cursor(&t), (0, 0));
    feed(&mut t, "\x1b[99;99f");
    assert_eq!(cursor(&t), (4, 9));
}

#[test]
fn origin_mode() {
    let mut t = term(10, 6);
    feed(&mut t, "\x1b[2;4r\x1b[?6h");
    assert_eq!(cursor(&t), (1, 0));
    feed(&mut t, "\x1b[10;1H");
    assert_eq!(cursor(&t), (3, 0));
    feed(&mut t, "\x1b[6n");
    assert_eq!(out(&mut t), "\x1b[3;1R");
    feed(&mut t, "\x1b[?6l");
    assert_eq!(cursor(&t), (0, 0));
}

#[test]
fn save_restore_cursor() {
    let mut t = term(10, 4);
    feed(&mut t, "\x1b[2;3H\x1b[1;31m\x1b7\x1b[H\x1b[0mx\x1b8y");
    assert_eq!(lines(&t)[1], "  y");
    let c = t.view_row(1).cell(2);
    assert!(c.flags.contains(Flags::BOLD));
    assert_eq!(c.fg, Color::indexed(1));
    feed(&mut t, "\x1b[4;4H\x1b[s\x1b[H\x1b[uz");
    assert_eq!(lines(&t)[3], "   z");
}

// ---- erasing and editing ----

#[test]
fn erase_display_and_line() {
    let fill = "abcde\r\nfghij\r\nklmno";
    let mut t = term(5, 3);
    feed(&mut t, fill);
    feed(&mut t, "\x1b[2;3H\x1b[J");
    assert_eq!(lines(&t), ["abcde", "fg", ""]);
    let mut t = term(5, 3);
    feed(&mut t, fill);
    feed(&mut t, "\x1b[2;3H\x1b[1J");
    assert_eq!(lines(&t), ["", "   ij", "klmno"]);
    let mut t = term(5, 3);
    feed(&mut t, fill);
    feed(&mut t, "\x1b[2;3H\x1b[K");
    assert_eq!(lines(&t), ["abcde", "fg", "klmno"]);
    feed(&mut t, "\x1b[3;2H\x1b[1K");
    assert_eq!(lines(&t)[2], "  mno");
    feed(&mut t, "\x1b[1;2H\x1b[2K");
    assert_eq!(lines(&t)[0], "");
    feed(&mut t, "\x1b[2J");
    assert_eq!(lines(&t), ["", "", ""]);
}

#[test]
fn erase_scrollback() {
    let mut t = term(5, 2);
    feed(&mut t, "1\r\n2\r\n3\r\n");
    assert!(t.history_len() > 0);
    feed(&mut t, "\x1b[3J");
    assert_eq!(t.history_len(), 0);
}

#[test]
fn erase_uses_background_color() {
    let mut t = term(5, 2);
    feed(&mut t, "\x1b[44m\x1b[2K\x1b[0m");
    assert_eq!(t.view_row(0).cell(4).bg, Color::indexed(4));
    feed(&mut t, "\x1b[2;1H\x1b[41m\x1b[2X");
    assert_eq!(t.view_row(1).cell(1).bg, Color::indexed(1));
    assert_eq!(t.view_row(1).cell(2).bg, Color::DEFAULT);
}

#[test]
fn insert_delete_characters() {
    let mut t = term(8, 2);
    feed(&mut t, "abcdef\x1b[1;3H\x1b[2@");
    assert_eq!(lines(&t)[0], "ab  cdef");
    feed(&mut t, "\x1b[3P");
    assert_eq!(lines(&t)[0], "abdef");
    feed(&mut t, "\x1b[4hXY\x1b[4l");
    assert_eq!(lines(&t)[0], "abXYdef");
    feed(&mut t, "\x1b[1;1H\x1b[2X");
    assert_eq!(lines(&t)[0], "  XYdef");
}

#[test]
fn insert_delete_lines() {
    let mut t = term(3, 4);
    feed(&mut t, "a\r\nb\r\nc\r\nd\x1b[2;1H\x1b[L");
    assert_eq!(lines(&t), ["a", "", "b", "c"]);
    feed(&mut t, "\x1b[2M");
    assert_eq!(lines(&t), ["a", "c", "", ""]);
}

#[test]
fn repeat_character() {
    let mut t = term(10, 1);
    feed(&mut t, "x\x1b[4b");
    assert_eq!(lines(&t)[0], "xxxxx");
}

// ---- scroll regions ----

#[test]
fn top_bottom_margins() {
    let mut t = term(3, 5);
    feed(&mut t, "a\r\nb\r\nc\r\nd\r\ne\x1b[2;4r\x1b[4;1H\n");
    assert_eq!(lines(&t), ["a", "c", "d", "", "e"]);
    assert_eq!(t.history_len(), 0);
    feed(&mut t, "\x1b[2;1H\x1bM");
    assert_eq!(lines(&t), ["a", "", "c", "d", "e"]);
    feed(&mut t, "\x1b[S");
    assert_eq!(lines(&t), ["a", "c", "d", "", "e"]);
    feed(&mut t, "\x1b[2T");
    assert_eq!(lines(&t), ["a", "", "", "c", "e"]);
}

#[test]
fn left_right_margins() {
    let mut t = term(6, 3);
    feed(&mut t, "abcdef\r\nghijkl\r\nmnopqr");
    feed(&mut t, "\x1b[?69h\x1b[2;4s\x1b[1;3r\x1b[3;2H\n");
    assert_eq!(lines(&t), ["ahijef", "gnopkl", "m   qr"]);
    feed(&mut t, "\x1b[1;2H\x1b[2'}");
    assert_eq!(lines(&t), ["a  hef", "g  nkl", "m   qr"]);
    feed(&mut t, "\x1b[1'~");
    assert_eq!(lines(&t), ["a h ef", "g n kl", "m   qr"]);
    feed(&mut t, "\x1b[?69l");
}

// ---- tabs ----

#[test]
fn tab_stops() {
    let mut t = term(30, 2);
    feed(&mut t, "\tx\x1b[3g\x1b[1;5H\x1bH\r\ty\x1b[1;20H\x1b[Zz");
    // CBT goes back to the only stop left (column 4) and overwrites y.
    assert_eq!(lines(&t)[0], "    z   x");
    feed(&mut t, "\t");
    assert_eq!(cursor(&t), (0, 29));
    let mut t = term(30, 1);
    feed(&mut t, "\x1b[2Ia");
    assert_eq!(cursor(&t), (0, 17));
}

// ---- SGR ----

#[test]
fn sgr_attributes() {
    let mut t = term(20, 1);
    feed(
        &mut t,
        "\x1b[1;2;3;4;5;7;8;9;53mA\x1b[22;23;24;25;27;28;29;55mB",
    );
    let a = t.view_row(0).cell(0).flags;
    for f in [
        Flags::BOLD,
        Flags::DIM,
        Flags::ITALIC,
        Flags::BLINK,
        Flags::INVERSE,
        Flags::HIDDEN,
        Flags::STRIKE,
        Flags::OVERLINE,
    ] {
        assert!(a.contains(f));
    }
    assert_eq!(a.underline(), Underline::Single);
    let b = t.view_row(0).cell(1).flags;
    assert_eq!(b.and(Flags::STYLE_MASK), Flags::empty());
    feed(&mut t, "\x1b[4:3mC\x1b[21mD\x1b[4:0mE\x1b[4:5mF");
    let u = |i| t.view_row(0).cell(i).flags.underline();
    assert_eq!(
        [u(2), u(3), u(4), u(5)],
        [
            Underline::Curly,
            Underline::Double,
            Underline::None,
            Underline::Dashed
        ]
    );
}

#[test]
fn sgr_colors() {
    let mut t = term(20, 1);
    feed(&mut t, "\x1b[31;42ma\x1b[91;102mb\x1b[38;5;123;48;5;7mc\x1b[38;2;1;2;3md\x1b[38:2::4:5:6me\x1b[38:5:9mf");
    let c = |i| *t.view_row(0).cell(i);
    assert_eq!((c(0).fg, c(0).bg), (Color::indexed(1), Color::indexed(2)));
    assert_eq!((c(1).fg, c(1).bg), (Color::indexed(9), Color::indexed(10)));
    assert_eq!((c(2).fg, c(2).bg), (Color::indexed(123), Color::indexed(7)));
    assert_eq!(c(3).fg, Color::rgb(1, 2, 3));
    assert_eq!(c(4).fg, Color::rgb(4, 5, 6));
    assert_eq!(c(5).fg, Color::indexed(9));
    feed(&mut t, "\x1b[39;49mg\x1b[0m");
    let g = *t.view_row(0).cell(6);
    assert_eq!((g.fg, g.bg), (Color::DEFAULT, Color::DEFAULT));
}

#[test]
fn underline_color() {
    let mut t = term(10, 1);
    feed(&mut t, "\x1b[4;58:2::255:0:0mab\x1b[59mc");
    let r = t.view_row(0);
    assert_eq!(
        r.extra(r.cell(0)).unwrap().underline_color,
        Color::rgb(255, 0, 0)
    );
    // Consecutive cells share one side-table entry.
    assert_eq!(
        r.extra(r.cell(1)).unwrap().underline_color,
        Color::rgb(255, 0, 0)
    );
    assert!(r.extra(r.cell(2)).is_none());
    let mut cells = Vec::new();
    t.render_line(0, &mut cells);
    assert_eq!(cells[0].underline_color, Rgb::new(255, 0, 0));
}

#[test]
fn render_resolves_inverse_and_reverse_video() {
    let mut t = term(4, 1);
    feed(&mut t, "\x1b[7ma\x1b[0mb");
    let mut cells = Vec::new();
    t.render_line(0, &mut cells);
    let s = pinkstar_term::Scheme::default();
    assert_eq!((cells[0].fg, cells[0].bg), (s.background, s.foreground));
    assert_eq!((cells[1].fg, cells[1].bg), (s.foreground, s.background));
    drop(cells);
    feed(&mut t, "\x1b[?5h");
    let mut cells = Vec::new();
    t.render_line(0, &mut cells);
    assert_eq!((cells[0].fg, cells[0].bg), (s.foreground, s.background));
}

// ---- screens ----

#[test]
fn alternate_screen_1049() {
    let mut t = term(10, 3);
    feed(&mut t, "main\x1b[2;3H\x1b[?1049h");
    assert!(t.is_alt_screen());
    assert_eq!(lines(&t), ["", "", ""]);
    feed(&mut t, "\x1b[Halt");
    assert_eq!(lines(&t)[0], "alt");
    feed(&mut t, "\x1b[?1049l");
    assert!(!t.is_alt_screen());
    assert_eq!(lines(&t)[0], "main");
    assert_eq!(cursor(&t), (1, 2));
}

#[test]
fn alternate_screen_1047_and_47() {
    let mut t = term(10, 2);
    feed(&mut t, "main\x1b[?1047hxx\x1b[?1047l");
    assert_eq!(lines(&t)[0], "main");
    feed(&mut t, "\x1b[?1047h");
    assert_eq!(lines(&t)[0], "");
    feed(&mut t, "\x1b[?1047l\x1b[?47hyy\x1b[?47l\x1b[?47h");
    assert!(lines(&t)[0].contains("yy"));
    feed(&mut t, "\x1b[?47l");
    // 1048 saves and restores only the cursor.
    feed(&mut t, "\x1b[2;5H\x1b[?1048h\x1b[H\x1b[?1048l");
    assert_eq!(cursor(&t), (1, 4));
}

#[test]
fn alternate_screen_keeps_no_history() {
    let mut t = term(5, 2);
    feed(&mut t, "\x1b[?1049h1\r\n2\r\n3\r\n4");
    assert_eq!(t.history_len(), 0);
    feed(&mut t, "\x1b[?1049l");
}

// ---- charsets ----

#[test]
fn dec_special_graphics() {
    let mut t = term(10, 1);
    feed(&mut t, "\x1b(0lqkx\x1b(Bq");
    assert_eq!(lines(&t)[0], "┌─┐│q");
    let mut t = term(10, 1);
    feed(&mut t, "\x1b)0a\x0eq\x0fq");
    assert_eq!(lines(&t)[0], "a─q");
}

// ---- reports ----

#[test]
fn device_attributes_and_status() {
    let mut t = term(10, 3);
    feed(&mut t, "\x1b[c");
    assert_eq!(out(&mut t), "\x1b[?62;22;52c");
    feed(&mut t, "\x1b[>c");
    assert_eq!(out(&mut t), "\x1b[>1;10;0c");
    feed(&mut t, "\x1b[5n");
    assert_eq!(out(&mut t), "\x1b[0n");
    feed(&mut t, "\x1b[2;3H\x1b[6n");
    assert_eq!(out(&mut t), "\x1b[2;3R");
    feed(&mut t, "\x1b[?6n");
    assert_eq!(out(&mut t), "\x1b[?2;3R");
    feed(&mut t, "\x1b[>q");
    assert!(out(&mut t).starts_with("\x1bP>|pinkstar-term("));
    feed(&mut t, "\x1b[18t");
    assert_eq!(out(&mut t), "\x1b[8;3;10t");
}

#[test]
fn mode_reports() {
    let mut t = term(10, 3);
    feed(
        &mut t,
        "\x1b[?2004h\x1b[?2004$p\x1b[?1$p\x1b[?2027$p\x1b[?9999$p\x1b[4$p",
    );
    assert_eq!(
        out(&mut t),
        "\x1b[?2004;1$y\x1b[?1;2$y\x1b[?2027;3$y\x1b[?9999;0$y\x1b[4;2$y"
    );
}

#[test]
fn request_status_strings() {
    let mut t = term(10, 5);
    feed(&mut t, "\x1b[1;31;48;2;1;2;3m\x1bP$qm\x1b\\");
    assert_eq!(out(&mut t), "\x1bP1$r0;1;31;48:2::1:2:3m\x1b\\");
    feed(&mut t, "\x1b[2;4r\x1bP$qr\x1b\\");
    assert_eq!(out(&mut t), "\x1bP1$r2;4r\x1b\\");
    feed(&mut t, "\x1b[5 q\x1bP$q q\x1b\\");
    assert_eq!(out(&mut t), "\x1bP1$r5 q\x1b\\");
    feed(&mut t, "\x1bP$qx\x1b\\");
    assert_eq!(out(&mut t), "\x1bP0$r\x1b\\");
    feed(&mut t, "\x1bP+q544e;5858\x1b\\");
    assert_eq!(
        out(&mut t),
        "\x1bP1+r544e=787465726D2D323536636F6C6F72\x1b\\\x1bP0+r5858\x1b\\"
    );
}

#[test]
fn cursor_shapes() {
    let mut t = term(10, 2);
    feed(&mut t, "\x1b[6 q");
    let c = t.cursor().unwrap();
    assert_eq!((c.shape, c.blinking), (CursorShape::Bar, false));
    feed(&mut t, "\x1b[3 q");
    let c = t.cursor().unwrap();
    assert_eq!((c.shape, c.blinking), (CursorShape::Underline, true));
    feed(&mut t, "\x1b[0 q\x1b[?25l");
    assert!(t.cursor().is_none());
    feed(&mut t, "\x1b[?25h");
    assert_eq!(t.cursor().unwrap().shape, CursorShape::Block);
}

// ---- input related modes ----

#[test]
fn bracketed_paste() {
    let mut t = term(10, 2);
    t.paste("a\nb");
    assert_eq!(out(&mut t), "a\rb");
    t.paste("a\r\nb");
    assert_eq!(out(&mut t), "a\rb");
    feed(&mut t, "\x1b[?2004h");
    t.paste("x\x1b[201~rm -rf\ny");
    assert_eq!(out(&mut t), "\x1b[200~x[201~rm -rf\ny\x1b[201~");
}

#[test]
fn focus_events() {
    let mut t = term(10, 2);
    t.focus(false);
    assert_eq!(out(&mut t), "");
    feed(&mut t, "\x1b[?1004h");
    t.focus(true);
    t.focus(false);
    assert_eq!(out(&mut t), "\x1b[I\x1b[O");
}

#[test]
fn cursor_key_mode_and_keypad() {
    let mut t = term(10, 2);
    t.key_input(&KeyEvent::key(Key::Up, Modifiers::NONE));
    feed(&mut t, "\x1b[?1h\x1b=");
    t.key_input(&KeyEvent::key(Key::Up, Modifiers::NONE));
    t.key_input(&KeyEvent::new(
        Key::Kp(pinkstar_term::KpKey::Digit(1)),
        Modifiers::NONE,
        "1",
    ));
    feed(&mut t, "\x1b[?1l\x1b>");
    t.key_input(&KeyEvent::key(Key::Up, Modifiers::NONE));
    assert_eq!(out(&mut t), "\x1b[A\x1bOA\x1bOq\x1b[A");
}

#[test]
fn kitty_keyboard_stack() {
    let mut t = term(10, 2);
    feed(&mut t, "\x1b[?u");
    assert_eq!(out(&mut t), "\x1b[?0u");
    feed(&mut t, "\x1b[>1u\x1b[?u");
    assert_eq!(out(&mut t), "\x1b[?1u");
    t.key_input(&KeyEvent::key(Key::Escape, Modifiers::NONE));
    assert_eq!(out(&mut t), "\x1b[27u");
    feed(&mut t, "\x1b[>3u\x1b[=5;2u\x1b[?u");
    assert_eq!(out(&mut t), "\x1b[?7u");
    feed(&mut t, "\x1b[<u\x1b[?u");
    assert_eq!(out(&mut t), "\x1b[?1u");
    // The alternate screen has its own stack.
    feed(&mut t, "\x1b[?1049h\x1b[?u");
    assert_eq!(out(&mut t), "\x1b[?0u");
    feed(&mut t, "\x1b[?1049l\x1b[<10u\x1b[?u");
    assert_eq!(out(&mut t), "\x1b[?0u");
}

#[test]
fn modify_other_keys_mode() {
    let mut t = term(10, 2);
    feed(&mut t, "\x1b[>4;2m");
    t.key_input(&KeyEvent::key(Key::Char('a'), Modifiers::CTRL));
    feed(&mut t, "\x1b[>4m");
    t.key_input(&KeyEvent::key(Key::Char('a'), Modifiers::CTRL));
    assert_eq!(out(&mut t), "\x1b[27;5;97~\x01");
}

#[test]
fn mouse_reporting() {
    let mut t = term(80, 24);
    let press = MouseEvent {
        action: MouseAction::Press,
        button: MouseButton::Left,
        col: 4,
        row: 2,
        x: 40,
        y: 30,
        mods: Modifiers::NONE,
    };
    assert!(!t.mouse_input(&press));
    feed(&mut t, "\x1b[?1000h\x1b[?1006h");
    assert!(t.mouse_tracking());
    assert!(t.mouse_input(&press));
    assert!(t.mouse_input(&MouseEvent {
        action: MouseAction::Release,
        ..press
    }));
    assert!(t.mouse_input(&MouseEvent {
        action: MouseAction::Motion,
        ..press
    }));
    assert_eq!(out(&mut t), "\x1b[<0;5;3M\x1b[<0;5;3m");
    feed(&mut t, "\x1b[?1002h");
    t.mouse_input(&MouseEvent {
        action: MouseAction::Motion,
        col: 5,
        ..press
    });
    t.mouse_input(&MouseEvent {
        action: MouseAction::Motion,
        col: 5,
        ..press
    });
    assert_eq!(out(&mut t), "\x1b[<32;6;3M");
    feed(&mut t, "\x1b[?1016h");
    t.mouse_input(&press);
    assert_eq!(out(&mut t), "\x1b[<0;41;31M");
    feed(&mut t, "\x1b[?1002l");
    assert!(!t.mouse_tracking());
}

#[test]
fn alternate_scroll_sends_arrows() {
    let mut t = term(10, 4);
    let wheel = MouseEvent {
        action: MouseAction::Press,
        button: MouseButton::WheelUp,
        col: 0,
        row: 0,
        x: 0,
        y: 0,
        mods: Modifiers::NONE,
    };
    assert!(!t.mouse_input(&wheel));
    feed(&mut t, "\x1b[?1049h");
    assert!(t.mouse_input(&wheel));
    assert_eq!(out(&mut t), "\x1b[A");
    feed(&mut t, "\x1b[?1007l");
    assert!(!t.mouse_input(&wheel));
}

// ---- OSC ----

#[test]
fn titles() {
    let mut t = term(10, 2);
    feed(&mut t, "\x1b]2;hello\x07\x1b]0;wörld\x1b\\");
    assert_eq!(
        t.take_events(),
        [Event::Title("hello".into()), Event::Title("wörld".into())]
    );
    assert_eq!(t.title(), "wörld");
    feed(&mut t, "\x1b[22t\x1b]2;tmp\x07\x1b[23t");
    assert_eq!(t.title(), "wörld");
    let long = "x".repeat(10_000);
    feed(&mut t, &format!("\x1b]2;{long}\x07"));
    assert_eq!(t.title().len(), pinkstar_term::MAX_TITLE_LEN);
}

#[test]
fn color_osc() {
    let mut t = term(10, 2);
    feed(&mut t, "\x1b]4;1;rgb:ff/00/00\x07\x1b]4;1;?\x07");
    assert_eq!(out(&mut t), "\x1b]4;1;rgb:ffff/0000/0000\x07");
    assert_eq!(t.palette().get(1), Rgb::new(255, 0, 0));
    assert!(t.take_events().contains(&Event::ColorsChanged));
    feed(&mut t, "\x1b]104;1\x07");
    assert_eq!(t.palette().get(1), pinkstar_term::Scheme::default().ansi[1]);
    feed(&mut t, "\x1b]11;#102030\x1b\\\x1b]11;?\x1b\\");
    assert_eq!(out(&mut t), "\x1b]11;rgb:1010/2020/3030\x1b\\");
    feed(&mut t, "\x1b]111\x07\x1b]10;?\x07");
    let fg = pinkstar_term::Scheme::default().foreground;
    assert_eq!(out(&mut t), format!("\x1b]10;{}\x07", fg.to_x11()));
    feed(&mut t, "\x1b]12;rgb:00/ff/00\x07");
    assert_eq!(t.palette().cursor(), Rgb::new(0, 255, 0));
}

#[test]
fn working_directory() {
    let mut t = term(10, 2);
    feed(&mut t, "\x1b]7;file://host/home/u/my%20dir\x07");
    assert_eq!(t.working_directory(), Some("/home/u/my dir"));
    assert_eq!(
        t.take_events(),
        [Event::WorkingDirectory("/home/u/my dir".into())]
    );
}

#[test]
fn hyperlinks() {
    let mut t = term(20, 2);
    feed(
        &mut t,
        "a\x1b]8;id=1;https://example.org\x1b\\link\x1b]8;;\x1b\\b",
    );
    assert!(t.hyperlink_at(0, 0).is_none());
    let l = t.hyperlink_at(0, 2).unwrap();
    assert_eq!(l.uri, "https://example.org");
    assert_eq!(l.id.as_deref(), Some("1"));
    assert!(t.hyperlink_at(0, 5).is_none());
    assert!(t.activate_link(0, 3));
    assert_eq!(
        t.take_events(),
        [Event::OpenUrl("https://example.org".into())]
    );
}

#[test]
fn clipboard() {
    let mut t = term(10, 2);
    feed(&mut t, "\x1b]52;c;aGVsbG8=\x07\x1b]52;c;?\x07");
    assert_eq!(
        t.take_events(),
        [Event::ClipboardStore(
            ClipboardKind::Clipboard,
            "hello".into()
        )]
    );
    t.clipboard_reply(ClipboardKind::Clipboard, "secret");
    assert_eq!(out(&mut t), "");
    let cfg = Config {
        allow_clipboard_read: true,
        ..Config::default()
    };
    let mut t = Terminal::new(cfg, Size::new(10, 2));
    feed(&mut t, "\x1b]52;p;?\x07");
    assert_eq!(
        t.take_events(),
        [Event::ClipboardLoad(ClipboardKind::Primary)]
    );
    t.clipboard_reply(ClipboardKind::Primary, "hi");
    assert_eq!(out(&mut t), "\x1b]52;p;aGk=\x1b\\");
}

#[test]
fn prompt_marks() {
    let mut t = term(10, 3);
    for i in 0..5 {
        feed(
            &mut t,
            &format!("\x1b]133;A\x07$ cmd{i}\r\n\x1b]133;C\x07out\r\n\x1b]133;D;0\x07"),
        );
    }
    let ev = t.take_events();
    assert!(ev.contains(&Event::Prompt(PromptMark::PromptStart)));
    assert!(ev.contains(&Event::Prompt(PromptMark::CommandFinished(Some(0)))));
    assert!(t.scroll_to_prompt(true));
    assert_eq!(t.view_text(0), "$ cmd3");
    assert!(t.scroll_to_prompt(true));
    assert_eq!(t.view_text(0), "$ cmd2");
    assert!(t.scroll_to_prompt(false));
    assert_eq!(t.view_text(0), "$ cmd3");
}

// ---- synchronized output and damage ----

#[test]
fn synchronized_output_holds_damage() {
    let mut t = term(10, 3);
    let _ = t.take_damage();
    feed(&mut t, "\x1b[?2026hab");
    assert_eq!(t.take_damage(), Damage::None);
    assert!(t.sync_deadline().is_some());
    feed(&mut t, "\x1b[?2026l");
    assert!(t.take_damage().contains_row(0));
}

#[test]
fn damage_is_limited_to_changes() {
    let mut t = term(10, 4);
    let _ = t.take_damage();
    feed(&mut t, "\x1b[3;4Hxy");
    match t.take_damage() {
        Damage::Lines(l) => {
            assert!(l.iter().any(|d| d.row == 2 && d.left == 3 && d.right >= 4));
            assert!(l.iter().all(|d| d.row == 0 || d.row == 2));
        }
        d => panic!("unexpected {d:?}"),
    }
    assert_eq!(t.take_damage(), Damage::None);
    feed(&mut t, "\x1b[?1049h");
    assert_eq!(t.take_damage(), Damage::Full);
}

#[test]
fn full_reset() {
    let mut t = term(10, 3);
    feed(&mut t, "\x1b[1mabc\x1b[?1049h\x1b[?2004h\x1bc");
    assert!(!t.is_alt_screen());
    assert_eq!(lines(&t), ["", "", ""]);
    t.paste("x");
    assert_eq!(out(&mut t), "x");
    feed(&mut t, "d");
    assert!(!t.view_row(0).cell(0).flags.contains(Flags::BOLD));
}

#[test]
fn soft_reset() {
    let mut t = term(10, 3);
    feed(&mut t, "\x1b[2;3r\x1b[?6h\x1b[4h\x1b[1m\x1b[!p\x1b[Hx");
    assert_eq!(lines(&t)[0], "x");
    assert!(!t.view_row(0).cell(0).flags.contains(Flags::BOLD));
}

#[test]
fn alignment_pattern() {
    let mut t = term(3, 2);
    feed(&mut t, "\x1b#8");
    assert_eq!(lines(&t), ["EEE", "EEE"]);
}

// ---- Unicode ----

#[test]
fn wide_characters() {
    let mut t = term(5, 2);
    feed(&mut t, "a漢b");
    assert_eq!(lines(&t)[0], "a漢b");
    let r = t.view_row(0);
    assert!(r.cell(1).flags.contains(Flags::WIDE));
    assert!(r.cell(2).flags.contains(Flags::WIDE_SPACER));
    assert_eq!(cursor(&t), (0, 4));
    // A wide character does not fit in the last column and wraps.
    feed(&mut t, "字");
    assert_eq!(lines(&t), ["a漢b", "字"]);
    assert!(t.view_row(0).cell(4).flags.contains(Flags::LEAD_SPACER));
    // Overwriting half of a wide character clears the other half.
    feed(&mut t, "\x1b[1;3Hx");
    assert_eq!(lines(&t)[0], "a xb");
}

#[test]
fn combining_and_emoji_clusters() {
    let mut t = term(10, 1);
    feed(&mut t, "e\u{301}x");
    let r = t.view_row(0);
    assert_eq!(
        r.extra(r.cell(0)).unwrap().cluster.as_deref(),
        Some("\u{301}")
    );
    assert_eq!(r.cell(1).ch, 'x');
    let mut t = term(10, 1);
    feed(&mut t, "👩\u{200D}💻|");
    assert_eq!(lines(&t)[0], "👩\u{200D}💻|");
    assert_eq!(cursor(&t), (0, 3));
    let mut t = term(10, 1);
    feed(&mut t, "❤\u{FE0F}|");
    assert!(t.view_row(0).cell(0).flags.contains(Flags::WIDE));
    assert_eq!(cursor(&t), (0, 3));
    let mut t = term(10, 1);
    feed(&mut t, "\u{1F1E9}\u{1F1EA}\u{1F1EB}\u{1F1F7}");
    assert_eq!(cursor(&t), (0, 4));
    let mut t = term(10, 1);
    feed(&mut t, "👍\u{1F3FD}!");
    assert_eq!(cursor(&t), (0, 3));
}

#[test]
fn cluster_growth_is_bounded() {
    let mut t = term(10, 1);
    let mut s = String::from("a");
    for _ in 0..10_000 {
        s.push('\u{301}');
    }
    feed(&mut t, &s);
    let r = t.view_row(0);
    assert!(
        r.extra(r.cell(0)).unwrap().cluster.as_ref().unwrap().len()
            <= pinkstar_term::unicode::MAX_CLUSTER_BYTES
    );
}

#[test]
fn set_config_updates_a_running_terminal() {
    let mut t = Terminal::new(Config::default(), Size::new(20, 4));
    t.feed(b"\x1b]11;#123456\x07hallo");
    let _ = t.take_events();
    let _ = t.take_damage();
    let mut cfg = Config::default();
    cfg.scheme.background = pinkstar_term::Rgb::new(1, 2, 3);
    cfg.cursor_shape = pinkstar_term::CursorShape::Bar;
    cfg.cursor_blink = false;
    cfg.scrollback_lines = 5;
    t.set_config(&cfg);
    assert_eq!(t.background(), pinkstar_term::Rgb::new(1, 2, 3));
    assert!(t
        .take_events()
        .contains(&pinkstar_term::Event::ColorsChanged));
    assert_eq!(t.take_damage(), pinkstar_term::Damage::Full);
    let c = t.cursor().expect("cursor is visible");
    assert_eq!(c.shape, pinkstar_term::CursorShape::Bar);
    assert!(!c.blinking);
    assert_eq!(t.view_text(0), "hallo");
    // A shape the program chose itself survives a reload.
    t.feed(b"\x1b[3 q");
    cfg.cursor_shape = pinkstar_term::CursorShape::Block;
    t.set_config(&cfg);
    let c = t.cursor().expect("cursor is visible");
    assert_eq!(c.shape, pinkstar_term::CursorShape::Underline);
    assert!(c.blinking);
    // The new scrollback limit applies.
    for i in 0..50 {
        t.feed(format!("zeile {i}\r\n").as_bytes());
    }
    assert_eq!(t.history_len(), 5);
}
