# Entwicklung

Skripte zum Ausprobieren des Compositors auf dem eigenen Rechner. Sie laufen
auch aus einer SSH- oder tmux-Sitzung heraus.

| Skript | Zweck |
|---|---|
| `dev/show.sh` | Release bauen, laufende Dev-Instanz beenden, Compositor auf VT 7 des eingebauten Bildschirms starten und drei Komet-Fenster öffnen (foot nur, wenn Komet nicht gebaut ist). Kehrt sofort zurück |
| `dev/stop.sh` | Dev-Instanz beenden (zuerst über IPC, dann über die gespeicherte PID) und zurück auf VT 1 schalten. `--keep-vt` bleibt auf der VT |
| `dev/shot.sh [name] [WxH] [scale]` | Headless mit Testfenstern starten und `dist/shots/<name>.png` schreiben |
| `dev/measure.sh` | Messwerte der laufenden Dev-Instanz (RSS, Leerlauf-CPU über 30 s, Startzeit) |

## Lokale Prüfung vor dem Push

`dev/check.sh` führt Formatprüfung, Clippy, Workspace-Tests und
`cargo deny` nacheinander aus. Auch nach einem Fehler laufen die übrigen
Schritte. Der Rückgabewert ist nur dann null, wenn alle vier bestehen.
Die benötigten Werkzeuge und Systempakete stehen in
[ci.yml](../.github/workflows/ci.yml).

Das Skript setzt ein eigenes Laufzeitverzeichnis und entfernt die
Verbindungsvariablen der grafischen Sitzung. Es ist keine Sandbox.
Bei wenig Arbeitsspeicher hilft `CARGO_BUILD_JOBS=4 dev/check.sh`.
Für Release-Build und Debian-Pakete gibt es zusätzlich die
[Prüfung im Container](../docs/PACKAGING.md).

## Seat-Zugang

Der Compositor öffnet Grafikkarte und Eingabegeräte nicht selbst, sondern
über libseat. Auf dem Entwicklungsrechner läuft dafür `seatd`
(`seatd -g video`, Socket `/run/seatd.sock`, Gruppe `video`).

Einmalig eingerichtet:

    sudo usermod -aG video,render "$USER"

- `video`: Zugriff auf den seatd-Socket, über den der Compositor DRM- und
  Eingabegeräte bekommt.
- `render`: Zugriff auf `/dev/dri/renderD*` für den Headless-Modus mit GLES
  (ohne diese Gruppe nimmt `dev/shot.sh` den Pixman-Renderer).

Eine bereits laufende Login-Sitzung kennt neue Gruppen erst nach dem nächsten
Login. `dev/show.sh` braucht das nicht: Es startet den Compositor mit
`sudo openvt -c 7 -s -- runuser -u $USER ...`; `runuser` liest die Gruppen
frisch aus `/etc/group`. `LIBSEAT_BACKEND=seatd` erzwingt seatd, weil es auf
VT 7 keine logind-Sitzung gibt.

`openvt -s` schaltet vor dem Start auf VT 7, damit seatd genau diese VT an den
Compositor gibt. Eine Textkonsole auf VT 1 und eine SSH-Sitzung bleiben
unberührt; stürzt der Compositor ab, gibt seatd die VT wieder frei.

## Sudo

`dev/show.sh` und `dev/stop.sh` brauchen root nur für `openvt` und `chvt`.
Sie fragen das Passwort einmal mit `sudo -v` ab. Ohne Terminal (etwa aus
einem Skript) lesen sie es von der Standardeingabe. Ein Passwort wird nirgends
gespeichert.

## Tastenkürzel auf dem Gerät

- Strg+Alt+F1 bis F12: Konsole wechseln, zurück zur Oberfläche mit
  Strg+Alt+F7.
- Super+Enter öffnet Komet (ohne Komet foot), Super+Q schließt, Super+T schaltet Kacheln an und
  aus; die vollständige Liste steht in docs/DESIGN.md und in
  `~/.config/pinkstaros/compositor.toml`.

Die Dev-Sitzung hat einen eigenen IPC-Socket
(`$XDG_RUNTIME_DIR/pinkstaros/dev-comp.sock`), damit nichts in einer echten
Anmeldung desselben Benutzers landet; für `orbitctl` von außen also
`ORBIT_SOCKET` darauf setzen. Läuft auf VT 7 schon eine angemeldete
Sitzung, bricht `dev/show.sh` ab; `dev/stop.sh` beendet nur die Instanz aus
der eigenen PID-Datei. In der Dev-Sitzung sind `inject-key` und
`inject-pointer` erlaubt (`ORBIT_DEV_INJECT`), sonst nur headless.

Messen: `orbitctl perf [--reset]` zeigt je Frame-Folge verpasste VBlanks
und die Zeitanteile (Layout, Dekoration, Commit mit Textur-Upload, Elemente
bauen, Compositing, Submit), `orbitctl bench-drag <id> move|resize <dx>
<dy> [ms]` zieht ein Fenster wie mit der Maus hin und zurück.

Ohne Tastatur lassen sich alle Aktionen über `orbitctl` auslösen:

    target/release/orbitctl state
    target/release/orbitctl action desktop 2
    target/release/orbitctl action focus left
    target/release/orbitctl screenshot /tmp/bild.png
    target/release/orbitctl action vt 1
    target/release/orbitctl action toggle-tiling
    target/release/orbitctl action window 3 activate
    target/release/orbitctl subscribe

Headless mit zwei Ausgaben (Multi-Monitor ohne zweiten Bildschirm):

    target/release/orbit-comp --headless --outputs 2 --screenshot /tmp/a.png

## Schriften

`dev/show.sh` und `dev/shot.sh` kopieren die Moritz-Schriften aus
`assets/fonts/` nach `~/.local/share/fonts/pinkstaros` und die
fontconfig-Datei nach `~/.config/fontconfig/conf.d/60-moritz-fonts.conf`.
Die Testfenster laufen in Komet, das Moritz Code eingebaut hat. Nur als
Rückfall startet foot mit `dev/foot.ini` (Moritz Code); die eigene
foot-Konfiguration bleibt unberührt.

## Eigene Programme im Startmenü

`dev/show.sh` schreibt die `.desktop`-Dateien unserer eigenen Programme
(`packaging/*/pinkstaros-*.desktop`) nach `~/.local/share/applications/`,
mit dem absoluten Pfad auf das Binary in `target/release/` dieses Checkouts.
So öffnen Startmenü und Orte etwa den eigenen Dateimanager
(`pinkstaros-files.desktop`). Angefasst werden dort nur Dateien mit dem
Präfix `pinkstaros-`; noch nicht gebaute Programme werden übersprungen.

## Hintergründe

Die Hintergrundbilder von PinkStarOS liegen nicht in diesem Repo. Für die
Entwicklung werden sie nach `~/.local/share/pinkstaros/backgrounds/` kopiert;
ohne Bild zeichnet der Compositor einen Verlauf von Schwarz nach Graphit.

## Logs

Die Dev-Instanz schreibt nach `$XDG_RUNTIME_DIR/pinkstaros/dev.log`. Unter
systemd (Variable `JOURNAL_STREAM`) gehen die Logs ins Journal.
`RUST_LOG=debug dev/show.sh` zeigt mehr.
