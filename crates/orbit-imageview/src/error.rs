// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Errors of the image viewer core.

use std::{fmt, io};

/// Why an image could not be shown or saved.
#[derive(Debug)]
pub enum ImageError {
    /// Reading or writing the file failed.
    Io(io::Error),
    /// Not an image format this viewer understands.
    Unsupported,
    /// The file is damaged or not what its name says.
    Decode(String),
    /// Decoding would need more memory than allowed (a "decompression
    /// bomb" or simply a giant image).
    TooLarge {
        /// Width in pixels as declared by the file.
        width: u32,
        /// Height in pixels as declared by the file.
        height: u32,
        /// The limit that was hit, in bytes.
        limit: u64,
    },
    /// Saving needs re-encoding with quality loss or loss of metadata; ask
    /// the user, then call again with permission.
    NeedsConfirmation(LossReason),
    /// The operation is not possible for this file (for example rotating
    /// an animation in place).
    NotPossible(&'static str),
    /// Encoding the result failed.
    Encode(String),
}

/// What would be lost by re-encoding.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LossReason {
    /// JPEG would be compressed again.
    JpegRecompression,
    /// GIF colours would be quantized to a palette again.
    GifPalette,
}

impl fmt::Display for ImageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "{e}"),
            Self::Unsupported => f.write_str("unsupported image format"),
            Self::Decode(m) => write!(f, "damaged image: {m}"),
            Self::TooLarge { width: 0, .. } => f.write_str("image needs more memory than allowed"),
            Self::TooLarge {
                width,
                height,
                limit,
            } => write!(
                f,
                "image of {width} × {height} pixels needs more than the allowed {} MiB",
                limit >> 20
            ),
            Self::NeedsConfirmation(LossReason::JpegRecompression) => {
                f.write_str("saving requires compressing the JPEG again, which loses quality")
            }
            Self::NeedsConfirmation(LossReason::GifPalette) => {
                f.write_str("saving requires reducing the colours of the GIF again")
            }
            Self::NotPossible(m) => f.write_str(m),
            Self::Encode(m) => write!(f, "could not save: {m}"),
        }
    }
}

impl std::error::Error for ImageError {}

impl From<io::Error> for ImageError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

impl From<image::ImageError> for ImageError {
    fn from(e: image::ImageError) -> Self {
        match e {
            image::ImageError::IoError(e) => Self::Io(e),
            image::ImageError::Unsupported(_) => Self::Unsupported,
            image::ImageError::Limits(_) => Self::TooLarge {
                width: 0,
                height: 0,
                limit: 0,
            },
            image::ImageError::Encoding(e) => Self::Encode(e.to_string()),
            other => Self::Decode(other.to_string()),
        }
    }
}

/// Result alias.
pub type Result<T> = std::result::Result<T, ImageError>;
