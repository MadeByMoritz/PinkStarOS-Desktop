# Messwerte

Gemessen am 15.12.2026 auf einem Laptop mit Intel UHD Graphics (CML GT2,
integrierte GPU), 8 Kernen, 7 GB RAM, eingebautem Bildschirm 1920 × 1080 bei
60 Hz. Release-Build (Commit des Messtags), Renderer GLES, Compositor auf
VT 7 über seatd, drei geöffnete foot-Fenster, Hintergrundbild 3840 × 2160 JPEG.

| Messgröße | Wert | Methode |
|---|---|---|
| Start bis erstes Frame | 3,2 s (3,9 s, wenn XWayland gleichzeitig startet) | Log-Eintrag `first frame presented elapsed_ms` (Prozessstart bis erster VBlank) |
| Start bis Socket bereit | 2,8 s | Log-Eintrag `compositor running startup_ms` |
| Speicher (RSS) im Leerlauf | 126 bis 134 MiB | `VmRSS` aus `/proc/PID/status` |
| CPU im Leerlauf (30 s) | 0,00 % (0 Ticks) | Differenz `utime+stime` aus `/proc/PID/stat` über 30 s |
| Kontextwechsel im Leerlauf (30 s) | 0 | Differenz der Kontextwechsel aus `/proc/PID/status` |
| Headless: Start bis Socket bereit | 22 ms | `--headless`, gleiches Log-Feld |

Messskript: `dev/measure.sh` (nach `dev/show.sh`). Gemessen wird erst, wenn
alle Animationen abgeschlossen sind; während einer Animation (höchstens
200 ms) zeichnet der Compositor mit der Bildwiederholrate.

XWayland läuft als eigener Prozess und ist im RSS des Compositors nicht
enthalten.

## Aufschlüsselung der Startzeit (Hardware)

| Abschnitt | Dauer |
|---|---|
| Prozessstart bis GPU geöffnet | 0,1 s |
| EGL- und GLES-Initialisierung (Mesa) | 0,5 s |
| Abfrage aller Anschlüsse (Kernel prüft auch leere HDMI/DP-Ausgänge) | 1,8 s |
| Modeset des eingebauten Bildschirms | 0,3 s |
| erstes Bild bis VBlank | 0,4 s |

Das Hintergrundbild wird parallel zur GPU-Initialisierung in einem eigenen
Thread dekodiert und verzögert den Start nicht. Den größten Anteil hat die
erzwungene Anschlussabfrage des Kernels; sie ist für korrektes Hotplug nötig.

## Speicher

Etwa die Hälfte des RSS entfällt auf den Mesa-Treiber und die GPU-Puffer
(Swapchain, Texturen). Das dekodierte 4K-Bild (33 MiB) wird nach dem
Zuschneiden auf die Ausgabe sofort freigegeben.

## Leerlauf

Im Stillstand gibt es weder Renderdurchläufe noch Timer: Eine Ausgabe wird
nur neu gezeichnet, wenn ein Client etwas einreicht, der Zeiger sich bewegt
oder sich das Layout ändert.
