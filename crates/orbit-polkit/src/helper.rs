// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The protocol of `polkit-agent-helper-1`, the setuid helper through which
//! every polkit agent authenticates.
//!
//! The agent starts the helper with the user name as its only argument and
//! writes the cookie of the request as the first line on its standard
//! input. The helper runs PAM and prints one line per conversation step:
//! `PAM_PROMPT_ECHO_OFF <prompt>` and `PAM_PROMPT_ECHO_ON <prompt>` expect
//! one answer line on standard input, `PAM_ERROR_MSG <text>` and
//! `PAM_TEXT_INFO <text>` are messages, and finally `SUCCESS` or `FAILURE`.
//! On success the helper itself tells polkitd that the cookie is
//! answered. Texts may carry C escapes (`\n`), which are undone.

use std::{
    ffi::OsString,
    path::{Path, PathBuf},
};

/// Where distributions install the helper.
pub const HELPER_PATHS: &[&str] = &[
    "/usr/lib/polkit-1/polkit-agent-helper-1",
    "/usr/libexec/polkit-agent-helper-1",
    "/usr/libexec/polkit-1/polkit-agent-helper-1",
    "/usr/lib/policykit-1/polkit-agent-helper-1",
];

/// The first installed helper.
pub fn find_helper() -> Option<PathBuf> {
    HELPER_PATHS
        .iter()
        .map(Path::new)
        .find(|p| p.is_file())
        .map(Path::to_path_buf)
}

/// How to start the helper.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HelperCommand {
    /// The program.
    pub program: PathBuf,
    /// Extra environment variables (for tests with a fake helper).
    pub env: Vec<(OsString, OsString)>,
}

impl HelperCommand {
    /// The system's helper, if installed.
    pub fn system() -> Option<Self> {
        find_helper().map(|program| Self {
            program,
            env: Vec::new(),
        })
    }
}

/// One line from the helper.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HelperLine {
    /// A hidden prompt (password).
    PromptHidden(String),
    /// A visible prompt (user name, one-time code).
    PromptVisible(String),
    /// An error message to show.
    Error(String),
    /// An informational message to show.
    Info(String),
    /// Authentication succeeded.
    Success,
    /// Authentication failed.
    Failure,
    /// Anything else (ignored).
    Other(String),
}

/// Undoes C escapes (`\n`, `\t`, `\\`, `\"`, octal) as GLib's
/// `g_strcompress` does.
pub fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some('b') => out.push('\u{8}'),
            Some('f') => out.push('\u{c}'),
            Some('v') => out.push('\u{b}'),
            Some(d @ '0'..='7') => {
                let mut v = d.to_digit(8).unwrap_or(0);
                for _ in 0..2 {
                    match chars.peek().and_then(|c| c.to_digit(8)) {
                        Some(n) => {
                            v = v * 8 + n;
                            chars.next();
                        }
                        None => break,
                    }
                }
                out.push(char::from_u32(v).unwrap_or('\u{fffd}'));
            }
            Some(other) => out.push(other),
            None => out.push('\\'),
        }
    }
    out
}

/// Parses one line (without the newline).
pub fn parse_line(line: &str) -> HelperLine {
    let line = line.trim_end_matches(['\n', '\r']);
    let rest = |prefix: &str| line.strip_prefix(prefix).map(unescape);
    if let Some(t) = rest("PAM_PROMPT_ECHO_OFF ") {
        HelperLine::PromptHidden(t)
    } else if let Some(t) = rest("PAM_PROMPT_ECHO_ON ") {
        HelperLine::PromptVisible(t)
    } else if let Some(t) = rest("PAM_ERROR_MSG ") {
        HelperLine::Error(t)
    } else if let Some(t) = rest("PAM_TEXT_INFO ") {
        HelperLine::Info(t)
    } else if line == "SUCCESS" {
        HelperLine::Success
    } else if line == "FAILURE" {
        HelperLine::Failure
    } else {
        HelperLine::Other(line.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_protocol() {
        assert_eq!(
            parse_line("PAM_PROMPT_ECHO_OFF Password: \n"),
            HelperLine::PromptHidden("Password: ".into())
        );
        assert_eq!(
            parse_line("PAM_PROMPT_ECHO_ON Login:"),
            HelperLine::PromptVisible("Login:".into())
        );
        assert_eq!(
            parse_line("PAM_ERROR_MSG Wrong\\nTry again"),
            HelperLine::Error("Wrong\nTry again".into())
        );
        assert_eq!(
            parse_line("PAM_TEXT_INFO Touch the key"),
            HelperLine::Info("Touch the key".into())
        );
        assert_eq!(parse_line("SUCCESS"), HelperLine::Success);
        assert_eq!(parse_line("FAILURE\n"), HelperLine::Failure);
        assert_eq!(parse_line("garbage"), HelperLine::Other("garbage".into()));
        assert_eq!(
            parse_line("PAM_PROMPT_ECHO_OFF"),
            HelperLine::Other("PAM_PROMPT_ECHO_OFF".into())
        );
    }

    #[test]
    fn unescapes() {
        assert_eq!(unescape(r#"a\\b\"c\tq\101\0"#), "a\\b\"c\tqA\0");
        assert_eq!(unescape("trailing\\"), "trailing\\");
        assert_eq!(unescape("plain"), "plain");
    }

    #[test]
    fn known_locations() {
        assert!(HELPER_PATHS
            .iter()
            .all(|p| p.ends_with("polkit-agent-helper-1")));
        if let Some(h) = find_helper() {
            assert!(h.is_file());
        }
    }
}
