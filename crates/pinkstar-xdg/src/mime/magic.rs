// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The binary `magic` file of shared-mime-info.

/// One `>offset=value` rule with its nested children.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Rule {
    offset: usize,
    range: usize,
    value: Vec<u8>,
    mask: Option<Vec<u8>>,
    children: Vec<Rule>,
}

impl Rule {
    fn matches(&self, data: &[u8]) -> bool {
        let len = self.value.len();
        let hit = (0..self.range).any(|r| {
            let start = self.offset + r;
            let Some(window) = data.get(start..start + len) else {
                return false;
            };
            match &self.mask {
                Some(mask) => window
                    .iter()
                    .zip(&self.value)
                    .zip(mask)
                    .all(|((d, v), m)| d & m == v & m),
                None => window == self.value.as_slice(),
            }
        });
        hit && (self.children.is_empty() || self.children.iter().any(|c| c.matches(data)))
    }

    fn extent(&self) -> usize {
        let own = self.offset + self.range + self.value.len();
        self.children.iter().map(Rule::extent).fold(own, usize::max)
    }
}

/// One `[priority:type]` section.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MagicEntry {
    /// Priority 0..100; higher wins.
    pub priority: u32,
    /// The MIME type.
    pub mime: String,
    rules: Vec<Rule>,
}

impl MagicEntry {
    /// True if any top-level rule (with its children) matches.
    pub fn matches(&self, data: &[u8]) -> bool {
        self.rules.iter().any(|r| r.matches(data))
    }

    /// Bytes from the start of a file needed to evaluate this entry.
    pub fn extent(&self) -> usize {
        self.rules.iter().map(Rule::extent).max().unwrap_or(0)
    }
}

/// Error position inside a magic file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MagicError {
    /// Byte offset of the problem.
    pub offset: usize,
}

/// Parses a magic file. Sections with errors are skipped; the first error is
/// reported together with all entries that could be read, so one bad
/// section does not disable MIME sniffing altogether.
pub fn parse(data: &[u8]) -> (Vec<MagicEntry>, Option<MagicError>) {
    const HEADER: &[u8] = b"MIME-Magic\0\n";
    let mut entries = Vec::new();
    let Some(mut rest) = data.strip_prefix(HEADER) else {
        return (entries, Some(MagicError { offset: 0 }));
    };
    let mut first_error = None;
    while !rest.is_empty() {
        let offset = data.len() - rest.len();
        match parse_section(rest) {
            Ok((entry, remaining)) => {
                if let Some(e) = entry {
                    entries.push(e);
                }
                rest = remaining;
            }
            Err(()) => {
                first_error.get_or_insert(MagicError { offset });
                // Resynchronize at the next section header.
                match find_subslice(&rest[1..], b"\n[") {
                    Some(pos) => rest = &rest[pos + 2..],
                    None => break,
                }
            }
        }
    }
    (entries, first_error)
}

fn find_subslice(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

fn parse_section(input: &[u8]) -> Result<(Option<MagicEntry>, &[u8]), ()> {
    let rest = input.strip_prefix(b"[").ok_or(())?;
    let end = rest.iter().position(|b| *b == b'\n').ok_or(())?;
    let header = rest[..end].strip_suffix(b"]").ok_or(())?;
    let header = std::str::from_utf8(header).map_err(|_| ())?;
    let (prio, mime) = header.split_once(':').ok_or(())?;
    let priority: u32 = prio.parse().map_err(|_| ())?;
    let mime = mime.to_owned();
    let mut rest = &rest[end + 1..];
    // (indent, rule) pairs in file order; built into a tree afterwards.
    let mut flat: Vec<(usize, Rule)> = Vec::new();
    while let Some(&b) = rest.first() {
        if b == b'[' {
            break;
        }
        let (indent, rule, remaining) = parse_rule(rest)?;
        flat.push((indent, rule));
        rest = remaining;
    }
    let rules = build_tree(flat);
    let entry = (!rules.is_empty()).then_some(MagicEntry {
        priority,
        mime,
        rules,
    });
    Ok((entry, rest))
}

fn build_tree(flat: Vec<(usize, Rule)>) -> Vec<Rule> {
    // A stack of open rules; each new rule closes all deeper ones.
    let mut stack: Vec<(usize, Rule)> = Vec::new();
    let mut roots = Vec::new();
    let close = |stack: &mut Vec<(usize, Rule)>, roots: &mut Vec<Rule>| {
        if let Some((_, rule)) = stack.pop() {
            match stack.last_mut() {
                Some((_, parent)) => parent.children.push(rule),
                None => roots.push(rule),
            }
        }
    };
    for (indent, rule) in flat {
        while stack.last().is_some_and(|(i, _)| *i >= indent) {
            close(&mut stack, &mut roots);
        }
        // A rule indented deeper than one level below its predecessor is
        // attached to the nearest shallower rule.
        stack.push((indent, rule));
    }
    while !stack.is_empty() {
        close(&mut stack, &mut roots);
    }
    roots
}

fn parse_number(input: &[u8]) -> Result<(usize, &[u8]), ()> {
    let digits = input.iter().take_while(|b| b.is_ascii_digit()).count();
    if digits == 0 || digits > 9 {
        return Err(());
    }
    let n = std::str::from_utf8(&input[..digits])
        .map_err(|_| ())?
        .parse()
        .map_err(|_| ())?;
    Ok((n, &input[digits..]))
}

fn parse_rule(input: &[u8]) -> Result<(usize, Rule, &[u8]), ()> {
    let (indent, rest) = if input.first().is_some_and(u8::is_ascii_digit) {
        parse_number(input)?
    } else {
        (0, input)
    };
    let rest = rest.strip_prefix(b">").ok_or(())?;
    let (offset, rest) = parse_number(rest)?;
    let rest = rest.strip_prefix(b"=").ok_or(())?;
    let len_bytes = rest.get(..2).ok_or(())?;
    let len = usize::from(u16::from_be_bytes([len_bytes[0], len_bytes[1]]));
    let rest = &rest[2..];
    let mut value = rest.get(..len).ok_or(())?.to_vec();
    let mut rest = &rest[len..];
    let mut mask = None;
    if let Some(r) = rest.strip_prefix(b"&") {
        mask = Some(r.get(..len).ok_or(())?.to_vec());
        rest = &r[len..];
    }
    let mut word = 1;
    if let Some(r) = rest.strip_prefix(b"~") {
        let (w, r) = parse_number(r)?;
        word = w;
        rest = r;
    }
    let mut range = 1;
    if let Some(r) = rest.strip_prefix(b"+") {
        let (n, r) = parse_number(r)?;
        range = n.max(1);
        rest = r;
    }
    // Unknown extensions up to the end of line are ignored, as the spec
    // reserves them for future use.
    let nl = rest.iter().position(|b| *b == b'\n').ok_or(())?;
    let rest = &rest[nl + 1..];
    // Values with a word size are stored big-endian; on little-endian
    // hosts they must be swapped per word.
    if word > 1 && cfg!(target_endian = "little") && len % word == 0 {
        for chunk in value.chunks_mut(word) {
            chunk.reverse();
        }
        if let Some(m) = mask.as_mut() {
            for chunk in m.chunks_mut(word) {
                chunk.reverse();
            }
        }
    }
    Ok((
        indent,
        Rule {
            offset,
            range,
            value,
            mask,
            children: Vec::new(),
        },
        rest,
    ))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
pub(crate) mod tests {
    use super::*;

    /// Encodes one rule line for fixtures.
    pub(crate) fn rule(
        indent: usize,
        offset: usize,
        value: &[u8],
        mask: Option<&[u8]>,
        range: usize,
    ) -> Vec<u8> {
        let mut out = Vec::new();
        if indent > 0 {
            out.extend(indent.to_string().bytes());
        }
        out.push(b'>');
        out.extend(offset.to_string().bytes());
        out.push(b'=');
        out.extend((value.len() as u16).to_be_bytes());
        out.extend(value);
        if let Some(m) = mask {
            out.push(b'&');
            out.extend(m);
        }
        if range > 1 {
            out.push(b'+');
            out.extend(range.to_string().bytes());
        }
        out.push(b'\n');
        out
    }

    #[test]
    fn parse_and_match_nested() {
        let mut f = b"MIME-Magic\0\n".to_vec();
        f.extend(b"[50:application/x-test]\n");
        f.extend(rule(0, 0, b"TEST", None, 1));
        f.extend(rule(1, 4, b"\n\n", None, 10));
        f.extend(b"[80:image/png]\n");
        f.extend(rule(0, 0, b"\x89PNG", None, 1));
        f.extend(b"[60:application/x-masked]\n");
        f.extend(rule(0, 0, b"\xf0\x00", Some(b"\xf0\x00"), 1));
        let (entries, err) = parse(&f);
        assert!(err.is_none());
        assert_eq!(entries.len(), 3);
        assert!(entries[0].matches(b"TESTabc\n\nx"));
        assert!(!entries[0].matches(b"TEST no newline"));
        assert!(entries[1].matches(b"\x89PNG\r\n"));
        assert!(entries[2].matches(b"\xf5\x12"));
        assert!(!entries[2].matches(b"\x05\x12"));
        assert_eq!(entries[0].extent(), 4 + 10 + 2);
    }

    #[test]
    fn broken_sections_are_skipped() {
        let mut f = b"MIME-Magic\0\n".to_vec();
        f.extend(b"[50:bad/one]\n>x=garbage\n");
        f.extend(b"[50:good/one]\n");
        f.extend(rule(0, 0, b"OK", None, 1));
        f.extend(b"[50:bad/truncated]\n>0=\x00\x10ab");
        let (entries, err) = parse(&f);
        assert!(err.is_some());
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].mime, "good/one");
        assert!(parse(b"not magic").1.is_some());
    }

    #[test]
    fn word_size_swaps() {
        let mut f = b"MIME-Magic\0\n[50:x/word]\n>0=\x00\x02\x12\x34~2\n".to_vec();
        f.extend(b"");
        let (entries, err) = parse(&f);
        assert!(err.is_none());
        let native = 0x1234u16.to_ne_bytes();
        assert!(entries[0].matches(&native));
    }
}
