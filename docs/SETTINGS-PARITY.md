# Einstellungen: Abgleich mit GNOME und Windows 11

Stand der Einstellungs-App (`orbit-settings`) gegenüber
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
| WLAN | Ein/Aus, Netzwerke mit Signal und Sicherheit, verbinden mit Passwort, trennen, vergessen, neu suchen | vorhanden | NetworkManager über `orbit-system` |
| WLAN | Flugmodus | vorhanden | schaltet WLAN und Mobilfunk |
| WLAN | Firmennetzwerke (802.1X) mit eigenem CA-Zertifikat | vorhanden | alle Netzdienste |
| WLAN | Verstecktes Netzwerk, Hotspot, QR-Code | vorhanden | nur mit NetworkManager; am Gerät ungeprüft |
| Netzwerk | Kabelverbindung: Zustand, Geschwindigkeit, Adresse | vorhanden | nur Anzeige |
| Netzwerk | IP, Gateway, DNS je Verbindung ansehen | vorhanden | Abschnitt „Verbindungsdetails“ |
| Netzwerk | IP/DNS von Hand setzen, automatisch verbinden, getaktet | vorhanden | `nmcli` |
| Netzwerk | VPN ein/aus | vorhanden | gespeicherte VPN- und WireGuard-Profile |
| Netzwerk | VPN aus Datei (WireGuard, OpenVPN) | vorhanden | `nmcli connection import` |
| Netzwerk | Proxy: Server, SOCKS, Ausnahmen, Skript | vorhanden | `[proxy]` in `desktop.toml`; Umgebung neuer Programme und gsettings |
| Bluetooth | Ein/Aus, Geräte mit Typ und Akku, suchen, koppeln, verbinden, trennen, entfernen | vorhanden | BlueZ über `orbit-system`; Code-Abfrage beim Koppeln übernimmt die Leiste |
| Bluetooth | Dateien senden | bewusst nicht | im Dateimanager (Rechtsklick, `orbit-obex`) |
| Bluetooth | Dateien empfangen | vorhanden | `[bluetooth] receive_files`, ab Werk aus; jede Datei wird gefragt |
| Anzeigen | Anordnung durch Ziehen mit Einrasten, Skalierung 100 bis 300 % | vorhanden | schreibt `[[output]]` in `compositor.toml`, mit Rücknahme nach 15 s |
| Anzeigen | Auflösung, Bildwiederholrate | vorhanden | aus den Modi, die der Bildschirm meldet |
| Anzeigen | Spiegeln, Bildschirm aus | vorhanden | je Bildschirm „Inhalt“ und „Eingeschaltet“ |
| Anzeigen | Hauptbildschirm, Drehung | vorhanden | `primary`, `rotation` in `[[output]]` |
| Anzeigen | Automatisch drehen | vorhanden | `[display] auto_rotate` in `desktop.toml`, ab Werk aus. Nur für interne Bildschirme mit iio-sensor-proxy. Ausschalten hält die aktuelle Ausrichtung in der Sitzung fest. |
| Anzeigen | Nachtmodus mit Zeitplan und Stärke | vorhanden | `[night]` in `desktop.toml`, Gammakurve der Grafikkarte |
| Anzeigen | HDR mit Helligkeit von Weiß | vorhanden | `orbit-comp/src/colour`; an keinem HDR-Bildschirm geprüft |
| Anzeigen | Variable Bildwiederholrate | vorhanden | ohne Schalter, nur bei Vollbild |
| Ton | Ausgabe- und Eingabegerät, Lautstärke, stumm, Lautstärke je Programm | vorhanden | Tondienst über `orbit-system` |
| Ton | Balance, Betriebsart und Anschluss des Geräts, Testton links/rechts, Pegel des Mikrofons | vorhanden | Testton und Pegel über `pw-play`, `pw-record` |
| Ton | Töne bei Meldungen und Signalton, Lautstärke dafür | vorhanden | `[sounds]`; `orbit-notifyd` erzeugt und spielt sie |
| Energie | Akkustand mit Restzeit, Energieprofil | vorhanden | UPower, power-profiles-daemon |
| Energie | Energiesparen unter einem Ladestand | vorhanden | `[idle] saver_below` in Prozent, ab Werk aus (0). Die Leiste der aktiven Sitzung hält das Profil im Akkubetrieb über `HoldProfile`. Am Netzteil und beim Sitzungswechsel gibt sie es frei. Manuelle Auswahl hat Vorrang. |
| Energie | Akkuverlauf | vorhanden | Bis zu fünf Messpunkte der letzten 24 Stunden je Systemakku aus UPower. Beim Öffnen und über „Verlauf aktualisieren“ neu gelesen. |
| Energie | Bildschirm aus nach, Sperren nach | vorhanden | `[idle]` in `desktop.toml`, der Compositor wertet es aus |
| Energie | Sperren vor Bereitschaft/Ruhezustand und beim Zuklappen | vorhanden | immer an (Compositor), wird als Hinweis gezeigt |
| Energie | Verhalten von Deckel (Akku, Netzteil) und Ein/Aus-Taste | vorhanden | `orbit-admin` über pkexec schreibt `logind.conf.d` |
| Energie | Automatische Bereitschaft (Akku, Netzteil), Akkustand in Prozent in der Leiste | vorhanden | `[idle]`, `[panel] battery_percent` |
| Energie | Akkus von Geräten, Warnung bei wenig Ladung | vorhanden | UPower; auch in der Leiste. Echte Geräte ungeprüft |
| Multitasking | Kachelmodus, Anzahl der Arbeitsflächen, aktive Ecken | vorhanden | `[desktops] count` (1 bis 9) in `desktop.toml`, `[corners]` in `input.toml`; Kachelmodus per Tastenkürzel, Geste oder Ecke |
| Darstellung | Hintergrund (Motive, eigenes Bild, Füllart, Farbe, Verlauf, Wechsel), Akzentfarbe | vorhanden | |
| Darstellung | Flächen: klassisch (Graphit) oder OLED-Schwarz | vorhanden | `[appearance] theme`; GTK und Qt über `PinkStarOS-OLED` |
| Darstellung | Hell/Dunkel | bewusst nicht | PinkStarOS hat ein dunkles Design |
| Apps | Standardprogramme (Browser, E-Mail, Dateien, Editor, Terminal, Bilder, Musik, Video) | vorhanden | `mimeapps.list`, `[default-apps]` |
| Apps | Je Programm: Dateitypen, Berechtigungen, Speicher, deinstallieren | teilweise | Dateitypen unter „Standardprogramme“, Berechtigungen unter „Datenschutz“; Speicher und Deinstallieren fehlen |
| Apps | Wechselmedien (Aktion beim Einstecken) | vorhanden | `[drives]` in `desktop.toml`: je Art (USB-Laufwerk, Karte, Disc, Handy) fragen, öffnen oder nichts tun |
| Benachrichtigungen | Nicht stören, Ruhezeit, Anzeigedauer, je Programm an/aus | vorhanden | `[notifications]` in `desktop.toml` |
| Benachrichtigungen | Auf dem Sperrbildschirm zeigen | vorhanden | nennt die Programme, nie den Inhalt |
| Suche | Suchorte, Suchanbieter | vorhanden | Seite „Suche“, `[search]` in `desktop.toml`: Programme, Einstellungen, Dateien nach Namen; ohne Index und ohne Internet, keine Anbieter anderer Programme |
| Online-Konten | alle | bewusst nicht | nicht Teil dieses Auftrags |
| Freigabe | Dateifreigabe, Medienfreigabe, Fernanmeldung | teilweise | Seite „Freigaben“: SSH (`ssh.service`) und Ordner über Samba, beide aus, bis jemand sie einschaltet; geändert wird über `orbit-admin`. Ordner stehen in `/etc/samba/pinkstaros.conf`, nur mit Passwort, ohne Gäste. Medienfreigabe (DLNA) und WebDAV fehlen |
| Maus und Tastfeld | Zeigergeschwindigkeit (Maus und Tastfeld getrennt), Scrolltempo und -richtung, Linkshänder, Beschleunigung, mittlere Taste, Doppelklick, Testfeld | vorhanden | `input.toml` |
| Maus und Tastfeld | Tippen, Ziehen, Klickarten, Zweifinger-, Rand- und Kreisscrollen, beim Tippen aus, mit Maus aus, Wischgesten | vorhanden | `[touchpad]`, `[gestures]` in `input.toml` |
| Maus und Tastfeld | Zeigergröße | vorhanden | `[cursor] size` |
| Tastatur | Eingabequellen: hinzufügen, entfernen, Reihenfolge, Variante | vorhanden | XKB-Regelliste |
| Tastatur | Tastenwiederholung mit Testfeld | vorhanden | |
| Tastatur | Tastenkürzel ansehen, ändern, abschalten, einzeln und alle zurücksetzen, Konflikte | vorhanden | `[keys]` in `compositor.toml` |
| Tastatur | Eigene Tastenkürzel für Programme und Befehle anlegen | vorhanden | `spawn <befehl>` in `[keys]` |
| Tastatur | Compose-Taste, Feststelltaste, Taste zum Wechseln der Belegung | vorhanden | XKB-Optionen in `[keyboard] options` |
| Tastatur | Belegung je Fenster, Num-Taste beim Start | vorhanden | `[keyboard]`, Umschalten mit Super+Leertaste oder in der Leiste |
| Farbe | Farbprofile je Bildschirm: ICC-Datei oder Angaben des Bildschirms | vorhanden | Matrix-Profile mit `vcgt`; Profile nur aus Tabellen gehen nicht |
| Drucker | Suchen, hinzufügen (ohne Treiber), Standard, anhalten, entfernen, Testseite, Aufträge ansehen und abbrechen | vorhanden | eigener IPP-Client (`backend/print`), Änderungen über `cups-pk-helper`; mit `ippeveprinter` geprüft |
| Drucker | Ältere Drucker | vorhanden | `print/driver.rs` fragt den Drucker und wählt unter den Treibern von CUPS; Modell, sonst PostScript oder PCL |
| Barrierefreiheit | Textgröße, Zeigergröße, Bewegung reduzieren, Tastenwiederholung aus | vorhanden | eigene Seite, dieselben Werte wie auf den Fachseiten |
| Barrierefreiheit | Hoher Kontrast | vorhanden | `orbit-look`, gilt in allen Programmen und Fensterrahmen |
| Barrierefreiheit | Einrastfunktion, langsame Tasten, Springtasten, Maustasten | vorhanden | `orbit-comp/src/access.rs` |
| Barrierefreiheit | Lupe, Farbfilter, Bildschirmtastatur, Aufblitzen | vorhanden | Compositor, `orbit-osk` |
| Barrierefreiheit | Bildschirmleser | vorhanden | eigene Programme sprechen selbst (`orbit-kit/src/speech.rs`, speech-dispatcher), für andere startet Orca; Inhalt des Terminals und freies Lesen ohne Fokus fehlen |
| Datenschutz und Sicherheit | Bildschirmsperre (Zeiten) | vorhanden | unter „Energie“ |
| Datenschutz und Sicherheit | Ortung, Kamera, Mikrofon, Dateiverlauf, Papierkorb leeren | vorhanden | Seiten „Datenschutz“ und „Speicher“; Portal-Berechtigungsspeicher, gilt für Programme, die über das Portal fragen |
| Datenschutz und Sicherheit | Thunderbolt, Secure Boot | vorhanden | Seite „Gerätesicherheit“: `bolt` und `/sys/firmware/efi`. Secure Boot lässt sich nur im UEFI umstellen |
| System: Region und Sprache | Sprache der eigenen Programme, Systemsprache, Formate | vorhanden | `[locale]`, locale1 |
| System: Datum und Zeit | Automatische Zeit, Zeitzone mit Suche, 24-Stunden-Format | vorhanden | timedate1 |
| System: Datum und Zeit | Zeit von Hand stellen, Wochenbeginn, Wochennummern | vorhanden | `timedate1.SetTime`, `[panel] week_starts` |
| System: Datum und Zeit | Automatische Zeitzone | vorhanden | `orbit-timezone` mit GeoClue, ab Werk aus |
| System: Benutzer | Eigenes Bild (Vorlagen, Datei, Zuschnitt), Name, Passwort mit Stärke | vorhanden | AccountsService, PAM; ohne AccountsService Bild nach `~/.face` |
| System: Benutzer | Konten anlegen, löschen, Administrator | vorhanden | AccountsService |
| System: Benutzer | Automatische Anmeldung nach dem Einschalten | vorhanden | `/etc/pinkstaros/autologin`, gelesen von `orbit-greeterd`; am Gerät ungeprüft |
| System: Benutzer | Fingerabdruck | vorhanden | `fprintd`; entsperrt nur den Bildschirm. Nie mit einem echten Sensor geprüft |
| System: Fernzugriff | Bildschirmfreigabe, Fernanmeldung | teilweise | ScreenCast bindet die Freigabe an die Portalverbindung und die App. Nach Verbindungsabbruch endet der Stream. RDP/VNC-Dienst und Eingabe über libei fehlen. |
| System: Info | Name des Geräts, System, Kernel, Prozessor, Speicher, Grafik, Platz, kopieren, Lizenzen | vorhanden | |
| System: Info | Gerätenamen ändern | vorhanden | hostname1 |
| System: Software-Updates | alle | bewusst nicht | nicht Teil dieses Auftrags |

## Windows 11

| Bereich | Option | Status | Bemerkung |
|---|---|---|---|
| System | Anzeige: Anordnung, Skalierung, Auflösung, Frequenz, Spiegeln | vorhanden | siehe oben |
| System | Anzeige: Ausrichtung, Nachtmodus | vorhanden | siehe oben |
| System | Anzeige: HDR | vorhanden | siehe oben |
| System | Sound: Geräte, Lautstärke, Lautstärkemixer | vorhanden | |
| System | Benachrichtigungen, Nicht stören | vorhanden | |
| System | Fokus (Zeitplan für Nicht stören) | vorhanden | Ruhezeit |
| System | Netzbetrieb und Akku: Energiemodus, Bildschirm aus, Sperren | vorhanden | |
| System | Akkuverbrauch je App, Energiesparmodus ab Schwelle | teilweise | Schwelle und Verlauf vorhanden. UPower liefert keine Verbrauchswerte je App. |
| System | Speicher (Belegung, Aufräumen, Warnung bei wenig Platz) | vorhanden | `backend/storage.rs`, Warnung in der Leiste |
| System | Multitasking (Fenster andocken, Desktops) | teilweise | Kachelmodus per Tastenkürzel |
| System | Zwischenablage (Verlauf) | vorhanden | Super+V, `orbit-clipboard`; abschaltbar unter „Datenschutz“ |
| System | Remotedesktop, Projizieren | fehlt | siehe Fernzugriff |
| System | Info, Umbenennen des PCs | vorhanden | hostname1 |
| Bluetooth und Geräte | Bluetooth | vorhanden | |
| Bluetooth und Geräte | Maus, Touchpad, Gesten | vorhanden | siehe Maus und Tastfeld |
| Bluetooth und Geräte | Drucker und Scanner | teilweise | Drucker siehe oben; Scanner (SANE) fehlt |
| Bluetooth und Geräte | Kameras, Stift, Automatische Wiedergabe, USB | teilweise | Automatische Wiedergabe je Art des Mediums; Stift fehlt |
| Netzwerk und Internet | WLAN, Ethernet, VPN, Flugmodus | vorhanden | |
| Netzwerk und Internet | Mobiler Hotspot, Proxy | vorhanden | DFÜ bewusst nicht |
| Personalisierung | Hintergrund, Farben (Akzent), Sperrbildschirm-Hintergrund | teilweise | Sperrbildschirm nutzt den Hintergrund des Desktops |
| Personalisierung | Designs, Hell/Dunkel | teilweise | zwei dunkle Flächen, kein helles Design |
| Personalisierung | Taskleiste: Suchfeld, Desktop-Umschalter, Fenstertitel, Uhr (24 h, Sekunden, Datum) | vorhanden | genau das, was die Leiste auswertet; wirkt sofort |
| Personalisierung | Taskleiste: Symbole der Ecke | vorhanden | hinter dem Pfeil, Auswahl durch Ziehen |
| Personalisierung | Taskleiste: oben oder unten, automatisch ausblenden | vorhanden | `[panel] position`, `auto_hide` |
| Personalisierung | Start: angeheftete und zuletzt benutzte Programme | fehlt | das Startmenü verwaltet sie selbst (Kontextmenü) |
| Personalisierung | Schriftarten | fehlt | fontconfig; die Oberfläche nutzt fest die Moritz-Schriften |
| Personalisierung | Textgröße | vorhanden | |
| Apps | Standard-Apps | vorhanden | |
| Apps | Autostart: Liste, abschalten, Programm oder Befehl hinzufügen | vorhanden | `~/.config/autostart` nach XDG |
| Apps | Installierte Apps, optionale Features | fehlt | gehört zum Softwareladen von PinkStarOS |
| Konten | Eigene Infos (Bild, Name), Kennwort | vorhanden | |
| Konten | Weitere Benutzer, Anmeldeoptionen (PIN, Fingerabdruck), E-Mail-Konten, Sicherung | teilweise | Benutzer vorhanden; Online-Dienste bewusst nicht |
| Zeit und Sprache | Datum und Uhrzeit, Sprache und Region | vorhanden | |
| Zeit und Sprache | Eingabe (Belegungen), Spracherkennung | teilweise | Belegungen vorhanden; Spracherkennung bewusst nicht |
| Barrierefreiheit | Textgröße, Mauszeiger, Animationseffekte | vorhanden | |
| Barrierefreiheit | Kontrastdesigns, Bildschirmlupe, Farbfilter, Einrastfunktion, Bildschirmtastatur | vorhanden | siehe oben |
| Barrierefreiheit | Sprachausgabe, Untertitel | teilweise | Sprachausgabe vorhanden, Untertitel fehlen |
| Datenschutz und Sicherheit | App-Berechtigungen, Geräteverschlüsselung, Mein Gerät suchen | teilweise | Berechtigungen vorhanden |
| Windows Update | alle | bewusst nicht | Software-Updates sind nicht Teil dieses Auftrags |

## Reihenfolge für die Lücken

1. Benutzer: Fingerabdruck an einem Gerät mit Sensor prüfen.
2. Automatisches Drehen und Sperren an einem Gerät mit Lagesensor prüfen.
3. Scanner, Untertitel.
