# Terminal-Kern (`pinkstar-term`)

Das Crate enthält alles, was das Terminal von PinkStarOS ohne Oberfläche
braucht. Die spätere Oberfläche zeichnet nur, was die Bibliothek beschreibt,
und reicht Tastatur, Maus und Größe weiter.

## Aufbau

| Modul | Aufgabe |
|---|---|
| `parser` | Escape-Zustandsmaschine nach dem DEC-Diagramm (VT500-Parser), UTF-8-Dekodierung, C1 als UTF-8, schnelle Pfade für Text und CSI-Parameter |
| `term` | Bildschirmzustand, alle Sequenzen, öffentliche API (`Terminal`) |
| `grid`, `row`, `cell` | Zeilenspeicher als Ringpuffer (Bildschirm und Scrollback in einer `VecDeque`), Reflow, Zellen |
| `selection`, `search` | Auswahl, Text-Export, Suche, URL-Erkennung |
| `keys`, `mouse` | Tastatur- und Mauskodierung als reine Funktionen |
| `damage` | Geänderte Zeilen und Spaltenbereiche seit der letzten Abfrage |
| `color` | Farbschema, 256-Farben-Palette, OSC-Farbangaben |
| `pty`, `session` | PTY, Kindprozess, Schreibpuffer mit Rückstau, Anbindung an die Ereignisschleife |

## Öffentliche API

- `Terminal::new(Config, Size)`, `feed(&[u8])`, `resize(Size)`.
- Zeichnen: `take_damage()` (`Damage::None`, `Full` oder Zeilen mit
  Spaltenbereich), `render_line(row, &mut Vec<RenderCell>)` mit aufgelösten
  Farben (invers, Auswahl, schwach, unsichtbar, Unterstreichfarbe),
  `view_row(row)` für Rohzellen, `cursor()` (Position, Form, Blinken, breit),
  `blink_visible(now)` und `next_blink_change(now)` statt eines Timers,
  `sync_deadline()` für Synchronized Output.
- Eingabe: `key_input(&KeyEvent)`, `mouse_input(&MouseEvent)` (false heißt:
  die Oberfläche wählt selbst aus), `paste(&str)`, `focus(bool)`,
  `clipboard_reply(..)`. Was an das Programm geht, liefert `take_output()`.
- Scrollen: `scroll_lines`, `scroll_pages`, `scroll_to_top/bottom`,
  `scroll_to_prompt` (OSC 133), `scroll_to_line`, `display_offset()`.
- Auswahl: `selection_start(row, col, kind)` (Zeichen, Wort, Zeile, Block),
  `selection_update`, `select_range`, `selection_clear`, `selection_text`,
  `is_selected`. Punkte sind absolut (Zeilennummer seit Start), deshalb bleibt
  die Auswahl beim Weiterlaufen der Ausgabe und beim Reflow am Text.
- Suche und Links: `search(text, ab, rückwärts, groß/klein)`, `url_at`,
  `hyperlink_at` (OSC 8), `activate_link`.
- Ereignisse über `take_events()`: Titel, Glocke, Zwischenablage schreiben und
  lesen, Arbeitsverzeichnis (OSC 7), Prompt-Marken (OSC 133), Farben
  geändert, Link öffnen, Kind beendet.
- `Session::spawn(Config, &PtyCommand, Size)` verbindet Terminal und PTY:
  `pty_fd()` lesbar → `on_readable()`, schreibbar solange `wants_write()` →
  `on_writable()`, `child_fd()` (pidfd) lesbar → `check_child()`. Die FDs
  hängt ein calloop-Client als `Generic`-Quelle ein; ein SIGCHLD-Handler ist
  nicht nötig.

## PTY

`openpt` mit `TIOCGPTPEER` (sonst `ptsname`) über rustix, Größe mit
`TIOCSWINSZ` samt Pixelgröße, `IUTF8` gesetzt. Das Kind läuft in eigener
Session (`setsid`) mit dem PTY als kontrollierendem Terminal (`TIOCSCTTY`),
`TERM=xterm-256color`, `COLORTERM=truecolor`. Ohne Programmangabe startet die
Login-Shell aus der Benutzerdatenbank (`getpwuid_r`), mit `-` vor `argv[0]`.
Der Master ist nicht blockierend; Eingaben landen in einem Puffer von höchstens
8 MiB, darüber hinaus wird Einfügen abgelehnt (`Backpressure`). Pro Lesen
werden höchstens 1 MiB verarbeitet, damit Zeichnen und Eingabe drankommen.
Beim Schließen bekommt die Prozessgruppe SIGHUP; ein kleiner Thread räumt das
Kind ab, damit keine Zombies bleiben (`hangup.rs`). Wer das Auflegen abfängt und
trotzdem weiterläuft, bekommt nach 3 Sekunden SIGTERM und nach weiteren 3
SIGKILL, auch im Vordergrund einer Shell. Wer es ignoriert (`nohup`), darf
bleiben. Komet wartet darauf, bevor es sich selbst beendet.

## Emulation

- C0, C1 (auch als UTF-8), ESC, CSI, OSC, DCS; SOS/PM/APC werden verschluckt.
- Cursor: CUU/CUD/CUF/CUB, CNL/CPL, CHA/HPA/HPR, VPA/VPR, CUP/HVP, CHT/CBT,
  Tabstopps (HTS, TBC), DECSC/DECRC, SCOSC/SCORC, Origin-Mode, Autowrap mit
  verzögertem Umbruch, Reverse-Wrap (45).
- Bearbeiten: ED/EL (auch selektiv mit DECSCA), ECH, ICH/DCH, IL/DL, REP,
  Einfüge-Modus, DECIC/DECDC, SU/SD, SL/SR, DECBI/DECFI, ISO-geschützte
  Bereiche (SPA/EPA), DECALN.
- Scrollbereiche: DECSTBM und DECSLRM mit DECLRMM (69). Nur Zeilen, die oben
  aus dem ganzen Bildschirm laufen, kommen in den Scrollback.
- Alternativer Bildschirm 47/1047/1048/1049 mit eigenem gespeicherten Cursor
  und eigenem Stapel für das kitty-Tastaturprotokoll.
- SGR: fett, schwach, kursiv, Unterstreichung einfach/doppelt/gewellt/
  gepunktet/gestrichelt (4:n, 21), Unterstreichfarbe (58/59), blinkend,
  invers, unsichtbar, durchgestrichen, Überstrich, 16/256/Truecolor in
  Semikolon- und Doppelpunktform.
- Zeichensätze G0-G3 mit SO/SI, SS2/SS3, LS2/LS3: ASCII, DEC Special
  Graphics, UK.
- Berichte: DA1 (`?62;22;52c`), DA2, DA3, DSR 5/6 (auch DEC-Form), DECRQM für
  ANSI- und DEC-Modi, DECRQSS (SGR, DECSTBM, DECSLRM, DECSCUSR, DECSCA,
  DECSCL), XTGETTCAP (TN, Co, RGB), XTVERSION, DECREQTPARM, XTWINOPS 14/16/18
  und Titelstapel 22/23, Farbschema-Abfrage 996.
- DECSCUSR (Block, Unterstrich, Balken, je blinkend oder fest), DECTCEM,
  DECSCNM, Blink-Modus 12.
- Bracketed Paste (Steuerzeichen im eingefügten Text werden entfernt, damit
  er die Klammer nicht schließen kann), Fokus-Ereignisse (1004), Synchronized
  Output (2026, höchstens 150 ms), Grapheme-Modus 2027 als fest gesetzt.
- Maus: X10 (9), 1000, 1002, 1003; Kodierung Standard, UTF-8 (1005), SGR
  (1006), urxvt (1015), SGR-Pixel (1016); Alternate Scroll (1007, Standard an).
- Tastatur: Cursor- und Keypad-Anwendungsmodus, LNM, DECBKM, modifyOtherKeys
  1 und 2 (`CSI > 4 ; n m`), kitty keyboard protocol mit allen Flags
  (eindeutig, Ereignistypen, alternative Tasten, alle Tasten, Text) und
  Push/Pop/Set/Query je Bildschirm. `Key::from_keysym` übersetzt xkb-Keysyms.
- OSC 0/2 Titel, 4/104 Palette, 10/11/12 und 110-112 Farben (auch Abfrage),
  7 Arbeitsverzeichnis, 8 Hyperlinks, 52 Zwischenablage (Lesen nur mit
  `allow_clipboard_read`, standardmäßig aus), 133 Prompt-Marken.
- DECCOLM (80/132 Spalten) ändert die Fenstergröße nicht, wie xterm ohne
  `allowColumnMode`; nur die Nebenwirkungen (Löschen, Ränder) finden statt.

## Unicode und Zellen

Breiten nach East Asian Width (`unicode-width`), Grapheme nach UAX #29
(`unicode-segmentation`): kombinierende Zeichen, ZWJ-Sequenzen, Hauttöne und
Flaggen landen in einer Zelle, VS16 macht ein schmales Symbol breit. Ein
schneller Vorabtest entscheidet für die meisten Schriften ohne die Tabellen.

Eine Zelle hat 16 Byte: Zeichen, zwei Farben, Attribute, Index in eine
Nebentabelle der Zeile. Dort liegen selten Gebrauchtes wie der Rest eines
Clusters (höchstens 64 Byte), die Unterstreichfarbe und der Hyperlink (als
geteiltes `Arc`); aufeinanderfolgende Zellen mit gleichem Stift teilen einen
Eintrag. Eine Zeile speichert nur Zellen bis zur letzten beschriebenen;
Löschen bis zum Zeilenende mit Standardfarben gibt Zellen frei, und eine neue
Zeile kostet weder Speicher noch Zeit.

## Scrollback

Bildschirm und Scrollback liegen in einem Ringpuffer. Volles Scrollen dreht
nur den Puffer; die älteste Zeile wird wiederverwendet. Grenzen:
`scrollback_lines` (Standard 10 000) und `scrollback_bytes` (Standard
256 MiB, gemessen an den belegten Puffern). Beim Ändern der Breite werden
umbrochene Zeilen zusammengeführt und neu umbrochen; breite Zeichen bleiben
ganz, Cursor, gespeicherter Cursor und Auswahl wandern mit dem Text. Der
alternative Bildschirm wird nur abgeschnitten oder aufgefüllt, sein Programm
zeichnet nach SIGWINCH neu.

## Robustheit

Keine Panik und kein unbegrenzter Speicher bei beliebigen Bytes: OSC höchstens
4 MiB (größere werden verworfen), DCS-Nutzdaten 4 KiB, 32 Parameter, Titel
4 KiB, Hyperlink 8 KiB, Titelstapel 16, kitty-Stapel 16, Cluster 64 Byte,
Antworten an das Programm höchstens 1 MiB. Tests mit deterministischem Zufall
(Rohbytes, grammatikbasierte Sequenzen, zerstückelte Eingabe in Stücken von
1 bis 7 Byte mit gleichem Ergebnis, feindliche Längen) prüfen das.

## Farbschema

Standard-Schema `Scheme::pinkstar()`; alle Werte lassen sich über `Config`
und zur Laufzeit per OSC ändern.

| Rolle | Farbe |
|---|---|
| Hintergrund | `#101015` |
| Vordergrund | `#E6E3EB` |
| Cursor, Akzent | `#FF3D81` |
| Text unter dem Block-Cursor | `#101015` |
| Auswahl (Hintergrund) | `#5C2340` |
| Suchtreffer | `#8A5A12` |
| 0 Schwarz / 8 Hellschwarz | `#1E1E26` / `#4C4B5A` |
| 1 Rot / 9 Hellrot | `#E8596E` / `#FF7D90` |
| 2 Grün / 10 Hellgrün | `#7DD3A0` / `#A3E8BE` |
| 3 Gelb / 11 Hellgelb | `#F0C674` / `#FFDB99` |
| 4 Blau / 12 Hellblau | `#6FA8F2` / `#98C2FF` |
| 5 Magenta / 13 Hellmagenta | `#C88CF0` / `#DDB0FF` |
| 6 Cyan / 14 Hellcyan | `#5ECFD6` / `#8DE6EB` |
| 7 Weiß / 15 Hellweiß | `#C8C5D0` / `#F5F3F8` |

Magenta ist bewusst violett gehalten, damit es nicht mit dem Pink des
Cursors verwechselt wird. Die Farben 16-255 folgen xterm (Würfel und Graustufen).

## Prüfung mit echten Programmen

`examples/headless_dump.rs` startet ein Programm im PTY, schickt Tasten,
Mausklicks oder Einfügungen und gibt den Bildschirm als Text aus
(`--log DATEI` schreibt die Rohausgabe mit). Beispiel:

```
cargo run --release -p pinkstar-term --example headless_dump -- \
  --size 80x24 'wait-for:~' 'type:ihallo<Esc>:wq<Enter>' -- vim datei.txt
```

Durchgespielt und unauffällig: vim (Öffnen, Schreiben, Suchen, Speichern,
Beenden, Syntaxfarben), htop (F6-Menü, Beenden), tmux (vertikal und
horizontal geteilt, Farben), less (Suche, Ende, Beenden), `ls --color`, mc
(Panels, Mausklick wechselt das Panel, F10), nano (Tippen mit Umlauten und
CJK, Strg+End, Suche, Mausklick mit `--mouse`, Speichern, Beenden), mzedit
(Erststart-Dialoge, Zwei-Spalten-Dateimanager, Kopieren auf die andere Seite,
Datei öffnen, Tippen, Auswahl mit Strg+A und Pfeilen, Kopieren mit OSC 52,
Einfügen, Suchen, Speichern, Schließen, Beenden), bash, zsh, fish, git mit
Pager, `apt-get install` mit Fortschrittsbalken. vttest: Cursorbewegung,
Bildschirmfunktionen, Zeichensätze, Berichte, VT102 Einfügen/Löschen,
ISO-6429-Cursor, REP, SD/SU/SL/SR, geschützte Bereiche (DECSCA, SPA), xterm
alternativer Bildschirm, VT420 DECBI/DECFI und Ränder. Die 132-Spalten-Seiten
erscheinen verschoben, weil DECCOLM die Größe nicht ändert.

Behobene Auffälligkeiten: DECREQTPARM fehlte (vttest wartete), REP wiederholte
auch nach einer anderen Sequenz (xterm nicht), SPA/EPA, SL/SR und DECBI/DECFI
fehlten.

## Messwerte

`examples/bench.rs` (200x50, 10 000 Zeilen Scrollback, Stücke zu 64 KiB,
CPU-Zeit des Threads, bester von drei Läufen). Gemessen auf einem Laptop mit
8 Threads, während parallel andere Builds liefen (Last 12-16); auf einem
freien Kern sind die Werte höher. callgrind zählt rund 21 Instruktionen pro
Byte für reine Textzeilen (davon etwa 8 für das Schreiben der Zelle und 4 im
Parser) und rund 50 für die gemischte Ausgabe, in der fast jedes Wort eine
eigene Farbsequenz trägt.

| Messung | Wert |
|---|---|
| Reine ASCII-Zeilen | 129-153 MiB/s |
| Gemischt (Text, Farben, UTF-8 mit CJK und Emoji, Neuzeichnen mit Cursorbewegung, Scrollbereiche) | 45-49 MiB/s |
| Speicher bei vollem Scrollback, Zeilen mit 93 Zeichen in 200 Spalten | 32 MiB |
| Speicher bei vollem Scrollback, gemischte Ausgabe | 21 MiB |
| Reflow von 10 050 Zeilen 200 → 120 → 200 Spalten | je etwa 40 ms |
| Suche ohne Treffer durch den ganzen Scrollback | etwa 80 ms |

Das Ziel von deutlich über 100 MiB/s erreicht reiner Text; gemischte Ausgabe
mit vielen Escape-Sequenzen und Nicht-ASCII-Zeichen liegt darunter.

## Schriften in Komet

Komet setzt das Raster ausschließlich in Moritz Code (eingebaut, die
Bedienelemente in Moritz Beat und Moritz Pulse aus dem Kit); fremde Schriften,
die das System bereitstellt, dienen nur als Ersatz für einzelne Zeichen, die
Moritz Code nicht enthält (Emoji, CJK und ähnliche Schriftsysteme), nie für
Zeichen, die es enthält. Fehlt ein Zeichen in allen Schriften, erscheint ein
Ersatzkästchen in seiner Zelle, ohne dass sich das Raster verschiebt.

## Nicht enthalten

- Regex-Suche (bräuchte ein großes Crate); die Suche ist Klartext, wahlweise
  ohne Groß-/Kleinschreibung.
- Sixel und andere Grafikprotokolle, doppelt hohe/breite Zeilen (DECDHL/
  DECDWL), DEC-Rechteckoperationen (DECCRA, DECFRA, DECERA), ENQ-Antwort.
