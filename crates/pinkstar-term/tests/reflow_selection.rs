// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Reflow on resize, selection, search and URL detection.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use pinkstar_term::{Config, Flags, Point, SelectionKind, Size, Terminal};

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

// ---- reflow ----

#[test]
fn narrowing_wraps_and_widening_joins() {
    let mut t = term(10, 4);
    feed(&mut t, "abcdefgh\r\n$ ");
    t.resize(Size::new(4, 4));
    assert_eq!(lines(&t), ["abcd", "efgh", "$", ""]);
    assert_eq!(cursor(&t), (2, 2));
    t.resize(Size::new(10, 4));
    assert_eq!(lines(&t), ["abcdefgh", "$", "", ""]);
    assert_eq!(cursor(&t), (1, 2));
    assert!(!t.view_row(0).is_wrapped());
}

#[test]
fn soft_wrapped_line_is_joined() {
    let mut t = term(4, 4);
    feed(&mut t, "abcdefghij");
    assert_eq!(lines(&t), ["abcd", "efgh", "ij", ""]);
    assert_eq!(cursor(&t), (2, 2));
    t.resize(Size::new(12, 4));
    assert_eq!(lines(&t), ["abcdefghij", "", "", ""]);
    assert_eq!(cursor(&t), (0, 10));
    feed(&mut t, "k");
    assert_eq!(lines(&t)[0], "abcdefghijk");
}

#[test]
fn reflow_pushes_into_and_pulls_from_history() {
    let mut t = term(6, 3);
    feed(&mut t, "aaaaaa\r\nbbbbbb\r\ncc");
    t.resize(Size::new(3, 3));
    // 2 + 2 + 1 rows: two rows go to the scrollback.
    assert_eq!(t.history_len(), 2);
    assert_eq!(lines(&t), ["bbb", "bbb", "cc"]);
    assert_eq!(cursor(&t), (2, 2));
    t.resize(Size::new(6, 3));
    assert_eq!(t.history_len(), 0);
    assert_eq!(lines(&t), ["aaaaaa", "bbbbbb", "cc"]);
}

#[test]
fn reflow_keeps_wide_characters_whole() {
    let mut t = term(6, 3);
    feed(&mut t, "ab漢字");
    t.resize(Size::new(3, 3));
    assert_eq!(lines(&t), ["ab", "漢", "字"]);
    assert!(t.view_row(0).cell(2).flags.contains(Flags::LEAD_SPACER));
    t.resize(Size::new(6, 3));
    assert_eq!(lines(&t), ["ab漢字", "", ""]);
}

#[test]
fn reflow_keeps_attributes_and_extras() {
    let mut t = term(6, 2);
    feed(&mut t, "\x1b[1;4:3;58;5;1mabcdef\x1b[0m");
    t.resize(Size::new(3, 3));
    let r = t.view_row(1);
    let c = r.cell(0);
    assert_eq!(c.ch, 'd');
    assert!(c.flags.contains(Flags::BOLD));
    assert_eq!(
        r.extra(c).unwrap().underline_color,
        pinkstar_term::Color::indexed(1)
    );
}

#[test]
fn height_change_keeps_cursor_line() {
    let mut t = term(5, 5);
    feed(&mut t, "1\r\n2\r\n3\r\n4\r\n5");
    t.resize(Size::new(5, 3));
    assert_eq!(lines(&t), ["3", "4", "5"]);
    assert_eq!(cursor(&t), (2, 1));
    t.resize(Size::new(5, 5));
    assert_eq!(lines(&t), ["1", "2", "3", "4", "5"]);
}

#[test]
fn alternate_screen_resize_and_main_reflow() {
    let mut t = term(8, 3);
    feed(&mut t, "abcdefgh\r\n\x1b[?1049hALT");
    t.resize(Size::new(4, 3));
    assert_eq!(lines(&t)[1], "ALT");
    feed(&mut t, "\x1b[?1049l");
    assert_eq!(lines(&t)[..2], ["abcd", "efgh"]);
    assert_eq!(cursor(&t), (2, 0));
}

#[test]
fn many_resizes_do_not_lose_text() {
    let mut t = term(40, 10);
    let mut expect = Vec::new();
    for i in 0..30 {
        let l = format!("line {i} {}", "x".repeat(i * 3 % 37));
        feed(&mut t, &format!("{l}\r\n"));
        expect.push(l.trim_end().to_string());
    }
    for w in [7, 13, 80, 3, 40, 21, 40] {
        t.resize(Size::new(w, 10));
    }
    let all = t.all_text();
    let got: Vec<&str> = all.lines().filter(|l| !l.is_empty()).collect();
    assert_eq!(got, expect);
}

// ---- selection ----

#[test]
fn simple_selection_and_wrap() {
    let mut t = term(5, 4);
    feed(&mut t, "hello world\r\nnext");
    // Rows: "hello" (wrapped), " worl" (wrapped), "d", "next".
    t.selection_start(0, 1, SelectionKind::Simple);
    assert!(t.selection_text().is_none());
    t.selection_update(1, 2);
    assert_eq!(t.selection_text().unwrap(), "ello wo");
    assert!(t.is_selected(0, 4));
    assert!(!t.is_selected(0, 0));
}

#[test]
fn selection_line_breaks() {
    let mut t = term(10, 3);
    feed(&mut t, "foo   \r\nbar\r\nbaz");
    t.selection_start(0, 0, SelectionKind::Simple);
    t.selection_update(2, 9);
    assert_eq!(t.selection_text().unwrap(), "foo\nbar\nbaz");
}

#[test]
fn word_and_line_selection() {
    let mut t = term(20, 2);
    feed(&mut t, "cd /usr/local/bin; ls");
    t.selection_start(0, 7, SelectionKind::Word);
    assert_eq!(t.selection_text().unwrap(), "/usr/local/bin");
    t.selection_update(1, 0);
    assert_eq!(t.selection_text().unwrap(), "/usr/local/bin; ls");
    t.selection_start(0, 5, SelectionKind::Line);
    assert_eq!(t.selection_text().unwrap(), "cd /usr/local/bin; ls");
}

#[test]
fn block_selection() {
    let mut t = term(10, 3);
    feed(&mut t, "abcdef\r\nghijkl\r\nmnopqr");
    t.selection_start(0, 1, SelectionKind::Block);
    t.selection_update(2, 3);
    assert_eq!(t.selection_text().unwrap(), "bcd\nhij\nnop");
}

#[test]
fn selection_follows_scrolling_and_reflow() {
    let mut t = term(10, 3);
    feed(&mut t, "keep this\r\n");
    t.selection_start(0, 0, SelectionKind::Simple);
    t.selection_update(0, 8);
    feed(&mut t, "a\r\nb\r\nc\r\n");
    assert_eq!(t.selection_text().unwrap(), "keep this");
    t.resize(Size::new(4, 3));
    assert_eq!(t.selection_text().unwrap(), "keep this");
    t.resize(Size::new(20, 3));
    assert_eq!(t.selection_text().unwrap(), "keep this");
}

#[test]
fn selection_cleared_by_overwrite() {
    let mut t = term(10, 3);
    feed(&mut t, "abc");
    t.selection_start(0, 0, SelectionKind::Simple);
    t.selection_update(0, 2);
    feed(&mut t, "\rX");
    assert!(t.selection_text().is_none());
}

#[test]
fn wide_char_selection() {
    let mut t = term(10, 1);
    feed(&mut t, "a漢字b");
    t.selection_start(0, 2, SelectionKind::Simple);
    t.selection_update(0, 3);
    assert_eq!(t.selection_text().unwrap(), "漢字");
}

// ---- search and URLs ----

#[test]
fn search_forward_backward() {
    let mut t = term(10, 4);
    feed(&mut t, "foo bar\r\nBar baz\r\nbar");
    let first = t.search("bar", None, false, true).unwrap();
    assert_eq!(first.0.col, 4);
    let next = t.search("bar", Some(first.0), false, true).unwrap();
    assert_eq!((t.view_row_of(next.0.line), next.0.col), (Some(2), 0));
    let ci = t.search("bar", Some(first.0), false, false).unwrap();
    assert_eq!((t.view_row_of(ci.0.line), ci.0.col), (Some(1), 0));
    let back = t.search("bar", None, true, true).unwrap();
    assert_eq!(t.view_row_of(back.0.line), Some(2));
    // Wraps around.
    let wrap = t.search("bar", Some(next.0), false, true).unwrap();
    assert_eq!(wrap.0, first.0);
    assert!(t.search("nothing", None, false, false).is_none());
    t.select_range(first.0, first.1);
    assert_eq!(t.selection_text().unwrap(), "bar");
}

#[test]
fn search_across_soft_wrap() {
    let mut t = term(5, 3);
    feed(&mut t, "xxxhello");
    let m = t.search("hello", None, false, true).unwrap();
    assert_eq!((m.0.col, m.1.col), (3, 2));
    assert_eq!(m.1.line, m.0.line + 1);
}

#[test]
fn search_in_scrollback() {
    let mut t = term(10, 2);
    feed(&mut t, "needle\r\n");
    for i in 0..50 {
        feed(&mut t, &format!("{i}\r\n"));
    }
    let m = t.search("needle", None, true, true).unwrap();
    assert!(t.view_row_of(m.0.line).is_none());
    t.scroll_to_line(m.0.line);
    let row = t.view_row_of(m.0.line).unwrap();
    assert_eq!(t.view_text(row), "needle");
}

#[test]
fn url_detection() {
    let mut t = term(30, 3);
    feed(
        &mut t,
        "see (https://example.org/a_(b)?x=1), ok\r\nwww.pinkstar.org.",
    );
    let (url, s, e) = t.url_at(0, 10).unwrap();
    assert_eq!(url, "https://example.org/a_(b)?x=1");
    assert_eq!((s.col, e.col), (5, 3));
    assert!(t.url_at(0, 2).is_none());
    let (url, _, _) = t.url_at(2, 3).unwrap();
    assert_eq!(url, "www.pinkstar.org");
    assert!(t.activate_link(2, 0));
}

#[test]
fn points_are_absolute() {
    let mut t = term(5, 2);
    let p = t.view_point(1, 3);
    assert_eq!(p, Point { line: 1, col: 3 });
    feed(&mut t, "\r\n\r\n\r\n");
    assert_eq!(t.view_row_of(1), None);
    assert_eq!(t.view_row_of(2), Some(0));
    assert_eq!(t.view_row_of(3), Some(1));
}
