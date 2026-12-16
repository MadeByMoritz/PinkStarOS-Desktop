// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The language is state of the whole process, so its test has one of its
//! own.
#![allow(clippy::unwrap_used)]

use pinkstar_settings::language::{apply, environment, VARIABLE};
use pinkstar_settings::{DesktopSettings, Language, Store};

#[test]
fn programs_get_the_language_of_the_settings() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    assert_eq!(environment(&store).get_str(VARIABLE), None);
    store
        .update::<DesktopSettings>(|d| d.locale.language = Language::De)
        .unwrap();
    assert_eq!(environment(&store).get_str(VARIABLE), Some("de"));
    assert!(!apply(&store));
    let text = std::fs::read_to_string(dir.path().join("desktop.toml")).unwrap();
    assert!(text.contains("# Uhr im 24"), "{text}");
    store
        .update::<DesktopSettings>(|d| d.locale.language = Language::En)
        .unwrap();
    assert_eq!(environment(&store).get_str(VARIABLE), Some("en"));
    assert!(apply(&store));
    store
        .update::<DesktopSettings>(|d| d.panel.clock_seconds = true)
        .unwrap();
    let text = std::fs::read_to_string(dir.path().join("desktop.toml")).unwrap();
    assert!(text.contains("# 24-hour clock"), "{text}");
    assert!(!apply(&store));
}
