# Orbit

**Orbit** (Orbit DE, „Orbit Desktop Environment“) ist der Desktop von
PinkStarOS: Wayland-Compositor, Shell, Login-Manager und System-Programme,
komplett in Rust geschrieben. Das Terminal heißt **Komet**.

Orbit ist für PinkStarOS gemacht, Basis ist Debian 13. Quelltext und
[Lizenz](LICENSE) sind offen, er lässt sich also auch anderswo einsetzen;
geprüft wird er nur dort.

Version 1.0.0 läuft täglich auf einem Laptop. Was an echten Geräten noch nicht
geprüft ist, steht in [docs/HANDOFF.md](docs/HANDOFF.md).

| Thema | Dokument |
|---|---|
| Stand, Ungeprüftes und offene Arbeit | [docs/HANDOFF.md](docs/HANDOFF.md) |
| Architektur, Crate-Wahl, Designsprache | [docs/DESIGN.md](docs/DESIGN.md) |
| Einstellungen im Vergleich mit GNOME und Windows | [docs/SETTINGS-PARITY.md](docs/SETTINGS-PARITY.md) |
| Messwerte | [docs/PERFORMANCE.md](docs/PERFORMANCE.md) |
| Farben der Oberfläche | [docs/COLORS.md](docs/COLORS.md) |

## Programme

Dateimanager, Einstellungen, Komet (Terminal), Taskmanager, Rechner und
Bildbetrachter, der auch Videos abspielt. Dazu Anmeldung, Sperrbildschirm,
Dateidialog und Rechteabfrage. Alles auf Deutsch und Englisch, umschaltbar ohne
Neustart. Programme für X11, GTK und Qt laufen mit passendem Aussehen.

Die eigenen Programme passen sich kleinen Fenstern an. Jedes hat eine
Mindestgröße, die auch im Kachelmodus gilt, ebenso die Mindestgrößen fremder
Programme.

## Installieren

Für Debian 13 (amd64), am besten eine frische Installation ohne anderen
Desktop. Das Archiv mit allen Paketen steht bei den
[Veröffentlichungen](https://github.com/MadeByMoritz/orbit/releases):

    wget https://github.com/MadeByMoritz/orbit/releases/download/v1.0.0/orbit-1.0.0-amd64.tar.gz
    tar xf orbit-1.0.0-amd64.tar.gz
    sudo apt update
    sudo apt install ./orbit-1.0.0-amd64/*.deb
    sudo systemctl enable --now orbit-greeterd.service

`orbit-desktop` zieht alles andere aus Debian nach. Der letzte Befehl schaltet
das Anmeldebild ein; ein vorhandener Anmeldemanager (gdm, sddm, lightdm) muss
vorher abgeschaltet sein. Ein Browser ist nicht dabei: `sudo apt install chromium`.

Update: neuere Pakete genauso installieren, danach ab- und wieder anmelden.

Selbst bauen: [docs/PACKAGING.md](docs/PACKAGING.md).

## Bedienung

Mod ist die Super-Taste. Alle Belegungen stehen in
`~/.config/pinkstaros/compositor.toml` und greifen beim Speichern ohne Neustart.
Tastatur, Maus und Touchpad stehen in `input.toml`, Animationen in
`desktop.toml` im selben Ordner; auch sie gelten sofort.

### Freier Modus und Kachelmodus

Jeder Desktop startet im freien Modus: Fenster öffnen in ihrer Wunschgröße,
überlappen und bleiben, wo man sie hinschiebt. `Mod+T` schaltet den Desktop in
den Kachelmodus: Alle Fenster des Desktops, auch verdeckte und minimierte,
werden nebeneinander angeordnet. Nochmal `Mod+T` stellt Positionen, Größen,
Reihenfolge und den Minimiert-Zustand von vorher wieder her.

### Tastatur

| Tasten | Wirkung |
|---|---|
| `Mod+Enter` | Terminal öffnen |
| `Mod+Q` oder `Mod+Shift+Q` | Fenster schließen |
| `Mod+T` | Kachelmodus für diesen Desktop an/aus |
| `Mod+F` | Vollbild an/aus |
| `Mod+M` | Maximieren und wiederherstellen |
| `Mod+N` | Minimieren |
| `Mod+Shift+M` | Zuletzt minimiertes Fenster zurückholen |
| `Mod+Shift+Leertaste` | Einzelnes Fenster schwebend an/aus (im Kachelmodus) |
| `Mod+Pfeiltasten` | Fokus zum Nachbarfenster |
| `Mod+Shift+Pfeiltasten` | Fenster in diese Richtung verschieben |
| `Mod+Strg+Pfeiltasten` | Größe ändern: im Kachelmodus die Trennlinie in Pfeilrichtung verschieben, sonst das Fenster um 5 % des Bildschirms breiter/höher (rechts/unten) oder schmaler/niedriger (links/oben) |
| `Mod+1` bis `Mod+9` | Zu Desktop 1 bis 9 wechseln |
| `Mod+Shift+1` bis `9` | Aktives Fenster auf Desktop 1 bis 9 schieben |
| `Mod+Bild auf` / `Mod+Bild ab` | Terminal deckender / durchsichtiger (5-%-Schritte, 40 bis 100 %) |
| `Druck` | Bildschirmfoto des Bildschirms unter dem Zeiger |
| `Mod+Druck` | Bildschirmfoto des aktiven Fensters mit Rahmen |
| `Shift+Druck` | Bereich mit der Maus aufziehen (Größe wird angezeigt), loslassen macht das Foto, `Esc` oder rechte Taste bricht ab |
| `Mod+L` | Sperren (startet das Sperrprogramm, Standard `orbit-lock`) |
| `Mod+K` | Bildschirm oder Fenster auf ein Display übertragen: gespiegelt oder als zweiter Bildschirm (Google Cast, Miracast) |
| `Strg+Shift+Esc` | Taskmanager |
| `Mod+V` | Verlauf der Zwischenablage |
| `Mod` allein | Startmenü: tippen sucht Programme, Einstellungen und Dateien, `Enter` startet auch Befehle |
| `Strg+Alt+F1` bis `F12` | Auf eine Textkonsole wechseln (nicht umbelegbar) |

### Maus

| Aktion | Wirkung |
|---|---|
| Titelleiste ziehen | Fenster verschieben; im Kachelmodus umsortieren, mit Vorschau |
| Kante oder Ecke ziehen | Größe ändern; im Kachelmodus verschiebt das die Trennlinie |
| Doppelklick auf die Titelleiste | Maximieren und wiederherstellen |
| Knöpfe rechts in der Titelleiste | Minimieren, Maximieren, Schließen |
| `Mod` + Linksziehen | Verschieben, egal wo im Fenster |
| `Mod` + Rechtsziehen | Größe ändern, egal wo im Fenster |

### Ein- und ausschalten

In `input.toml`:

| Einstellung | Bedeutung |
|---|---|
| `[keyboard] layouts = ["de", "us"]` | Tastaturbelegungen, die erste gilt |
| `[keyboard] variants = ["nodeadkeys"]` | Variante je Belegung |
| `[keyboard] options = "caps:escape"` | XKB-Optionen, z. B. `grp:alt_shift_toggle` zum Umschalten |
| `[keyboard] repeat_delay`, `repeat_rate` | Tastenwiederholung (ms, pro Sekunde) |
| `[pointer] speed = 0.0` | Zeigergeschwindigkeit, -1.0 bis 1.0 |
| `[pointer] touchpad_scroll` | Scrollen mit zwei Fingern: `pinkstaros` (wie Windows 11) oder `classic` |
| `[pointer] natural_scroll`, `wheel_speed` | Mausrad umkehren, Tempo des Mausrads |
| `[pointer] left_handed`, `acceleration`, `middle_emulation`, `double_click_ms` | Linkshänder, Beschleunigung, beide Tasten als mittlere, Zeit für den Doppelklick |
| `[pointer] tap_to_click` | Antippen klickt (Touchpad) |
| `[touchpad] enabled` | `always`, `without-mouse` (aus, solange eine Maus steckt) oder `never` |
| `[touchpad] circle_scroll` | Scrollen im Kreis am Rand: `automatic` (runde Touchpads), `on`, `off` |
| `[touchpad] edge_scroll`, `scroll_speed`, `speed`, `click`, `tap_drag`, `drag_lock`, `disable_while_typing` | Rand statt zwei Finger, Tempo, Klickart, Ziehen, Ruhe beim Tippen |
| `[gestures] three_left`, `three_right`, `three_up`, `three_down` | Wischen mit drei Fingern: eine Aktion wie bei `[keys]` |

Alles davon steht auch in den Einstellungen unter „Maus und Touchpad“.

In `desktop.toml`: `[night]` wärmt abends die Farben (`mode` = `off`,
`schedule` oder `always`, `from`, `until`, `temperature` in Kelvin).
`[appearance] animations = false` schaltet Animationen aus,
`[idle] lock_after_minutes` und `screen_off_after_minutes` sperren bzw.
schalten den Bildschirm nach so vielen Minuten ohne Eingabe ab (0 = nie).
`[appearance] theme = "oled"` macht alle Flächen schwarz, `[panel] position`
(`bottom`, `top`) und `auto_hide` legen die Leiste fest. Jede Eingabe schaltet den Bildschirm wieder ein. Programme, die eine Inaktivitätssperre
setzen (Videos), halten beides auf, solange ihr Fenster sichtbar ist.

Bildschirmfotos landen als PNG mit Datum und Uhrzeit im Namen in
`Bilder/Bildschirmfotos` (Bilderordner aus `user-dirs.dirs`) und zugleich in
der Zwischenablage.

### Sperren

Gesperrt zeigt jeder Bildschirm nur das Sperrprogramm (oder Schwarz), alle
Tasten gehen an das Sperrprogramm, Tastenkürzel außer `Strg+Alt+F1` bis `F12`
sind aus. Stürzt das Sperrprogramm ab, bleibt der Bildschirm gesperrt und
schwarz, bis ein neu gestartetes Sperrprogramm entsperrt (`Mod+L` startet
es erneut). Fehlt das Sperrprogramm, sperrt der Compositor nicht und meldet
das im Log und per IPC-Ereignis `lock-failed`. Vor dem Ruhezustand wird
gesperrt.

In `compositor.toml`:

| Einstellung | Bedeutung |
|---|---|
| `[layout] gaps = 8` | Abstand zwischen Kacheln in Pixeln |
| `[terminal] opacity = 0.95` | Deckkraft neuer Terminal-Fenster (`1.0` = deckend) |
| `[terminal] app_ids = [...]` | Programme, die als Terminal gelten |
| `[terminal] command = ["komet"]` | Programm für `Mod+Enter` |
| `[cursor] theme`, `size` | Zeiger-Thema und -Größe |
| `[lock] command = ["orbit-lock"]` | Sperrprogramm |
| `[[output]]` mit `name`, `scale`, `x`, `y`, `rotation`, `primary` | Skalierung, Anordnung, Drehung (0, 90, 180, 270) und Hauptbildschirm |
| `[keys]` | Tastenbelegung, eine Zeile pro Kombination |

Eine ältere `compositor.toml` mit `[input]` und `[animations]` wird beim
ersten Start einmal umgezogen; die alte Fassung bleibt als
`compositor.toml.v1` liegen.

Eine Standard-Belegung schaltet man ab, indem man der Kombination die Aktion
`"none"` gibt, zum Beispiel `"Super+t" = "none"`. Eine kaputte Datei
führt zu Standardwerten und einer Warnung im Journal, nie zu einem schwarzen
Bildschirm. Der Hintergrund wird in `background.toml` eingestellt.

Aktionen für `[keys]`: `terminal`, `spawn <befehl>`, `close`, `fullscreen`,
`maximize`, `minimize`, `unminimize`, `toggle-floating`, `toggle-tiling`,
`keep-above`, `opacity <up|down>`, `focus|move|swap|resize <left|right|up|down>`,
`focus-output|move-to-output <richtung>`, `desktop <1-9|next|previous>`,
`move-to-desktop <1-9>`, `screenshot`, `screenshot-window`,
`screenshot-area`, `lock`, `screen-off`, `emit <name>`,
`reload-config`, `quit`.

### Kommandozeile

`orbitctl` steuert den laufenden Compositor:

    orbitctl state                    Bildschirme, Desktops und Fenster anzeigen
    orbitctl action toggle-tiling     eine Aktion auslösen (alle Aktionen von oben)
    orbitctl action desktop 2
    orbitctl action window <id> activate|minimize|close
    orbitctl action background-next   nächster Hintergrund
    orbitctl screenshot bild.png      Screenshot speichern
    orbitctl subscribe                Ereignisse mitlesen
    orbitctl reload                   Config neu laden
    orbitctl action logout            Abmelden: Fenster höflich schließen, dann beenden
    orbitctl quit                     Compositor beenden

## Bauen

    cargo build --release

Die Rust-Version ist in `rust-toolchain.toml` festgelegt.

## Lizenz

Eigener Code und eigene Assets stehen unter der Moritz Open License 1.0, siehe
[LICENSE](LICENSE). Die Projekte, auf denen der Desktop aufbaut, nennt
[CREDITS.md](CREDITS.md).

<picture>
  <source media="(prefers-color-scheme: dark)" srcset=".clanker/clanker-dark.svg">
  <img alt="Clanker Index" src=".clanker/clanker-light.svg">
</picture>
