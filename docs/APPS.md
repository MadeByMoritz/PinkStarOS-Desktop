# Programm-Kerne

Die kleinen Programme des Desktops (Systemmonitor, Rechner, Bildbetrachter)
und die Hintergrunddienste für Portale und polkit bestehen aus einem
UI-unabhängigen Kern in einer Bibliothek. Die Oberflächen kommen später über
das Widget-Kit und rufen nur die hier beschriebenen Schnittstellen auf.

## Systemmonitor (`pinkstar-sysmon`)

Zweck: Prozesse, CPU, Speicher, Datenträger, Netz und Sensoren aus den
stabilen Kernel-Schnittstellen `/proc` und `/sys`.

API:

- `Sampler::new()` bzw. `Sampler::with_roots(proc, sys)` für Fixture-Bäume.
  `sample()` oder `sample_sections(Sections)` liest einmal und liefert
  `&Snapshot`; Raten und Auslastung entstehen aus der Differenz zum vorigen
  Aufruf. Es gibt keinen Timer und zwischen zwei Aufrufen wird nichts
  gelesen. `Sections::PROCESSES` und `Sections::RESOURCES` decken die
  beiden üblichen Seiten ab; abgeschaltete Teile behalten ihren alten Wert.
- `Snapshot`: `cpu`, `cores`, `core_mhz`, `memory` (genutzt = gesamt minus
  `MemAvailable`), `load`, `uptime`, `processes` (nach PID sortiert),
  `disks` (statvfs über `/proc/self/mountinfo`, Pseudo-Dateisysteme,
  squashfs und Netzlaufwerke ausgefiltert, ein Eintrag pro Gerät),
  `disk_io` (ganze Geräte aus `/proc/diskstats`), `network`
  (`/proc/net/dev`), `sensors` (hwmon: Temperaturen mit Schwellen, Lüfter),
  `gpus` (nur `gpu_busy_percent` von amdgpu, die einzige stabile
  sysfs-Datei dafür; andere Treiber fehlen bewusst), `cost`.
- `Process`: PID, Eltern, Name, Kommandozeile, `program()`, Zustand, UID,
  Threads, nice, CPU-Anteil (100 = ein Kern), CPU-Zeit, RSS, I/O-Raten
  (`None` bei fremden Prozessen ohne Rechte), `group` aus der cgroup
  (`App { app_id }`, `Service`, `Session`, `Kernel`, `Other`).
- `view::sorted_indices`, `view::tree` (Baum in Anzeigereihenfolge, Treffer
  eines Filters samt Vorfahren), `view::groups` (Summen je App/Dienst),
  `view::Filter`, `view::SortSpec`.
- `AppResolver::new(&AppIndex)`: Prozess zu Name und Icon über die App-ID
  der systemd-Unit, sonst über `Exec`/`TryExec`, sonst über
  `StartupWMClass`.
- `control::send_signal(pid, Signal::{Terminate, Kill, Stop, Continue})`,
  `control::set_nice`, `control::nice`; Fehler `PermissionDenied`,
  `NoSuchProcess` mit verständlichem Text.
- `History<T>`: Ringpuffer fester Länge für Diagramme.
- `raise_fd_limit()`: hebt das weiche Limit offener Dateien an, damit alle
  Prozesse ihre Deskriptoren behalten können.

Effizienz: Die `stat`- und `io`-Dateien jedes Prozesses bleiben geöffnet und
werden pro Abtastung mit einem einzigen `pread` neu gelesen (der Kernel
erzeugt sie bei jedem Lesen ab Offset 0 neu). Der Deskriptor hängt am
Prozess, nicht an der PID; eine wiederverwendete PID wird über die
Startzeit erkannt. Wie viele Deskriptoren offen bleiben, richtet sich nach
dem weichen `RLIMIT_NOFILE`. `status`, `cmdline` und `cgroup` werden nur
bei neuen Prozessen oder nach `exec` (Namenswechsel) gelesen. Puffer,
Prozesseinträge und deren Zeichenketten werden wiederverwendet.

Was die Oberfläche tun muss: einen Timer (etwa 1 s) betreiben und
`sample_sections` mit den Teilen der sichtbaren Seite aufrufen, am besten
in einem Worker-Thread (der `Sampler` ist `Send`), weil manche
Sensortreiber langsam antworten; `AppResolver` einmal bauen und bei
Änderungen des App-Index neu; Spalten über `view` sortieren; Fehler von
`control` anzeigen.

Messwerte (Release, ThinkPad mit 8 Threads unter Last durch parallele
Builds, `cargo run --release -p pinkstar-sysmon --example sysmon-bench --
--spawn 260`): Prozessseite (CPU, Speicher, 515 Prozesse samt I/O) im
Median 3,3 ms Wand- und Thread-CPU-Zeit; CPU-Teil 0,2 ms, Speicher
0,04 ms, Datenträger 0,15 ms, Netz 0,08 ms. Sensoren: 17 Fühler 32 ms
Wandzeit bei 1,3 ms CPU-Zeit, die Wartezeit steckt in den Treibern
(Embedded Controller, ACPI); daher der Worker-Thread.

## Rechner (`pinkstar-calc`)

Zweck: Ausdrücke und Tastenfolgen auswerten, wissenschaftlich und im
Programmierer-Modus.

Zahlen: Grundrechenarten, ganzzahlige Potenzen, exakte Wurzeln und
Rundungen rechnen mit Brüchen aus großen Ganzzahlen (`num-bigint`; der
Bruchtyp ist eigener Code). Damit ist `0.1 + 0.2` genau `0.3` und
`1/3 · 3` genau `1`. Gleitkomma entsteht nur bei transzendenten Funktionen
und irrationalen Wurzeln; der Wert gilt danach als Näherung und wird auf
15 signifikante Stellen gerundet angezeigt. Bekannte Winkel sind exakt
(`sin 30° = 0,5`, `tan 45° = 1`, `asin 0,5 = 30°`), Rauschen unterhalb
der Genauigkeit des Arguments wird zu 0 (`sin π = 0`). Zähler und Nenner
sind auf 32 768 Bit begrenzt; darüber wird genähert oder „Ergebnis zu
groß“ gemeldet.

Syntax: `+ − × ÷ ^ mod`, Klammern (fehlende schließende am Ende werden
ergänzt), implizite Multiplikation (`2π`, `3(4+5)`), `!`, `²`, `³`, `√`,
`∛`, Konstanten `pi`/`π`, `e`, `ans`. Funktionen: `sqrt`, `cbrt`,
`root(x; n)`, `sin cos tan asin acos atan` (Grad, Bogenmaß, Gon),
`sinh cosh tanh`, `ln`, `log`/`lg`, `log(x; b)`, `log2`/`lb`, `exp`,
`abs`, `round(x[; n])`, `floor`, `ceil`, `trunc`, `frac`. Dezimalkomma und
Punkt werden beide akzeptiert, Argumente trennt deshalb `;`. Rangfolge:
`+ −` < `× ÷ mod` < Vorzeichen < `^` (rechtsassoziativ) < `! % ² ³`.

Prozent (Taschenrechner-Regel): `a + b%` = `a + a·b/100`, `a − b%`
entsprechend, `a × b%` = `a·b/100`, `a ÷ b%` = `a/(b/100)`, `b%` allein
= `b/100`.

Programmierer-Modus: Wortbreite 8, 16, 32, 64 Bit, mit oder ohne
Vorzeichen, Basis 2/8/10/16 (Präfixe `0x`, `0o`, `0b`, `0d`),
`+ − × ÷ %`/`mod`, `& | ^ ~`, `and or xor not nand nor`, `<< >>`,
`shl shr rol ror`. Überlauf läuft um wie in einem Register.

API:

- `Calculator`: `evaluate(text)`, `preview(text)`, `format(&Value)`,
  `set_mode(Mode::Scientific | Mode::Programmer(IntMode))`, `ans()`,
  `memory_add/subtract/store/recall/clear`, `history()`, `settings`
  (`AngleUnit`, `FormatOptions` mit Dezimaltrenner, Tausendertrennung,
  Stellenzahl, Grenzen der wissenschaftlichen Schreibweise).
- `Keypad`: `press(&mut Calculator, Key)`, `display()`, `formula()`,
  `preview()`, `error()`. Tasten erzeugen dieselben Tokens wie Text,
  Funktionen wirken sofort auf die Eingabe, `=` wiederholt die letzte
  Operation, eine Ziffer nach einem Ergebnis beginnt neu.
- `representations()`, `toggle_bit()` für die Bitanzeige,
  `format_fraction()` für eine Bruchansicht.
- Fehler `CalcError`: `DivisionByZero`, `Domain`, `Overflow`,
  `FactorialArgument`, `Syntax { position }`, `UnknownName`,
  `ArgumentCount`, `InvalidInteger`; englischer Text über `Display`, die
  Oberfläche übersetzt anhand der Variante.

Was die Oberfläche tun muss: Tasten auf `Key` abbilden (Tastatur und
Maus), `display`/`formula` zeichnen, einen Moduswechsel anbieten, Verlauf
und Speicheranzeige aus `Calculator` lesen, Fehlermeldungen übersetzen.

Messwerte: Alle Auswertungen in den Tests (auch `3248!`, `(1/3)^30000`,
100 000 öffnende Klammern) enden in Millisekunden; Schachtelung ist auf
200 Ebenen und Eingaben auf 2 000 Tokens begrenzt.

## Bildbetrachter (`pinkstar-imageview`)

Zweck: Bilder dekodieren, drehen, durch Ordner blättern und die Mathematik
für Zoom, Verschieben und Animationen, ohne Oberfläche.

API:

- `decode_file(path, &DecodeOptions)` bzw. `decode_bytes`: PNG, JPEG,
  GIF und WebP (auch animiert, `animate: true`), BMP, ICO, TIFF (Feature
  `tiff`, Standard an), SVG über resvg. Ergebnis `Decoded` mit `image`
  (RGBA, EXIF-Orientierung angewandt), `full_size` (100 % nach Drehung),
  `orientation`, `metadata`, `frames`. Erkennung am Inhalt, sonst an der
  Endung.
- Speichergrenze `Limits { max_bytes, max_dimension }` (Standard 512 MiB
  Pixel, 65 535 px): Der Kopf wird zuerst gelesen, zu große Bilder enden
  mit `ImageError::TooLarge` statt mit einer Allokation; dieselbe Grenze
  geht an die Decoder, damit gefälschte Köpfe nichts erreichen.
  Animationen über der Grenze zeigen das erste Bild.
- Zielgröße `target`: JPEG ab einem Viertel der Größe direkt per DCT auf
  1/4 oder 1/8 (`jpeg-decoder`), sonst wird nach dem Dekodieren mit
  Box-Filter halbiert und flächengemittelt verkleinert; SVG wird in der
  Zielgröße gerendert.
- `exif::parse`: eigener kleiner EXIF-Leser (Hersteller, Modell, Objektiv,
  Datum, Belichtung, Blende, ISO, Brennweite, Blitz, GPS, Orientierung),
  robust gegen kaputte Daten.
- `save_edit(path, Edit, allow_lossy)`: JPEG verlustfrei über das
  EXIF-Orientierungsfeld (ein fehlendes EXIF-Segment wird ergänzt), PNG,
  BMP, TIFF und WebP verlustfrei neu kodiert (16 Bit und ICC-Profil
  bleiben bei PNG), GIF und JPEG ohne Orientierungsfeld nur mit
  `allow_lossy`, sonst `ImageError::NeedsConfirmation(grund)`.
  Animationen, ICO und SVG werden nicht verändert. Atomisches Ersetzen,
  Dateirechte bleiben.
- `Folder::open(datei)`: Bilder des Ordners in natürlicher Sortierung
  (`NaturalKey` aus `pinkstar-files`), `next`/`previous` (wahlweise
  umlaufend), `neighbours(n)` für das Vorausladen, `refresh`,
  `remove_current`.
- `Loader::new(threads, cache_bytes)`: Worker mit LRU-Cache;
  `show(path, opts)` hat Vorrang und verwirft Wartendes, `preload(paths)`
  lädt Nachbarn; Ergebnisse als `Loaded` über `Events` (eventfd, wie
  `EventReceiver` in `pinkstar-system`).
- `Viewport`: `fit`, `fit_enlarge`, `actual_size`, `set_zoom_at` und
  `zoom_by` um den Mauspunkt, `zoom_in`/`zoom_out` in Stufen, `pan_by`,
  `resize`, `clamp`, Umrechnung Fenster ↔ Bild, `visible_rect`.
- `Mipmaps`: halbierte Stufen, `for_scale(zoom)` wählt die passende.
- `Player`: Animationszeit ohne eigenen Timer, `frame_at(now)` liefert
  Bild und Zeitpunkt des nächsten Wechsels; Pause, Fortsetzen, Springen,
  Wiederholungen.

Was die Oberfläche tun muss: `Events` in calloop einhängen, das Bild aus
der passenden Mipmap-Stufe zeichnen, für Animationen einen Timer auf
`next_change` stellen, Rückfragen zu `NeedsConfirmation` stellen und nach
`save_edit` den Cache mit `Loader::forget` leeren.

Messwerte (Release, gleicher Rechner, Last durch parallele Builds;
`cargo run --release -p pinkstar-imageview --example imageview-bench`,
erzeugte Testbilder mit Rauschen):

| Bild | Ziel | Zeit (CPU) | Pixel-Speicher |
|---|---|---|---|
| JPEG 6000 × 4000 (24 MP) | voll | 315 ms | 91 MiB |
| JPEG 24 MP | 1920 × 1080 | 440 ms | 6 MiB |
| JPEG 24 MP | 256 × 256 (DCT 1/8) | 145 ms | 0,2 MiB |
| PNG 3840 × 2160 | voll | 180 ms | 31 MiB |
| PNG 4K | 1920 × 1080 | 210 ms | 7 MiB |
| Mipmaps 24 MP (5 Stufen) | | 98 ms | +30 MiB |

Für die Ansicht in Fenstergröße lohnt das volle Dekodieren mit
anschließendem Halbieren; die DCT-Skalierung von `jpeg-decoder` lohnt erst
ab einem Viertel (Vorschaubilder, Filmstreifen).
