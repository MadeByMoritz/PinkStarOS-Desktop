// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The body markup of the Desktop Notifications Specification: `<b>`,
//! `<i>`, `<u>`, `<a href>` and `<img>` (shown as its alt text), plus the
//! XML entities. Anything else is dropped as a tag, never shown raw.

/// A run of text with one style.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Span {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub link: Option<String>,
}

fn decode_entity(name: &str) -> Option<char> {
    match name {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        "nbsp" => Some('\u{a0}'),
        _ => {
            let num = name.strip_prefix('#')?;
            let code = match num.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                None => num.parse().ok()?,
            };
            char::from_u32(code)
        }
    }
}

fn attribute(tag: &str, name: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let at = lower.find(&format!("{name}="))?;
    let rest = &tag[at + name.len() + 1..];
    let quote = rest.chars().next()?;
    if quote == '"' || quote == '\'' {
        let end = rest[1..].find(quote)?;
        Some(unescape(&rest[1..1 + end]))
    } else {
        Some(rest.split_whitespace().next().unwrap_or("").to_owned())
    }
}

/// Decode entities in plain text.
pub fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        let tail = &rest[i..];
        match tail.find(';').filter(|&e| e <= 10) {
            Some(e) => match decode_entity(&tail[1..e]) {
                Some(c) => {
                    out.push(c);
                    rest = &tail[e + 1..];
                }
                None => {
                    out.push('&');
                    rest = &tail[1..];
                }
            },
            None => {
                out.push('&');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// Parse a body into styled spans. Line breaks are kept as `\n` inside
/// span text; runs of other white space collapse like in HTML.
pub fn parse(body: &str) -> Vec<Span> {
    let mut spans: Vec<Span> = Vec::new();
    let (mut bold, mut italic, mut underline) = (0u32, 0u32, 0u32);
    let mut link: Option<String> = None;
    let mut rest = body;
    let push =
        |spans: &mut Vec<Span>, text: String, b: bool, i: bool, u: bool, l: &Option<String>| {
            if text.is_empty() {
                return;
            }
            if let Some(last) = spans.last_mut() {
                if last.bold == b && last.italic == i && last.underline == u && &last.link == l {
                    last.text.push_str(&text);
                    return;
                }
            }
            spans.push(Span {
                text,
                bold: b,
                italic: i,
                underline: u,
                link: l.clone(),
            });
        };
    while !rest.is_empty() {
        let (text, after) = match rest.find('<') {
            Some(i) => (&rest[..i], &rest[i..]),
            None => (rest, ""),
        };
        push(
            &mut spans,
            unescape(text),
            bold > 0,
            italic > 0,
            underline > 0 || link.is_some(),
            &link,
        );
        if after.is_empty() {
            break;
        }
        let Some(end) = after.find('>') else {
            // An unclosed `<` is text, as lenient servers show it.
            push(
                &mut spans,
                unescape(after),
                bold > 0,
                italic > 0,
                underline > 0,
                &link,
            );
            break;
        };
        let tag = after[1..end].trim();
        rest = &after[end + 1..];
        let closing = tag.starts_with('/');
        let name: String = tag
            .trim_start_matches('/')
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric())
            .collect::<String>()
            .to_ascii_lowercase();
        let step = |n: &mut u32| {
            if closing {
                *n = n.saturating_sub(1);
            } else {
                *n += 1;
            }
        };
        match name.as_str() {
            "b" | "strong" => step(&mut bold),
            "i" | "em" => step(&mut italic),
            "u" => step(&mut underline),
            "a" => {
                link = if closing {
                    None
                } else {
                    attribute(tag, "href")
                }
            }
            "br" => push(&mut spans, "\n".into(), false, false, false, &None),
            "img" => {
                if let Some(alt) = attribute(tag, "alt").filter(|a| !a.is_empty()) {
                    push(&mut spans, alt, bold > 0, italic > 0, underline > 0, &link);
                }
            }
            _ => {}
        }
    }
    collapse(&mut spans);
    spans.retain(|s| !s.text.is_empty());
    spans
}

/// Collapse spaces and tabs across span borders like HTML, keep explicit
/// line breaks.
fn collapse(spans: &mut [Span]) {
    // At the start, after a line break or after an emitted space, more
    // white space is dropped.
    let mut skip = true;
    for s in spans {
        let mut out = String::with_capacity(s.text.len());
        let mut pending = false;
        for c in s.text.chars() {
            if c == '\n' {
                while out.ends_with(' ') {
                    out.pop();
                }
                out.push('\n');
                pending = false;
                skip = true;
            } else if c.is_whitespace() && c != '\u{a0}' {
                pending = !skip;
            } else {
                if pending {
                    out.push(' ');
                }
                pending = false;
                skip = false;
                out.push(c);
            }
        }
        if pending {
            out.push(' ');
            skip = true;
        }
        s.text = out;
    }
}

/// Plain text of the spans.
pub fn plain(spans: &[Span]) -> String {
    spans.iter().map(|s| s.text.as_str()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn styles_nest_and_merge() {
        let s = parse("Hallo <b>fett <i>kursiv</i></b> und <u>unter</u>");
        assert_eq!(s.len(), 5);
        assert_eq!(s[0].text, "Hallo ");
        assert!(s[1].bold && !s[1].italic);
        assert!(s[2].bold && s[2].italic);
        assert_eq!(s[3].text, " und ");
        assert!(s[4].underline);
    }

    #[test]
    fn links_images_and_entities() {
        let s = parse("<a href=\"https://x.de/?a=1&amp;b=2\">Seite</a> &lt;3 <img src=\"x.png\" alt=\"Bild\"/>");
        assert_eq!(s[0].link.as_deref(), Some("https://x.de/?a=1&b=2"));
        assert!(s[0].underline);
        assert_eq!(plain(&s), "Seite <3 Bild");
        assert_eq!(
            unescape("a &amp b &#228; &#xFC; &unknown;"),
            "a &amp b ä ü &unknown;"
        );
    }

    #[test]
    fn unknown_tags_vanish_and_space_collapses() {
        let s = parse("<span   foo=1>Zeile  eins</span>\n  Zeile zwei<br>drei");
        assert_eq!(plain(&s), "Zeile eins\nZeile zwei\ndrei");
        assert_eq!(plain(&parse("1 < 2")), "1 < 2");
        assert!(parse("").is_empty());
    }
}

/// A piece of a wrapped line: text in one style at an x offset.
#[derive(Debug, Clone, PartialEq)]
pub struct Run {
    pub x: f32,
    pub text: String,
    pub span: usize,
}

/// Break styled spans into at most `max_lines` lines of `width`. `measure`
/// gives the width of a text in the style of span `i`. Words longer than a
/// line are cut; a cut-off last line ends with an ellipsis.
pub fn wrap(
    spans: &[Span],
    width: f32,
    max_lines: usize,
    mut measure: impl FnMut(&str, usize) -> f32,
) -> Vec<Vec<Run>> {
    // Tokens: (span, text, is_break); spaces stay attached to the word
    // before them so measuring stays exact.
    let mut tokens: Vec<(usize, String, bool)> = Vec::new();
    for (i, s) in spans.iter().enumerate() {
        for (li, line) in s.text.split('\n').enumerate() {
            if li > 0 {
                tokens.push((i, String::new(), true));
            }
            let mut word = String::new();
            for c in line.chars() {
                word.push(c);
                if c == ' ' {
                    tokens.push((i, std::mem::take(&mut word), false));
                }
            }
            if !word.is_empty() {
                tokens.push((i, word, false));
            }
        }
    }
    let mut lines: Vec<Vec<Run>> = vec![Vec::new()];
    let mut x = 0.0_f32;
    let mut truncated = false;
    let mut i = 0;
    while i < tokens.len() {
        let (span, ref text, is_break) = tokens[i];
        if is_break {
            if lines.len() == max_lines {
                truncated = i + 1 < tokens.len();
                break;
            }
            lines.push(Vec::new());
            x = 0.0;
            i += 1;
            continue;
        }
        let w = measure(text.trim_end(), span);
        if x > 0.0 && x + w > width {
            if lines.len() == max_lines {
                truncated = true;
                break;
            }
            lines.push(Vec::new());
            x = 0.0;
        }
        let mut piece = text.clone();
        if x == 0.0 && w > width {
            // A single overlong word: cut it at the width.
            let mut cut = String::new();
            for c in text.chars() {
                cut.push(c);
                if measure(&cut, span) > width {
                    cut.pop();
                    break;
                }
            }
            if cut.is_empty() {
                cut = text.chars().take(1).collect();
            }
            let rest: String = text.chars().skip(cut.chars().count()).collect();
            piece = cut;
            if !rest.is_empty() {
                tokens.insert(i + 1, (span, rest, false));
            }
        }
        let pw = measure(&piece, span);
        let line = lines.last_mut();
        if let Some(line) = line {
            match line.last_mut() {
                Some(last) if last.span == span => last.text.push_str(&piece),
                _ => line.push(Run {
                    x,
                    text: piece,
                    span,
                }),
            }
        }
        x += pw;
        i += 1;
    }
    if truncated {
        if let Some(line) = lines.last_mut() {
            if let Some(last) = line.last_mut() {
                let mut t = last.text.trim_end().to_owned();
                loop {
                    let candidate = format!("{t}…");
                    let w = last.x + measure(&candidate, last.span);
                    if w <= width || t.is_empty() {
                        last.text = candidate;
                        break;
                    }
                    t.pop();
                }
            }
        }
    }
    for line in &mut lines {
        if let Some(last) = line.last_mut() {
            let trimmed = last.text.trim_end().len();
            last.text.truncate(trimmed);
        }
    }
    while lines.last().is_some_and(Vec::is_empty) && lines.len() > 1 {
        lines.pop();
    }
    lines
}

#[cfg(test)]
mod wrap_tests {
    use super::*;

    fn fixed(text: &str, _span: usize) -> f32 {
        text.chars().count() as f32 * 10.0
    }

    #[test]
    fn wraps_words_and_keeps_styles() {
        let spans = parse("eins zwei <b>drei</b> vier");
        let lines = wrap(&spans, 100.0, 5, fixed);
        let texts: Vec<String> = lines
            .iter()
            .map(|l| {
                l.iter()
                    .map(|r| r.text.as_str())
                    .collect::<Vec<_>>()
                    .join("|")
            })
            .collect();
        assert_eq!(texts, ["eins zwei", "drei| vier"]);
        assert_eq!(lines[1][1].x, 40.0);
        assert_eq!(lines[1][0].span, 1);
    }

    #[test]
    fn truncates_with_ellipsis_and_cuts_long_words() {
        let spans = parse("aaaa bbbb cccc dddd eeee");
        let lines = wrap(&spans, 90.0, 2, fixed);
        assert_eq!(lines.len(), 2);
        assert!(lines[1][0].text.ends_with('…'));
        let lines = wrap(&parse("abcdefghijkl"), 50.0, 3, fixed);
        assert_eq!(lines[0][0].text, "abcde");
        assert_eq!(lines[1][0].text, "fghij");
        assert_eq!(lines[2][0].text, "kl");
        let lines = wrap(&parse("a\nb\n\nc"), 50.0, 9, fixed);
        assert_eq!(lines.len(), 4);
    }
}
