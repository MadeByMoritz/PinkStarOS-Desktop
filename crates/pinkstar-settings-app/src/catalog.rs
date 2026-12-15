// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The categories of the sidebar and the searchable settings on each page.
//!
//! The labels of the form rows come from [`SETTINGS`], so the search finds
//! exactly the words that are on screen.

/// One page of the application.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Category {
    Appearance,
    Panel,
    Keyboard,
    Display,
    Users,
    Sound,
    Network,
    Bluetooth,
    Mouse,
    DateTime,
    Power,
    Notifications,
    DefaultApps,
    About,
}

impl Category {
    pub const ALL: [Category; 14] = [
        Category::Appearance,
        Category::Panel,
        Category::Keyboard,
        Category::Display,
        Category::Users,
        Category::Sound,
        Category::Network,
        Category::Bluetooth,
        Category::Mouse,
        Category::DateTime,
        Category::Power,
        Category::Notifications,
        Category::DefaultApps,
        Category::About,
    ];

    pub fn index(self) -> usize {
        Self::ALL.iter().position(|&c| c == self).unwrap_or(0)
    }

    pub fn title(self) -> &'static str {
        match self {
            Category::Appearance => "Erscheinungsbild",
            Category::Panel => "Leiste & Uhr",
            Category::Keyboard => "Tastatur",
            Category::Display => "Anzeige",
            Category::Users => "Benutzer",
            Category::Sound => "Ton",
            Category::Network => "Netzwerk",
            Category::Bluetooth => "Bluetooth",
            Category::Mouse => "Maus & Touchpad",
            Category::DateTime => "Datum & Zeit",
            Category::Power => "Energie",
            Category::Notifications => "Benachrichtigungen",
            Category::DefaultApps => "Standardanwendungen",
            Category::About => "Info",
        }
    }

    /// One line under the page heading.
    pub fn description(self) -> &'static str {
        match self {
            Category::Appearance => "Hintergrund, Akzentfarbe, Schrift und Bewegung.",
            Category::Panel => "Lage und Höhe der Leiste, Darstellung der Uhr.",
            Category::Keyboard => "Belegungen, Tastenwiederholung und Tastenkürzel.",
            Category::Display => "Anordnung und Skalierung der Bildschirme.",
            Category::Users => "Bild, Name und Passwort des Benutzerkontos.",
            Category::Sound => "Geräte, Lautstärke und laufende Wiedergaben.",
            Category::Network => "WLAN, kabelgebundene Verbindungen und Flugmodus.",
            Category::Bluetooth => "Geräte suchen, koppeln und verbinden.",
            Category::Mouse => "Zeigergeschwindigkeit, Scrollrichtung und Tippen.",
            Category::DateTime => "Zeitzone, Zeitabgleich und Uhrformat.",
            Category::Power => "Akku, Energieprofil, Sperren und Abschalten.",
            Category::Notifications => "Nicht stören, Anzeigedauer und Anwendungen.",
            Category::DefaultApps => "Welche Anwendung Dateien und Adressen öffnet.",
            Category::About => "System, Version und Hardware.",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Category::Appearance => "preferences-desktop-wallpaper",
            Category::Panel => "preferences-desktop",
            Category::Keyboard => "preferences-desktop-keyboard",
            Category::Display => "preferences-desktop-display",
            Category::Users => "system-users",
            Category::Sound => "preferences-desktop-sound",
            Category::Network => "preferences-system-network",
            Category::Bluetooth => "preferences-bluetooth",
            Category::Mouse => "preferences-desktop-mouse",
            Category::DateTime => "preferences-system-time",
            Category::Power => "preferences-system-power",
            Category::Notifications => "preferences-system-notifications",
            Category::DefaultApps => "preferences-desktop-default-applications",
            Category::About => "help-about",
        }
    }

    /// Name on the command line.
    pub fn slug(self) -> &'static str {
        match self {
            Category::Appearance => "erscheinungsbild",
            Category::Panel => "leiste",
            Category::Keyboard => "tastatur",
            Category::Display => "anzeige",
            Category::Users => "benutzer",
            Category::Sound => "ton",
            Category::Network => "netzwerk",
            Category::Bluetooth => "bluetooth",
            Category::Mouse => "maus",
            Category::DateTime => "zeit",
            Category::Power => "energie",
            Category::Notifications => "benachrichtigungen",
            Category::DefaultApps => "standardanwendungen",
            Category::About => "info",
        }
    }

    /// English aliases, so `.desktop` actions and scripts can use either.
    fn alias(self) -> &'static str {
        match self {
            Category::Appearance => "appearance",
            Category::Panel => "panel",
            Category::Keyboard => "keyboard",
            Category::Display => "display",
            Category::Users => "users",
            Category::Sound => "sound",
            Category::Network => "network",
            Category::Bluetooth => "bt",
            Category::Mouse => "mouse",
            Category::DateTime => "datetime",
            Category::Power => "power",
            Category::Notifications => "notifications",
            Category::DefaultApps => "default-apps",
            Category::About => "about",
        }
    }

    pub fn from_arg(s: &str) -> Option<Category> {
        let s = s.trim().to_lowercase();
        Self::ALL
            .into_iter()
            .find(|c| c.slug() == s || c.alias() == s || fold(c.title()) == fold(&s))
    }

    /// Extra words the category is found by.
    fn keywords(self) -> &'static str {
        match self {
            Category::Appearance => "design thema farbe hintergrund bild wallpaper",
            Category::Panel => "taskleiste uhr leiste",
            Category::Keyboard => "tasten layout kürzel shortcut",
            Category::Display => "monitor bildschirm auflösung skalierung",
            Category::Users => "konto avatar passwort name",
            Category::Sound => "audio lautstärke lautsprecher mikrofon",
            Category::Network => "wlan wifi internet ethernet lan flugmodus",
            Category::Bluetooth => "kopfhörer headset funk",
            Category::Mouse => "zeiger touchpad scrollen",
            Category::DateTime => "uhr zeitzone ntp datum",
            Category::Power => "akku batterie energiesparen bildschirmschoner",
            Category::Notifications => "meldungen nicht stören",
            Category::DefaultApps => "browser mail standard öffnen mit",
            Category::About => "system version hardware über",
        }
    }
}

/// A single searchable setting: a row on a page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Setting {
    /// Stable name the page uses to register the row's control.
    pub key: &'static str,
    pub category: Category,
    /// The row label on screen.
    pub label: &'static str,
    /// Further words that find it.
    pub keywords: &'static str,
}

macro_rules! settings {
    ($($key:literal, $cat:ident, $label:literal, $kw:literal;)*) => {
        &[$(Setting { key: $key, category: Category::$cat, label: $label, keywords: $kw },)*]
    };
}

pub const SETTINGS: &[Setting] = settings![
    "bg.images", Appearance, "Hintergrundbild", "wallpaper motiv";
    "bg.mode", Appearance, "Hintergrund", "wechseln rotation farbe verlauf";
    "bg.fit", Appearance, "Anpassung", "füllen einpassen strecken kacheln";
    "bg.color", Appearance, "Hintergrundfarbe", "farbe einfarbig";
    "bg.color2", Appearance, "Verlaufsfarbe", "verlauf unten zweite farbe";
    "look.accent", Appearance, "Akzentfarbe", "farbe pink auswahl fokus";
    "look.animations", Appearance, "Animationen", "bewegung übergänge effekte";
    "look.font_scale", Appearance, "Schriftgröße", "schrift text größe skalierung";
    "panel.position", Panel, "Lage", "oben unten position";
    "panel.height", Panel, "Höhe", "größe leiste";
    "clock.24h", Panel, "24-Stunden-Format", "uhr am pm";
    "clock.seconds", Panel, "Sekunden anzeigen", "uhr";
    "clock.date", Panel, "Datum anzeigen", "uhr kalender";
    "kb.layouts", Keyboard, "Belegungen", "layout sprache tastatur";
    "kb.variant", Keyboard, "Variante", "layout nodeadkeys";
    "kb.add", Keyboard, "Hinzufügen", "belegung layout";
    "kb.delay", Keyboard, "Verzögerung", "wiederholung tastenwiederholung";
    "kb.rate", Keyboard, "Geschwindigkeit", "wiederholung rate";
    "kb.test", Keyboard, "Testfeld", "ausprobieren";
    "kb.shortcuts", Keyboard, "Tastenkürzel", "shortcut kombination super";
    "display.arrangement", Display, "Anordnung", "monitore position";
    "display.scale", Display, "Skalierung", "zoom dpi hidpi";
    "display.mode", Display, "Auflösung", "modus pixel";
    "display.refresh", Display, "Bildwiederholrate", "hertz hz";
    "user.avatar", Users, "Benutzerbild", "avatar foto bild";
    "user.name", Users, "Vollständiger Name", "realname anzeigename";
    "user.password", Users, "Passwort ändern", "kennwort";
    "sound.output", Sound, "Ausgabegerät", "lautsprecher kopfhörer";
    "sound.output_volume", Sound, "Lautstärke", "laut leise";
    "sound.input", Sound, "Eingabegerät", "mikrofon";
    "sound.input_volume", Sound, "Eingangspegel", "mikrofon empfindlichkeit";
    "sound.streams", Sound, "Anwendungen", "wiedergabe streams";
    "net.airplane", Network, "Flugmodus", "funk aus";
    "net.wifi", Network, "WLAN", "wifi drahtlos";
    "net.networks", Network, "Netzwerke", "wlan ssid verbinden";
    "net.wired", Network, "Kabelgebunden", "ethernet lan";
    "bt.power", Bluetooth, "Bluetooth", "funk";
    "bt.devices", Bluetooth, "Geräte", "koppeln verbinden headset";
    "mouse.speed", Mouse, "Zeigergeschwindigkeit", "maus beschleunigung";
    "mouse.natural", Mouse, "Natürliches Scrollen", "scrollrichtung umkehren";
    "mouse.tap", Mouse, "Tippen zum Klicken", "touchpad klicken";
    "time.now", DateTime, "Aktuelle Zeit", "uhrzeit datum";
    "time.zone", DateTime, "Zeitzone", "region ort";
    "time.ntp", DateTime, "Automatisch stellen", "ntp zeitabgleich internet";
    "time.24h", DateTime, "24-Stunden-Format", "uhr am pm";
    "power.battery", Power, "Akku", "batterie ladung";
    "power.profile", Power, "Energieprofil", "leistung energiesparen ausgewogen";
    "power.lock", Power, "Sperren nach", "bildschirmsperre leerlauf";
    "power.screen_off", Power, "Bildschirm aus nach", "abschalten leerlauf";
    "notify.dnd", Notifications, "Nicht stören", "stumm ruhe";
    "notify.timeout", Notifications, "Anzeigedauer", "sekunden dauer";
    "notify.apps", Notifications, "Anwendungen", "pro anwendung";
    "apps.browser", DefaultApps, "Webbrowser", "internet http";
    "apps.mail", DefaultApps, "E-Mail", "mailto post";
    "apps.files", DefaultApps, "Dateimanager", "ordner";
    "apps.editor", DefaultApps, "Texteditor", "text";
    "apps.images", DefaultApps, "Bilder", "foto bildbetrachter";
    "apps.music", DefaultApps, "Musik", "audio";
    "apps.video", DefaultApps, "Video", "film";
    "apps.terminal", DefaultApps, "Terminal", "konsole shell";
    "about.system", About, "System", "version os";
    "about.hardware", About, "Hardware", "prozessor speicher";
];

/// The setting registered under `key`.
pub fn setting(key: &str) -> Option<&'static Setting> {
    SETTINGS.iter().find(|s| s.key == key)
}

/// Lower case with umlauts and ß spelled out, so "groesse" finds "Größe".
pub fn fold(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars().flat_map(char::to_lowercase) {
        match c {
            'ä' => out.push_str("ae"),
            'ö' => out.push_str("oe"),
            'ü' => out.push_str("ue"),
            'ß' => out.push_str("ss"),
            c => out.push(c),
        }
    }
    out
}

/// One line of the sidebar while searching.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    Category(Category),
    Setting(&'static Setting),
}

impl Hit {
    pub fn category(self) -> Category {
        match self {
            Hit::Category(c) => c,
            Hit::Setting(s) => s.category,
        }
    }
}

/// How well `words` match the folded query: 3 for a word starting with it,
/// 2 for a hit inside a word, 0 for none.
fn score(query: &str, words: &str) -> u8 {
    let words = fold(words);
    if words
        .split(|c: char| !c.is_alphanumeric())
        .any(|w| w.starts_with(query))
    {
        3
    } else if words.contains(query) {
        2
    } else {
        0
    }
}

/// Categories and settings matching `query`, best first. Every hit of a
/// setting is preceded by its category, so the list reads like a tree.
pub fn search(query: &str) -> Vec<Hit> {
    let q = fold(query.trim());
    if q.is_empty() {
        return Category::ALL.into_iter().map(Hit::Category).collect();
    }
    let mut out = Vec::new();
    for c in Category::ALL {
        let own = score(&q, c.title()).max(score(&q, c.keywords()).min(2));
        let mut settings: Vec<(u8, &'static Setting)> = SETTINGS
            .iter()
            .filter(|s| s.category == c)
            .map(|s| (score(&q, s.label).max(score(&q, s.keywords).min(2)), s))
            .filter(|(sc, _)| *sc > 0)
            .collect();
        if own == 0 && settings.is_empty() {
            continue;
        }
        settings.sort_by_key(|s| std::cmp::Reverse(s.0));
        out.push(Hit::Category(c));
        out.extend(settings.into_iter().map(|(_, s)| Hit::Setting(s)));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_unique_and_every_category_has_settings() {
        let mut keys: Vec<&str> = SETTINGS.iter().map(|s| s.key).collect();
        keys.sort_unstable();
        let n = keys.len();
        keys.dedup();
        assert_eq!(keys.len(), n);
        for c in Category::ALL {
            assert!(SETTINGS.iter().any(|s| s.category == c), "{c:?}");
        }
    }

    #[test]
    fn arguments_accept_slugs_aliases_and_titles() {
        assert_eq!(Category::from_arg("ton"), Some(Category::Sound));
        assert_eq!(Category::from_arg("Network"), Some(Category::Network));
        assert_eq!(Category::from_arg("Datum & Zeit"), Some(Category::DateTime));
        assert_eq!(Category::from_arg("leiste"), Some(Category::Panel));
        assert_eq!(Category::from_arg("nichts"), None);
        for c in Category::ALL {
            assert_eq!(Category::from_arg(c.slug()), Some(c));
            assert_eq!(Category::ALL[c.index()], c);
        }
    }

    #[test]
    fn folding_spells_out_umlauts() {
        assert_eq!(fold("Größe Übergänge"), "groesse uebergaenge");
    }

    #[test]
    fn empty_query_lists_categories() {
        let hits = search("  ");
        assert_eq!(hits.len(), Category::ALL.len());
        assert!(hits.iter().all(|h| matches!(h, Hit::Category(_))));
    }

    #[test]
    fn finds_settings_under_their_category() {
        let hits = search("sekunden");
        assert_eq!(hits.first(), Some(&Hit::Category(Category::Panel)));
        assert!(hits
            .iter()
            .any(|h| matches!(h, Hit::Setting(s) if s.key == "clock.seconds")));
        let hits = search("groesse");
        assert!(hits
            .iter()
            .any(|h| matches!(h, Hit::Setting(s) if s.key == "look.font_scale")));
    }

    #[test]
    fn keywords_find_categories() {
        let hits = search("wlan");
        assert!(hits.contains(&Hit::Category(Category::Network)));
        assert!(hits.iter().all(|h| h.category() == Category::Network));
    }

    #[test]
    fn word_starts_score_higher_than_inner_hits() {
        assert_eq!(score("zeit", "Aktuelle Zeit"), 3);
        assert_eq!(score("zeit", "Bildschirmzeit"), 2);
        assert_eq!(score("zeit", "Akku"), 0);
    }
}
