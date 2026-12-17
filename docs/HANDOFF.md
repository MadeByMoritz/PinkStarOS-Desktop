# Stand und Weiterarbeit

Stand 17.12.2026, nachts. Sagt, was da ist, was ungeprüft ist und was als
Nächstes kommt. Regeln für Code stehen in [AGENTS.md](../AGENTS.md),
Architektur in [DESIGN.md](DESIGN.md).

Orbit ist der Desktop von PinkStarOS: eigener Compositor (Smithay), eigene
Shell, eigener Login-Manager, eigene Programme, alles in Rust mit eigenem
Widget-Kit, Basis Debian 13. Auf dem Entwicklungs-Laptop läuft er als einziger
Desktop; die Pakete kommen aus `dev/deb` ([PACKAGING.md](PACKAGING.md)).
Installiert sind dort alle 24 Pakete vom 17.12.2026.

Es gibt einen Zweig, `main`. Ältere Zweige sind eingearbeitet und gelöscht.

## Was da ist

| Baustein | Crates | Anmerkung |
|---|---|---|
| Compositor | `pinkstar-comp`, `pinkstar-ipc` | freier und gekachelter Modus, neun Desktops, XWayland, mehrere Bildschirme, Sperre, Bildschirmfotos, Eingabe für Tests (`pinkstarctl inject-key`, `inject-pointer`, nur headless) |
| Sitzung, Anmeldung, Sperre | `pinkstar-session`, `pinkstar-greeterd`, `pinkstar-auth`, `pinkstar-lock` | [LOGIN.md](LOGIN.md) |
| Shell | `pinkstar-shell` | Leiste, Startmenü, Popups, Benachrichtigungen; [SHELL.md](SHELL.md) |
| Widget-Kit | `pinkstar-kit` | [KIT.md](KIT.md) |
| Programme | `pinkstar-files-app`, `pinkstar-settings-app`, `pinkstar-term` (Komet), `pinkstar-calc`, `pinkstar-imageview`, `pinkstar-sysmon` | [APPS.md](APPS.md), [TERMINAL.md](TERMINAL.md), [SETTINGS-PARITY.md](SETTINGS-PARITY.md) |
| Dialoge | `pinkstar-dialogs`, `pinkstar-picker`, `pinkstar-portal`, `pinkstar-polkit-agent` | Dateiauswahl, Rechteabfrage, Portal |
| Bildschirm teilen | `pinkstar-portal`, `pinkstar-screencast` | Symbol in der Leiste nur, solange geteilt wird; Beenden dort. Das Hinweisfenster von Chromium blendet der Compositor aus (`capture.rs`, `is_sharing_notice`) |
| Auf ein Display übertragen | `pinkstar-cast`, `pinkstar-shell/src/cast.rs` | Mod+K. Solange der Desktop zu sehen ist, zeigt er ein neutrales Hintergrundbild (`[background] neutral_on_display`). Google Cast: Suche über mDNS, TLS auf Port 8009, H.264 oder VP8 und Opus über verschlüsseltes RTP, 1080p mit 30 Bildern. Gespiegelt, einzelnes Fenster oder zweiter Bildschirm (`virt.rs` im Compositor, lebt so lange wie die IPC-Verbindung). Miracast über das Netz (MS-MICE: Windows-PCs, viele Beamer): `mice.rs` klopft an, `wfd.rs` spricht RTSP, H.264 und AAC als MPEG-TS. Ohne Fernseher: `cargo run -p pinkstar-cast --example display` und `--example miracast_display` |
| Laufwerke | `pinkstar-automount` | Einbinden beim Einstecken, `/usb1`, `/usb2` … über `pinkstar-usb-links`. NTFS, exFAT, FAT, HFS+, APFS (nur lesen), Linux-Formate. Ohne Stick: `modprobe dummy_hcd; modprobe g_mass_storage file=abbild.img removable=1` |
| Touchpad | `pinkstar-touchpad`, `pinkstar-comp/src/{rim,swipe}.rs` | Scrollen im Kreis am Rand (Dienst `pinkstar-touchpadd`, gestartet über seinen Socket, liest nur mit), Wischen mit drei Fingern (vier erkennt nicht jedes Touchpad). Alles Übrige macht libinput (`backend/devices.rs`) |
| Netz | `pinkstar-system`, `pinkstar-netd` | NetworkManager, iwd, ConnMan oder `pinkstar-netd` für das, was der Debian-Installer einrichtet. Firmen- und Schulnetze (802.1X) mit eigener CA. DNS über systemd-resolved |
| Sprache | `pinkstar-i18n` | [I18N.md](I18N.md) |
| Themen, Icons, Schriften | `assets/`, `xtask-assets` | [THEMES.md](THEMES.md), [COLORS.md](COLORS.md) |

## Ungeprüft

Headless oder mit Attrappen geprüft, am Gerät noch nie:

- zweiter Monitor am Kabel (Hauptbildschirm, Moduswechsel, Spiegeln, Ein- und Ausstecken), variable
  Bildrate, Touchscreen, Grafiktablett
- Miracast an einem echten Display (gegen einen eigenen Empfänger geprüft)
- Scrollen im Kreis an einem runden Touchpad, japanische Tastatur
- HFS+ an einem echten Datenträger
- Schulnetz mit 802.1X (gegen hostapd geprüft, nicht gegen die Schule)
- Drucken, abgelaufenes Passwort beim Anmelden
- ConnMan: nur gegen eine Attrappe. **Nie auf dem Laptop starten**, auch nicht
  in einem Namensraum: `/dev/rfkill` gilt für das ganze Gerät, der Versuch hat
  WLAN und Bluetooth abgeschaltet
- Bildbetrachter: Hardwaredekodierung, Wechsel der Tonspur

Am 17.12.2026 am Laptop von Moritz bestätigt: Übertragen auf den Fernseher mit
Ton, Trennen, neutraler Hintergrund und zweiter Bildschirm (ohne Leiste, so
gewollt), Nachtmodus, Drehung samt Rücknahme nach 15 s, Wischen mit drei Fingern,
Kacheln mit Mindestgrößen, kleine Fenster, Taskmanager mit Diensten und
Kennwortabfrage, Pfeil der Leiste, Papierkorb.

## Bekannte Fehler

- `mzed` (MoritzEdit, eigenes Repo) fängt SIGHUP und SIGTERM ab, beendet sich
  aber nicht und läuft ohne Terminal mit voller Last weiter. Komet räumt solche
  Programme inzwischen ab; der Fehler selbst gehört in `mzed` behoben.
- Nach dem Abmelden bleibt `at-spi2-registryd` (`--use-gnome-session`) stehen.
  Damit hält logind die alte Sitzung offen (`loginctl list-sessions`).
- `komet::zsh_prompt` und
  `pinkstar-files::errors_are_reported_and_job_continues` schlagen auf dem
  Laptop fehl, wenn die Tests aus einer root-Sitzung über einen
  Nutzerwechsel laufen.

## Als Nächstes

1. Miracast ohne gemeinsames Netz: Wi-Fi Direct über wpa_supplicant
   (`pinkstar-netd`) oder NetworkManager. Der Rest (`wfd.rs`) steht. Braucht
   einen Empfänger zum Testen; vor Versuchen mit der echten Funkkarte fragen.
   Displays, die über das Netz eine PIN verlangen, gehen noch nicht.
2. Lücken aus [SETTINGS-PARITY.md](SETTINGS-PARITY.md): eigene Tastenkürzel,
   Drucker, Konten anlegen, VPN anlegen, Hotspot, Bedienungshilfen, Autostart
   (`pinkstar_xdg::autostart` liest und schaltet schon, es fehlt die Seite).
3. Verschlüsselte Laufwerke (LUKS, BitLocker), Handys (MTP, PTP, iPhone).
4. Anmeldebild übernimmt Skalierung und Anordnung der Bildschirme.
5. HDR, explizite GPU-Synchronisation, Farbprofile.
6. Arbeitsspeicher (Ziel: Compositor und Shell unter 150 MB), Dauerlauf über
   24 Stunden.

## Entscheidungen von Moritz, die gelten

- **Umfang:** Update-Repo, ISO und Installer entstehen woanders; hier geht es
  nur um den Desktop.
- **Namen:** Desktop **Orbit** (Orbit DE), Terminal **Komet**, Pakete
  `orbit-*`. Sichtbare Texte im Desktop behalten PinkStarOS, ebenso Programme,
  Ordner und Desktop-Dateien. Das Repo wird erst umbenannt, wenn Orbit fertig
  ist.
- **Aussehen:** dunkel, plastische Knöpfe, Pink nur als Akzent. Gewählter Tab
  mit pinkem Unterstrich, Auswahl in Listen dezent. Nichts nebenbei umbauen.
- **Kein Ausführen-Fenster**, kein Autostart im Taskmanager: Befehle startet
  das Startmenü, Autostart gehört in die Einstellungen. Der Taskmanager sieht
  aus wie die übrigen Programme, nicht wie der von Windows.
- **Kleine Fenster:** Programme passen sich an (Leisten brechen um,
  Beschriftung über dem Regler, Symbole statt Seitenleiste) und haben eine
  Mindestgröße, die auch beim Kacheln gilt.
- **Fenster:** freier Modus als Standard, Mod+T kachelt, Mod allein öffnet das
  Startmenü.
- **Leiste:** Programme links, Startknopf mit Stern in der Mitte, rechts die
  Symbole und die Uhr.
- **Schriften:** Moritz-Fonts; alles, was sie nicht haben, aus
  Debian-Schriften.
- **Standardprogramme:** Dateimanager, Komet, mzed als Texteditor, Chromium
  für PDF.
- **System-Standards:** DNS dns.moritzlabs.de, dahinter 1.1.1.1; Zeit von
  ntp.moritzlabs.de, NTS von nts.moritzlabs.de über chrony.
- **Scrollen am Touchpad:** „PinkStarOS“ (wie Windows 11) als Standard,
  „Klassisch“ wählbar. Das Mausrad bleibt, wie es ist.

## Arbeiten am Laptop

- Nichts beenden, was nicht selbst gestartet wurde. Kein `pkill` oder
  `killall`, kein Neustart von Netzwerk-, SSH- oder Login-Diensten, solange
  jemand angemeldet ist. WLAN und Bluetooth nur lesen. Zugangsdaten nie in
  Repo, Skripte oder Logs.
- Sichtbares selbst am Bild prüfen, auf Deutsch und Englisch. Ehrlich sagen,
  was ungeprüft ist.
- GitHub Actions laufen nicht (Minuten aufgebraucht). Vor jedem Push lokal die
  Prüfungen aus [AGENTS.md](../AGENTS.md).
- Headless ansehen: `dev/shot.sh`; auf einer eigenen Konsole: `dev/show.sh`,
  beenden mit `dev/stop.sh` ([dev/README.md](../dev/README.md)).
