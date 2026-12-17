# Shell: Leiste, Startmenü, Benachrichtigungen, OSD

Das Crate `crates/orbit-shell` enthält die Shell des Desktops. Es baut
ausschließlich auf dem Widget-Kit `orbit-kit` auf und nutzt die
vorhandenen Bausteine: `orbit-ipc` (Fenster, Desktops, Aktionen),
`orbit-xdg` (Programme, Suche, Symbole, Starten), `orbit-system`
(Akku, Netzwerk, Lautstärke, Helligkeit, Bluetooth, Benachrichtigungen,
Tray), `orbit-settings` (Uhr, Animationen, Tastaturbelegungen,
Standardprogramme) und `orbit-auth` (Name und Profilbild).

Strg+Umschalt+Esc öffnet den Taskmanager oder holt das vorhandene Fenster nach vorn.

## Aufbau

| Schicht | Inhalt |
|---|---|
| `model` | Reine Logik ohne Widgets, vollständig mit Unit-Tests: Fensterliste und Desktop-Umschalter (`tasks`), Statussymbole (`status`), Startmenü mit Suche, Kategorien, Anheften und Tastaturauswahl (`start`), Uhr (`clock`), Monatskalender mit ISO-Kalenderwochen (`calendar`), Benachrichtigungsstapel mit Animation und Halten unter dem Zeiger (`stack`), Markup der Benachrichtigungen samt Zeilenumbruch (`markup`), OSD (`osd`), Befehle im Startmenü (`run`) |
| `ui` | Eigene Kit-Widgets: Leiste (`bar`), Startknopf (`orb`), Listenzeilen, Popup-Rahmen und Kalender (`rows`), Startmenü (`start`), Benachrichtigungskarten und OSD (`notify`) |
| `panel`, `notifyd`, `run` | Steuerung: verbinden Modelle, Widgets und Dienste |
| `backend` | Alles, was nach außen wirkt (Compositor-Aktionen, Systemdienste, Programme starten, Ausschalten), läuft über das Trait `Backend`. Tests und Vorschau nutzen einen Recorder, der nur mitschreibt |
| `surface`, `headless` | Die Steuerung besitzt keine Fenster. Ein Host stellt pro Fläche eine Kit-`App` bereit: unter Wayland eine layer-shell-Fläche, ohne Display-Server der `Headless`-Host, der die Flächen wie ein Compositor übereinanderlegt |
| `bridge` | Privates Zeilenprotokoll (JSON) zwischen Leiste und `orbit-notifyd` für Glocke, Verlauf und Nicht stören |

## Flächen

| Fläche | Prozess | Lage |
|---|---|---|
| Leiste | `orbit-panel` | unten über die ganze Breite, 46 px hoch, davon 40 px Leiste als exklusive Zone; der runde Startknopf (46 px) ragt 6 px über die Leiste |
| Status-Popups, Fenstermenü, Tray-Menüs | `orbit-panel` | Popups der Leiste, über dem jeweiligen Symbol |
| Startmenü | `orbit-panel` | zentriert über dem Startknopf, nimmt die Tastatur |
| Abmelde-Dialog | `orbit-panel` | Bildschirmmitte |
| Benachrichtigungen | `orbit-notifyd` | oben rechts, Höhe folgt dem Stapel |
| OSD | `orbit-notifyd` | unten mittig über der Leiste |

## Verhalten

- Startmenü: öffnet auf `start-menu-toggle` (Super allein), Klick auf den
  Startknopf und beim ersten Tastendruck im Suchfeld der Leiste. Links
  Angeheftet, Zuletzt benutzt, Alle Programme nach Kategorien (auf- und
  zuklappbar, alphabetisch); rechts Orte, Einstellungen (Programm mit den
  Kategorien `Settings` und `DesktopSettings`), Dateimanager, Terminal;
  unten Sperren, Abmelden, Neu starten, Herunterfahren. Abmelden, Neustart
  und Herunterfahren fragen nach. Tippen sucht sofort (Rangfolge aus
  `orbit-xdg`, Zuletzt-benutzt-Bonus), Pfeile, Tab, Pos1/Ende wählen,
  Enter startet, Esc leert erst die Suche und schließt dann. Ohne Treffer
  startet Enter den Text als Befehl, wenn es das Programm gibt. Rechtsklick oder Menütaste:
  Starten, Anheften/Lösen, Aktionen der Desktop-Datei. Angeheftet wird in
  `~/.config/pinkstaros/start-menu.toml`; beim ersten Start sind ein
  Browser, ein Texteditor, eine Textverarbeitung und ein Mailprogramm
  angeheftet, sofern installiert (gefunden über ihre Kategorien).
- Öffnen fühlt sich sofort an: Der Programmindex wird beim Start geladen,
  alle Programmsymbole werden dabei aufgelöst und zwischengespeichert;
  Öffnen baut nur Zeilen aus dem Speicher. Die Zeit vom Signal bis zum
  fertigen ersten Bild wird gemessen (`Panel::last_open`).
- Fensterliste: Symbol und Titel je Fenster des aktiven Desktops, aktives
  Fenster eingedrückt mit pinker Linie, minimierte gedimmt, dringende
  pulsieren viermal pink und bleiben dann rosa getönt. Klick aktiviert
  bzw. minimiert das aktive, Mittelklick schließt, Rechtsklick öffnet das
  Fenstermenü (auf Desktop verschieben, schwebend, immer im Vordergrund,
  minimieren, maximieren, schließen). Bei Platzmangel schrumpfen die
  Einträge gleichmäßig, unter 88 px bleibt nur das Symbol, danach kommt ein
  Überlaufknopf mit Menü.
- Statussymbole: fehlt ein Dienst oder Gerät, verschwindet das Symbol.
  Netzwerkgeräte, die NetworkManager nicht verwaltet, zählen trotzdem als
  verbunden, wenn sie Adresse und Gateway haben. Mausrad über dem
  Lautsprecher ändert die Lautstärke in 5-%-Schritten, Mittelklick schaltet
  stumm.
- Symbole anderer Programme stehen hinter dem Pfeil. Ziehen legt sie in die
  Leiste oder zurück; die Auswahl steht unter `[panel] tray` in `desktop.toml`.
  Verlangt ein Programm Aufmerksamkeit, steht sein Symbol so lange in der
  Leiste. Ohne versteckte Symbole gibt es keinen Pfeil.
- Warnungen (`model/warn.rs`): Akku fast leer und gleich leer (Stufen von
  UPower), Akkus von Geräten, wenig Platz auf `/` oder im persönlichen
  Ordner (unter 5 % und 5 GiB, alle zehn Minuten geprüft). Jede Stufe
  meldet sich einmal; am Netzteil verschwindet die Meldung.
- Uhr: Format aus `[panel]` (24 h, Sekunden, Datum). Ein Zeitgeber auf die
  nächste volle Minute, mit Sekundenanzeige auf die nächste Sekunde; sonst
  keine Weckrufe.
- Benachrichtigungen: Karten mit Symbol oder Bild, App, Zeit, Titel, Text
  mit Markup (fett, kursiv als normal, unterstrichen, Links, Bilder als
  Alternativtext), Aktionsknöpfen und Schließen-Knopf. Kritische bleiben
  stehen und haben eine pinke Kante. Ein- und Ausblenden schiebt die Karte
  von rechts (160 ms), darunterliegende rücken weich nach. Eine Karte unter
  dem Zeiger bleibt, auch wenn der Server sie schon in den Verlauf gelegt
  hat, und geht 1,2 s nach dem Verlassen.
- OSD: Lautstärke, Stumm, Mikrofon, Helligkeit aus den Snapshot-Änderungen
  von `orbit-system` (der erste Snapshot nach dem Start zeigt nichts),
  Tastaturbelegung und Feststelltaste aus Compositor-Ereignissen
  (`emit caps-lock-on`, `emit caps-lock-off`,
  `emit keyboard-layout:<name>`). Blendet nach 1,5 s in 160 ms aus.
  Ändert die Leiste selbst die Lautstärke, bleibt das OSD kurz still.
- Auf ein Display übertragen (Ereignis `cast-menu`, Standard `Super+K`):
  Bildschirm, Fenster oder „Als zweiter Bildschirm“ wählen, mit oder ohne Ton,
  Display anklicken. Google Cast und Miracast.

## Vorschau und Prüfung

`cargo run --release -p orbit-shell --example preview -- dist/shell`
rendert alle Ansichten mit den Daten des Rechners (Programme,
Zuletzt-benutzt, Benutzer, Akku, Netzwerk, Audio, Helligkeit, Uhr,
Hintergrund, mit `ORBIT_SOCKET` die Fenster eines laufenden Compositors)
in 1x und 1.5x bei 1280 × 800 logischen Pixeln und spielt dabei Klicks,
Tippen, Pfeiltasten und Zeigerbewegungen durch. Bilder mit `-demo` zeigen
Teile, für die dieser Rechner keine Daten hat (Bluetooth, WLAN unter
NetworkManager, Benachrichtigungen, Tray). Schreibzugriffe (Zuletzt
benutzt, Anheften, Verlauf) gehen in ein Wegwerfverzeichnis, alle Aktionen
in einen Recorder.

Tests: `cargo test -p orbit-shell` (Modelle, Markup, Protokoll und die
Leiste headless mit simulierten Eingaben in `tests/panel.rs`).
