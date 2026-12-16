// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Opening links with the application registered for their scheme.

use pinkstar_settings::{language, Store};
use pinkstar_xdg::{launch_entry, AppIndex, BaseDirs, LaunchOptions, MimeApps, MimeDb};

/// The MIME type that stands for the handler of a URL's scheme.
pub fn handler_type(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once(':')?;
    let valid = scheme
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic())
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
    (valid && !rest.is_empty()).then(|| format!("x-scheme-handler/{}", scheme.to_ascii_lowercase()))
}

/// Starts the default application for `url`. Reads the application
/// database, so call it off the event loop.
pub fn open_url(url: &str) -> Result<(), String> {
    let mime = handler_type(url).ok_or_else(|| format!("not a URL: {url}"))?;
    let base = BaseDirs::from_process();
    let env = language::environment(&Store::from_base(&base));
    let apps = AppIndex::load(&base, &env);
    let assoc = MimeApps::load(&base, &env);
    // Scheme handlers have no parent types; an empty database is enough.
    let db = MimeDb::load_from_dirs(&[]);
    let entry = assoc
        .default_app(&mime, &db, &apps)
        .ok_or_else(|| format!("no application for {mime}"))?;
    launch_entry(
        entry,
        None,
        &[url.to_owned()],
        &LaunchOptions::default(),
        &env,
    )
    .map(|_| ())
    .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scheme_handlers() {
        assert_eq!(
            handler_type("https://example.org/a").as_deref(),
            Some("x-scheme-handler/https")
        );
        assert_eq!(
            handler_type("MAILTO:a@b.c").as_deref(),
            Some("x-scheme-handler/mailto")
        );
        assert_eq!(
            handler_type("file:///tmp/a").as_deref(),
            Some("x-scheme-handler/file")
        );
        assert_eq!(handler_type("kein link"), None);
        assert_eq!(handler_type("1x:abc"), None);
        assert_eq!(handler_type("http:"), None);
    }
}
