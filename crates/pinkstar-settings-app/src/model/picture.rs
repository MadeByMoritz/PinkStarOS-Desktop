// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! What the user typed or dropped as "my own picture".

use std::path::{Path, PathBuf};

/// Why an input is not a usable picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Problem {
    Empty,
    /// Not an absolute path, even after `~` and `file://` were resolved.
    Relative,
    /// Neither PNG nor JPEG, the formats the desktop decodes.
    Format,
}

/// The absolute path behind `input`: a plain path, a path starting with
/// `~/`, or a `file://` URI (the first line of a dropped URI list).
/// Surrounding quotes and spaces are ignored, as pasted paths have them.
pub fn path(input: &str, home: Option<&Path>) -> Result<PathBuf, Problem> {
    let first = input
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty() && !l.starts_with('#'))
        .ok_or(Problem::Empty)?;
    let text = first.trim_matches(|c| c == '"' || c == '\'').trim();
    if text.is_empty() {
        return Err(Problem::Empty);
    }
    let path = if text.starts_with("file:") {
        pinkstar_xdg::uri::uri_to_path(text).ok_or(Problem::Relative)?
    } else if let Some(rest) = text.strip_prefix("~/") {
        home.ok_or(Problem::Relative)?.join(rest)
    } else {
        PathBuf::from(text)
    };
    if !path.is_absolute() {
        return Err(Problem::Relative);
    }
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);
    match ext.as_deref() {
        Some("png" | "jpg" | "jpeg") => Ok(path),
        _ => Err(Problem::Format),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_home_and_uri_spellings_are_understood() {
        let home = Path::new("/home/kim");
        assert_eq!(path("/a/b.png", None), Ok(PathBuf::from("/a/b.png")));
        assert_eq!(
            path("  '~/Bilder/See.JPG' ", Some(home)),
            Ok(PathBuf::from("/home/kim/Bilder/See.JPG"))
        );
        assert_eq!(
            path("file:///a/mein%20bild.jpeg\r\nfile:///zwei.png\r\n", None),
            Ok(PathBuf::from("/a/mein bild.jpeg"))
        );
    }

    #[test]
    fn unusable_inputs_say_why() {
        assert_eq!(path("  \n", None), Err(Problem::Empty));
        assert_eq!(path("\"\"", None), Err(Problem::Empty));
        assert_eq!(path("bild.png", None), Err(Problem::Relative));
        assert_eq!(path("~/bild.png", None), Err(Problem::Relative));
        assert_eq!(path("/a/b.gif", None), Err(Problem::Format));
        assert_eq!(path("/a/ohne-endung", None), Err(Problem::Format));
    }
}
