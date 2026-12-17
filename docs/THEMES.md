<!-- SPDX-License-Identifier: LicenseRef-MOL-1.0 -->
# GTK- und Qt-Theme PinkStarOS

Fremde Programme (GTK 3, GTK 4, libadwaita, Qt 5, Qt 6) sollen neben den
eigenen Programmen des Widget-Kits nicht herausfallen. Das Theme
`PinkStarOS` übernimmt dafür Farben, Verläufe, Radien und Maße des Kits.

## Eine Quelle

`xtask-assets themes` erzeugt alles aus zwei Quellen:

- `orbit_kit::theme::Theme::default()` (direkt importiert): Palette,
  Plastik-Rezepte samt Zuständen (`Theme::plastic`, `Theme::selection`),
  Maße, Schriftgrößen, Animationsdauer. Ändert sich das Kit, ändert sich
  das Theme beim nächsten Bauen mit.
- `assets/themes/tokens.toml`: nur, was das Kit nicht kennt: Namen
  (Theme, Symbol- und Zeigerthema), die Titelleiste des Compositors
  (`deco::theme`, bis sie ins Kit wandert) und Zustandsfarben für Warnung,
  Erfolg und Links.

Die Vorlagen in `assets/themes/` enthalten keine Farb- oder Maßwerte, nur
Platzhalter: `{{pink}}`, `{{pink/60}}` (60 % Deckkraft),
`{{button-hover-bg}}` (fertiger Plastik-Verlauf), `{{> datei}}` (Einbinden).
Unbekannte Namen brechen das Bauen mit Zeilennummer ab.

| Quelle | Ergebnis in `dist/themes/PinkStarOS/` |
|---|---|
| `index.theme.in` | `index.theme` |
| `colors.css.in` | benannte Farben (`@define-color`) für GTK 3 und 4 |
| `gtk-3.0/gtk.css.in` | `gtk-3.0/gtk.css`, `gtk-dark.css` (gleich, es gibt nur Dunkel) |
| `gtk-4.0/gtk.css.in`, `widgets.css.in` | `gtk-4.0/gtk.css`, `gtk-dark.css` |
| `gtk-4.0/libadwaita.css.in` | `gtk-4.0/libadwaita.css` |
| `assets/*.svg.in` | `gtk-{3,4}.0/assets/*.svg`: Häkchen, Optionspunkt, Pfeile, Griffe, Fensterknopf-Symbole |
| `kvantum/kvconfig.in` | `Kvantum/PinkStarOS.kvconfig` |
| im Code (`themes/kvantum.rs`) | `Kvantum/PinkStarOS.svg` |

Bauen und zum Ansehen installieren (nur das Theme, keine Einstellungen):

    cargo run -p xtask-assets --release -- themes
    cp -a dist/themes/PinkStarOS ~/.local/share/themes/

## GTK 3 und GTK 4

Vollständige eigene Themes, kein Aufsatz auf Adwaita: Knöpfe (normal,
Zeiger, gedrückt, gesperrt; Standard/`suggested-action` mit pinkem
Innenring, `destructive-action` mit pinker Schrift und pinkem Plastik unter
dem Zeiger, `flat`, `linked`, Umschalter mit pinker Linie), Eingabefelder,
Drehfelder, Auswahllisten, Ankreuzfelder, Optionsfelder, Schalter,
Schieberegler, Fortschritt, Pegel, Rollbalken mit Pfeilknöpfen (GTK 3) und
Griffrillen, Reiter, Menüleisten, Menüs, Popover, Listen, Baumansichten mit
Spaltenköpfen und pinkem Sortierpfeil, Seitenleisten, Infobars, Tooltips,
Dialoge, Dateiauswahl, Kalender, Ausklapper, Teiler, Werkzeug- und
Aktionsleisten, Statusseiten.

Headerbars sehen aus wie die Titelleiste des Compositors: schwarzer
Graphitverlauf, 1 px Glanzlinie, unten 2 px pink nur im aktiven Fenster,
Fensterknöpfe 20 × 20 px als graphitfarbenes Plastik mit den Symbolen des
Compositors, Schließen wird unter dem Zeiger pink.

Bewusste Abweichungen vom Kit:

- Gewählter Reiter: kein Fokusrahmen, sondern ein pinker Unterstrich unter
  dem Titel, der dahinter bis etwa zur halben Texthöhe ausläuft (60 % →
  transparent). Gilt auch für Stack-Switcher, libadwaita-Tabs und Qt.
- Gruppenrahmen (`GtkFrame`): der Titel steht im geätzten Rahmen, nicht
  darüber; GTK zeichnet den Rahmen um das ganze Widget.
- Sortierpfeil in GTK-3-Baumansichten ist ein Symbol aus dem Icon-Thema,
  pink eingefärbt.

## libadwaita

libadwaita lädt immer sein eigenes Stylesheet und übergeht `gtk-theme`.
Es lädt aber `~/.config/gtk-4.0/gtk.css` mit höherem Vorrang. Dafür gibt
es `gtk-4.0/libadwaita.css` (das vollständige GTK-4-Theme ohne den
Padding-Reset, die libadwaita-Farbvariablen und Regeln für Karten,
Boxed-Lists, Zeilen, View-Switcher, Tab-Leisten, Toasts, Banner,
Alert-Dialoge, Split-Views). Eingebunden wird es mit der Einzeilerdatei
`packaging/themes/user-gtk-4.0.css` (`@import` statt Kopie, damit die
relativen Bildpfade gelten).

Was geht:

- Farben: libadwaita 1.6 und neuer (Debian 13: 1.7) über
  `:root { --accent-bg-color: …; }` und die übrigen Variablen,
  libadwaita bis 1.5 über `@define-color`. Beides steht in der Datei.
- Form: jede Regel des Themes gewinnt gegen libadwaita, weil die
  Benutzerdatei Vorrang hat: Plastik-Knöpfe, Felder, Listen, Headerbars,
  Fensterknöpfe, Auswahl, Reiter.
- Dunkel und Akzent auch ohne Benutzerdatei: `color-scheme='prefer-dark'`
  und `accent-color='pink'` (GNOME 47+) im gsettings-Override; libadwaita
  liest sie über das Settings-Portal.

Was nicht geht:

- Ohne `~/.config/gtk-4.0/gtk.css` bleibt libadwaita bei Adwaita (nur
  dunkel und mit pinkem Akzent). Systemweit gibt es keinen Ort, den
  libadwaita liest; die Sitzung muss die Datei pro Benutzer anlegen.
- Interne Maße, die libadwaita im Code festlegt (Breakpoints, Abstände in
  Clamp und Preferences, Animationen), bleiben, wie sie sind.
- Mit GTK 4.14 (nicht Debian 13) meldet der Parser `:root` als
  unbekannt; das ist folgenlos.
- Programme mit eigenen Stylesheets (Farben im Code) behalten diese
  Farben, soweit sie nicht über die Variablen gehen.

## Qt 5 und Qt 6

Entscheidung: **Kvantum** (`qt-style-kvantum`, Debian 13: 1.1.4, Plugins für
Qt 5 und Qt 6 im selben Paket) mit der GTK-3-Plattformintegration
(`qt5-gtk-platformtheme`, `qt6-gtk-platformtheme`).

| | Fusion + qt5ct/qt6ct (Palette + QSS) | Kvantum |
|---|---|---|
| Aussehen | flache Fusion-Formen; Verläufe, Glanzlinien und Plastik nur per QSS, das jedes Widget komplett neu beschreiben muss und mit eigenen Stylesheets der Programme kollidiert | SVG-Elemente je Zustand: Plastik, Glanz, Lichtkante, pinke Unterstriche werden genau gezeichnet |
| Vollständigkeit | QSS deckt nicht alles ab (Menüs, Kopfzeilen, Rollbalken teils nur halb) | alle QStyle-Elemente, auch Dock, MDI, Wählscheibe |
| Einstellungen | qt5ct/qt6ct lesen ihre Datei nur aus dem Benutzerverzeichnis; ohne sie keine Schrift- und Symboleinstellung | Theme systemweit über `/etc/xdg/Kvantum/kvantum.kvconfig`; Schrift, Symbole, Dialoge kommen über `QT_QPA_PLATFORMTHEME=gtk3` aus denselben Einstellungen wie GTK |
| Abhängigkeit | Teil von Qt | zusätzliches Debian-Paket |
| Lizenz | LGPL (Qt) | GPL-3.0; nur Laufzeit-Abhängigkeit als Debian-Paket, nichts davon wird kopiert oder gelinkt. Unser Beitrag sind die SVG- und kvconfig-Dateien unter der MOL 1.0 |
| Risiko | stabil, aber blass | eigenes Projekt eines Entwicklers; seit 2014 gepflegt, in Debian seit Jahren. Fehlt das Paket, fällt Qt mit einer Warnung auf Fusion zurück |

Umgesetzt ist Kvantum. Die SVG erzeugt `themes/kvantum.rs` aus denselben
Plastik-Rezepten wie die GTK-Themes: jedes Element ist ein Stapel
abgerundeter Rechtecke, analytisch in Kvantums neun Stücke (`-top`,
`-topleft`, … und Inneres) zerlegt, ohne Clip-Pfade (QtSvg kennt keine).
Die kvconfig setzt jeden Abschnitt des Kvantum-Standardthemes selbst,
damit nichts auf dessen Aussehen zurückfällt.

Grenzen: Kvantum kann den Fokusring nicht außerhalb eines Widgets
zeichnen; er liegt auf der Kante (2 px pink). Gedrückte Toolbox-Reiter
(QToolBox) zeichnet Qt selbst. Menüs haben keinen Schatten: Kvantum zeichnet ihn nur
in durchscheinende Menüfenster (`composite=true`), das ist bewusst aus.

## Einstellungen, damit die Themes greifen

Alles in `packaging/themes/`, Zielpfade in `install.list`:

- `90_pinkstaros-theme.gschema.override` (`/usr/share/glib-2.0/schemas/`):
  `gtk-theme`, `icon-theme`, `cursor-theme`, `cursor-size`, `font-name`
  (Moritz Beat 10.5), `document-font-name`, `monospace-font-name`
  (Moritz Code 10.5), `color-scheme='prefer-dark'`, `accent-color='pink'`,
  `overlay-scrolling=false` (sichtbare Rollbalken wie im Kit), dazu
  `org.gnome.desktop.wm.preferences` (`button-layout`, `titlebar-font`).
  Gegen die Schemas von Debian 13 mit `glib-compile-schemas --strict`
  geprüft.
- `gtk-3.0/settings.ini`, `gtk-4.0/settings.ini` (`/etc/xdg/…`): dieselben
  Werte für Programme ohne dconf. Eigene Werte gehören nach
  `~/.config/gtk-{3,4}.0/settings.ini`.
- `Kvantum/kvantum.kvconfig` (`/etc/xdg/Kvantum/`): wählt das Theme.
- `user-gtk-4.0.css` (`/usr/share/pinkstaros/`): Vorlage für
  `~/.config/gtk-4.0/gtk.css` (libadwaita).
- `index.theme` des Themes nennt GTK-, Symbol- und Zeigerthema.

Ein Unit-Test prüft, dass diese Dateien dieselben Namen und Schriften
nennen wie die Tokens und dass `install.list` jede Datei aufführt.

## Aufgaben für Sitzung und Compositor

1. Beim Sitzungsstart `/usr/share/pinkstaros/user-gtk-4.0.css` nach
   `~/.config/gtk-4.0/gtk.css` kopieren, aber nur, wenn dort noch keine
   Datei liegt (nie überschreiben).
2. `QT_QPA_PLATFORMTHEME=gtk3`, `QT_STYLE_OVERRIDE=kvantum`, `XCURSOR_THEME`
   und `XCURSOR_SIZE` setzt `orbit-session` (`env.rs`), reicht sie an den
   systemd-Benutzer-Manager und D-Bus weiter und nimmt sie beim Abmelden aus
   dem Benutzer-Manager zurück. In `/usr/lib/environment.d` stehen sie nicht,
   sonst bekämen auch GNOME und KDE sie. D-Bus kann Variablen nur setzen,
   nicht löschen: Läuft der Sitzungsbus weiter, behält er sie.
3. XWayland-Programme lesen GTK-Einstellungen über XSETTINGS (Manager-
   Selektion `_XSETTINGS_S0` auf dem XWayland-Bildschirm). Ohne
   XSETTINGS-Dienst fallen sie auf `settings.ini` zurück, was mit den
   Dateien oben auch geht; ein Dienst sollte setzen:
   - `Net/ThemeName` = `PinkStarOS`
   - `Net/IconThemeName` = `PinkStarOS`
   - `Gtk/CursorThemeName` = `PinkStarOS`, `Gtk/CursorThemeSize` = 24
   - `Gtk/FontName` = `Moritz Beat 10.5`, `Gtk/MonospaceFontName` = `Moritz Code 10.5`
   - `Gtk/DecorationLayout` = `:minimize,maximize,close`
   - `Gtk/OverlayScrolling` = 0, `Gtk/EnableAnimations` = 1
   - `Xft/DPI` = 96 × 1024 × Skalierung, `Xft/Antialias` = 1,
     `Xft/Hinting` = 1, `Xft/HintStyle` = `hintslight`, `Xft/RGBA` = `none`
   - `Net/CursorBlink` = 1, `Net/EnableEventSounds` = 0
   Die Werte kommen aus gsettings (`org.gnome.desktop.interface`), damit
   Änderungen live ankommen.
4. Gefunden beim Test: Mit dem GLES-Renderer meldet der Compositor
   `zwp_linux_dmabuf_v1` in Version 6 und schickt im Feedback kein
   `main_device` (Smithay lässt es ab Version 6 weg). GTK 4.18
   (Debian 13) stürzt daran in `linux_dmabuf_tranche_done` ab; jedes
   GTK-4-Programm wäre betroffen. Abhilfe im Compositor: das Global in
   Version 5 anlegen oder warten, bis GTK das fehlende Ereignis abfängt.
   Mit Pixman (`--software`) tritt es nicht auf.
5. Ebenfalls beim Test gesehen: Menüs und Popover von XWayland-Programmen
   (override-redirect) erscheinen oben links statt am Menüeintrag.

## Geprüft

Im Headless-Modus des Compositors mit privatem `XDG_DATA_HOME`,
`XDG_CONFIG_HOME`, `XDG_CONFIG_DIRS`, Schemaverzeichnis und eigener
D-Bus-Sitzung (die Benutzerkonfiguration bleibt unberührt), Wayland und
XWayland, Skalierung 1 und 2:

- GTK 3.24.41 und GTK 4.14 (Entwicklungsrechner) sowie GTK 3.24 und 4.18,
  libadwaita 1.7, Qt 6.8 mit Kvantum 1.1.4 aus Debian 13 (Pakete entpackt
  und mit ihrem eigenen Loader gestartet); Qt 5.15 mit Kvantum 1.0.10.
- Programme: `gtk3-widget-factory`, `gtk4-builder-tool preview` mit
  Testseiten nach den Kit-Galerien, `adwaita-1-demo`, Qt-Beispiel
  `gallery` (Qt 5 und 6), `kvantumpreview`. Zustände über `xdotool` unter
  XWayland: Zeiger, Klick, Tastaturfokus, offene Menüs, Auswahl.
- Vergleichsbilder: `dist/themes/compare-controls.png`,
  `compare-lists.png`, `compare-menus.png`, `compare-libadwaita.png`,
  `desktop-gtk3-gtk4-qt6.png`, `qt5-kvantum.png`; Einzelaufnahmen unter
  `dist/themes/shots/`.

Nicht geprüft: echte Hardware-Ausgabe, Qt-Programme mit eigenen
Stylesheets, KDE-Programme (KColorScheme), Druckdialoge.
