// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Default applications: which types each choice covers and which installed
//! applications can take it.

/// The facts about an installed application the page needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct App {
    /// Desktop file ID, e.g. `foot.desktop`.
    pub id: String,
    pub name: String,
    pub icon: Option<String>,
    pub categories: Vec<String>,
    pub mime_types: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Browser,
    Mail,
    Files,
    Editor,
    Images,
    Music,
    Video,
    Terminal,
}

impl Kind {
    pub const ALL: [Kind; 8] = [
        Kind::Browser,
        Kind::Mail,
        Kind::Files,
        Kind::Editor,
        Kind::Images,
        Kind::Music,
        Kind::Video,
        Kind::Terminal,
    ];

    /// The catalog key of the row.
    pub fn key(self) -> &'static str {
        match self {
            Kind::Browser => "apps.browser",
            Kind::Mail => "apps.mail",
            Kind::Files => "apps.files",
            Kind::Editor => "apps.editor",
            Kind::Images => "apps.images",
            Kind::Music => "apps.music",
            Kind::Video => "apps.video",
            Kind::Terminal => "apps.terminal",
        }
    }

    /// The types set in `mimeapps.list`; the first decides the current
    /// choice. The terminal lives in `desktop.toml` instead.
    pub fn mime_types(self) -> &'static [&'static str] {
        match self {
            Kind::Browser => &[
                "x-scheme-handler/http",
                "x-scheme-handler/https",
                "text/html",
            ],
            Kind::Mail => &["x-scheme-handler/mailto"],
            Kind::Files => &["inode/directory"],
            Kind::Editor => &["text/plain"],
            Kind::Images => &[
                "image/png",
                "image/jpeg",
                "image/gif",
                "image/webp",
                "image/bmp",
                "image/tiff",
            ],
            Kind::Music => &[
                "audio/mpeg",
                "audio/flac",
                "audio/ogg",
                "audio/x-vorbis+ogg",
                "audio/x-wav",
                "audio/mp4",
            ],
            Kind::Video => &[
                "video/mp4",
                "video/x-matroska",
                "video/webm",
                "video/mpeg",
                "video/quicktime",
                "video/ogg",
            ],
            Kind::Terminal => &[],
        }
    }

    pub fn primary(self) -> Option<&'static str> {
        self.mime_types().first().copied()
    }

    /// Applications that can take this role, sorted by name.
    pub fn candidates(self, apps: &[App]) -> Vec<&App> {
        let mut out: Vec<&App> = apps
            .iter()
            .filter(|a| match self {
                Kind::Terminal => a.categories.iter().any(|c| c == "TerminalEmulator"),
                _ => self
                    .mime_types()
                    .iter()
                    .any(|t| a.mime_types.iter().any(|m| m == t)),
            })
            .collect();
        out.sort_by_key(|a| a.name.to_lowercase());
        out
    }

    /// The types to point at `app`: the primary one always (the user chose
    /// it for this role), the others only if the application lists them, so
    /// a viewer for PNG does not become the default for TIFF it cannot read.
    pub fn types_for(self, app: &App) -> Vec<&'static str> {
        self.mime_types()
            .iter()
            .enumerate()
            .filter(|(i, t)| *i == 0 || app.mime_types.iter().any(|m| m == *t))
            .map(|(_, t)| *t)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(id: &str, name: &str, categories: &[&str], types: &[&str]) -> App {
        App {
            id: id.into(),
            name: name.into(),
            icon: None,
            categories: categories.iter().map(|s| s.to_string()).collect(),
            mime_types: types.iter().map(|s| s.to_string()).collect(),
        }
    }

    #[test]
    fn candidates_by_type_and_category() {
        let apps = vec![
            app("foot.desktop", "Foot", &["System", "TerminalEmulator"], &[]),
            app("viewer.desktop", "Bilder", &["Graphics"], &["image/png"]),
            app(
                "browser.desktop",
                "Netz",
                &["Network"],
                &["text/html", "x-scheme-handler/http"],
            ),
            app(
                "other.desktop",
                "Andere",
                &["Network"],
                &["x-scheme-handler/https"],
            ),
        ];
        let names =
            |k: Kind| -> Vec<&str> { k.candidates(&apps).iter().map(|a| a.id.as_str()).collect() };
        assert_eq!(names(Kind::Terminal), vec!["foot.desktop"]);
        assert_eq!(names(Kind::Images), vec!["viewer.desktop"]);
        assert_eq!(
            names(Kind::Browser),
            vec!["other.desktop", "browser.desktop"]
        );
        assert!(names(Kind::Mail).is_empty());
    }

    #[test]
    fn only_supported_types_are_claimed() {
        let viewer = app("v.desktop", "V", &[], &["image/jpeg", "image/webp"]);
        assert_eq!(
            Kind::Images.types_for(&viewer),
            vec!["image/png", "image/jpeg", "image/webp"]
        );
        assert!(Kind::Terminal.types_for(&viewer).is_empty());
        assert_eq!(Kind::Browser.primary(), Some("x-scheme-handler/http"));
        assert_eq!(Kind::ALL.len(), 8);
        assert!(Kind::ALL
            .iter()
            .all(|k| crate::catalog::setting(k.key()).is_some()));
    }
}
