// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Directory layout, `index.theme` and icon lookup following the
//! freedesktop Icon Theme Specification.

use std::fs;
use std::path::{Path, PathBuf};

use super::manifest::Manifest;
use crate::{Context, Error, Result};

/// The scalable directories serve every size in this range.
const SCALABLE_MIN: u32 = 8;
const SCALABLE_MAX: u32 = 512;

/// Major MIME types whose unknown subtypes fall back to `<major>-x-generic`.
const MIME_MAJORS: [&str; 9] = [
    "application",
    "audio",
    "font",
    "image",
    "inode",
    "model",
    "multipart",
    "text",
    "video",
];

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Fixed,
    Scalable { min: u32, max: u32 },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Directory {
    /// Relative to the theme root, e.g. `16x16/places`.
    pub path: String,
    pub size: u32,
    pub context: String,
    pub kind: Kind,
}

impl Directory {
    fn matches(&self, size: u32) -> bool {
        match self.kind {
            Kind::Fixed => self.size == size,
            Kind::Scalable { min, max } => (min..=max).contains(&size),
        }
    }

    fn distance(&self, size: u32) -> u32 {
        match self.kind {
            Kind::Fixed => self.size.abs_diff(size),
            Kind::Scalable { min, max } => {
                if size < min {
                    min - size
                } else {
                    size.saturating_sub(max)
                }
            }
        }
    }

    fn extension(&self) -> &'static str {
        match self.kind {
            Kind::Fixed => "png",
            Kind::Scalable { .. } => "svg",
        }
    }
}

/// All directories of the theme, fixed sizes first, then scalable.
pub fn directories(manifest: &Manifest) -> Vec<Directory> {
    let mut dirs = Vec::new();
    for &size in &manifest.theme.sizes {
        for context in &manifest.contexts {
            if manifest.sizes(context).contains(&size) {
                dirs.push(Directory {
                    path: format!("{size}x{size}/{}", context.dir),
                    size,
                    context: context.name.clone(),
                    kind: Kind::Fixed,
                });
            }
        }
    }
    for context in &manifest.contexts {
        dirs.push(Directory {
            path: format!("scalable/{}", context.dir),
            size: 64,
            context: context.name.clone(),
            kind: Kind::Scalable {
                min: SCALABLE_MIN,
                max: SCALABLE_MAX,
            },
        });
    }
    dirs
}

/// Every file of the theme relative to its root, with the name it links to
/// for aliases.
pub fn files(manifest: &Manifest) -> Vec<(String, Option<String>)> {
    let mut files = Vec::new();
    for dir in directories(manifest) {
        let context_dir = dir.path.rsplit('/').next().unwrap_or_default();
        for icon in manifest.icons.iter().filter(|i| i.context == context_dir) {
            let ext = dir.extension();
            let target = format!("{}.{ext}", icon.name);
            files.push((format!("{}/{target}", dir.path), None));
            for alias in &icon.aliases {
                files.push((format!("{}/{alias}.{ext}", dir.path), Some(target.clone())));
            }
        }
    }
    files
}

pub fn index_theme(manifest: &Manifest) -> String {
    let theme = &manifest.theme;
    let dirs = directories(manifest);
    let list: Vec<&str> = dirs.iter().map(|d| d.path.as_str()).collect();
    let mut out = format!(
        "[Icon Theme]\nName={}\nComment={}\nInherits={}\nExample={}\n\
         Directories={}\n",
        theme.name,
        theme.comment,
        theme.inherits,
        theme.example,
        list.join(",")
    );
    for dir in &dirs {
        out.push_str(&format!(
            "\n[{}]\nSize={}\nContext={}\n",
            dir.path, dir.size, dir.context
        ));
        match dir.kind {
            Kind::Fixed => out.push_str("Type=Fixed\n"),
            Kind::Scalable { min, max } => {
                out.push_str(&format!("Type=Scalable\nMinSize={min}\nMaxSize={max}\n"));
            }
        }
    }
    out
}

/// An installed theme, read back from its `index.theme`.
pub struct Theme {
    root: PathBuf,
    dirs: Vec<Directory>,
}

impl Theme {
    pub fn load(root: &Path) -> Result<Self> {
        let path = root.join("index.theme");
        let text =
            fs::read_to_string(&path).context(|| format!("cannot read {}", path.display()))?;
        Ok(Self {
            root: root.to_path_buf(),
            dirs: parse_index(&text)?,
        })
    }

    /// Finds an icon the way the spec's `LookupIcon` does, trying the
    /// fallback names of `name` in turn.
    pub fn lookup(&self, name: &str, size: u32) -> Option<PathBuf> {
        fallback_names(name)
            .iter()
            .find_map(|candidate| self.lookup_exact(candidate, size))
    }

    fn lookup_exact(&self, name: &str, size: u32) -> Option<PathBuf> {
        let file = |dir: &Directory| {
            let path = self
                .root
                .join(&dir.path)
                .join(format!("{name}.{}", dir.extension()));
            path.exists().then_some(path)
        };
        if let Some(path) = self.dirs.iter().filter(|d| d.matches(size)).find_map(file) {
            return Some(path);
        }
        self.dirs
            .iter()
            .filter_map(|dir| file(dir).map(|path| (dir.distance(size), path)))
            .min_by_key(|(distance, _)| *distance)
            .map(|(_, path)| path)
    }
}

/// The names tried for `name`: itself, then with dash-separated parts cut
/// off from the end, then a generic icon of its kind.
pub fn fallback_names(name: &str) -> Vec<String> {
    let mut names = vec![name.to_string()];
    let mut rest = name;
    while let Some((head, _)) = rest.rsplit_once('-') {
        names.push(head.to_string());
        rest = head;
    }
    let major = name.split('-').next().unwrap_or_default();
    if name.contains('-') && MIME_MAJORS.contains(&major) {
        names.push(format!("{major}-x-generic"));
        names.push("application-octet-stream".into());
    } else if name.starts_with("applications-") || name.contains('.') {
        // Categories and reverse-DNS application ids.
        names.push("applications-other".into());
    }
    names.push("image-missing".into());
    names
}

fn parse_index(text: &str) -> Result<Vec<Directory>> {
    let mut sections: Vec<(String, Vec<(String, String)>)> = Vec::new();
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            sections.push((name.to_string(), Vec::new()));
        } else if let (Some((key, value)), Some(section)) =
            (line.split_once('='), sections.last_mut())
        {
            section
                .1
                .push((key.trim().to_string(), value.trim().to_string()));
        }
    }
    let get = |section: &str, key: &str| -> Option<String> {
        sections
            .iter()
            .find(|(name, _)| name == section)
            .and_then(|(_, entries)| entries.iter().find(|(k, _)| k == key))
            .map(|(_, v)| v.clone())
    };
    let list = get("Icon Theme", "Directories")
        .ok_or_else(|| Error::new("index.theme lists no directories"))?;
    let number = |section: &str, key: &str| -> Result<Option<u32>> {
        get(section, key)
            .map(|v| {
                v.parse()
                    .map_err(|_| Error::new(format!("[{section}] {key}={v}")))
            })
            .transpose()
    };
    list.split(',')
        .filter(|d| !d.is_empty())
        .map(|path| {
            let size =
                number(path, "Size")?.ok_or_else(|| Error::new(format!("[{path}] has no Size")))?;
            let kind = match get(path, "Type").as_deref() {
                Some("Scalable") => Kind::Scalable {
                    min: number(path, "MinSize")?.unwrap_or(size),
                    max: number(path, "MaxSize")?.unwrap_or(size),
                },
                _ => Kind::Fixed,
            };
            Ok(Directory {
                path: path.to_string(),
                size,
                context: get(path, "Context").unwrap_or_default(),
                kind,
            })
        })
        .collect()
}

/// Checks that every name of the manifest resolves at every size of the
/// theme, and that unknown names reach the expected fallbacks.
pub fn verify(theme: &Theme, manifest: &Manifest) -> Result<()> {
    for icon in &manifest.icons {
        for name in std::iter::once(&icon.name).chain(&icon.aliases) {
            for &size in &manifest.theme.sizes {
                let found = theme
                    .lookup_exact(name, size)
                    .ok_or_else(|| Error::new(format!("`{name}` is not found at {size} px")))?;
                if !found.exists() {
                    return Err(Error::new(format!("`{name}` links nowhere")));
                }
            }
        }
    }
    for (unknown, expected) in [
        ("application-x-pinkstar-unknown", "application-octet-stream"),
        ("text-x-pinkstar-unknown", "text-x-generic"),
        ("org.example.Unknown", "applications-other"),
        ("applications-pinkstar-unknown", "applications-other"),
        ("pinkstar-unknown-symbol", "image-missing"),
    ] {
        for &size in &manifest.theme.sizes {
            // Aliases are symlinks; judge by the file they point to.
            let found = theme
                .lookup(unknown, size)
                .and_then(|path| fs::canonicalize(path).ok());
            let stem = found
                .as_deref()
                .and_then(Path::file_stem)
                .and_then(|s| s.to_str());
            if stem != Some(expected) {
                return Err(Error::new(format!(
                    "`{unknown}` at {size} px resolves to {found:?}, expected `{expected}`"
                )));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn fallback_names_follow_the_spec_and_kind() {
        assert_eq!(
            fallback_names("text-x-foo"),
            [
                "text-x-foo",
                "text-x",
                "text",
                "text-x-generic",
                "application-octet-stream",
                "image-missing"
            ]
        );
        assert_eq!(
            fallback_names("org.foo.Bar"),
            ["org.foo.Bar", "applications-other", "image-missing"]
        );
        assert_eq!(fallback_names("weird"), ["weird", "image-missing"]);
    }

    /// Lays out the theme of the real manifest with empty files and checks
    /// the lookup of every name at every size, and the fallbacks.
    #[test]
    fn every_manifest_name_resolves_and_unknown_names_fall_back() {
        let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/icons");
        let text = fs::read_to_string(assets.join("icons.toml")).unwrap();
        let manifest = Manifest::parse(&text).unwrap();

        let root = std::env::temp_dir().join(format!("xtask-icons-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for (file, link) in files(&manifest) {
            let path = root.join(&file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            match link {
                Some(target) => std::os::unix::fs::symlink(target, &path).unwrap(),
                None => fs::write(&path, b"").unwrap(),
            }
        }
        fs::write(root.join("index.theme"), index_theme(&manifest)).unwrap();

        let theme = Theme::load(&root).unwrap();
        let result = verify(&theme, &manifest);
        fs::remove_dir_all(&root).unwrap();
        result.unwrap();
    }
}
