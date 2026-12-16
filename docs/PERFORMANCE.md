# Messwerte

Gemessen am 15.12.2026 auf einem Laptop mit Intel UHD Graphics (CML GT2,
integrierte GPU), 8 Kernen, 7 GB RAM, eingebautem Bildschirm 1920 × 1080 bei
60 Hz. Release-Build (Commit des Messtags), Renderer GLES, Compositor auf
VT 7 über seatd, drei geöffnete foot-Fenster, Hintergrundbild 3840 × 2160 JPEG.

| Messgröße | vorher (14.12.) | nachher (15.12.) | Methode |
|---|---|---|---|
| Start bis erstes Frame | 3,2 s (3,9 s mit XWayland) | 0,31 bis 0,38 s | Log `first frame presented elapsed_ms` |
| Start bis Socket bereit | 2,8 s | 0,34 s | Log `compositor running startup_ms` |
| Speicher (RSS) im Leerlauf | 126 bis 134 MiB | 143 bis 145 MiB | `VmRSS` aus `/proc/PID/status` |
| CPU im Leerlauf (30 s) | 0,00 % | 0,00 % (0 Ticks) | `utime+stime` aus `/proc/PID/stat` |
| Kontextwechsel im Leerlauf (30 s) | 0 | 0 | `/proc/PID/status` |
| Verpasste VBlanks beim Öffnen (Super+Enter) | Fenster blieb unsichtbar bis zur nächsten Mausbewegung | 0 in 4 von 4 Öffnungen | Log `frame burst` (`RUST_LOG=pinkstar_comp=debug`) |
| Verpasste VBlanks beim Schließen, Desktop-Wechsel, Kacheln an/aus | nicht gemessen | 0 | wie oben |
| Renderzeit pro Frame während Animationen | bis 265 ms (erstes Frame wartete auf das Hintergrundbild) | 1,7 bis 4 ms im Mittel, höchstens 10 ms | wie oben |
| Headless: Start bis Socket bereit | 22 ms | 22 ms | `--headless` |

Messskript: `dev/measure.sh` (nach `dev/show.sh`). Gemessen wird erst, wenn
alle Animationen abgeschlossen sind; während einer Animation (höchstens
200 ms) zeichnet der Compositor mit der Bildwiederholrate.

XWayland läuft als eigener Prozess und ist im RSS des Compositors nicht
enthalten.

## Was die Startzeit gesenkt hat

| Ursache vorher | Dauer | Änderung |
|---|---|---|
| Erzwungene Abfrage aller Anschlüsse (DDC auf HDMI/DP) | 1,8 s | Zustand aus dem Kernel-Cache übernehmen; neue Anschlüsse kommen über udev-Ereignisse, nach denen der Kernel selbst geprüft hat |
| Modeset mit vorherigem Abschalten aller Anschlüsse | 0,3 s | Anschlüsse nicht abschalten, den Modus der Konsole übernehmen |
| Erstes Frame wartete auf das dekodierte Hintergrundbild | bis 0,27 s | Verlauf sofort, Bild wird in Worker-Threads dekodiert und skaliert und dann eingeblendet |
| XWayland-Start parallel zum ersten Frame | 0,7 s | XWayland startet direkt nach dem ersten Frame |

Übrig bleiben vor allem die EGL/GLES-Initialisierung von Mesa (etwa 0,2 s)
und das erste Frame.

## Was das Öffnen unsichtbar machte

Die Öffnen-Animation beginnt mit fast durchsichtigem Fenster. Ergab ein
Animationsschritt keinen Schaden (Damage), blieb die Ausgabe stehen, bis die
nächste Eingabe ein neues Frame anforderte. Jetzt treiben laufende
Animationen die Frames selbst weiter, auch über Schritte ohne Schaden.
Fenster werden außerdem erst mit ihrem ersten Buffer gezeichnet (vorher
blitzte ein leerer Rahmen auf), und Overlay-Planes werden nicht mehr
ausprobiert, weil ihre Atomic-Testcommits beim Öffnen mehrere Millisekunden
kosteten. Zwei Headless-Integrationstests (`tests/headless.rs`) prüfen, dass
ein Fenster und reine Inhaltsänderungen ohne jede Eingabe auf dem Bildschirm
ankommen.

## Speicher

Der Anstieg gegenüber dem Vortag kommt von den Titelleisten-Teilen auf
Vorrat (breiter linker Teil, damit ein Resize nicht neu zeichnen muss) und
den Worker-Puffern des Hintergrunds. Etwa die Hälfte des RSS entfällt auf den Mesa-Treiber und die GPU-Puffer
(Swapchain, Texturen). Das dekodierte 4K-Bild (33 MiB) wird nach dem
Zuschneiden auf die Ausgabe sofort freigegeben.

## Hintergrund: ein Puffer pro Ausgabe (pinkstar-settings)

Gemessen am 15.12.2026 headless mit Pixman (`--headless --software`, ohne
Clients, `VmRSS` und `VmHWM` aus `/proc/PID/status` 5 s nach dem Start,
Median aus fünf Läufen), Release-Build, Bilder aus `assets/backgrounds`.
„Vorher“ ist `origin/main` mit `5eb7487`, „nachher“ die Rotation aus
`pinkstar-settings`.

| Ausgaben | RSS vorher | RSS nachher | Spitze vorher | Spitze nachher |
|---|---|---|---|---|
| 1 × 1920 × 1080 | 77 bis 87 MiB | 48 MiB | 119 bis 160 MiB | 110 MiB |
| 2 × 1920 × 1080 | 109 MiB | 74 MiB | 267 MiB | 153 MiB |

Vorher blieb das dekodierte Quellbild (4K, 33 MiB RGBA) im Speicher, damit
neue Ausgaben ohne erneutes Dekodieren bedient werden konnten, und jede
Ausgabe skalierte in einem eigenen Thread mit eigener Kopie. Jetzt dekodiert
ein einziger Worker-Thread als RGB (24 MiB statt 33 MiB), schneidet ohne
Zwischenkopie zu, bedient alle in einem Schwung angeforderten Ausgaben mit
derselben Dekodierung und gibt das Quellbild danach frei; pro Ausgabe bleibt
nur der skalierte Puffer. Zusätzlich gibt `malloc_trim` nach jedem Schwung
den Heap zurück: Das Freigeben des großen Bildes hebt die dynamische
mmap-Schwelle von glibc an, sodass die Skalierpuffer sonst im Heap liegen
blieben (6 MiB). Ein neu dekodiertes Bild braucht eine neue Dekodierung (etwa
0,2 s im Worker, ohne den Compositor zu blockieren). Verlauf und Farbe
werden in halber Ausgabegröße erzeugt (2 MiB bei 1920 × 1080). Das
Bild steht headless etwa 0,4 s nach dem Start bereit; bis dahin zeigt die
Ausgabe den Verlauf.

Auf der echten Hardware (GLES, VT 7) wurde nicht nachgemessen, weil die
laufende Sitzung dort nicht neu gestartet werden darf.

## Speicher des Compositors auf der Hardware (GLES, drei foot-Fenster)

Gemessen mit `/proc/PID/smaps` nach dem Umbau des Hintergrunds auf
pinkstar-settings:

| Posten | RSS |
|---|---|
| libLLVM (von Mesas libgallium mitgeladen, geteilt mit jedem GL-Prozess) | 45 MiB |
| libgallium (Mesa-Treiber) | 12 MiB |
| Programmcode pinkstar-comp | 9,5 MiB |
| Heap (eigene Daten und Treiber-Allokationen) | 25 MiB |
| anonyme Abbildungen (große Puffer, u. a. Hintergrund im Arbeitsspeicher) | 9 MiB |
| Client-Puffer (shm, geteilt mit den Clients) | 5 MiB |
| übrige Bibliotheken | 12 MiB |
| **Summe RSS** | **118 MiB** |
| PSS (geteilte Seiten anteilig) | 83 MiB |
| privat beschrieben (nur dieser Prozess) | 42 MiB |

Fast die Hälfte des RSS sind Seiten der Mesa-Bibliotheken, die beim Laden
(Relokationen) berührt werden; sie teilen sich alle GL-Prozesse, XWayland
eingeschlossen. Das Ziel von 80 MiB RSS ist damit mit Mesa auf diesem Gerät
nicht erreichbar, privat belegt der Compositor 42 MiB. Größter eigener
Posten ist die CPU-Kopie des skalierten Hintergrunds (8 MiB je
1920 × 1080-Ausgabe), die Smithays `MemoryRenderBuffer` neben der Textur
hält.

## Leerlauf

Im Stillstand gibt es weder Renderdurchläufe noch Timer: Eine Ausgabe wird
nur neu gezeichnet, wenn ein Client etwas einreicht, der Zeiger sich bewegt
oder sich das Layout ändert.

## Kit-Clients über das Wayland-Backend

Gemessen am 15.12.2026 mit dem Compositor im Headless-Modus (1280 × 800,
Skalierung 1), Release-Build. Die Werte stammen aus `--stats` der Beispiele
`layer_bar` und `gallery_window`: Zeit von `wayland::run` bis zum ersten
eingereichten Puffer, `VmRSS` und die je Bild in den shm-Puffer kopierten
Bytes. Leerlauf wie oben über `/proc/PID/stat` und `/proc/PID/status`.

| Messgröße | `layer_bar` | `gallery_window files` (800 × 520) |
|---|---|---|
| Start bis erstes Bild | 41 ms kalt, 12 ms warm | 69 bis 133 ms |
| Speicher (RSS) | 8,2 MiB | 16,5 MiB |
| Erstes Bild, kopiert | 200 KiB (ganze Leiste) | 1,6 MiB (ganzes Fenster) |
| CPU im Leerlauf (30 s) | 0 Ticks | 0 Ticks |
| Kontextwechsel im Leerlauf (30 s) | 2 (Minutentakt der Uhr) | 0 |

Das Backend kopiert nur die beschädigten Rechtecke aus dem fertigen Bild in
einen freien shm-Puffer, ergänzt um das, was dieser Puffer seit seinem
letzten Einsatz verpasst hat. Ein Hover über die Dateiliste
(`gallery_window files --stats --hover 300,300 --hover 300,324 …`) kostete
zuerst 978 096 B je Bild (59 % des Fensters), weil Liste, Baum und
Symbolraster bei jedem Hover-Wechsel ihre ganze Fläche neu zeichneten. Seit
sie nur die alte und die neue Zeile oder Zelle neu zeichnen, sind es
215 808 B (13 %).

## Grafikbeschleunigung und Frame-Aufschlüsselung (gfx)

Gemessen am 15./16.12.2026 auf demselben Laptop (Intel UHD CML GT2,
1920 × 1080, 60 Hz), Release-Build, Dev-Sitzung auf VT 7, sechs
foot-Fenster. Während aller Messungen war der Rechner fremd belastet
(Load 7 bis 25 durch parallele Bauläufe und drei Dauerläufer); die
Wandzeiten sind deshalb Obergrenzen. Werkzeug: `pinkstarctl perf` (Zeiten je
Frame-Folge aus `perf.rs`), `pinkstarctl bench-drag` (Ziehen und Resize wie
mit der Maus, 1,5 s hin und zurück), Aktionen über IPC.

„Vorher“ ist das Log der Sitzung vom 15.12. vor den Änderungen (dort zählte
der Textur-Upload zur Renderzeit), „nachher“ der Stand mit Import beim
Commit, Nine-Patch-Rahmen und dmabuf-Feedback.

| Szenario (6 Fenster) | vorher: verpasste VBlanks / Render max | nachher: verpasste VBlanks | Render Mittel / max | größter Posten im schlechtesten Frame |
|---|---|---|---|---|
| Kacheln an/aus (6 Wechsel) | 1 bis 5 je Wechsel / 15 bis 69 ms | 1 in 6 Wechseln | 2,2 bis 3,7 ms / 4,9 bis 10,8 ms | Commit 5,6 bis 24,7 ms bei 3,4 bis 8,2 MiB shm-Upload |
| Vollbild an/aus (6 Wechsel) | 3 bis 5 / bis 50 ms | 1 in 6 Wechseln | 1,9 bis 3,9 ms / 4,0 bis 13,1 ms | Commit 19 ms bei 8,1 MiB (ein Full-HD-Puffer) |
| Fenster ziehen (92 Frames) | nicht gemessen | 0 | 1,5 ms / 5,0 ms | Layout 0,6 ms je Frame |
| Resize größer (92 Frames) | nicht gemessen | 0 | 2,3 ms / 6,2 ms | Upload 2,0 MiB je Frame, Commit 0,8 ms |
| Resize kleiner (92 Frames) | nicht gemessen | 0 | 2,0 ms / 6,8 ms | Commit 1,1 ms |
| Startmenü öffnen | „ruckelt“ | 0 | 1 bis 2 Frames im Compositor | siehe unten |

Aufschlüsselung im Mittel je Frame (Kacheln an/aus): Layout 0,02 bis
0,11 ms, Dekoration 0 bis 0,45 ms (nur beim ersten Wechsel, danach 0),
Commit mit Upload 0,6 bis 2,5 ms, Elemente bauen 0,15 ms, Compositing 1,6
bis 3,0 ms, Frame-Callbacks 0,05 ms, Submit 0,2 bis 1,1 ms.

Befunde:

- Der Renderdurchlauf selbst liegt im Ziel (Mittel unter 4 ms). Was Frames
  kostet, ist das Hochladen großer shm-Puffer: Wechselt ein Fenster die
  Größe, zeichnet der Client neu und der Compositor kopiert den ganzen
  Puffer in eine neue Textur (8,1 MiB für ein Vollbild-foot). Auf dem
  belasteten Rechner dauerte das 5 bis 25 ms am Stück. Dagegen hilft nur,
  dass Clients GPU-Puffer liefern (dmabuf, siehe unten) oder weniger Fläche
  neu zeichnen; der Compositor kopiert bereits nur beschädigte Bereiche.
- Rahmen kosten nach dem ersten Zeichnen nichts mehr: Seiten und unterer
  Rand sind Nine-Patch-Teile, ein Resize zeichnet und lädt nichts neu
  (vorher je Schritt zwei Seitenstreifen und der untere Rand).
- Das Startmenü ist im Compositor nach ein bis zwei Frames auf dem
  Bildschirm (keine Animation, ein Layer-Surface-Commit). Wahrgenommenes
  Ruckeln liegt in der Zeit, die die Leiste zum Zeichnen des Menüs braucht.
- `foot` meldet weiter „compositor is not releasing buffers immediately“:
  Smithay hält den Puffer bis zum nächsten Commit (siehe DESIGN.md).

### GPU für Clients

Mit dem dmabuf-Feedback (Version 5, Render-Node als Hauptgerät) rendern
Clients in Hardware. Nachgewiesen headless mit GLES auf dem Gerät (verschachtelt
gestartet, Real-Screenshots):

| Programm | Ergebnis |
|---|---|
| `eglinfo -p wayland` | Mesa Intel UHD Graphics (CML GT2) |
| `glxinfo` über XWayland | direct rendering: Yes, Mesa Intel UHD (Glamor/DRI3) |
| Google Chrome 157 (Wayland) | chrome://gpu: Compositing, Rasterization, WebGL, Video Decode „Hardware accelerated“; Seite lädt, Tastatur kommt an |
| GTK 4.14 (`gtk4-demo`, `gtk4-widget-factory`) | bindet dmabuf v5, erhält `main_device`, zeichnet, kein Absturz |

GTK- und Chromium-Programme starteten in der Dev-Sitzung 25 bis 70 s
verzögert, weil `xdg-desktop-portal` ohne `WAYLAND_DISPLAY` in der
D-Bus-Aktivierungsumgebung nicht startet. `dev/show.sh` setzt die Variable
jetzt (`dbus-update-activation-environment`); danach erscheint `gtk4-demo`
nach unter 5 s. Eine echte Sitzung muss dasselbe tun.

### Hintergrundwechsel

Ein 4K-JPEG auf Full HD brauchte 1,9 bis 2,2 s (Dekodieren und bikubisches
Skalieren jedes Quellpixels, belasteter Rechner), und schnell
hintereinander gewählte Bilder wurden alle nacheinander gerechnet (daher
bis zu 20 s). Jetzt mittelt die Skalierung bei Verkleinerung um das
Zweifache oder mehr zuerst ganze Pixelblöcke, der Worker rechnet je Ausgabe
nur den neuesten Auftrag, und das neue Bild blendet in 300 ms über das alte.
