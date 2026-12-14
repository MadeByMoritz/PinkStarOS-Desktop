# Architektur und Designsprache

Dieses Dokument legt fest, wie der Desktop von PinkStarOS aufgebaut ist, welche
Bibliotheken er nutzt und wie er aussieht. Es gilt für alle Crates im Repo.

## Prozesse

| Prozess | Aufgabe |
|---|---|
| `pinkstar-comp` | Wayland-Compositor: Ausgabe, Eingabe, Fensterverwaltung (Kacheln), Server-Dekorationen, Hintergrund, IPC-Server |
| Shell-Prozesse | Leiste, Startmenü, Benachrichtigungen, Sperrbildschirm. Jeder ist ein eigener Wayland-Client über `wlr-layer-shell`, damit ein Absturz der Shell nie den Compositor mitreißt |
| `pinkstarctl` | Kommandozeile für den IPC-Socket: Zustand abfragen, Aktionen auslösen, Ereignisse mitlesen, Screenshots |

Der Compositor ist der einzige Prozess mit Zugriff auf DRM und Eingabegeräte.
Den Zugang zum Seat vermittelt libseat (seatd oder logind). Alle anderen
Prozesse laufen als gewöhnliche Clients.

## Crates im Repo

| Crate | Inhalt |
|---|---|
| `crates/pinkstar-comp` | Compositor (Binärdatei `pinkstar-comp`) |
| `crates/pinkstar-kit` | Gemeinsames Widget-Kit: Farben, Maße, Schriften, Text, plastische Grundformen (Verläufe, Bevel, Knöpfe, Titelleisten). Wird von allen Shell-Prozessen und später auch vom Compositor für die Dekorationen genutzt, damit alles gleich aussieht |
| `crates/pinkstar-ipc` | IPC-Protokoll (Typen für Anfragen, Antworten, Ereignisse, Aktionen) und die Binärdatei `pinkstarctl` |

## IPC

- Socket: `$XDG_RUNTIME_DIR/pinkstaros/comp.sock` (Unix-Stream-Socket, nur für
  den eigenen Benutzer lesbar). Mit `PINKSTAR_SOCKET` lässt sich ein anderer Pfad
  setzen, etwa für Test-Instanzen.
- Format: zeilenweises JSON, eine Nachricht pro Zeile, UTF-8.
- Anfrage: `{"cmd":"state"}`, `{"cmd":"action","action":"focus left"}`,
  `{"cmd":"screenshot","path":"/tmp/a.png"}`, `{"cmd":"subscribe"}`,
  `{"cmd":"reload"}`, `{"cmd":"quit"}`.
- Antwort: `{"ok":true,"data":...}` oder `{"ok":false,"error":"..."}`.
- Ereignisse nach `subscribe`: `{"event":"focus",...}`, `{"event":"desktop",...}`,
  `{"event":"window-opened",...}`, `{"event":"window-closed",...}`,
  `{"event":"config-reloaded",...}`, `{"event":"custom","name":"..."}`.
- Aktionen sind dieselben Zeichenketten wie in der Tastenbelegung der Config
  (`desktop 3`, `move-to-desktop 2`, `focus left`, `spawn foot`, ...). Ein Parser
  im Crate `pinkstar-ipc` wird von Compositor und `pinkstarctl` geteilt.
- Ein langsamer oder kaputter IPC-Client wird getrennt, sobald sein
  Sendepuffer 1 MiB übersteigt oder er ungültige Daten schickt. Er blockiert
  den Compositor nie.

## Konfiguration

- Ort: `~/.config/pinkstaros/*.toml` (genauer `$XDG_CONFIG_HOME/pinkstaros`).
  Der Compositor liest `compositor.toml`.
- Jede Datei hat ein Feld `version`. Fehlt es, gilt die Datei als Version 0 und
  wird beim Laden schrittweise auf die aktuelle Version migriert. Die Datei
  selbst wird dabei nicht umgeschrieben, nur eine Warnung ins Log geschrieben.
- Fehlerfall: Ist die Datei kaputt, gelten die Standardwerte und es erscheint
  eine Warnung im Log. Jeder Abschnitt wird einzeln gelesen: Ein Fehler in
  `[input]` lässt `[keys]` unberührt. Ein schwarzer Bildschirm wegen einer
  Config ist ausgeschlossen.
- Änderungen werden live übernommen (inotify auf das Config-Verzeichnis).

## Compositor-Aufbau

| Modul | Aufgabe |
|---|---|
| `layout` | Kachel-Logik ohne Abhängigkeit zu Smithay: Binärbaum pro Desktop und Ausgabe, schwebende Ebene, Vollbild, Maximieren, Minimieren, Fokus und Verschieben in vier Richtungen, Trennlinien für Maus-Resize. Vollständig mit Unit-Tests abgedeckt |
| `config` | Laden, Migration, Standardwerte, Tastenbelegung |
| `state` | Zentraler Zustand und die Smithay-Handler aller Protokolle |
| `input` | Tastatur, Maus, Touchpad, Tastenkürzel, VT-Wechsel |
| `render` | Zusammenstellen der Render-Elemente pro Ausgabe |
| `deco` | Zeichnen der Fensterrahmen (Farben, Maße, Verläufe, Titelzeile) direkt auf tiny-skia und cosmic-text; Farben und Maße nur in `deco::theme` |
| `decoration` | Server-Dekoration: gecachte Titelleisten und Rahmen, Trefferprüfung der Knöpfe |
| `background` | Hintergrundbild oder Verlauf, einmal pro Ausgabegröße skaliert |
| `cursor` | Xcursor-Themen und eingebauter Pfeil |
| `ipc` | Socket-Server |
| `backend::udev` | DRM/KMS mit GBM, GLES oder Pixman als Ersatz, libseat, libinput, Hotplug |
| `backend::headless` | Offscreen-Ausgabe für Tests und Screenshots ohne Bildschirm |

Gezeichnet wird nur, wenn sich etwas geändert hat: Jede Ausgabe hat einen
Zustand (ruhend, angefordert, wartet auf VBlank). Im Stillstand gibt es weder
Renderdurchläufe noch Timer. Die Schadensberechnung übernimmt Smithays
`OutputDamageTracker` bzw. `DrmCompositor`.

Ein fremder Client darf den Compositor nie zum Absturz bringen: Laufzeitpfade
enthalten kein `unwrap`/`expect`, Protokollfehler beenden den Client, nicht den
Compositor.

## Offene Punkte

- Zusammenführung mit `pinkstar-kit`: Der Compositor zeichnet seine Rahmen
  vorerst mit dem eigenen Modul `deco`, damit sein Build nicht vom
  Zwischenstand des Widget-Kits abhängt. In einem eigenen späteren Schritt
  wird `deco::theme` auf die Theme-Quelle des Kits umgestellt und die
  doppelten Zeichenhilfen entfallen.

## Crate-Wahl

Wenige, gut gepflegte Crates. Alle Versionen sind exakt gepinnt.

| Crate | Version | Lizenz | Wofür | Warum |
|---|---|---|---|---|
| smithay | git `66ded2f` (nach 0.7.0) | MIT | Compositor-Bausteine | Einzige ausgereifte Rust-Bibliothek für Wayland-Compositoren. Der Git-Stand enthält gegenüber 0.7.0 (Juni 2025) viele Korrekturen, unter anderem an wl_shm und DRM |
| smithay-drm-extras | git `66ded2f` | MIT | Connector-Hotplug-Erkennung | Teil von Smithay, spart eigenen Connector-Abgleich |
| calloop | 0.14 (über Smithay) | MIT | Ereignisschleife | Von Smithay vorgegeben |
| tiny-skia | 0.12.0 | BSD-3-Clause | 2D-Zeichnen (Dekorationen, Widgets) | Reines Rust, schnell, Antialiasing, Verläufe |
| cosmic-text | 0.19.0 | MIT OR Apache-2.0 | Textsatz und Rasterung | Shaping, Bidi, Zeilenumbruch, reines Rust |
| resvg / usvg | 0.51.0 | Apache-2.0 OR MIT | SVG-Symbole | Ab dieser Version nicht mehr MPL; kommt mit der Shell (Meilenstein 3) |
| smithay-client-toolkit | 0.21.1 | MIT | Shell-Clients | Kommt mit der Shell |
| zbus | 6.6.0 | MIT | D-Bus | Kommt mit der Shell (Benachrichtigungen, Energie) |
| serde, serde_json | 1.0.230, 1.0.157 | MIT OR Apache-2.0 | IPC und Config | Standard |
| toml | 1.2.3 | MIT OR Apache-2.0 | Config | Standard |
| tracing, tracing-subscriber, tracing-journald | 0.1.45, 0.3.24, 0.3.2 | MIT | Logs | Journal unter systemd, sonst stderr |
| image | 0.25.10 | MIT OR Apache-2.0 | Hintergrundbilder (JPEG, PNG) | Nur Decoder, keine weiteren Formate |
| png | 0.18.1 | MIT OR Apache-2.0 | Screenshots | Klein, reines Rust |
| xcursor | 0.3.12 | MIT | Cursor-Themen | Liest Xcursor-Dateien, reines Rust |
| rustix | 1.1.6 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | inotify, Prozesse | Ohnehin über Smithay im Baum |

Erlaubt sind nur MIT, Apache-2.0, BSD, ISC, Zlib, MPL-2.0 und Unicode-Lizenzen.
`cargo deny check` prüft das in der CI. Die Liste aller Lizenzen erzeugt
`cargo about generate about.hbs > THIRD-PARTY-LICENSES`.

## Designsprache

Frühe 2000er, plastisch: Verläufe, Glanzlinien, abgesetzte Kanten. Die
Oberfläche ist überwiegend schwarz-weiß und dunkel, Pink ist nur Akzent
(Fokuslinie, Schließen-Knopf unter dem Zeiger, Stern im Logo). Alles liegt auf
einem Raster von 4 px. Im Compositor stehen die Werte als Konstanten in
`deco::theme` (siehe Offene Punkte).

### Farben

Markenfarben aus `branding/logos/10-brand/farben.css` von PinkStarOS und die
daraus abgeleiteten Grautöne:

| Name | Wert | Einsatz |
|---|---|---|
| Pink | `#FF3D81` | Akzent: 2 px Fokuslinie unter der aktiven Titelleiste, Schließen-Knopf bei Hover |
| Pink hell | `#FFC4D3` | Glanz pinker Flächen, für Shell-Akzente reserviert |
| Pink dunkel | `#C13A5C` | Schattenseite des pinken Schließen-Knopfs |
| Wein | `#7A1535` | Kontur des pinken Schließen-Knopfs |
| Nacht | `#3A0818` | dunkler Markenton, für Shell-Akzente reserviert |
| Tinte | `#0B0B0F` | Ende des Titelleisten-Verlaufs, Konturen, Symbole auf Glas |
| Graphit hell | `#4A4A56` | Lichtkante im aktiven Rahmen |
| Graphit | `#3A3A44` | Anfang des Titelleisten-Verlaufs, Ende des Hintergrund-Verlaufs |
| Graphit dunkel | `#1C1C22` | Mitte des Titelleisten-Verlaufs |
| Grau | `#6E6E7E` | inaktive Titelleiste und Rahmen |
| Hellgrau | `#C4C4D2` | Titeltext inaktiv, Glasknöpfe (Mitte) |
| Weiß | `#FFFFFF` | Titeltext aktiv, Glanz |

### Maße

| Element | Maß |
|---|---|
| Raster | 4 px |
| Titelleiste | 28 px hoch, davon 2 px pinke Akzentlinie unten (aktiv) |
| Fensterrahmen | 4 px (links, rechts, unten) |
| Ecken | oben 6 px gerundet, unten eckig |
| Knöpfe in der Titelleiste | 20 × 20 px, Abstand 4 px, rechter Rand 4 px |
| Leiste unten (Shell) | 36 px |
| Lücken zwischen Kacheln | 8 px, ebenso zum Bildschirmrand; darunter liegt eine dunkle Fläche (Tinte, 90 %), damit die Fugen ruhig und gleichmäßig wirken |
| App-Symbol in der Titelleiste | 16 px, 8 px vom linken Rand, 6 px Abstand zum Titel |
| Animationen | 120 bis 200 ms, ease-out |

### Titelleiste

- Aktiv: dunkler Graphit-Verlauf `#3A3A44` → `#1C1C22` (50 %) → `#0B0B0F`,
  obere Hälfte mit leichtem weißem Schimmer, oben 1 px Glanzlinie (Weiß, 43 %
  Deckkraft), Kontur 1 px Tinte, unten 2 px pinke Akzentlinie `#FF3D81`.
- Inaktiv: flacheres mittleres Grau `#80808E` → `#6E6E7E` → `#5C5C6A`, Kontur
  Graphit hell, kein Pink.
- Titel: Moritz Beat SemiBold, 10 pt (13 px bei Scale 1), aktiv Weiß mit 1 px
  Schatten in Tinte, inaktiv Hellgrau. Links ausgerichtet mit 8 px Einzug, bei
  Platzmangel mit „…“ gekürzt. Links davor das App-Symbol aus dem Icon-Thema
  PinkStarOS (Name aus der Desktop-Datei der App, sonst eine passende
  Kategorie wie `utilities-terminal`, sonst `applications-other`).

### Rahmen

4 px Bevel, dunkel: außen 1 px Kontur, dann 1 px Lichtkante, 1 px Fläche,
innen 1 px Schattenkante; rechts und unten gespiegelt, damit der Inhalt
eingelassen wirkt. Aktiv: Tinte, `#4A4A56`, `#2A2A32`, Tinte. Inaktiv:
`#4A4A56`, `#9A9AA8`, `#6E6E7E`, `#50505C`.

### Knöpfe

20 × 20 px, 4 px gerundet, plastische Glasknöpfe: Verlauf Weiß-Grau
`#F4F4F8` → `#C4C4D2` → `#8A8A98`, obere Hälfte mit weißem Glanz
(51 % → 12 %), Kontur 1 px Tinte, Symbole in Tinte mit hellem Schatten.
Unter dem Zeiger heller. Der Schließen-Knopf wird bei Hover und Druck pink
(`#FF8FB3` → `#FF3D81` → `#C13A5C`, Kontur Wein, Symbol Weiß). Gedrückt
kehrt sich der Verlauf um. Inaktive Fenster: flachere graue Knöpfe.

### Zeiger

Standard ist das Xcursor-Thema PinkStarOS (überschreibbar mit `XCURSOR_THEME`
oder in der Config). Fehlt es, zeichnet der Compositor einen eingebauten
Pfeil: weißes Glas (Weiß → Hellgrau) mit Kontur in Tinte.

### Schrift

| Zweck | Schrift |
|---|---|
| Oberfläche | Moritz Beat Regular, 10 pt |
| Fenstertitel | Moritz Beat SemiBold, 10 pt |
| Überschriften | Moritz Pulse |
| Terminal, Code | Moritz Code |

Die Oberfläche nutzt ausschließlich diese Schriften. Sie stehen unter der
MOL 1.0 und liegen mit der fontconfig-Datei `60-moritz-fonts.conf` in
`assets/fonts/`. Der Compositor bettet Moritz Beat für die Fenstertitel ein;
Clients finden die Schriften über fontconfig (in der Entwicklung installieren
`dev/show.sh` und `dev/shot.sh` sie nach `~/.local/share/fonts/pinkstaros`).

### Hintergrund

Ein Bild aus der Config oder zufällig aus einem Ordner (Standard
`/usr/share/backgrounds/pinkstaros`), auf die Ausgabe zugeschnitten. Ohne Bild:
vertikaler Verlauf Schwarz → Graphit (`#0B0B0F` → `#3A3A44`).
