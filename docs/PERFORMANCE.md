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
