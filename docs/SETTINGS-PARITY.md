# Einstellungen: Abgleich mit GNOME und Windows 11

Stand der Einstellungs-App (`pinkstar-settings`) gegenüber
gnome-control-center und den Einstellungen von Windows 11. Status:

- **vorhanden**: in der App, gegen das Demo-System bedient; wo ein
  Systemdienst dahintersteht, auf dem Zielgerät noch abzunehmen.
- **teilweise**: ein Teil ist da, der Rest steht in der Bemerkung.
- **fehlt**: noch nicht gebaut; die Bemerkung nennt den Dienst, über den es
  ginge, und was davor fehlt.
- **bewusst nicht**: nicht Teil dieses Desktops oder dieses Auftrags.

## gnome-control-center

| Bereich | Option | Status | Bemerkung |
|---|---|---|---|
| WLAN | Ein/Aus, Netzwerke mit Signal und Sicherheit, verbinden mit Passwort, trennen, vergessen, neu suchen | vorhanden | NetworkManager über `pinkstar-system` |
| WLAN | Flugmodus | vorhanden | schaltet WLAN und Mobilfunk |
| WLAN | Firmennetzwerke (802.1X) mit eigenem CA-Zertifikat | vorhanden | alle Netzdienste |
| WLAN | Verstecktes Netzwerk, Hotspot, QR-Code | fehlt | NetworkManager `AddAndActivateConnection` mit AP-Einstellungen |
| Netzwerk | Kabelverbindung: Zustand, Geschwindigkeit, Adresse | vorhanden | nur Anzeige |
| Netzwerk | IP, Gateway, DNS je Verbindung ansehen | vorhanden | Abschnitt „Verbindungsdetails“ |
| Netzwerk | IP/DNS von Hand setzen, automatisch verbinden, getaktet | fehlt | NetworkManager `Settings.Connection.Update` |
| Netzwerk | VPN ein/aus | vorhanden | gespeicherte VPN- und WireGuard-Profile |
| Netzwerk | VPN anlegen/importieren, Proxy | fehlt | NetworkManager `Settings.AddConnection`; Proxy über die Portal-Einstellungen |
| Bluetooth | Ein/Aus, Geräte mit Typ und Akku, suchen, koppeln, verbinden, trennen, entfernen | vorhanden | BlueZ über `pinkstar-system`; Code-Abfrage beim Koppeln übernimmt die Leiste |
| Bluetooth | Dateien senden | bewusst nicht | OBEX gehört in den Dateimanager |
| Anzeigen | Anordnung durch Ziehen mit Einrasten, Skalierung 100 bis 300 % | vorhanden | schreibt `[[output]]` in `compositor.toml`, mit Rücknahme nach 15 s |
| Anzeigen | Auflösung, Bildwiederholrate | vorhanden | aus den Modi, die der Bildschirm meldet |
| Anzeigen | Spiegeln, Bildschirm aus | vorhanden | je Bildschirm „Inhalt“ und „Eingeschaltet“ |
| Anzeigen | Hauptbildschirm, Drehung | vorhanden | `primary`, `rotation` in `[[output]]`; am Gerät ungeprüft |
| Anzeigen | Nachtmodus mit Zeitplan und Stärke | vorhanden | `[night]` in `desktop.toml`, Gammakurve der Grafikkarte; am Gerät ungeprüft |
| Anzeigen | HDR, variable Bildwiederholrate | fehlt | Compositor |
| Ton | Ausgabe- und Eingabegerät, Lautstärke, stumm, Lautstärke je Programm | vorhanden | Tondienst über `pinkstar-system` |
| Ton | Balance, Profil/Anschluss des Geräts, Testton, Warnton, Pegelanzeige | fehlt | Karten-Profile und Peak-Monitor des Tondienstes; Testton braucht eine Wiedergabe-Bibliothek |
| Energie | Akkustand mit Restzeit, Energieprofil | vorhanden | UPower, power-profiles-daemon |
| Energie | Bildschirm aus nach, Sperren nach | vorhanden | `[idle]` in `desktop.toml`, der Compositor wertet es aus |
| Energie | Sperren vor Bereitschaft/Ruhezustand und beim Zuklappen | vorhanden | immer an (Compositor), wird als Hinweis gezeigt |
| Energie | Verhalten von Deckel und Ein/Aus-Taste | teilweise | Anzeige aus logind; ändern geht nur über `logind.conf` (root) |
| Energie | Automatische Bereitschaft, Akkustand in Prozent in der Leiste, Akkus von Geräten | fehlt | Bereitschaft: `[idle]` plus logind `Suspend`; Geräteakkus: UPower-Geräteliste |
| Multitasking | Kachelmodus, Arbeitsflächen | teilweise | Tastenkürzel dafür sind einstellbar; Schalter für aktive Ecken, Anzahl der Arbeitsflächen fehlen (Compositor hat feste neun) |
| Darstellung | Hintergrund (Motive, eigenes Bild, Füllart, Farbe, Verlauf, Wechsel), Akzentfarbe | vorhanden | |
| Darstellung | Hell/Dunkel | bewusst nicht | PinkStarOS hat ein dunkles Design |
| Apps | Standardprogramme (Browser, E-Mail, Dateien, Editor, Terminal, Bilder, Musik, Video) | vorhanden | `mimeapps.list`, `[default-apps]` |
| Apps | Je Programm: Dateitypen, Berechtigungen, Speicher, deinstallieren | fehlt | Dateitypen: `mimeapps.list`; Berechtigungen: Portal-Berechtigungsspeicher |
| Apps | Wechselmedien (Aktion beim Einstecken) | teilweise | Einbinden und Hinweis mit Öffnen und Auswerfen (`pinkstar-automount`), keine Auswahl je Medium |
| Benachrichtigungen | Nicht stören, Anzeigedauer, je Programm an/aus | vorhanden | `desktop.toml`, `notifications-apps.toml` |
| Benachrichtigungen | Auf dem Sperrbildschirm zeigen | fehlt | Sperrbildschirm zeigt noch keine |
| Suche | Suchorte, Suchanbieter | fehlt | die Suche des Startmenüs kennt nur Programme |
| Online-Konten | alle | bewusst nicht | nicht Teil dieses Auftrags |
| Freigabe | Dateifreigabe, Medienfreigabe, Fernanmeldung | fehlt | SSH: systemd-Unit `ssh.service` über systemd1 (braucht polkit); Dateien: Samba/WebDAV wären neue Dienste |
| Maus und Tastfeld | Zeigergeschwindigkeit (Maus und Tastfeld getrennt), Scrolltempo und -richtung, Linkshänder, Beschleunigung, mittlere Taste, Doppelklick, Testfeld | vorhanden | `input.toml` |
| Maus und Tastfeld | Tippen, Ziehen, Klickarten, Zweifinger-, Rand- und Kreisscrollen, beim Tippen aus, mit Maus aus, Wischgesten | vorhanden | `[touchpad]`, `[gestures]` in `input.toml` |
| Maus und Tastfeld | Zeigergröße | vorhanden | `[cursor] size` |
| Tastatur | Eingabequellen: hinzufügen, entfernen, Reihenfolge, Variante | vorhanden | XKB-Regelliste |
| Tastatur | Tastenwiederholung mit Testfeld | vorhanden | |
| Tastatur | Tastenkürzel ansehen, ändern, abschalten, einzeln und alle zurücksetzen, Konflikte | vorhanden | `[keys]` in `compositor.toml` |
| Tastatur | Eigene Tastenkürzel für Befehle anlegen | fehlt | `spawn <befehl>` kennt der Compositor schon; es fehlt nur der Dialog |
| Tastatur | Compose-Taste, Taste für Sonderzeichen, Belegung je Fenster | fehlt | XKB-Optionen (`[keyboard] options` gibt es schon) |
| Farbe | Farbprofile | fehlt | colord; der Compositor wendet noch keine Profile an |
| Drucker | Drucker anzeigen, hinzufügen, Warteschlange | fehlt | CUPS über IPP (`localhost:631`): lesen ginge mit einem kleinen IPP-Client ohne libcups; Plan: erst Liste und Aufträge, dann Hinzufügen über `CUPS-Add-Modify-Printer` |
| Barrierefreiheit | Textgröße, Zeigergröße, Bewegung reduzieren, Tastenwiederholung aus | vorhanden | eigene Seite, dieselben Werte wie auf den Fachseiten |
| Barrierefreiheit | Hoher Kontrast | fehlt | braucht ein zweites Theme im Kit |
| Barrierefreiheit | Einrastfunktion, langsame Tasten, Springtasten, Maustasten | fehlt | XKB-AccessX im Compositor |
| Barrierefreiheit | Bildschirmleser, Vergrößerung, Bildschirmtastatur, optische Warnsignale | fehlt | AT-SPI im Kit bzw. Zoom im Compositor |
| Datenschutz und Sicherheit | Bildschirmsperre (Zeiten) | vorhanden | unter „Energie“ |
| Datenschutz und Sicherheit | Ortung, Kamera, Mikrofon, Dateiverlauf, Papierkorb leeren, Diagnose | fehlt | Portal-Berechtigungsspeicher; Verlauf und Papierkorb im Dateimanager |
| Datenschutz und Sicherheit | Thunderbolt, Secure Boot | fehlt | bolt bzw. Anzeige aus `/sys/firmware/efi` |
| System: Region und Sprache | Sprache der eigenen Programme, Systemsprache, Formate | vorhanden | `[locale]`, locale1 |
| System: Datum und Zeit | Automatische Zeit, Zeitzone mit Suche, 24-Stunden-Format | vorhanden | timedate1 |
| System: Datum und Zeit | Zeit von Hand stellen, automatische Zeitzone, Wochenbeginn, Wochennummern | fehlt | `timedate1.SetTime`; Zeitzone: GeoClue; Wochenbeginn braucht Kalender im Kit und in der Leiste |
| System: Benutzer | Eigenes Bild (Vorlagen, Datei, Zuschnitt), Name, Passwort mit Stärke | vorhanden | AccountsService, PAM; ohne AccountsService Bild nach `~/.face` |
| System: Benutzer | Liste aller Konten | vorhanden | nur Anzeige |
| System: Benutzer | Konten anlegen, löschen, Administrator, automatische Anmeldung, Fingerabdruck | fehlt | AccountsService `CreateUser`/`DeleteUser`/`SetAccountType`/`SetAutomaticLogin`; fprintd |
| System: Fernzugriff | Bildschirmfreigabe, Fernanmeldung | fehlt | braucht einen RDP/VNC-Dienst und das ScreenCast-Portal |
| System: Info | Name des Geräts, System, Kernel, Prozessor, Speicher, Grafik, Platz, kopieren, Lizenzen | vorhanden | |
| System: Info | Gerätenamen ändern | fehlt | hostname1 `SetStaticHostname` |
| System: Software-Updates | alle | bewusst nicht | nicht Teil dieses Auftrags |

## Windows 11

| Bereich | Option | Status | Bemerkung |
|---|---|---|---|
| System | Anzeige: Anordnung, Skalierung, Auflösung, Frequenz, Spiegeln | vorhanden | siehe oben |
| System | Anzeige: Ausrichtung, Nachtmodus | vorhanden | siehe oben |
| System | Anzeige: HDR | fehlt | Compositor |
| System | Sound: Geräte, Lautstärke, Lautstärkemixer | vorhanden | |
| System | Benachrichtigungen, Nicht stören | vorhanden | |
| System | Fokus (Zeitplan für Nicht stören) | fehlt | Zeitplan im Benachrichtigungsdienst der Shell |
| System | Netzbetrieb und Akku: Energiemodus, Bildschirm aus, Sperren | vorhanden | |
| System | Akkuverbrauch je App, Energiesparmodus ab Schwelle | fehlt | UPower-Verlauf; Schwelle über power-profiles-daemon |
| System | Speicher (Belegung, Aufräumen) | fehlt | Anzeige ginge aus statvfs; Aufräumen gehört in den Dateimanager |
| System | Multitasking (Fenster andocken, Desktops) | teilweise | Kachelmodus per Tastenkürzel |
| System | Zwischenablage (Verlauf) | fehlt | braucht einen Verlauf in der Shell |
| System | Remotedesktop, Projizieren | fehlt | siehe Fernzugriff |
| System | Info, Umbenennen des PCs | teilweise | Umbenennen fehlt (hostname1) |
| Bluetooth und Geräte | Bluetooth | vorhanden | |
| Bluetooth und Geräte | Maus, Touchpad, Gesten | vorhanden | siehe Maus und Tastfeld |
| Bluetooth und Geräte | Drucker und Scanner | fehlt | CUPS, SANE |
| Bluetooth und Geräte | Kameras, Stift, Automatische Wiedergabe, USB | fehlt | UDisks2 für Wechselmedien; Rest ohne Debian-Standarddienst |
| Netzwerk und Internet | WLAN, Ethernet, VPN, Flugmodus | vorhanden | VPN nur ein/aus |
| Netzwerk und Internet | Mobiler Hotspot, Proxy, DFÜ, erweiterte Adaptereinstellungen | fehlt | NetworkManager |
| Personalisierung | Hintergrund, Farben (Akzent), Sperrbildschirm-Hintergrund | teilweise | Sperrbildschirm nutzt den Hintergrund des Desktops |
| Personalisierung | Designs, Hell/Dunkel | bewusst nicht | ein Design |
| Personalisierung | Taskleiste: Suchfeld, Desktop-Umschalter, Fenstertitel, Uhr (24 h, Sekunden, Datum) | vorhanden | genau das, was die Leiste auswertet; wirkt sofort |
| Personalisierung | Taskleiste: Symbole der Ecke | vorhanden | hinter dem Pfeil, Auswahl durch Ziehen |
| Personalisierung | Taskleiste: Ausrichtung, automatisch ausblenden | fehlt | Leiste hat eine feste Anordnung |
| Personalisierung | Start: angeheftete und zuletzt benutzte Programme | fehlt | das Startmenü verwaltet sie selbst (Kontextmenü) |
| Personalisierung | Schriftarten | fehlt | fontconfig; die Oberfläche nutzt fest die Moritz-Schriften |
| Personalisierung | Textgröße | vorhanden | |
| Apps | Standard-Apps | vorhanden | |
| Apps | Installierte Apps, optionale Features, Autostart | fehlt | Autostart: `~/.config/autostart` nach XDG wäre klein und sinnvoll als Nächstes |
| Konten | Eigene Infos (Bild, Name), Kennwort | vorhanden | |
| Konten | Weitere Benutzer, Anmeldeoptionen (PIN, Fingerabdruck), E-Mail-Konten, Sicherung | fehlt | AccountsService, fprintd; Online-Dienste bewusst nicht |
| Zeit und Sprache | Datum und Uhrzeit, Sprache und Region | vorhanden | |
| Zeit und Sprache | Eingabe (Belegungen), Spracherkennung | teilweise | Belegungen vorhanden; Spracherkennung bewusst nicht |
| Barrierefreiheit | Textgröße, Mauszeiger, Animationseffekte | vorhanden | |
| Barrierefreiheit | Kontrastdesigns, Bildschirmlupe, Farbfilter, Sprachausgabe, Untertitel, Einrastfunktion, Bildschirmtastatur | fehlt | siehe oben |
| Datenschutz und Sicherheit | App-Berechtigungen, Geräteverschlüsselung, Mein Gerät suchen | fehlt | Portal-Berechtigungen; Verschlüsselung nur Anzeige (LUKS) |
| Windows Update | alle | bewusst nicht | Software-Updates sind nicht Teil dieses Auftrags |

## Reihenfolge für die Lücken

1. Anzeige: Hauptbildschirm, Drehung, danach Nachtmodus (alle zuerst im
   Compositor).
2. Maus und Tastfeld: Linkshänder, Beschleunigungsprofil,
   Scrollarten (Felder in `input.toml`, Auswertung im Compositor).
3. Netzwerk: IP/DNS von Hand, automatisch verbinden, verstecktes Netzwerk,
   VPN-Import.
4. Benutzer: Konten anlegen und löschen, automatische Anmeldung.
5. Tastatur: eigene Tastenkürzel, Compose-Taste; Tastaturhilfen (AccessX).
6. Ton: Geräteprofil, Balance, Pegelanzeige, Testton.
7. Info: Gerätenamen ändern; Datum: Zeit von Hand; Autostart.
8. Drucker über IPP.
9. Hoher Kontrast, Bildschirmleser und Vergrößerung (brauchen Arbeit im Kit
   und im Compositor).
