// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Round profile pictures: the user's own picture (AccountsService
//! `IconFile`), otherwise the default avatar of the user.

use std::path::Path;

use image::imageops::{self, FilterType};
use pinkstar_auth::users::AVATAR_DIR;
use pinkstar_kit::painter::Resources;
use pinkstar_kit::tiny_skia::{IntSize, Pixmap};

/// The default avatars, embedded so the screens work before anything is
/// installed. Names as in `pinkstar_auth::users::AVATARS`.
const BUILTIN: [(&str, &str); 8] = [
    ("cat", include_str!("../../../assets/icons/avatars/cat.svg")),
    (
        "flower",
        include_str!("../../../assets/icons/avatars/flower.svg"),
    ),
    (
        "heart",
        include_str!("../../../assets/icons/avatars/heart.svg"),
    ),
    (
        "lightning",
        include_str!("../../../assets/icons/avatars/lightning.svg"),
    ),
    (
        "planet",
        include_str!("../../../assets/icons/avatars/planet.svg"),
    ),
    (
        "rocket",
        include_str!("../../../assets/icons/avatars/rocket.svg"),
    ),
    (
        "star",
        include_str!("../../../assets/icons/avatars/star.svg"),
    ),
    (
        "wave",
        include_str!("../../../assets/icons/avatars/wave.svg"),
    ),
];
/// Pictures larger than this are scaled down on load.
const MAX_SOURCE: u32 = 512;

/// A decoded profile picture, square, before it is fitted to a size.
#[derive(Debug, Clone)]
pub struct Picture(image::RgbaImage);

impl Picture {
    /// Decode a picture file, cropped to a centred square.
    pub fn load(path: &Path) -> Result<Self, String> {
        let mut reader = image::ImageReader::open(path)
            .and_then(|r| r.with_guessed_format())
            .map_err(|e| format!("{}: {e}", path.display()))?;
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(4096);
        limits.max_image_height = Some(4096);
        limits.max_alloc = Some(64 * 1024 * 1024);
        reader.limits(limits);
        let img = reader
            .decode()
            .map_err(|e| format!("{}: {e}", path.display()))?
            .into_rgba8();
        Ok(Self::from_image(img))
    }

    pub fn from_image(img: image::RgbaImage) -> Self {
        let side = img.width().min(img.height()).max(1);
        let x = (img.width() - side.min(img.width())) / 2;
        let y = (img.height() - side.min(img.height())) / 2;
        let square = imageops::crop_imm(&img, x, y, side, side).to_image();
        if side > MAX_SOURCE {
            Self(imageops::resize(
                &square,
                MAX_SOURCE,
                MAX_SOURCE,
                FilterType::Triangle,
            ))
        } else {
            Self(square)
        }
    }

    /// The picture as a round pixmap of `size` device pixels.
    pub fn round(&self, size: u32) -> Option<Pixmap> {
        let size = size.max(1);
        let scaled = imageops::resize(&self.0, size, size, FilterType::Triangle);
        let mut data = scaled.into_raw();
        // Premultiply for tiny-skia.
        for px in data.as_chunks_mut::<4>().0 {
            let a = u16::from(px[3]);
            for c in &mut px[..3] {
                *c = ((u16::from(*c) * a + 127) / 255) as u8;
            }
        }
        let mut pm = Pixmap::from_vec(data, IntSize::from_wh(size, size)?)?;
        mask_circle(&mut pm);
        Some(pm)
    }
}

/// Where an installed default avatar would be.
pub fn installed_default(name: &str) -> Option<std::path::PathBuf> {
    let p = Path::new(AVATAR_DIR).join(format!("{name}.png"));
    p.is_file().then_some(p)
}

/// Icon name under which the built-in avatar is registered.
fn icon_name(name: &str) -> String {
    // Dashed names fall back to the kit's built-in "pinkstar" icon.
    format!("login_avatar_{name}")
}

/// The built-in default avatar as a round pixmap, rendered through the
/// window's icon cache.
pub fn builtin(res: &mut Resources, name: &str, size: u32) -> Option<Pixmap> {
    let svg = BUILTIN
        .iter()
        .find(|(n, _)| *n == name)
        .or_else(|| BUILTIN.first())
        .map(|(_, s)| *s)?;
    let icon = icon_name(name);
    if !res.icons.contains(&icon) {
        res.icons.register(&icon, svg);
    }
    let mut pm = res.icons.get(&icon, size)?.clone();
    mask_circle(&mut pm);
    Some(pm)
}

/// Cut a premultiplied square pixmap to a circle with a soft one pixel
/// edge.
pub fn mask_circle(pm: &mut Pixmap) {
    let (w, h) = (pm.width() as usize, pm.height() as usize);
    let c = w.min(h) as f32 / 2.0;
    for (i, px) in pm.data_mut().as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let (x, y) = ((i % w) as f32 + 0.5, (i / w) as f32 + 0.5);
        if (i / w) >= h {
            break;
        }
        let d = ((x - c).powi(2) + (y - c).powi(2)).sqrt();
        let cover = (c - d + 0.5).clamp(0.0, 1.0);
        if cover < 1.0 {
            for v in px.iter_mut() {
                *v = (f32::from(*v) * cover).round() as u8;
            }
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn pictures_become_round_squares() {
        let img = image::RgbaImage::from_pixel(300, 200, image::Rgba([255, 0, 0, 255]));
        let pic = Picture::from_image(img);
        let pm = pic.round(64).unwrap();
        assert_eq!((pm.width(), pm.height()), (64, 64));
        let px = |x: usize, y: usize| pm.data()[(y * 64 + x) * 4 + 3];
        assert_eq!(px(32, 32), 255, "opaque centre");
        assert_eq!(px(0, 0), 0, "transparent corner");
        assert!(px(32, 0) > 0, "edge midpoint is inside");
    }

    #[test]
    fn every_default_avatar_renders() {
        let mut res = Resources::new();
        let mut images = std::collections::HashSet::new();
        for name in pinkstar_auth::users::AVATARS {
            let pm = builtin(&mut res, name, 48).unwrap();
            assert!(
                images.insert(pm.data().to_vec()),
                "duplicate avatar: {name}"
            );
            assert_eq!(pm.width(), 48);
            assert_eq!(pm.data()[3], 0, "{name}: corner cut away");
        }
        assert!(builtin(&mut res, "unknown", 32).is_some(), "falls back");
    }

    #[test]
    fn large_pictures_are_limited() {
        let img = image::RgbaImage::from_pixel(2000, 2000, image::Rgba([1, 2, 3, 255]));
        assert_eq!(Picture::from_image(img).0.width(), MAX_SOURCE);
    }
}
