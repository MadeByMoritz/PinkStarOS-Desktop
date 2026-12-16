// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Image viewer core of the PinkStarOS desktop, without any user interface.
//!
//! - [`decode_file`]: PNG, JPEG, GIF and WebP (also animated), BMP, ICO,
//!   TIFF (feature `tiff`) and SVG, with EXIF orientation applied, an
//!   optional target size and a hard memory limit ([`Limits`]).
//! - [`exif`]: metadata for an info panel and the lossless orientation
//!   edit of JPEG files.
//! - [`save_edit`]: rotate and mirror on disk, losslessly where the format
//!   allows, otherwise only with the caller's permission.
//! - [`Folder`]: the images of a folder in natural order.
//! - [`Loader`]: decoding in worker threads with preloading and a cache;
//!   results arrive through [`Events`], pollable for calloop.
//! - [`Viewport`]: zoom and pan as pure, tested functions.
//! - [`Mipmaps`]: halved levels for zooming out of large images.
//! - [`Player`]: animation timing without a timer of its own.

mod anim;
mod decode;
mod error;
pub mod exif;
mod folder;
mod format;
mod loader;
mod mipmap;
mod queue;
mod save;
mod transform;
mod viewport;

pub use anim::{FrameAt, Player, Repeat};
pub use decode::{
    decode_bytes, decode_file, fit_size, AnimationFrame, DecodeOptions, Decoded, Limits,
};
pub use error::{ImageError, LossReason, Result};
pub use exif::Metadata;
pub use folder::{is_media, Folder};
pub use format::{from_name as format_from_name, sniff as sniff_format, Format};
pub use image::RgbaImage;
pub use loader::{Loaded, Loader};
pub use mipmap::{halve, scale_bilinear, Mipmaps};
pub use queue::Events;
pub use save::{edit_bytes, save_edit, SaveMethod};
pub use transform::{Edit, Orientation};
pub use viewport::{fit_zoom, Viewport, ZoomMode, MAX_ZOOM, MIN_ZOOM, ZOOM_STEPS};
/// English texts; German is the source language.
pub const CATALOG_EN: &str = include_str!("../i18n/en.toml");

#[cfg(test)]
mod tests {
    #[test]
    fn english_catalog_is_complete() {
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        pinkstar_i18n::check::assert_complete(&src, super::CATALOG_EN);
    }
}
