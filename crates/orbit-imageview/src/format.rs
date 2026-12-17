// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Format detection: by content first, by name as a fallback.

use std::path::Path;

/// Formats the viewer decodes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Format {
    /// PNG (and APNG as a still image).
    Png,
    /// JPEG.
    Jpeg,
    /// GIF, possibly animated.
    Gif,
    /// WebP, possibly animated.
    WebP,
    /// Windows bitmap.
    Bmp,
    /// TIFF (with the `tiff` feature).
    Tiff,
    /// Windows icon.
    Ico,
    /// SVG vector graphics (also gzip-compressed `.svgz`).
    Svg,
}

impl Format {
    /// MIME type.
    pub fn mime(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
            Self::Gif => "image/gif",
            Self::WebP => "image/webp",
            Self::Bmp => "image/bmp",
            Self::Tiff => "image/tiff",
            Self::Ico => "image/vnd.microsoft.icon",
            Self::Svg => "image/svg+xml",
        }
    }

    /// Whether this build can decode the format.
    pub fn supported(self) -> bool {
        self != Self::Tiff || cfg!(feature = "tiff")
    }

    pub(crate) fn to_image(self) -> Option<image::ImageFormat> {
        Some(match self {
            Self::Png => image::ImageFormat::Png,
            Self::Jpeg => image::ImageFormat::Jpeg,
            Self::Gif => image::ImageFormat::Gif,
            Self::WebP => image::ImageFormat::WebP,
            Self::Bmp => image::ImageFormat::Bmp,
            Self::Tiff => image::ImageFormat::Tiff,
            Self::Ico => image::ImageFormat::Ico,
            Self::Svg => return None,
        })
    }
}

/// Recognizes a format from the first bytes of a file.
pub fn sniff(head: &[u8]) -> Option<Format> {
    let starts = |m: &[u8]| head.starts_with(m);
    if starts(b"\x89PNG\r\n\x1a\n") {
        Some(Format::Png)
    } else if starts(b"\xff\xd8\xff") {
        Some(Format::Jpeg)
    } else if starts(b"GIF87a") || starts(b"GIF89a") {
        Some(Format::Gif)
    } else if head.len() >= 12 && &head[..4] == b"RIFF" && &head[8..12] == b"WEBP" {
        Some(Format::WebP)
    } else if starts(b"BM") {
        Some(Format::Bmp)
    } else if starts(b"II*\0") || starts(b"MM\0*") {
        Some(Format::Tiff)
    } else if starts(b"\0\0\x01\0") || starts(b"\0\0\x02\0") {
        Some(Format::Ico)
    } else if starts(b"\x1f\x8b") {
        // gzip: only SVGZ is plausible among images.
        Some(Format::Svg)
    } else if looks_like_svg(head) {
        Some(Format::Svg)
    } else {
        None
    }
}

fn looks_like_svg(head: &[u8]) -> bool {
    let text = String::from_utf8_lossy(&head[..head.len().min(1024)]).to_ascii_lowercase();
    let t = text.trim_start_matches('\u{feff}').trim_start();
    (t.starts_with("<?xml")
        || t.starts_with("<svg")
        || t.starts_with("<!--")
        || t.starts_with("<!doctype svg"))
        && t.contains("<svg")
}

/// Guesses the format from a file name, for listings that must not open
/// every file.
pub fn from_name(name: &str) -> Option<Format> {
    let ext = Path::new(name).extension()?.to_str()?.to_ascii_lowercase();
    Some(match ext.as_str() {
        "png" | "apng" => Format::Png,
        "jpg" | "jpeg" | "jpe" | "jfif" => Format::Jpeg,
        "gif" => Format::Gif,
        "webp" => Format::WebP,
        "bmp" | "dib" => Format::Bmp,
        "tif" | "tiff" => Format::Tiff,
        "ico" | "cur" => Format::Ico,
        "svg" | "svgz" => Format::Svg,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sniffs_magic() {
        assert_eq!(sniff(b"\x89PNG\r\n\x1a\nxxxx"), Some(Format::Png));
        assert_eq!(sniff(b"\xff\xd8\xff\xe0"), Some(Format::Jpeg));
        assert_eq!(sniff(b"GIF89a.."), Some(Format::Gif));
        assert_eq!(sniff(b"RIFF\0\0\0\0WEBPVP8 "), Some(Format::WebP));
        assert_eq!(sniff(b"BM\0\0"), Some(Format::Bmp));
        assert_eq!(sniff(b"II*\0"), Some(Format::Tiff));
        assert_eq!(sniff(b"\0\0\x01\0\x01\0"), Some(Format::Ico));
        assert_eq!(
            sniff(b"\xef\xbb\xbf<?xml version=\"1.0\"?>\n<svg xmlns=\"\">"),
            Some(Format::Svg)
        );
        assert_eq!(
            sniff("\u{feff}<svg xmlns=\"\">".as_bytes()),
            Some(Format::Svg)
        );
        assert_eq!(
            sniff(b"  <?xml version='1.0'?><!-- x --><svg>"),
            Some(Format::Svg)
        );
        assert_eq!(sniff(b"<html>"), None);
        assert_eq!(sniff(b""), None);
    }

    #[test]
    fn names() {
        assert_eq!(from_name("Photo.JPG"), Some(Format::Jpeg));
        assert_eq!(from_name("a.tar.gz"), None);
        assert_eq!(from_name("icon.svgz"), Some(Format::Svg));
        assert_eq!(from_name("noext"), None);
        assert_eq!(Format::Png.mime(), "image/png");
        assert!(Format::Png.supported());
    }
}
