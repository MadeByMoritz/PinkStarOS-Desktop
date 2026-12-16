// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Desktop background: settings, rotation and the source for an output.
//!
//! Rules of the rotation:
//!
//! - The pictures come from `$XDG_DATA_HOME/pinkstaros/backgrounds` and
//!   `/usr/share/backgrounds/pinkstaros`. Files of the same motif in several
//!   aspect ratios form a group (`name-3840x2160.jpg`, `name-3840x2400.jpg`).
//! - Every login picks a random motif, never the one of the previous login.
//!   The last motif is kept in `$XDG_STATE_HOME/pinkstaros/background-state.toml`.
//! - Each output then shows the variant of that motif whose aspect ratio is
//!   closest to its own.
//! - A picture set by the user stays until the rotation is switched on again.
//! - Without any picture the colour gradient of the settings is shown.
//!
//! The decisions are pure functions of settings, [`Catalog`], [`RotationState`]
//! and an injected random source, so they are tested without files. The
//! compositor calls [`choose_at_login`] once per start; the login and lock
//! screens call [`current_background`] to show the same picture.

pub mod render;

use std::path::{Path, PathBuf};

use pinkstar_i18n::{mark, tr};
use pinkstar_xdg::BaseDirs;
use serde::{Deserialize, Serialize};

use crate::atomic::write_atomic;
use crate::color::Rgb;
use crate::document::{load, take_section, LoadOptions, Schema, Warning};
use crate::sections::BackgroundSettings;
use crate::store::Store;

/// System wide background directory of the distribution.
pub const SYSTEM_DIR: &str = "/usr/share/backgrounds/pinkstaros";

/// File extensions of pictures the decoder understands.
const EXTENSIONS: [&str; 3] = ["jpg", "jpeg", "png"];

/// What the background shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    /// A different PinkStarOS picture at every login.
    #[default]
    Rotate,
    /// The picture in [`Background::image`].
    Image,
    /// Plain [`Background::color`].
    Color,
    /// Vertical gradient from [`Background::color`] to [`Background::color2`].
    Gradient,
}

/// How a picture is placed on an output.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Fit {
    /// Fill the output, centred, cutting off what sticks out.
    #[default]
    Cover,
    /// Show the whole picture, centred, bars in `color`.
    Fit,
    /// Fill the output, ignoring the aspect ratio.
    Stretch,
    /// Original size, centred, surrounded by `color`.
    Center,
    /// Original size, repeated from the top left corner.
    Tile,
}

/// The `[background]` section of `background.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Background {
    pub mode: Mode,
    /// Absolute path of the picture for [`Mode::Image`].
    pub image: String,
    pub fit: Fit,
    /// Plain colour, top of the gradient and colour of the bars.
    pub color: Rgb,
    /// Bottom of the gradient.
    pub color2: Rgb,
    /// A plain picture while the desktop is on a wireless display, so that a
    /// private one is not shown to everybody.
    pub neutral_on_display: bool,
}

impl Default for Background {
    fn default() -> Self {
        Self {
            mode: Mode::Rotate,
            image: String::new(),
            fit: Fit::Cover,
            color: Rgb::new(0x0B, 0x0B, 0x0F),
            color2: Rgb::new(0x3A, 0x3A, 0x44),
            neutral_on_display: true,
        }
    }
}

impl Background {
    pub(crate) fn validate(&mut self, notes: &mut Vec<String>) {
        if self.mode == Mode::Image && self.image.trim().is_empty() {
            notes.push("[background] mode = \"image\" without an image, using rotation".into());
            self.mode = Mode::Rotate;
        }
    }

    /// The gradient shown when there is no picture.
    pub fn fallback(&self) -> Source {
        Source::Gradient {
            top: self.color,
            bottom: self.color2,
        }
    }
}

pub(crate) const BACKGROUND_DOCS: &[(&str, &str)] = &[
    (
        "mode",
        mark("\"rotate\": bei jeder Anmeldung ein anderes PinkStarOS-Bild\n\"image\": das Bild unter \"image\" bleibt fest\n\"color\": einfarbig, \"gradient\": Verlauf von \"color\" nach \"color2\""),
    ),
    ("image", mark("Absoluter Pfad des festen Bildes (für mode = \"image\").")),
    (
        "fit",
        mark("Darstellung: \"cover\" (füllen, zentriert), \"fit\" (ganz zeigen),\n\"stretch\" (verzerren), \"center\" (Originalgröße), \"tile\" (kacheln)."),
    ),
    ("color", mark("Farbe für \"color\", oberes Ende des Verlaufs und Ränder bei \"fit\"/\"center\".")),
    ("color2", mark("Unteres Ende des Verlaufs.")),
    (
        "neutral_on_display",
        mark("Beim Übertragen auf ein Display ein neutrales Bild statt des eigenen zeigen."),
    ),
];

/// One picture file with its pixel size.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    pub path: PathBuf,
    /// Motif shared by the aspect ratio variants.
    pub group: String,
    pub width: u32,
    pub height: u32,
}

impl Image {
    pub fn aspect(&self) -> f64 {
        f64::from(self.width) / f64::from(self.height.max(1))
    }
}

/// Motif of a picture file: the file stem without a trailing `-<w>x<h>`.
pub fn group_of(path: &Path) -> String {
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    if let Some((base, size)) = stem.rsplit_once('-') {
        let is_size = size.split_once('x').is_some_and(|(w, h)| {
            !w.is_empty()
                && !h.is_empty()
                && w.bytes().all(|b| b.is_ascii_digit())
                && h.bytes().all(|b| b.is_ascii_digit())
        });
        if is_size && !base.is_empty() {
            return base.to_owned();
        }
    }
    stem
}

/// The pictures available for the rotation.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Catalog {
    images: Vec<Image>,
}

impl Catalog {
    pub fn new(mut images: Vec<Image>) -> Self {
        images.sort_by(|a, b| a.group.cmp(&b.group).then_with(|| a.path.cmp(&b.path)));
        Self { images }
    }

    /// Read the picture headers in `dirs` (not recursive). A file name in an
    /// earlier directory hides the same name in later ones, so users can
    /// replace a system picture. Unreadable files are skipped.
    pub fn scan(dirs: &[PathBuf]) -> Self {
        let mut images: Vec<Image> = Vec::new();
        for dir in dirs {
            let Ok(entries) = std::fs::read_dir(dir) else {
                continue;
            };
            let mut paths: Vec<PathBuf> = entries
                .filter_map(Result::ok)
                .map(|e| e.path())
                .filter(|p| {
                    p.extension()
                        .and_then(|e| e.to_str())
                        .is_some_and(|e| EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
                })
                .collect();
            paths.sort();
            for path in paths {
                if images
                    .iter()
                    .any(|i| i.path.file_name() == path.file_name())
                {
                    continue;
                }
                let dims = image::ImageReader::open(&path)
                    .and_then(|r| r.with_guessed_format())
                    .map_err(|e| e.to_string())
                    .and_then(|r| r.into_dimensions().map_err(|e| e.to_string()));
                match dims {
                    Ok((width, height)) if width > 0 && height > 0 => images.push(Image {
                        group: group_of(&path),
                        path,
                        width,
                        height,
                    }),
                    Ok(_) => {}
                    Err(e) => tracing::debug!(path = %path.display(), "background skipped: {e}"),
                }
            }
        }
        Self::new(images)
    }

    pub fn images(&self) -> &[Image] {
        &self.images
    }

    pub fn is_empty(&self) -> bool {
        self.images.is_empty()
    }

    /// The motifs, sorted and without duplicates.
    pub fn groups(&self) -> Vec<&str> {
        let mut groups: Vec<&str> = self.images.iter().map(|i| i.group.as_str()).collect();
        groups.dedup();
        groups
    }

    pub fn has_group(&self, group: &str) -> bool {
        self.images.iter().any(|i| i.group == group)
    }

    /// The variant of `group` whose aspect ratio is closest to `aspect`
    /// (compared as ratio, so 4:3 vs 16:10 weighs like 16:10 vs 4:3). On a
    /// tie the larger picture wins.
    pub fn variant(&self, group: &str, aspect: f64) -> Option<&Image> {
        let target = if aspect.is_finite() && aspect > 0.0 {
            aspect.ln()
        } else {
            (16.0f64 / 9.0).ln()
        };
        let distance = |i: &Image| (i.aspect().ln() - target).abs();
        self.images
            .iter()
            .filter(|i| i.group == group)
            .min_by(|a, b| {
                distance(a).total_cmp(&distance(b)).then_with(|| {
                    (u64::from(b.width) * u64::from(b.height))
                        .cmp(&(u64::from(a.width) * u64::from(a.height)))
                })
            })
    }
}

/// Default picture directories, highest priority first.
pub fn default_dirs(base: &BaseDirs) -> Vec<PathBuf> {
    vec![
        base.data_home.join("pinkstaros/backgrounds"),
        PathBuf::from(SYSTEM_DIR),
    ]
}

/// A random source: returns an index below its argument (which is never 0).
pub type Rng<'a> = &'a mut dyn FnMut(usize) -> usize;

/// Pick a motif at random that differs from `last` whenever there is more
/// than one. A `last` that no longer exists does not restrict the choice.
pub fn pick_group(groups: &[&str], last: Option<&str>, rng: Rng<'_>) -> Option<String> {
    let others: Vec<&str> = groups
        .iter()
        .copied()
        .filter(|g| Some(*g) != last)
        .collect();
    let pool = if others.is_empty() {
        groups
    } else {
        &others[..]
    };
    if pool.is_empty() {
        return None;
    }
    let index = rng(pool.len()).min(pool.len() - 1);
    pool.get(index).map(|g| (*g).to_owned())
}

/// What is persisted between logins.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RotationState {
    /// Motif chosen by the last rotation.
    pub last: Option<String>,
}

/// Motif for [`Background::neutral_on_display`].
pub const NEUTRAL_GROUP: &str = "pinkstaros-retro-spiegelboden";

/// Decided background, independent of the output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Choice {
    /// A motif of the rotation; the variant depends on the output.
    Rotation(String),
    /// The user's own picture.
    Fixed(PathBuf),
    Color(Rgb),
    Gradient(Rgb, Rgb),
}

/// What to draw on one output.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Source {
    Image {
        path: PathBuf,
        fit: Fit,
        backdrop: Rgb,
    },
    Color(Rgb),
    Gradient {
        top: Rgb,
        bottom: Rgb,
    },
}

impl Choice {
    /// The source for an output with the aspect ratio `aspect` (width / height).
    pub fn source(&self, settings: &Background, catalog: &Catalog, aspect: f64) -> Source {
        let image = |path: PathBuf| Source::Image {
            path,
            fit: settings.fit,
            backdrop: settings.color,
        };
        match self {
            Choice::Rotation(group) => catalog
                .variant(group, aspect)
                .map(|i| image(i.path.clone()))
                .unwrap_or_else(|| settings.fallback()),
            Choice::Fixed(path) => image(path.clone()),
            Choice::Color(c) => Source::Color(*c),
            Choice::Gradient(top, bottom) => Source::Gradient {
                top: *top,
                bottom: *bottom,
            },
        }
    }
}

fn fixed_choice(settings: &Background) -> Choice {
    match settings.mode {
        Mode::Image => Choice::Fixed(PathBuf::from(&settings.image)),
        Mode::Color => Choice::Color(settings.color),
        Mode::Rotate | Mode::Gradient => Choice::Gradient(settings.color, settings.color2),
    }
}

/// A new rotation pick: any motif except the last one.
pub fn choose_next(
    settings: &Background,
    catalog: &Catalog,
    state: &RotationState,
    rng: Rng<'_>,
) -> (Choice, RotationState) {
    match pick_group(&catalog.groups(), state.last.as_deref(), rng) {
        Some(group) => (
            Choice::Rotation(group.clone()),
            RotationState { last: Some(group) },
        ),
        None => (
            Choice::Gradient(settings.color, settings.color2),
            state.clone(),
        ),
    }
}

/// The decision of a login. Only the rotation changes the state.
pub fn choose_at_login(
    settings: &Background,
    catalog: &Catalog,
    state: &RotationState,
    rng: Rng<'_>,
) -> (Choice, RotationState) {
    match settings.mode {
        Mode::Rotate => choose_next(settings, catalog, state, rng),
        _ => (fixed_choice(settings), state.clone()),
    }
}

/// The background as it currently is, without picking anything new: the
/// motif of the last login (or the first motif if there was none yet).
pub fn choose_current(settings: &Background, catalog: &Catalog, state: &RotationState) -> Choice {
    if settings.mode != Mode::Rotate {
        return fixed_choice(settings);
    }
    let last = state.last.as_deref().filter(|g| catalog.has_group(g));
    match last.or_else(|| catalog.groups().first().copied()) {
        Some(group) => Choice::Rotation(group.to_owned()),
        None => Choice::Gradient(settings.color, settings.color2),
    }
}

/// The decision after the settings changed at runtime. Switching the
/// rotation on (again) picks a new motif; a running rotation keeps its motif
/// while it still exists.
pub fn choose_after_change(
    old: &Background,
    new: &Background,
    current: &Choice,
    catalog: &Catalog,
    state: &RotationState,
    rng: Rng<'_>,
) -> (Choice, RotationState) {
    if new.mode != Mode::Rotate {
        return (fixed_choice(new), state.clone());
    }
    if old.mode == Mode::Rotate {
        if let Choice::Rotation(group) = current {
            if catalog.has_group(group) {
                return (current.clone(), state.clone());
            }
        }
    }
    choose_next(new, catalog, state, rng)
}

/// Random index below `n` from the per-process random keys of the standard
/// library, mixed with the clock. Only a different picture per login is
/// needed, not cryptographic quality.
pub fn system_rng(n: usize) -> usize {
    use std::hash::{BuildHasher, Hasher};
    if n == 0 {
        return 0;
    }
    let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    hasher.write_u128(nanos);
    hasher.write_u32(std::process::id());
    (hasher.finish() % n as u64) as usize
}

const STATE_SCHEMA: Schema = Schema {
    file_name: "background-state.toml",
    migrations: &[state_v0_to_v1],
};

/// The state file had no earlier format; a file without version is read as is.
fn state_v0_to_v1(_: &mut toml::Table, _: &mut Vec<String>) {}

/// `$XDG_STATE_HOME/pinkstaros/background-state.toml`.
pub fn state_path(base: &BaseDirs) -> PathBuf {
    base.pinkstar_state_dir().join(STATE_SCHEMA.file_name)
}

/// Read the rotation state; problems give an empty state and warnings.
pub fn load_state(path: &Path) -> (RotationState, Vec<Warning>) {
    let mut doc = load(path, &STATE_SCHEMA, &LoadOptions::default());
    let mut notes = Vec::new();
    let mut table = toml::Table::new();
    table.insert(
        "state".into(),
        toml::Value::Table(std::mem::take(&mut doc.table)),
    );
    let state: RotationState = take_section(&mut table, "state", &mut notes);
    doc.warnings
        .extend(crate::document::invalid(STATE_SCHEMA.file_name, notes));
    (state, doc.warnings)
}

/// Write the rotation state atomically.
pub fn save_state(path: &Path, state: &RotationState) -> std::io::Result<()> {
    let mut text = format!(
        "# {}\nversion = {}\n",
        tr("Zustand der Hintergrund-Rotation, wird vom Desktop geschrieben."),
        STATE_SCHEMA.current_version()
    );
    if let Some(last) = &state.last {
        text.push_str(&format!("last = {}\n", toml::Value::String(last.clone())));
    }
    write_atomic(path, text.as_bytes())
}

/// Everything needed to answer "which background?" for the current user.
#[derive(Debug, Clone)]
pub struct Backgrounds {
    pub settings: Background,
    pub catalog: Catalog,
    pub state: RotationState,
    pub state_path: PathBuf,
}

impl Backgrounds {
    /// Read settings, pictures and state of the current user.
    pub fn load(store: &Store, base: &BaseDirs) -> (Self, Vec<Warning>) {
        let loaded = store.load::<BackgroundSettings>();
        let path = state_path(base);
        let (state, state_warnings) = load_state(&path);
        let mut warnings = loaded.warnings;
        warnings.extend(state_warnings);
        (
            Self {
                settings: loaded.value.background,
                catalog: Catalog::scan(&default_dirs(base)),
                state,
                state_path: path,
            },
            warnings,
        )
    }

    /// The background as the desktop shows it now, for an output with the
    /// aspect ratio `output_aspect`.
    pub fn current_background(&self, output_aspect: f64) -> Source {
        choose_current(&self.settings, &self.catalog, &self.state).source(
            &self.settings,
            &self.catalog,
            output_aspect,
        )
    }
}

/// The background the desktop currently shows, for the login and lock
/// screens: same settings, pictures and rotation state as the compositor.
pub fn current_background(output_aspect: f64) -> Source {
    let base = BaseDirs::from_process();
    let (backgrounds, warnings) = Backgrounds::load(&Store::from_base(&base), &base);
    for w in warnings {
        tracing::warn!("{w}");
    }
    backgrounds.current_background(output_aspect)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    fn img(name: &str, w: u32, h: u32) -> Image {
        let path = PathBuf::from(format!("/bg/{name}-{w}x{h}.jpg"));
        Image {
            group: group_of(&path),
            path,
            width: w,
            height: h,
        }
    }

    fn catalog(names: &[&str]) -> Catalog {
        let mut images = Vec::new();
        for n in names {
            images.push(img(n, 3840, 2160));
            images.push(img(n, 3840, 2400));
            images.push(img(n, 2880, 2160));
        }
        Catalog::new(images)
    }

    /// Deterministic generator for the many-runs tests (xorshift).
    fn seeded(mut seed: u64) -> impl FnMut(usize) -> usize {
        move |n| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n as u64) as usize
        }
    }

    #[test]
    fn groups_from_file_names() {
        assert_eq!(
            group_of(Path::new("/a/pinkstaros-retro-ring-3840x2160.jpg")),
            "pinkstaros-retro-ring"
        );
        assert_eq!(group_of(Path::new("/a/holiday.jpg")), "holiday");
        assert_eq!(group_of(Path::new("/a/my-photo.png")), "my-photo");
        assert_eq!(group_of(Path::new("/a/-10x10.png")), "-10x10");
        assert_eq!(group_of(Path::new("/a/a-x10.png")), "a-x10");
        let c = catalog(&["b", "a", "c"]);
        assert_eq!(c.groups(), vec!["a", "b", "c"]);
    }

    #[test]
    fn never_the_same_twice_in_a_row() {
        let settings = Background::default();
        let c = catalog(&["a", "b", "c", "d", "e"]);
        let mut rng = seeded(0x9E37_79B9_7F4A_7C15);
        let mut state = RotationState::default();
        let mut seen = std::collections::BTreeSet::new();
        for _ in 0..2000 {
            let (choice, next) = choose_at_login(&settings, &c, &state, &mut rng);
            let Choice::Rotation(group) = &choice else {
                panic!("{choice:?}");
            };
            assert_ne!(state.last.as_ref(), Some(group));
            assert_eq!(next.last.as_ref(), Some(group));
            seen.insert(group.clone());
            state = next;
        }
        // All motifs come up.
        assert_eq!(seen.len(), 5);
        // Also with the real random source.
        for _ in 0..200 {
            let (_, next) = choose_at_login(&settings, &c, &state, &mut system_rng);
            assert_ne!(next.last, state.last);
            state = next;
        }
    }

    #[test]
    fn two_pictures_alternate() {
        let c = catalog(&["a", "b"]);
        let mut state = RotationState::default();
        let mut rng = seeded(7);
        let mut order = Vec::new();
        for _ in 0..6 {
            let (_, next) = choose_at_login(&Background::default(), &c, &state, &mut rng);
            state = next;
            order.push(state.last.clone().unwrap());
        }
        for pair in order.windows(2) {
            assert_ne!(pair[0], pair[1]);
        }
    }

    #[test]
    fn single_picture_and_deleted_last() {
        let c = catalog(&["only"]);
        let state = RotationState {
            last: Some("only".into()),
        };
        // An out of range random value is clamped, not a panic.
        let (choice, next) = choose_at_login(&Background::default(), &c, &state, &mut |_| 99);
        assert_eq!(choice, Choice::Rotation("only".into()));
        assert_eq!(next, state);

        let state = RotationState {
            last: Some("deleted".into()),
        };
        let c = catalog(&["a", "b"]);
        let mut picks = std::collections::BTreeSet::new();
        for i in 0..2 {
            let (choice, _) = choose_at_login(&Background::default(), &c, &state, &mut |_| i);
            picks.insert(format!("{choice:?}"));
        }
        assert_eq!(picks.len(), 2, "both remaining motifs are possible");
        // The current background falls back to the first motif.
        assert_eq!(
            choose_current(&Background::default(), &c, &state),
            Choice::Rotation("a".into())
        );
    }

    #[test]
    fn empty_folder_gives_gradient() {
        let settings = Background::default();
        let state = RotationState {
            last: Some("x".into()),
        };
        let (choice, next) = choose_at_login(&settings, &Catalog::default(), &state, &mut |_| 0);
        assert_eq!(next, state, "the state survives an empty folder");
        assert_eq!(
            choice.source(&settings, &Catalog::default(), 1.6),
            settings.fallback()
        );
        let dir = tempfile::tempdir().unwrap();
        assert!(Catalog::scan(&[dir.path().to_path_buf(), dir.path().join("missing")]).is_empty());
        assert_eq!(
            choose_current(&settings, &Catalog::default(), &state).source(
                &settings,
                &Catalog::default(),
                1.0
            ),
            settings.fallback()
        );
    }

    #[test]
    fn fixed_picture_stays_until_rotation_returns() {
        let c = catalog(&["a", "b", "c"]);
        let fixed = Background {
            mode: Mode::Image,
            image: "/home/u/me.jpg".into(),
            ..Background::default()
        };
        let state = RotationState {
            last: Some("b".into()),
        };
        for i in 0..5 {
            let (choice, next) = choose_at_login(&fixed, &c, &state, &mut |_| i % 2);
            assert_eq!(choice, Choice::Fixed("/home/u/me.jpg".into()));
            assert_eq!(next, state, "a fixed picture does not touch the rotation");
        }
        assert_eq!(
            Choice::Fixed("/home/u/me.jpg".into()).source(&fixed, &c, 1.0),
            Source::Image {
                path: "/home/u/me.jpg".into(),
                fit: Fit::Cover,
                backdrop: fixed.color
            }
        );

        // Switching the rotation on again picks a new motif, not the last one.
        let rotate = Background::default();
        for i in 0..2 {
            let (choice, next) = choose_after_change(
                &fixed,
                &rotate,
                &Choice::Fixed("/home/u/me.jpg".into()),
                &c,
                &state,
                &mut |_| i,
            );
            assert!(
                matches!(&choice, Choice::Rotation(g) if g != "b"),
                "{choice:?}"
            );
            assert_eq!(
                next.last.as_deref(),
                Some(match &choice {
                    Choice::Rotation(g) => g.as_str(),
                    _ => "",
                })
            );
        }

        // A rotation that stays on keeps its motif when e.g. the fit changes.
        let tiled = Background {
            fit: Fit::Tile,
            ..Background::default()
        };
        let current = Choice::Rotation("c".into());
        let (choice, next) = choose_after_change(&rotate, &tiled, &current, &c, &state, &mut |_| 0);
        assert_eq!(choice, current);
        assert_eq!(next, state);
        // Unless its pictures are gone.
        let (choice, _) = choose_after_change(
            &rotate,
            &tiled,
            &Choice::Rotation("gone".into()),
            &c,
            &state,
            &mut |_| 0,
        );
        assert!(matches!(choice, Choice::Rotation(g) if g != "b"));

        // Setting a picture while rotating fixes it.
        let (choice, _) = choose_after_change(&rotate, &fixed, &current, &c, &state, &mut |_| 0);
        assert_eq!(choice, Choice::Fixed("/home/u/me.jpg".into()));
    }

    #[test]
    fn colour_modes() {
        let c = catalog(&["a"]);
        let color = Background {
            mode: Mode::Color,
            color: Rgb::new(1, 2, 3),
            ..Background::default()
        };
        let (choice, _) = choose_at_login(&color, &c, &RotationState::default(), &mut |_| 0);
        assert_eq!(
            choice.source(&color, &c, 1.0),
            Source::Color(Rgb::new(1, 2, 3))
        );
        let gradient = Background {
            mode: Mode::Gradient,
            ..Background::default()
        };
        assert_eq!(
            choose_current(&gradient, &c, &RotationState::default()).source(&gradient, &c, 1.0),
            gradient.fallback()
        );
    }

    #[test]
    fn aspect_ratio_variant() {
        let c = catalog(&["a"]);
        let pick = |aspect: f64| c.variant("a", aspect).map(|i| (i.width, i.height));
        assert_eq!(pick(1920.0 / 1080.0), Some((3840, 2160)));
        assert_eq!(pick(2560.0 / 1440.0), Some((3840, 2160)));
        assert_eq!(pick(1920.0 / 1200.0), Some((3840, 2400)));
        assert_eq!(pick(1440.0 / 900.0), Some((3840, 2400)));
        assert_eq!(pick(1024.0 / 768.0), Some((2880, 2160)));
        assert_eq!(pick(1280.0 / 1024.0), Some((2880, 2160)));
        // Ultra wide and portrait take the nearest there is.
        assert_eq!(pick(3440.0 / 1440.0), Some((3840, 2160)));
        assert_eq!(pick(1080.0 / 1920.0), Some((2880, 2160)));
        assert_eq!(pick(f64::NAN), Some((3840, 2160)));
        assert_eq!(c.variant("b", 1.0), None);
        // With one variant only, that one is used for every output.
        let single = Catalog::new(vec![img("x", 1000, 1000)]);
        assert_eq!(single.variant("x", 1.78).map(|i| i.width), Some(1000));
        // On a tie the larger file wins.
        let tie = Catalog::new(vec![img("t", 160, 90), img("t", 1600, 900)]);
        assert_eq!(tie.variant("t", 1.78).map(|i| i.width), Some(1600));

        let settings = Background::default();
        let choice = Choice::Rotation("a".into());
        assert_eq!(
            choice.source(&settings, &c, 1.6),
            Source::Image {
                path: "/bg/a-3840x2400.jpg".into(),
                fit: Fit::Cover,
                backdrop: settings.color
            }
        );
    }

    #[test]
    fn scan_reads_headers_and_prefers_user_files() {
        let user = tempfile::tempdir().unwrap();
        let system = tempfile::tempdir().unwrap();
        let write = |dir: &Path, name: &str, w: u32, h: u32| {
            image::RgbImage::new(w, h).save(dir.join(name)).unwrap();
        };
        write(system.path(), "m-16x9.png", 16, 9);
        write(system.path(), "m-16x10.png", 16, 10);
        write(user.path(), "m-16x10.png", 32, 20);
        write(user.path(), "own.png", 4, 3);
        std::fs::write(user.path().join("broken.jpg"), b"no").unwrap();
        std::fs::write(user.path().join("notes.txt"), b"no").unwrap();
        let c = Catalog::scan(&[user.path().to_path_buf(), system.path().to_path_buf()]);
        assert_eq!(c.groups(), vec!["m", "own"]);
        assert_eq!(c.images().len(), 3);
        let v = c.variant("m", 1.6).unwrap();
        assert_eq!((v.width, v.path.starts_with(user.path())), (32, true));
        assert_eq!(c.variant("m", 1.78).unwrap().width, 16);
    }

    #[test]
    fn state_file_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state/background-state.toml");
        let (state, warnings) = load_state(&path);
        assert_eq!(state, RotationState::default());
        assert!(warnings.is_empty());
        let state = RotationState {
            last: Some("pinkstaros-retro-\"ring\"".into()),
        };
        save_state(&path, &state).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("version = 1"));
        assert_eq!(load_state(&path).0, state);
        save_state(&path, &RotationState::default()).unwrap();
        assert_eq!(load_state(&path).0, RotationState::default());
        std::fs::write(&path, "last = 3").unwrap();
        let (state, warnings) = load_state(&path);
        assert_eq!(state, RotationState::default());
        assert!(!warnings.is_empty());
    }

    #[test]
    fn backgrounds_context() {
        let home = tempfile::tempdir().unwrap();
        let env = pinkstar_xdg::Env::from_pairs([("HOME", home.path().as_os_str())]);
        let base = BaseDirs::from_env(&env);
        let pics = base.data_home.join("pinkstaros/backgrounds");
        std::fs::create_dir_all(&pics).unwrap();
        image::RgbImage::new(16, 9)
            .save(pics.join("a-16x9.png"))
            .unwrap();
        image::RgbImage::new(16, 9)
            .save(pics.join("b-16x9.png"))
            .unwrap();
        let store = Store::from_base(&base);
        save_state(
            &state_path(&base),
            &RotationState {
                last: Some("b".into()),
            },
        )
        .unwrap();
        let (bg, warnings) = Backgrounds::load(&store, &base);
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(
            bg.current_background(16.0 / 9.0),
            Source::Image {
                path: pics.join("b-16x9.png"),
                fit: Fit::Cover,
                backdrop: Background::default().color
            }
        );
    }
}
