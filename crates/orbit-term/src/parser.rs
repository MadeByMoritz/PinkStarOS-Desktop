// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Escape sequence parser after the well-known DEC/ANSI state diagram
//! (Paul Williams' VT500 parser), extended with UTF-8 decoding in the
//! ground state and C1 controls received as UTF-8 code points.
//!
//! The parser owns no screen state. It calls a [`Perform`] implementation
//! for every recognised action. All buffers are bounded: oversized OSC
//! strings, DCS payloads or parameter lists are truncated or ignored, so an
//! arbitrary byte stream can never make the parser grow without limit.

/// Maximum number of CSI/DCS parameters (including sub-parameters).
pub const MAX_PARAMS: usize = 32;
/// Maximum number of intermediate bytes kept for a sequence.
pub const MAX_INTERMEDIATES: usize = 2;
/// Maximum length of an OSC payload in bytes. OSC 52 clipboard transfers are
/// the largest legitimate strings; 4 MiB of base64 is 3 MiB of text.
pub const MAX_OSC_LEN: usize = 4 * 1024 * 1024;

/// Receiver of the parser's actions.
pub trait Perform {
    /// A printable character.
    fn print(&mut self, c: char);
    /// A run of printable ASCII bytes (0x20..=0x7E). The default forwards
    /// every byte to [`Perform::print`]; implementations override it for speed.
    fn print_ascii(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.print(b as char);
        }
    }
    /// A run of printable text without control characters. The default
    /// splits it into [`Perform::print_ascii`] and [`Perform::print`] calls.
    fn print_str(&mut self, s: &str) {
        let b = s.as_bytes();
        let mut pos = 0;
        while pos < b.len() {
            if b[pos] < 0x80 {
                let start = pos;
                while pos < b.len() && b[pos] < 0x80 {
                    pos += 1;
                }
                self.print_ascii(&b[start..pos]);
            } else if let Some(c) = s[pos..].chars().next() {
                pos += c.len_utf8();
                self.print(c);
            } else {
                break;
            }
        }
    }
    /// A C0 or C1 control function.
    fn execute(&mut self, byte: u8);
    /// A complete CSI sequence. `ignore` is set when the sequence overflowed
    /// a limit and must not be acted upon.
    fn csi_dispatch(&mut self, params: &Params, intermediates: &[u8], ignore: bool, action: u8);
    /// A complete ESC sequence.
    fn esc_dispatch(&mut self, intermediates: &[u8], ignore: bool, byte: u8);
    /// A complete OSC string. `bell_terminated` tells whether it ended with
    /// BEL instead of ST, so replies can use the same terminator.
    fn osc_dispatch(&mut self, data: &[u8], bell_terminated: bool);
    /// Start of a DCS string.
    fn dcs_hook(&mut self, params: &Params, intermediates: &[u8], ignore: bool, action: u8);
    /// One payload byte of a DCS string.
    fn dcs_put(&mut self, byte: u8);
    /// End of a DCS string.
    fn dcs_unhook(&mut self);
}

/// CSI/DCS parameters with sub-parameter grouping (`38:2::255:0:0`).
#[derive(Debug, Clone)]
pub struct Params {
    values: [u16; MAX_PARAMS],
    /// `sub[i]` is set when value `i` was separated from its predecessor by
    /// a colon, i.e. it belongs to the same group.
    sub: [bool; MAX_PARAMS],
    len: usize,
    /// Whether the current (last) value received any digit.
    current_has_digit: bool,
}

impl Default for Params {
    fn default() -> Self {
        Self {
            values: [0; MAX_PARAMS],
            sub: [false; MAX_PARAMS],
            len: 0,
            current_has_digit: false,
        }
    }
}

impl Params {
    fn clear(&mut self) {
        self.len = 0;
        self.current_has_digit = false;
    }

    /// Number of values, sub-parameters included.
    pub fn len(&self) -> usize {
        self.len
    }

    /// Whether no parameter was given.
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Raw value `i` (0 when absent).
    pub fn get(&self, i: usize) -> u16 {
        if i < self.len {
            self.values[i]
        } else {
            0
        }
    }

    /// Value of top-level parameter group `i`, with `default` for absent or
    /// zero values (the usual CSI convention).
    pub fn arg(&self, i: usize, default: u16) -> u16 {
        match self.groups().nth(i).and_then(|g| g.first().copied()) {
            Some(0) | None => default,
            Some(v) => v,
        }
    }

    /// Value of top-level parameter group `i` where zero is meaningful.
    pub fn arg_raw(&self, i: usize) -> Option<u16> {
        self.groups().nth(i).and_then(|g| g.first().copied())
    }

    /// Whether any value is a colon-separated sub-parameter. Without
    /// them every value is a group of its own.
    pub fn has_subparams(&self) -> bool {
        self.sub[..self.len].iter().any(|&s| s)
    }

    /// All values in order, sub-parameters included.
    pub fn values(&self) -> &[u16] {
        &self.values[..self.len]
    }

    /// Iterator over colon-separated groups; each group has at least one value.
    pub fn groups(&self) -> Groups<'_> {
        Groups {
            params: self,
            pos: 0,
        }
    }

    fn push_digit(&mut self, d: u8) -> bool {
        if self.len == 0 {
            self.len = 1;
            self.values[0] = 0;
            self.sub[0] = false;
        }
        let v = &mut self.values[self.len - 1];
        *v = v.saturating_mul(10).saturating_add(u16::from(d));
        self.current_has_digit = true;
        true
    }

    /// Starts the next value. Returns false when the limit is exceeded.
    fn next(&mut self, sub: bool) -> bool {
        if self.len == 0 {
            // Leading separator: the first value is an omitted (default) one.
            self.len = 1;
            self.values[0] = 0;
            self.sub[0] = false;
        }
        if self.len >= MAX_PARAMS {
            return false;
        }
        self.values[self.len] = 0;
        self.sub[self.len] = sub;
        self.len += 1;
        self.current_has_digit = false;
        true
    }
}

/// Iterator returned by [`Params::groups`].
pub struct Groups<'a> {
    params: &'a Params,
    pos: usize,
}

impl<'a> Iterator for Groups<'a> {
    type Item = &'a [u16];
    fn next(&mut self) -> Option<&'a [u16]> {
        let p = self.params;
        if self.pos >= p.len {
            return None;
        }
        let start = self.pos;
        let mut end = start + 1;
        while end < p.len && p.sub[end] {
            end += 1;
        }
        self.pos = end;
        Some(&p.values[start..end])
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Ground,
    Escape,
    EscapeIntermediate,
    CsiEntry,
    CsiParam,
    CsiIntermediate,
    CsiIgnore,
    DcsEntry,
    DcsParam,
    DcsIntermediate,
    DcsPassthrough,
    DcsIgnore,
    OscString,
    SosPmApcString,
}

/// Finds the end of the printable run starting at `from` (the first C0
/// control or DEL) and whether the run is plain ASCII. Works on eight
/// bytes at a time: this loop sees every byte of the output.
#[inline]
fn scan_text(bytes: &[u8], from: usize) -> (usize, bool) {
    const ONES: u64 = 0x0101_0101_0101_0101;
    const HIGH: u64 = 0x8080_8080_8080_8080;
    let mut i = from;
    let mut high = 0u64;
    while i + 8 <= bytes.len() {
        let mut word = [0u8; 8];
        word.copy_from_slice(&bytes[i..i + 8]);
        let x = u64::from_le_bytes(word);
        // Any byte below 0x20, or equal to 0x7f (exact existence tests).
        let below = x.wrapping_sub(ONES * 0x20) & !x & HIGH;
        let del = (x ^ (ONES * 0x7f)).wrapping_sub(ONES) & !(x ^ (ONES * 0x7f)) & HIGH;
        let stop = below | del;
        if stop != 0 {
            // The lowest set bit marks the first control byte exactly
            // (the tests can only be wrong above a real hit), so the
            // run ends there without looking at single bytes.
            let n = (stop.trailing_zeros() / 8) as usize;
            let before = (1u64 << (8 * n)).wrapping_sub(1);
            high |= x & HIGH & before;
            return (i + n, high == 0);
        }
        high |= x & HIGH;
        i += 8;
    }
    while i < bytes.len() && bytes[i] >= 0x20 && bytes[i] != 0x7f {
        high |= u64::from(bytes[i] & 0x80);
        i += 1;
    }
    (i, high == 0)
}

/// The escape sequence state machine.
#[derive(Debug, Clone)]
pub struct Parser {
    state: State,
    params: Params,
    intermediates: [u8; MAX_INTERMEDIATES],
    n_intermediates: usize,
    ignoring: bool,
    osc: Vec<u8>,
    osc_overflow: bool,
    utf8_buf: [u8; 4],
    utf8_len: u8,
    utf8_need: u8,
}

impl Default for Parser {
    fn default() -> Self {
        Self::new()
    }
}

impl Parser {
    /// A parser in the ground state.
    pub fn new() -> Self {
        Self {
            state: State::Ground,
            params: Params::default(),
            intermediates: [0; MAX_INTERMEDIATES],
            n_intermediates: 0,
            ignoring: false,
            osc: Vec::new(),
            osc_overflow: false,
            utf8_buf: [0; 4],
            utf8_len: 0,
            utf8_need: 0,
        }
    }

    /// Whether the parser is in the ground state with no partial UTF-8
    /// sequence pending.
    pub fn is_ground(&self) -> bool {
        self.state == State::Ground && self.utf8_need == 0
    }

    /// Feeds bytes and performs the resulting actions.
    pub fn advance<P: Perform>(&mut self, perf: &mut P, bytes: &[u8]) {
        let mut i = 0;
        while i < bytes.len() {
            match self.state {
                State::Ground if self.utf8_need == 0 => {
                    // Fast path: printable text up to the next control byte
                    // is decoded in one go.
                    let start = i;
                    let (end, ascii) = scan_text(bytes, i);
                    i = end;
                    if i > start {
                        if ascii {
                            perf.print_ascii(&bytes[start..end]);
                            continue;
                        }
                        let used = self.text_run(perf, &bytes[start..end]);
                        i = start + used;
                        if used < end - start && self.state == State::Ground {
                            // An invalid or incomplete UTF-8 sequence goes
                            // through the byte-wise decoder.
                            let b = bytes[i];
                            i += 1;
                            self.byte(perf, b);
                        }
                        continue;
                    }
                    // Fast path: `ESC [` opens most sequences of coloured
                    // output; entering CSI directly saves two trips
                    // through the state machine. In the ground state ESC
                    // only resets what entering CSI resets as well.
                    if bytes[i] == 0x1b && bytes.get(i + 1) == Some(&b'[') {
                        self.enter_csi();
                        i += 2;
                        continue;
                    }
                }
                State::CsiEntry | State::CsiParam => {
                    // Fast path: parameter digits and separators.
                    while i < bytes.len() {
                        let b = bytes[i];
                        if b.is_ascii_digit() {
                            self.params.push_digit(b - b'0');
                            self.state = State::CsiParam;
                        } else if b == b';' {
                            if !self.params.next(false) {
                                self.state = State::CsiIgnore;
                                break;
                            }
                            self.state = State::CsiParam;
                        } else {
                            break;
                        }
                        i += 1;
                    }
                    if i == bytes.len() {
                        break;
                    }
                    // A final byte right after the parameters: dispatch
                    // here, exactly as the state machine would.
                    let b = bytes[i];
                    if (0x40..=0x7e).contains(&b) && self.state != State::CsiIgnore {
                        perf.csi_dispatch(&self.params, self.intermediates(), self.ignoring, b);
                        self.state = State::Ground;
                        i += 1;
                        continue;
                    }
                }
                _ => {}
            }
            let b = bytes[i];
            i += 1;
            self.byte(perf, b);
        }
    }

    /// Prints a run of bytes without C0 controls. Returns how many bytes
    /// formed complete, valid UTF-8 and were consumed.
    fn text_run<P: Perform>(&mut self, perf: &mut P, run: &[u8]) -> usize {
        let valid = match std::str::from_utf8(run) {
            Ok(s) => s,
            Err(e) => std::str::from_utf8(&run[..e.valid_up_to()]).unwrap_or_default(),
        };
        let bytes = valid.as_bytes();
        // C1 controls are U+0080..U+009F, encoded as C2 80..C2 9F.
        let has_c1 = bytes.windows(2).any(|w| w[0] == 0xc2 && w[1] < 0xa0);
        if !has_c1 {
            perf.print_str(valid);
            return bytes.len();
        }
        let mut pos = 0;
        while pos < bytes.len() {
            if bytes[pos] < 0x80 {
                let start = pos;
                while pos < bytes.len() && bytes[pos] < 0x80 {
                    pos += 1;
                }
                perf.print_ascii(&bytes[start..pos]);
                continue;
            }
            let Some(c) = valid[pos..].chars().next() else {
                break;
            };
            pos += c.len_utf8();
            self.ground_char(perf, c);
            if self.state != State::Ground {
                // A C1 control (CSI, OSC ...) started a sequence; the rest
                // of the run belongs to the state machine.
                return pos;
            }
        }
        pos
    }

    #[inline]
    fn byte<P: Perform>(&mut self, perf: &mut P, b: u8) {
        if self.state == State::Ground {
            self.ground(perf, b);
            return;
        }
        // In string states, a byte with the high bit set belongs to UTF-8
        // text and is stored as is.
        if b >= 0x80 {
            match self.state {
                State::OscString => self.osc_put(b),
                State::DcsPassthrough => perf.dcs_put(b),
                _ => {}
            }
            return;
        }
        // "Anywhere" transitions.
        match b {
            0x18 | 0x1a => {
                self.leave_string(perf, false);
                perf.execute(b);
                self.state = State::Ground;
                return;
            }
            0x1b => {
                self.leave_string(perf, false);
                self.enter_escape();
                return;
            }
            _ => {}
        }
        match self.state {
            State::Ground => {}
            State::Escape => self.escape(perf, b),
            State::EscapeIntermediate => match b {
                0x00..=0x1f => perf.execute(b),
                0x20..=0x2f => self.collect(b),
                0x30..=0x7e => {
                    perf.esc_dispatch(self.intermediates(), self.ignoring, b);
                    self.state = State::Ground;
                }
                _ => {}
            },
            State::CsiEntry | State::CsiParam => match b {
                0x00..=0x1f => perf.execute(b),
                0x30..=0x39 => {
                    self.params.push_digit(b - b'0');
                    self.state = State::CsiParam;
                }
                b';' | b':' => {
                    if !self.params.next(b == b':') {
                        self.state = State::CsiIgnore;
                    } else {
                        self.state = State::CsiParam;
                    }
                }
                0x3c..=0x3f => {
                    if self.state == State::CsiEntry {
                        self.collect(b);
                        self.state = State::CsiParam;
                    } else {
                        self.state = State::CsiIgnore;
                    }
                }
                0x20..=0x2f => {
                    self.collect(b);
                    self.state = State::CsiIntermediate;
                }
                0x40..=0x7e => {
                    perf.csi_dispatch(&self.params, self.intermediates(), self.ignoring, b);
                    self.state = State::Ground;
                }
                _ => {}
            },
            State::CsiIntermediate => match b {
                0x00..=0x1f => perf.execute(b),
                0x20..=0x2f => self.collect(b),
                0x30..=0x3f => self.state = State::CsiIgnore,
                0x40..=0x7e => {
                    perf.csi_dispatch(&self.params, self.intermediates(), self.ignoring, b);
                    self.state = State::Ground;
                }
                _ => {}
            },
            State::CsiIgnore => match b {
                0x00..=0x1f => perf.execute(b),
                0x40..=0x7e => self.state = State::Ground,
                _ => {}
            },
            State::DcsEntry | State::DcsParam => match b {
                0x30..=0x39 => {
                    self.params.push_digit(b - b'0');
                    self.state = State::DcsParam;
                }
                b';' | b':' => {
                    if !self.params.next(b == b':') {
                        self.state = State::DcsIgnore;
                    } else {
                        self.state = State::DcsParam;
                    }
                }
                0x3c..=0x3f => {
                    if self.state == State::DcsEntry {
                        self.collect(b);
                        self.state = State::DcsParam;
                    } else {
                        self.state = State::DcsIgnore;
                    }
                }
                0x20..=0x2f => {
                    self.collect(b);
                    self.state = State::DcsIntermediate;
                }
                0x40..=0x7e => self.dcs_hook(perf, b),
                _ => {}
            },
            State::DcsIntermediate => match b {
                0x20..=0x2f => self.collect(b),
                0x30..=0x3f => self.state = State::DcsIgnore,
                0x40..=0x7e => self.dcs_hook(perf, b),
                _ => {}
            },
            State::DcsPassthrough => match b {
                0x7f => {}
                _ => perf.dcs_put(b),
            },
            State::DcsIgnore => {}
            State::OscString => match b {
                0x07 => {
                    self.osc_end(perf, true);
                    self.state = State::Ground;
                }
                0x00..=0x1f => {}
                _ => self.osc_put(b),
            },
            State::SosPmApcString => {}
        }
    }

    fn ground<P: Perform>(&mut self, perf: &mut P, b: u8) {
        if self.utf8_need > 0 {
            if b & 0xc0 == 0x80 {
                self.utf8_buf[self.utf8_len as usize] = b;
                self.utf8_len += 1;
                if self.utf8_len == self.utf8_need {
                    let n = self.utf8_len as usize;
                    self.utf8_need = 0;
                    self.utf8_len = 0;
                    match std::str::from_utf8(&self.utf8_buf[..n])
                        .ok()
                        .and_then(|s| s.chars().next())
                    {
                        Some(c) => self.ground_char(perf, c),
                        None => perf.print(char::REPLACEMENT_CHARACTER),
                    }
                }
                return;
            }
            // Truncated sequence: replace it and reprocess this byte.
            self.utf8_need = 0;
            self.utf8_len = 0;
            perf.print(char::REPLACEMENT_CHARACTER);
        }
        match b {
            0x1b => self.enter_escape(),
            0x00..=0x1f => perf.execute(b),
            0x20..=0x7e => perf.print(b as char),
            0x7f => {}
            0xc2..=0xdf => self.utf8_start(b, 2),
            0xe0..=0xef => self.utf8_start(b, 3),
            0xf0..=0xf4 => self.utf8_start(b, 4),
            _ => perf.print(char::REPLACEMENT_CHARACTER),
        }
    }

    fn utf8_start(&mut self, b: u8, need: u8) {
        self.utf8_buf[0] = b;
        self.utf8_len = 1;
        self.utf8_need = need;
    }

    /// A decoded non-ASCII code point in the ground state. U+0080..U+009F
    /// are the C1 controls in their UTF-8 form.
    fn ground_char<P: Perform>(&mut self, perf: &mut P, c: char) {
        let cp = c as u32;
        if (0x80..0xa0).contains(&cp) {
            let b = cp as u8;
            match b {
                0x90 => self.enter_dcs(),
                0x9b => self.enter_csi(),
                0x9d => self.enter_osc(),
                0x98 | 0x9e | 0x9f => self.state = State::SosPmApcString,
                0x9c => {}
                _ => perf.execute(b),
            }
        } else {
            perf.print(c);
        }
    }

    fn escape<P: Perform>(&mut self, perf: &mut P, b: u8) {
        match b {
            0x00..=0x1f => perf.execute(b),
            0x20..=0x2f => {
                self.collect(b);
                self.state = State::EscapeIntermediate;
            }
            b'[' => self.enter_csi(),
            b']' => self.enter_osc(),
            b'P' => self.enter_dcs(),
            b'X' | b'^' | b'_' => self.state = State::SosPmApcString,
            0x30..=0x7e => {
                perf.esc_dispatch(&[], false, b);
                self.state = State::Ground;
            }
            _ => {}
        }
    }

    fn enter_escape(&mut self) {
        self.state = State::Escape;
        self.n_intermediates = 0;
        self.ignoring = false;
    }

    fn enter_csi(&mut self) {
        self.state = State::CsiEntry;
        self.params.clear();
        self.n_intermediates = 0;
        self.ignoring = false;
    }

    fn enter_dcs(&mut self) {
        self.state = State::DcsEntry;
        self.params.clear();
        self.n_intermediates = 0;
        self.ignoring = false;
    }

    fn enter_osc(&mut self) {
        self.state = State::OscString;
        self.osc.clear();
        self.osc_overflow = false;
    }

    fn dcs_hook<P: Perform>(&mut self, perf: &mut P, b: u8) {
        perf.dcs_hook(&self.params, self.intermediates(), self.ignoring, b);
        self.state = State::DcsPassthrough;
    }

    fn collect(&mut self, b: u8) {
        if self.n_intermediates < MAX_INTERMEDIATES {
            self.intermediates[self.n_intermediates] = b;
            self.n_intermediates += 1;
        } else {
            self.ignoring = true;
        }
    }

    fn intermediates(&self) -> &[u8] {
        &self.intermediates[..self.n_intermediates]
    }

    fn osc_put(&mut self, b: u8) {
        if self.osc.len() < MAX_OSC_LEN {
            self.osc.push(b);
        } else {
            self.osc_overflow = true;
        }
    }

    fn osc_end<P: Perform>(&mut self, perf: &mut P, bell: bool) {
        if !self.osc_overflow {
            perf.osc_dispatch(&self.osc, bell);
        }
        self.osc.clear();
        // Do not keep a huge allocation around after a clipboard transfer.
        if self.osc.capacity() > 64 * 1024 {
            self.osc.shrink_to(1024);
        }
        self.osc_overflow = false;
    }

    /// Called when a string state is left through ESC, CAN or SUB.
    fn leave_string<P: Perform>(&mut self, perf: &mut P, bell: bool) {
        match self.state {
            State::OscString => self.osc_end(perf, bell),
            State::DcsPassthrough => perf.dcs_unhook(),
            _ => {}
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Log(Vec<String>);

    impl Perform for Log {
        fn print(&mut self, c: char) {
            self.0.push(format!("p{c}"));
        }
        fn execute(&mut self, b: u8) {
            self.0.push(format!("x{b:02x}"));
        }
        fn csi_dispatch(&mut self, p: &Params, i: &[u8], ign: bool, a: u8) {
            let g: Vec<String> = p
                .groups()
                .map(|g| {
                    g.iter()
                        .map(|v| v.to_string())
                        .collect::<Vec<_>>()
                        .join(":")
                })
                .collect();
            self.0.push(format!(
                "csi{}{}{}{}",
                String::from_utf8_lossy(i),
                g.join(";"),
                a as char,
                if ign { "!" } else { "" }
            ));
        }
        fn esc_dispatch(&mut self, i: &[u8], _ign: bool, b: u8) {
            self.0
                .push(format!("esc{}{}", String::from_utf8_lossy(i), b as char));
        }
        fn osc_dispatch(&mut self, d: &[u8], bell: bool) {
            self.0.push(format!(
                "osc{}{}",
                String::from_utf8_lossy(d),
                if bell { "B" } else { "S" }
            ));
        }
        fn dcs_hook(&mut self, p: &Params, i: &[u8], _ign: bool, a: u8) {
            self.0.push(format!(
                "dcs{}{}{}",
                String::from_utf8_lossy(i),
                p.len(),
                a as char
            ));
        }
        fn dcs_put(&mut self, b: u8) {
            self.0.push(format!("d{}", b as char));
        }
        fn dcs_unhook(&mut self) {
            self.0.push("unhook".into());
        }
    }

    fn run(bytes: &[u8]) -> Vec<String> {
        let mut p = Parser::new();
        let mut l = Log::default();
        p.advance(&mut l, bytes);
        l.0
    }

    #[test]
    fn csi_with_params_and_subparams() {
        assert_eq!(run(b"\x1b[1;2H"), ["csi1;2H"]);
        assert_eq!(run(b"\x1b[38:2::255:0:0m"), ["csi38:2:0:255:0:0m"]);
        assert_eq!(run(b"\x1b[?1049h"), ["csi?1049h"]);
        assert_eq!(run(b"\x1b[;5H"), ["csi0;5H"]);
        assert_eq!(run(b"\x1b[ q"), ["csi q"]);
    }

    #[test]
    fn too_many_params_are_ignored() {
        let mut s = b"\x1b[".to_vec();
        for _ in 0..40 {
            s.extend_from_slice(b"1;");
        }
        s.push(b'm');
        assert_eq!(run(&s), Vec::<String>::new());
    }

    #[test]
    fn controls_inside_csi_execute() {
        assert_eq!(run(b"\x1b[1\n;2H"), ["x0a", "csi1;2H"]);
    }

    #[test]
    fn osc_terminators() {
        assert_eq!(run(b"\x1b]0;hi\x07"), ["osc0;hiB"]);
        assert_eq!(run(b"\x1b]0;hi\x1b\\"), ["osc0;hiS", "esc\\"]);
        assert_eq!(run("\x1b]2;ä\x07".as_bytes()), ["osc2;äB"]);
    }

    #[test]
    fn dcs_passthrough() {
        assert_eq!(run(b"\x1bP$qm\x1b\\"), ["dcs$0q", "dm", "unhook", "esc\\"]);
    }

    #[test]
    fn utf8_split_and_invalid() {
        let mut p = Parser::new();
        let mut l = Log::default();
        let s = "é€😀".as_bytes();
        for b in s {
            p.advance(&mut l, std::slice::from_ref(b));
        }
        assert_eq!(l.0, ["pé", "p€", "p😀"]);
        assert_eq!(run(b"\xffa\xc3"), ["p\u{fffd}", "pa"]);
        assert_eq!(run(b"\xc3a"), ["p\u{fffd}", "pa"]);
    }

    #[test]
    fn text_scan() {
        let s = b"abcdefghijklmnop\x1bq";
        assert_eq!(scan_text(s, 0), (16, true));
        assert_eq!(scan_text(b"abcdefgh\x7fabc", 0), (8, true));
        assert_eq!(
            scan_text("abcdefghä€xyzabcdefg\n".as_bytes(), 0),
            (23, false)
        );
        assert_eq!(scan_text(b"\x01", 0), (0, true));
        for n in 0..20 {
            let mut v = vec![b'x'; n];
            v.push(0x1f);
            assert_eq!(scan_text(&v, 0), (n, true));
        }
    }

    #[test]
    fn c1_as_utf8() {
        assert_eq!(run("\u{9b}5A".as_bytes()), ["csi5A"]);
        assert_eq!(run("\u{85}".as_bytes()), ["x85"]);
    }

    #[test]
    fn can_aborts_sequence() {
        assert_eq!(run(b"\x1b[12\x18A"), ["x18", "pA"]);
    }

    #[test]
    fn osc_overflow_is_dropped() {
        let mut s = b"\x1b]52;c;".to_vec();
        s.resize(MAX_OSC_LEN + 100, b'A');
        s.push(7);
        s.push(b'z');
        assert_eq!(run(&s), ["pz"]);
    }
}
