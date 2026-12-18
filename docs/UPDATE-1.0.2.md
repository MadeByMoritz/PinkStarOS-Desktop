# Orbit 1.0.2 für Debian 13 (amd64)

Das Zusatzpaket aktualisiert auf einer vorhandenen Orbit-1.0.0-Installation den Compositor, die Leiste, Benachrichtigungen, Komet, Einstellungen, Bildschirmtastatur und orbitctl. Ein vorhandenes Zusatzpaket 1.0.1 wird ersetzt. Die Basispakete behalten ihre Versionsnummer.

Nach dem Herunterladen von Paket und SHA256SUMS im Downloadordner ausführen.

```sh
sha256sum -c SHA256SUMS
sudo apt install ./orbit-local-desktop_1.0.2-local1_amd64.deb
```

Arbeit speichern und neu anmelden. Der Bash-Hook für Komet greift bei einem Benutzerwechsel mit su. Das Paket nutzt dpkg-divert und sichert die Systemdatei /etc/bash.bashrc. Vor einem Wechsel zu einer neuen vollständigen Paketserie das Zusatzpaket mit `sudo apt remove orbit-local-desktop` entfernen. Dabei werden die ursprünglichen Programme wieder aktiv.

## Eine Taste deaktivieren oder ändern

1. **Einstellungen → Tastatur und Tastenkürzel → Layout anpassen** öffnen.
2. Eine Taste anklicken, in der Liste auswählen oder über **Taste drücken** erfassen. Bei japanischer Belegung entspricht die Taste links von 1 meist **半角 / 全角** (TLDE, evdev 41).
3. **Deaktivieren**, **Bild auf · Page Up**, **Bild ab · Page Down** oder z. B. **F13** auswählen und **Zuweisen** drücken. Das Suchfeld akzeptiert XKB-Namen wie XF86AudioMute und Unicode-Symbole wie U20AC.
4. Zum Wiederherstellen die Taste auf der Zeichnung oder in der Liste auswählen und **Standard → Zuweisen** verwenden. Deaktivierte Tasten senden keine Eingabe mehr.

Die Änderung gilt für alle Belegungen des Benutzers. Die Liste enthält die Linux-Codes 1 bis 767. Welche Tasten die Hardware tatsächlich meldet, hängt von Tastatur und Firmware ab. Reine Fn-Funktionen ohne Linux-Tastenereignis lassen sich nicht erfassen. Manche Anwendungen verarbeiten physische Codes anstelle von XKB-Symbolen.

## Bauen

Nach Bereitstellung der Build-Abhängigkeiten und `cargo fetch --locked` erzeugt `sh packaging/local/build.sh` das Zusatzpaket in dist/. Die vollständige Paketserie hat weiterhin ihren eigenen Build unter dev/deb.
