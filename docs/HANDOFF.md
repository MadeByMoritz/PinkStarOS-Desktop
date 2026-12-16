# Übergabe

Stand 16.12.2026, früh morgens. Dieses Dokument ist für den nächsten
Organisator (ein KI-Agent, der Subagenten steuert) und für Moritz. Es sagt,
was da ist, was fehlt, wie gearbeitet wird und was als Nächstes dran ist.

Der Entwicklungs-Laptop (Ubuntu 24.04) wird danach mit Debian 13 neu
aufgesetzt. Alles, was zählt, liegt in diesem Repo: fertige Arbeit auf `main`,
Unfertiges in den `wip/`-Zweigen, Aufträge und Notizen unter
[`docs/handoff/`](handoff/).

## Auftrag in einem Absatz

PinkStarOS Desktop: eigener Wayland-Compositor (Smithay), eigene Shell,
eigener Login-Manager und eigene System-Programme für eine Distribution auf
Basis von Debian 13. Alles in Rust, kein GTK/Qt, eigenes Widget-Kit, Lizenz
MOL 1.0, nur freizügig lizenzierte Abhängigkeiten. Der vollständige
ursprüngliche Auftrag steht nicht im Repo; Moritz hat ihn. Architektur und
Crate-Wahl: [DESIGN.md](DESIGN.md).

## Was auf `main` liegt

| Baustein | Crate(s) | Stand |
|---|---|---|
| Compositor | `pinkstar-comp`, `pinkstar-ipc` | läuft auf echter Hardware. Freier Modus und Kachelmodus (Mod+T), Desktops 1 bis 9, Mausbedienung, Animationen, XWayland, layer-shell, Popup-Grabs, Sperr-Protokoll, Inaktivität, Bildschirmfotos, Hotplug, Medientasten, Terminal-Deckkraft |
| Sitzungsstart | `pinkstar-session` | gebaut, läuft in der Live-Sitzung |
| Shell | `pinkstar-shell` | Leiste, Startmenü, Status-Popups, Benachrichtigungsdienst, Pegel-Anzeige. Auf dem Gerät benutzt |
| Widget-Kit | `pinkstar-kit` | Widgets, Theme, Wayland-Anbindung. Anleitung: [KIT.md](KIT.md) |
| Dateimanager | `pinkstar-files-app`, `pinkstar-files` | fertig, mit eingespielter Eingabe geprüft. Drag-and-drop ungeprüft |
| Einstellungen | `pinkstar-settings-app`, `pinkstar-settings` | 15 Seiten, deutsch und englisch. Lücken: [SETTINGS-PARITY.md](SETTINGS-PARITY.md) |
| Sprache | `pinkstar-i18n` | Deutsch als Quelltext, englische Kataloge. Anleitung: [I18N.md](I18N.md). Alle Programme umgestellt, Umschalten ohne Neustart. Pflicht für alles Neue: [AGENTS.md](../AGENTS.md) |
| Laufwerke | `pinkstar-automount` | Einbinden beim Einstecken mit Hinweis (Öffnen, Auswerfen), `/usb1`, `/usb2` … über den Dienst `pinkstar-usb-links`. NTFS, exFAT, FAT, HFS+, APFS (nur lesen, braucht `apfs-dkms`), alle Linux-Formate. Testen ohne Stick: `modprobe dummy_hcd; modprobe g_mass_storage file=abbild.img removable=1`. Offen: verschlüsselte Laufwerke (LUKS, BitLocker), Handys (MTP, PTP, iPhone) |
| Bildschirm teilen | `pinkstar-portal`, `pinkstar-screencast`, Leiste | Symbol in der Leiste nur, solange geteilt wird; Beenden dort. Das eigene Hinweisfenster von Chromium blendet der Compositor aus (`capture.rs`, `is_sharing_notice`) |
| Auf ein Display übertragen | `pinkstar-cast`, `pinkstar-shell/src/cast.rs` | Mod+K. Google Cast (Cast Streaming, selbst geschrieben): Suche über mDNS, TLS auf Port 8009, H.264 oder VP8 und Opus über verschlüsseltes RTP. 1080p mit 30 Bildern, Ton als eigene Ausgabe `pinkstar-cast`. Testen ohne Fernseher: `cargo run -p pinkstar-cast --example display`. Offen: Miracast (Wi-Fi Direct), erweiterter Desktop, Prüfung des Gerätezertifikats |
| Login und Sperren | `pinkstar-lock` (Binaries `pinkstar-lock`, `pinkstar-auth`), `pinkstar-greeterd`, `pinkstar-auth` | auf dem Gerät benutzt (echte PAM-Anmeldung, logind-Sitzung). [LOGIN.md](LOGIN.md) |
| Systemdienste | `pinkstar-system` | Ton, Netzwerk, Bluetooth, Akku, Helligkeit, Zeit, Benachrichtigungen, Tray. [SYSTEM.md](SYSTEM.md) |
| Kerne ohne Oberfläche | `pinkstar-term`, `pinkstar-sysmon`, `pinkstar-calc`, `pinkstar-imageview`, `pinkstar-portal`, `pinkstar-polkit` | getestete Logik, [APPS.md](APPS.md), [TERMINAL.md](TERMINAL.md) |
| Grundlagen | `pinkstar-xdg` | .desktop, MIME, Icons, Programmstart |
| Assets | `assets/`, `xtask-assets` | Mauszeiger, 595 Icons, 15 Hintergründe, Moritz-Fonts, GTK- und Qt-Theme ([THEMES.md](THEMES.md)) |

Weitere Doku: [PERFORMANCE.md](PERFORMANCE.md), [COLORS.md](COLORS.md),
[SHELL.md](SHELL.md), Bedienung im [README](../README.md).

## Stand auf `work/handoff-liste` (16.12.2026, mittags)

Der Laptop läuft mit Debian 13 und nur noch mit PinkStarOS; KDE und SDDM sind
entfernt, die Pakete aus `dev/deb` sind installiert, die Anmeldung kommt von
`pinkstar-greeterd`. Der Zweig enthält gegenüber `main`:

- `wip/gfx`, der Rest von `wip/termapp`, `wip/kitfix` und `wip/deb` sind
  eingearbeitet.
- Zwischenablage mit mehreren Formaten, Dateien per Drag-and-drop nach
  Chromium (headless mit echtem Chromium geprüft), freier Streifen und
  Auswahlrahmen im Dateimanager.
- Compositor: Zeiger-Fokus folgt der Szene (Klick nach Esc), mehrere Fenster
  bleiben maximiert, Icons in der Titelleiste über `StartupWMClass`.
- Shell: Popups bleiben an der Leiste, wenn sie schrumpfen; Akku mit drei
  Gesichtern.
- Komet: farbige Emoji, 14 pt, Standard-Terminal der Pakete statt `foot`.

- WLAN ohne NetworkManager: `pinkstar-netd` (Paket `pinkstaros-netd`)
  übernimmt, was der Debian-Installer in `/etc/network/interfaces` einträgt,
  und Konfigurationen von wpa_supplicant. iwd und ConnMan werden direkt
  angesprochen. Firmen- und Schulnetze (802.1X) mit eigenem CA-Zertifikat.
  Geprüft mit virtuellen Funkkarten gegen hostapd (WPA2, WPA3, PEAP, TTLS,
  TLS) und echtes iwd; ConnMan nur gegen eine Attrappe.
- DNS in den Einstellungen über systemd-resolved: dns.moritzlabs.de (nur DNS
  over TLS), dahinter 1.1.1.1. Eine Wahl, die nicht antwortet, wird
  zurückgenommen.
- Bluetooth in der Leiste: suchen, koppeln, Codes bestätigen.
- Popups der Leiste zeichnen sich selbst neu und nehmen Tastatureingaben an.

Nie ConnMan auf dem Laptop starten, auch nicht in einem Namensraum:
`/dev/rfkill` gilt für das ganze Gerät, der Versuch hat WLAN und Bluetooth
abgeschaltet.

Dateidialog: eigener Dialog für Öffnen, Speichern und Ordner über das Portal
(`pinkstar-dialogs`, siehe [APPS.md](APPS.md)). Für ein anderes LLM liegen
Aufgaben in `~/Documents/chatgpt`.

Rechteabfrage: `pinkstar-polkit-agent` läuft mit der Sitzung. Der Dialog ist
als Bild mit eingespielter Eingabe geprüft, die Anmeldung bei polkit nur gegen
eine Attrappe; eine echte Abfrage in der Sitzung steht noch aus.

Bildschirme: `work/outputs` baut auf diesem Zweig auf und enthält den
fertiggestellten Compositor-Teil von `wip/outputs` (Auflösung, Skalierung,
Ein/Aus, Spiegeln, Erkennung über EDID; `pinkstarctl outputs` und
`output <name> …`). Headless geprüft, auf echter Hardware nie gestartet.
wlr-output-management fehlt bewusst. Die Seite „Anzeige“ der Einstellungen
stellt alles davon ein und wurde mit zwei virtuellen Bildschirmen geprüft
(Modus, Spiegeln, Aus, Rücknahme nach 15 s). Vor dem ersten Start auf einem
vorhandenen Laptop `scale = 1.0` in `[[output]]` eintragen, sonst wird nach
Pixeldichte skaliert.

Fremde Programme: X11-Fenster bekommen den X11-Fokus (`focus.rs`), dürfen
ihre Größe ändern, sich melden und oben bleiben. `compat.rs` bietet die
Protokolle, die Programme anderer Desktops suchen (Zwischenablage-Verwaltung,
Touchpad-Gesten, Tastenkürzel für virtuelle Maschinen, KDE-Rahmen für GTK 3,
xdg-foreign und weitere), `touch.rs` Touchscreens (nie an einem Gerät
geprüft). Ungeprüft, weil
die Geräte fehlen: Grafiktabletts (`tablet.rs`) und variable Bildrate für
Vollbild (`adaptive` in `backend/udev.rs`). Es fehlen: explizite GPU-Synchronisation
(`linux-drm-syncobj`, wichtig für NVIDIA), `fifo` und `commit-timing`,
und HDR (braucht Farbverwaltung im Renderer und einen
HDR-Bildschirm zum Prüfen). X11-Programme zeichnen auf skalierten Bildschirmen scharf
(`update_x11_scale`, Schalter `[x11] scaling`). Bildschirm teilen geht über
das Portal (Chromium geprüft), eine Anzeige in der Leiste, dass geteilt wird,
fehlt noch.

Offen, in dieser Reihenfolge: `work/outputs`, `wip/apps`, Übersetzungen, SETTINGS-PARITY, deco und kit
zusammenführen, Arbeitsspeicher und Dauerlauf.

## Unfertiges in `wip/`-Zweigen

Jeder Zweig ist der Stand eines Agenten in dem Moment, in dem er gestoppt
wurde. Die Stände sind ungeprüft und bauen nicht unbedingt. Der passende
Auftrag liegt unter `docs/handoff/briefs/`.

| Zweig | Inhalt | Auftrag | Wichtigkeit |
|---|---|---|---|
| `wip/gfx` | Grafikbeschleunigung: dmabuf-Feedback mit `main_device`, früher Puffer-Import, Frame-Aufschlüsselung, Nine-Patch-Rahmen, Hintergrundwechsel unter 1 s, Drag-Icon, Eingabe-Injektion | `gfx.md` | hoch, zuerst |
| `wip/termapp` | Komet (Terminal-Oberfläche), Prompt-Stile, Zoom | `komet.md` | hoch |
| `wip/kitfix` | Korrektur `ScrollArea::place_child` im Kit | siehe „Bekannte Fehler" | klein, schnell |
| `wip/apps` | Rechner, Systemmonitor, Bildbetrachter als Programme, Kit-Pflege | siehe OFFENE-LISTE | mittel |
| `wip/lockui` | Dialoge (Dateiauswahl fürs Portal, Rechteabfrage, WLAN-Passwort). Sperr- und Anmeldebildschirm daraus sind überholt, sie liegen auf `main` | siehe OFFENE-LISTE | mittel |
| `wip/outputs` | Bildschirm-Verwaltung (wlr-output-management) | siehe OFFENE-LISTE | mittel |
| `wip/deb` | Debian-13-Container-Build, .deb-Pakete, Metapaket | `docs/PACKAGING.md` auf dem Zweig | vor der ISO |

`feature/*`-Zweige stammen von einem zweiten Assistenten (Login-Arbeit) und
sind bereits in `main` gemergt.

## Entscheidungen von Moritz, die gelten

- **Aussehen:** dunkel (Schwarz und Graphit), helle Schrift, plastische
  Knöpfe, Pink nur als Akzent. Alle Farben: [COLORS.md](COLORS.md). Die
  Kit-Galerie und die Screenshots der Einstellungen sind freigegeben, nichts
  umgestalten. Gewählter Tab: pinker Unterstrich, der hinter dem Text nach
  oben ausläuft, kein Rahmen. Auswahl in Listen dezent, nicht vollflächig pink.
- **Icons:** plastische 3D-Objekte, mindestens 500. Akku-Symbole sollen
  simpler werden: nur `:)`, `:|`, `:(`.
- **Fenster:** alle Titelleisten schwarz, nur das aktive trägt die pinke
  Linie. Standard ist der freie Modus; Mod+T kachelt und stellt wieder her.
  Mod allein öffnet das Startmenü. Mod+Shift+Q und Mod+Q schließen.
- **Leiste:** offene Programme ganz links, runder Startknopf mit Stern in der
  Mitte, schmales Suchfeld links davon, ganz rechts Tray, WLAN, Ton, Akku,
  Glocke, Uhr. Bei vielen Programmen blättert das Mausrad, Anzeige Pfeil,
  Punkt, Pfeil.
- **Terminal:** heißt Komet (Binary und app_id `komet`). Prompt-Stile
  „PinkStarOS" (`benutzer:~$`, ohne Rechnername, Standard) und „Klassisch"
  (Debian-Standard). Zoom mit Mod+Mausrad. Terminal-Deckkraft mit
  Mod+Bild auf/ab. `foot` ist nur Platzhalter und fliegt raus.
- **Schriften:** ausschließlich Moritz-Fonts. Emoji und andere Schriftsysteme
  über Debian-Standardschriften als Recommends im Metapaket.
- **Sprache:** Deutsch und Englisch, in den Einstellungen umschaltbar.
  Deutsche Texte neutral, ohne Sie oder Du.
- **Einstellungen:** sollen alles können, was Windows 11 und
  gnome-control-center können, soweit ein Debian-Dienst dahintersteht.
- **System-Standards:** DNS dns.moritzlabs.de (1.dns.frankfurt…,
  2.dns.amsterdam…), Zeit 1.ntp/2.ntp.moritzlabs.de, NTS nts.moritzlabs.de
  über chrony, als eigenes Konfig-Paket.
- **Qt-Theme:** über Kvantum als Laufzeit-Abhängigkeit. Moritz hat dazu noch
  nicht ausdrücklich Ja gesagt.
- **Repos:** Komet bleibt in diesem Repo. mzedit ist ein eigenes Repo und
  wird Standard-Editor.

## Arbeitsweise

Der Organisator plant, vergibt Aufträge an Subagenten, prüft Ergebnisse per
Screenshot und berichtet kurz. Regeln für jeden Subagenten stehen in
[`handoff/briefs/agent-rules.md`](handoff/briefs/agent-rules.md).

- **Antworten an Moritz:** kurz, deutsch, ohne Umschweife. Ehrlich sagen, was
  ungeprüft ist.
- **Höchstens drei Agenten gleichzeitig.** Mehr werden nicht fertig und
  kosten nach jedem Limit-Reset zusätzliche Tokens fürs Wiedereinlesen.
  Aufträge nacheinander abschließen.
- **Jeder Agent in eigenem `git worktree`**, pusht nach jedem fertigen Schritt
  auf `main` (`git fetch && git rebase origin/main && git push origin
  HEAD:main`), fasst nur seine Pfade an.
- **Nutzungslimits:** Agenten bleiben am 5-Stunden-Limit hängen. Erinnerung
  kurz nach dem Reset setzen und nur die vereinbarten Agenten fortsetzen.
- **Kein API-Key.** Das frühere API-Guthaben ist aufgebraucht und überzogen;
  nicht wieder benutzen.
- **CI läuft nicht** (GitHub-Actions-Minuten aufgebraucht). Vor jedem Push
  lokal: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`,
  `cargo test`, `cargo deny check`.
- **Was ein Agent als schwach erkennt, bessert er nach**, statt es nur zu
  melden.
- **Sichtbares immer am Bildschirm zeigen** und vorher selbst per Screenshot
  ansehen. Headless-Tests dürfen einen Fehler nicht verdecken, indem der Test
  selbst ein Bild auslöst.
- **Testen mit Eingabe:** Der Compositor kennt im Headless-Modus
  `pinkstarctl inject-key <kombi>` und `inject-pointer <x> <y>
  [left|right|middle|left-down|left-up | scroll <n>]`.
- **Sitzungsschutz:** nie tmux, SSH oder die eigene Konsole beenden, kein
  `pkill`/`killall` mit Mustern, kein Reboot, keine Neustarts von Login-,
  Netzwerk- oder SSH-Diensten. Netzwerk, WLAN und Bluetooth der Maschine nur
  lesen. Zugangsdaten nie in Repo, Skripte oder Logs.

## Starten und ansehen

- `dev/show.sh` baut und startet Compositor, Leiste und Benachrichtigungsdienst
  auf VT 7 und öffnet Testfenster; `dev/stop.sh` beendet es. `dev/shot.sh`
  erzeugt einen Headless-Screenshot. Details: `dev/README.md`.
- Auf dem alten Laptop lief zuletzt eine echte Login-Sitzung aus
  `/opt/pinkstar-live` (Login-Dienst als vorübergehende systemd-Einheit,
  PAM-Dateien unter `/etc/pam.d`). `dev/show.sh` und diese Sitzung teilen sich
  bisher den Socket `$XDG_RUNTIME_DIR/pinkstaros/comp.sock`; das muss getrennt
  werden, bevor beides nebeneinander läuft.
- Auf Debian 13 zuerst die Build-Abhängigkeiten aus `dev/README.md` bzw. dem
  Zweig `wip/deb` installieren, Rust laut `rust-toolchain.toml`.

## Als Nächstes, in dieser Reihenfolge

1. Debian 13 aufsetzen, Repo klonen, einmal den ganzen Workspace bauen und
   testen. Dabei reparieren, was nicht übersetzt (zuletzt: Tests von
   `pinkstar-shell` nach einer Erweiterung von `StateData`).
2. `wip/gfx` fertigstellen und auf `main` bringen. Offen laut Moritz:
   YouTube-Videos in Chrome, Rest-Ruckeln in Chrome und im Startmenü,
   Mod+T und Vollbild bei manchen Programmen.
3. `wip/termapp` (Komet) fertigstellen, `foot` ersetzen.
4. `wip/kitfix` einbringen; danach Kit-Zwischenablage mit mehreren MIME-Typen
   (Dateien kopieren und in andere Programme einfügen: `text/uri-list`,
   `x-special/gnome-copied-files`). Moritz nennt das sehr wichtig.
5. Dialoge aus `wip/lockui`: Dateiauswahl über das Portal (damit Chrome sie
   benutzt), Rechteabfrage.
6. Shell-Nacharbeit: Benachrichtigungs-Popup der Glocke klebt unten an der
   Leiste und schrumpft nach unten; Akku-Symbole vereinfachen; Startmenü
   übernimmt Profilbild ohne Verzögerung.
7. `work/outputs` am Laptop mit einem zweiten Bildschirm prüfen.
8. `wip/apps`: Rechner, Systemmonitor, Bildbetrachter.
9. Anmeldebild übernimmt Skalierung und Anordnung der Bildschirme aus den
   Einstellungen (heute nur derselbe Standard).
10. Lücken aus SETTINGS-PARITY.md.
11. Farben und Maße von Fensterrahmen (`pinkstar-comp/src/deco`) und Kit auf
    eine Quelle zusammenführen.
12. `wip/deb`: Pakete, Metapaket `pinkstaros-desktop`, Konfig-Paket.
13. 24-Stunden-Dauertest, RAM senken (Ziel: Compositor plus Shell unter
    150 MB; zuletzt 117 bis 134 MiB allein für den Compositor, davon 57 MiB
    geteilte Mesa-Seiten).

Die ausführliche, chronologische Liste mit allen Rückmeldungen:
[`handoff/OFFENE-LISTE.md`](handoff/OFFENE-LISTE.md).

## Auf echter Hardware noch zu prüfen

- Reboot-Verhalten des Login-Managers; falsches und abgelaufenes Passwort;
  Neustart und Herunterfahren vom Anmeldebildschirm und aus dem Startmenü.
- Alle Schreibwege der Einstellungen gegen echte Dienste: NetworkManager,
  BlueZ, PipeWire, timedate1, locale1, AccountsService. Der alte Laptop hatte
  systemd-networkd, kein BlueZ, PulseAudio und kein AccountsService.
- Drag-and-drop im Dateimanager und zu fremden Programmen, echte
  USB-Laufwerke, Mehrfachauswahl mit Strg und Umschalt.
- Bildschirmfotos, zweiter Monitor, Moduswechsel.
- GTK-, Qt- und XWayland-Programme mit unserem Theme und Mauszeiger; Firefox.
- Portal und Rechteabfrage gegen echtes xdg-desktop-portal und polkitd.

## Bekannte Fehler

- Bei stark gefärbter Ausgabe schafft der Terminal-Kern das Ziel von
  100 MiB/s noch nicht.

## Sicherung außerhalb von GitHub

Auf GitHub liegt der gesamte Code samt Aufträgen und Notizen. Nur lokal
existieren:

| Ordner | Inhalt | nötig? |
|---|---|---|
| `~/.config/pinkstaros` | Moritz' Desktop-Einstellungen | ja, wenn sie erhalten bleiben sollen |
| `~/claude-work/ref` | Klone der Lese-Repos (Branding, Styleguide, MoritzEdit, private Stilreferenz) | nein, lassen sich neu klonen |
| `~/claude-work/wt-*/dist`, `~/claude-work/*/dist` | Screenshots und Vorschaubilder | nein, werden neu erzeugt |
| `~/.config/pinkstar-dev` | Originale der Aufträge; bereinigte Kopien liegen in `docs/handoff/` | nein. Die Datei `api-key` darin löschen |
| `/opt/pinkstar-live`, `/etc/pam.d/pinkstar-*` | Live-Installation des Login-Managers | nein |
