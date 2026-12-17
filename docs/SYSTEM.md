# Systemdienste (`orbit-system`)

Die Bibliothek `crates/orbit-system` bindet die Systemdienste an, ohne
selbst etwas darzustellen. Leiste, OSD, Benachrichtigungen und die
Systemeinstellungen bauen darauf auf.

## Modell

- `System::start(Config)` startet genau einen Hintergrund-Thread
  (`orbit-system`). Darauf läuft die Laufzeitumgebung `zruntime`, die zbus 6
  ohnehin mitbringt: alle D-Bus-Verbindungen, Sockets, inotify und Timer.
- Der Client bekommt einen `EventReceiver`: eine Warteschlange mit eventfd.
  Der eventfd ist lesbar, solange Ereignisse warten. Einbindung in calloop:

  ```rust
  let (system, events) = System::start(Config::default())?;
  let fd = events.as_fd().try_clone_to_owned()?;
  handle.insert_source(Generic::new(fd, Interest::READ, Mode::Level), move |_, _, app| {
      for event in events.drain() { app.on_system_event(event); }
      Ok(PostAction::Continue)
  })?;
  ```

- Jedes Modul hat einen Zustands-Snapshot (`Clone`, `PartialEq`), lesbar mit
  `system.power().state()` usw. Ein Ereignis `Event::Power(PowerEvent::Changed(..))`
  usw. kommt nur, wenn sich der Snapshot wirklich geändert hat. Liegt noch ein
  älterer Snapshot desselben Moduls in der Warteschlange, wird er ersetzt:
  Ein beschäftigter Client bekommt den neuesten Stand einmal statt aller
  Zwischenschritte. Der ersetzte Snapshot behält seinen Platz und kann so vor
  später eingereihten Einzelereignissen ankommen; der Snapshot ist immer der
  aktuelle Stand.
- Aktionen kehren sofort zurück und liefern eine `ActionId`; das Ergebnis kommt
  als `Event::ActionFinished { id, result }`. Die UI blockiert nie.
- Einzelne Ereignisse ohne Snapshot: `PowerEvent::{Lock, Unlock,
  PrepareForSleep, PrepareForShutdown}`, `NetworkEvent::SecretsRequested`,
  `BluetoothEvent::AgentRequest`, `NotificationEvent::{Arrived, Closed}`.
- Fehlt ein Dienst, steht `Availability::Unavailable` im Snapshot, Aktionen
  enden mit `Error::Unavailable`. Erscheint der Dienst später
  (`NameOwnerChanged`), wird das Modul ohne Neustart verfügbar. Ein
  fehlerhafter Dienst wird erst nach dem nächsten Besitzerwechsel erneut
  versucht, es gibt keine Fehlerflut.
- Leerlauf: kein Polling. Alles läuft über D-Bus-Signale, inotify, Kernel-
  uevents und das Abo des Soundservers. Messung siehe unten.

## Module

| Modul | Quelle | Snapshot | Aktionen |
|---|---|---|---|
| `power` | UPower, power-profiles-daemon (`org.freedesktop.UPower.PowerProfiles`, sonst `net.hadess.PowerProfiles`), logind | Akku (Prozent, Zustand, Restzeit, Warnstufe, Symbol), Akkus von Geräten, Netzteil, Deckel, Profile, `CanX`, Sitzung (aktiv, gesperrt, Leerlauf), Inhibitoren | Suspend, Hibernate, HybridSleep, SuspendThenHibernate, PowerOff, Reboot (polkit interaktiv), Sitzung sperren, Locked- und Idle-Hinweis, Profil wechseln, Inhibitor nehmen und freigeben, `refresh_capabilities` |
| `backlight` | sysfs `/sys/class/backlight` (lesen), logind `Session.SetBrightness` (schreiben) | Geräte mit Typ, Wert, Maximum; `primary()` nach Kernel-Vorrang firmware > platform > raw | Wert oder Anteil setzen |
| `network` | NetworkManager (ObjectManager, ein Match-Regel für alles); für WLAN, das er nicht verwaltet: `orbit-netd`, iwd, ConnMan; ohne ihn der Kernel (sysfs, rtnetlink) | Gesamtzustand, Konnektivität, primäre und aktive Verbindungen, VPN, Geräte mit IPv4/IPv6, Access Points (SSID, Stärke, Sicherheit, verbunden, bekannt), gespeicherte Profile, Funkschalter; `wifi_networks()` je SSID der stärkste AP | WLAN, WWAN, Flugmodus, Netzwerk an/aus, Scan, verbinden (bekanntes Profil oder neues mit Passwort), aktivieren, trennen, Profil löschen, Secret Agent registrieren und beantworten |
| `bluetooth` | BlueZ (ObjectManager) | Adapter (an, sucht, sichtbar), Geräte (Name, Symbol, Art, gekoppelt, vertraut, verbunden, RSSI, Akku) | Adapter an/aus, sichtbar, Suche, koppeln, verbinden, trennen, vertrauen, entfernen, Pairing-Agent registrieren und beantworten (PIN, Passkey, Bestätigung, Autorisierung) |
| `audio` | PulseAudio-Protokoll (pipewire-pulse oder PulseAudio) | Server, Standard-Aus- und Eingang, Geräte mit Lautstärke je Kanal, Stumm, Ports, Symbol; Wiedergabe- und Aufnahmeströme der Programme; `microphone_in_use()` | Lautstärke und Stumm für Geräte und Ströme, Standardgerät, Port, Strom verschieben |
| `time` | timedated, localed, tzdata `zone1970.tab` | Zeitzone, NTP, synchronisiert, RTC, Locale, Tastaturlayout | Zeitzone, NTP, Uhrzeit, Locale, Tastaturlayout setzen; `time::timezones()` |
| `notifications` | eigener Server `org.freedesktop.Notifications` 1.2 | Popups, Warteschlange, Verlauf, Nicht stören, Einstellungen je Anwendung | Aktion auslösen (mit Aktivierungstoken), verwerfen, Popup ausblenden, Verlauf leeren, Nicht stören, Anwendungseinstellungen |
| `messages` | Dienst für Benachrichtigungen | keiner | Meldung des Desktops zeigen, ersetzen, zurücknehmen |
| `tray` | eigener `org.kde.StatusNotifierWatcher` plus Host, `com.canonical.dbusmenu` | Elemente mit Titel, Status, Symbolname und Pixmaps (ARGB, `to_rgba()`), Tooltip, Menü als Baum | Aktivieren, sekundär, Kontextmenü, Scrollen, Menüeintrag geklickt, Menü öffnet/schließt |

Benutzerkonten deckt `orbit-auth` ab; dieses Crate enthält dafür nichts.

## Einzelheiten

- logind: Die eigene Sitzung kommt aus `XDG_SESSION_ID`, sonst aus der PID,
  sonst aus der Display-Sitzung des Benutzers. Die `CanX`-Antworten haben kein
  Änderungssignal; sie werden beim Start gelesen und mit
  `refresh_capabilities()` aufgefrischt (etwa vor dem Öffnen des
  Ausschalten-Menüs). Inhibitoren werden neu gelesen, wenn sich
  `BlockInhibited` oder `DelayInhibited` ändern.
- timedated und localed starten nur bei Bedarf und beenden sich im Leerlauf.
  Das Modul startet sie einmal für den ersten Snapshot, behält ihn, solange
  sie weg sind, und liest neu, wenn sie wiederkommen. `NTPSynchronized` hat
  kein Änderungssignal und wird bei jeder anderen Meldung mitgelesen.
- Helligkeit: inotify auf die Geräteverzeichnisse und `brightness` meldet
  Schreibzugriffe (logind, andere Werkzeuge), der uevent-Socket des Kernels
  meldet Hotkey-Änderungen der Firmware sowie neue und entfernte Geräte.
- Netzwerk: Der Secret Agent wird nur auf Anfrage registriert
  (`register_secret_agent`), damit genau ein Prozess die Passwortdialoge
  zeigt. `SecretRequest::wanted` nennt die abzufragenden Schlüssel (`psk`,
  `wep-key0`, `password`). Antwort mit `provide_secrets(id, Some(map))` oder
  `None` (Abbruch, Fehler `UserCanceled` an NetworkManager). Geheimnisse
  speichert NetworkManager selbst.
- Netzwerk ohne NetworkManager: `Device::manager` sagt, wer ein Gerät
  verwaltet, Aktionen gehen dorthin. Ein anderer Dienst beschreibt nur
  Geräte, die NetworkManager liegen lässt. Für WLAN, um das sich niemand
  kümmert, startet das Modul `orbit-netd` über D-Bus.
  `connect_enterprise` nimmt eine Anmeldung nach 802.1X (`Enterprise`);
  `certificate::read` liest CA-Zertifikate in DER und PEM.
- `orbit-netd` (root, `org.pinkstaros.Net`): spricht mit einem
  wpa_supplicant, der für eine Schnittstelle allein läuft (ifupdown,
  systemd-networkd, dhcpcd). Scheitert eine Verbindung, gilt wieder das alte
  Netz und nichts wird gespeichert. Gespeichert wird dort, wo der Start die
  Netze liest: in der Konfigurationsdatei, oder bei `wpa-ssid` in
  `/etc/network/interfaces` einmalig in einer eigenen
  (`/etc/wpa_supplicant/orbit-<Schnittstelle>.conf`); das Original bleibt
  als `/etc/network/interfaces.before-pinkstar`. Erzeugte Konfigurationen
  (netplan) bleiben unberührt, die Wahl gilt dann bis zum Neustart. Rechte
  über polkit: `org.pinkstaros.net.control` und `.modify`.
- DNS: `SetDns` schreibt
  `/etc/systemd/resolved.conf.d/90-pinkstaros.conf`. Lösen Namen danach nicht
  mehr auf, kommt die alte Datei zurück.
- Bluetooth: Der Agent hat die Fähigkeit `KeyboardDisplay` und wird
  Standard-Agent. Antwort mit `agent_reply(id, AgentReply::...)`.
- Audio: Verbindung über `PULSE_SERVER` oder `$XDG_RUNTIME_DIR/pulse/native`.
  Ist kein Server da, wartet das Modul mit inotify auf den Socket. Lautstärke
  1.0 = 100 % (Rohwert 65536), Änderungen erhalten die Balance der Kanäle.
  Monitor-Quellen sind ausgeblendet.
- Benachrichtigungen: Der Name wird nie einem laufenden Server weggenommen
  (außer mit `ServerConfig::replace_existing`); das Modul reiht sich ein und
  übernimmt, sobald der Name frei wird. Ablauf: neue Meldungen werden Popup
  (höchstens `max_popups`, weitere warten, kritische zuerst). Nach dem Timeout
  (`-1`: `default_timeout`, `0`: nie, kritisch: nie) wandert ein Popup in den
  Verlauf und bleibt offen, seine Aktionen funktionieren weiter. `transient`
  und Anwendungen ohne Verlauf werden stattdessen mit Grund 1 geschlossen.
  Nicht stören schickt alles außer kritischen Meldungen direkt in den Verlauf.
  `replaces_id` ersetzt an Ort und Stelle. Nicht `resident` schließt nach einer
  Aktion (Grund 2). Unterstützte Hints: `urgency`, `category`,
  `desktop-entry`, `image-data` (auch `image_data`, `icon_data`),
  `image-path`, `transient`, `resident`, `action-icons`, `suppress-sound`,
  `sound-file`, `sound-name`. `Notification::body_plain()` entfernt Markup.
- Tray: Im Modus `WatcherAndHost` übernimmt das Modul den Watcher-Namen nur,
  wenn ihn niemand hat, und räumt Elemente beendeter Programme auf. Der Host
  spricht immer über den Bus mit dem jeweiligen Watcher. Aufrufe an
  Anwendungen haben 3 s Zeitlimit, damit ein hängendes Programm nichts
  aufhält.

## Prüfung

- Unit-Tests für alle reine Logik (Snapshot-Aufbau, Notification-Modell,
  Parser, Lautstärke-Skalierung, Fehlerzuordnung, Warteschlange).
- Integrationstests in `tests/`: je Test ein privater `dbus-daemon` mit
  Mock-Diensten aus zbus (UPower, Profile, logind, NetworkManager mit Secret
  Agent, BlueZ mit Agent, timedated, localed, Tray-Element mit dbusmenu,
  Notification-Client), ein Mock-Soundserver mit dem PulseAudio-Protokoll
  samt Neustart und ein falsches sysfs-Verzeichnis für die Helligkeit.
  Schreibende Aktionen laufen nur gegen diese Mocks. Ohne installiertes
  `dbus-daemon` (Paket `dbus-daemon`) werden die Bus-Tests mit Hinweis
  übersprungen; Audio- und Helligkeitstests brauchen keinen Bus.
- `cargo run -p orbit-system --example sysdump -- [--secs N] [--serve]`
  gibt alle Snapshots des echten Rechners nur lesend aus, schreibt danach
  N Sekunden (Standard 30) Ereignisse mit und misst die CPU-Zeit.
