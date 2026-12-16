// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Command line: `komet [-e command...] [--working-directory path] [--title t]`.

use std::ffi::OsString;
use std::path::PathBuf;

use crate::strings::{fill, texts};

/// What the command line asks for.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Args {
    /// Program and arguments to run instead of the login shell.
    pub command: Vec<OsString>,
    /// Working directory of the first tab.
    pub working_directory: Option<PathBuf>,
    /// A window title that programs cannot change.
    pub title: Option<String>,
}

/// The outcome of parsing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Parsed {
    Run(Args),
    Help,
    Version,
    /// A message for the user; the program exits with status 2.
    Error(String),
}

/// Parses the arguments after the program name. Everything after `-e`
/// belongs to the command, like in xterm and most other terminals.
pub fn parse(args: impl IntoIterator<Item = OsString>) -> Parsed {
    let mut out = Args::default();
    let mut it = args.into_iter();
    while let Some(arg) = it.next() {
        let Some(text) = arg.to_str() else {
            return Parsed::Error(fill(texts().unknown_option, &arg.to_string_lossy()));
        };
        let (name, inline) = match text.split_once('=') {
            Some((n, v)) if n.starts_with("--") => (n, Some(v.to_owned())),
            _ => (text, None),
        };
        match name {
            "-h" | "--help" => return Parsed::Help,
            "-V" | "--version" => return Parsed::Version,
            "-e" | "--command" | "--" => {
                out.command = it.collect();
                if out.command.is_empty() && name != "--" {
                    return Parsed::Error(fill(texts().missing_value, name));
                }
                break;
            }
            "--working-directory" | "--title" => {
                let value = match inline {
                    Some(v) => OsString::from(v),
                    None => match it.next() {
                        Some(v) => v,
                        None => return Parsed::Error(fill(texts().missing_value, name)),
                    },
                };
                if name == "--title" {
                    out.title = Some(value.to_string_lossy().into_owned());
                } else {
                    out.working_directory = Some(PathBuf::from(value));
                }
            }
            _ => return Parsed::Error(fill(texts().unknown_option, text)),
        }
    }
    Parsed::Run(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(args: &[&str]) -> Parsed {
        parse(args.iter().map(OsString::from))
    }

    #[test]
    fn no_arguments_run_the_shell() {
        assert_eq!(p(&[]), Parsed::Run(Args::default()));
    }

    #[test]
    fn command_takes_the_rest() {
        let Parsed::Run(a) = p(&["--title", "T", "-e", "vim", "--title", "x"]) else {
            panic!("expected a run");
        };
        assert_eq!(a.title.as_deref(), Some("T"));
        assert_eq!(a.command, ["vim", "--title", "x"].map(OsString::from));
    }

    #[test]
    fn options_with_equals_sign() {
        let Parsed::Run(a) = p(&["--working-directory=/tmp", "--title=a=b"]) else {
            panic!("expected a run");
        };
        assert_eq!(a.working_directory, Some(PathBuf::from("/tmp")));
        assert_eq!(a.title.as_deref(), Some("a=b"));
    }

    #[test]
    fn errors_and_help() {
        assert_eq!(p(&["--help"]), Parsed::Help);
        assert_eq!(p(&["-V"]), Parsed::Version);
        assert!(matches!(p(&["--nope"]), Parsed::Error(_)));
        assert!(matches!(p(&["--title"]), Parsed::Error(_)));
        assert!(matches!(p(&["-e"]), Parsed::Error(_)));
        assert_eq!(p(&["--"]), Parsed::Run(Args::default()));
    }
}
