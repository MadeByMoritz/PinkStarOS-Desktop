# Orbit 1.1.2

## Einstellungen nach einem Update

Beim normalen Sitzungsstart sichert Orbit vor der Migration die vorhandenen Dateien desktop.toml, input.toml, background.toml, compositor.toml und komet.toml unter `$XDG_CONFIG_HOME/pinkstaros/backups/1.1.2/`. Ohne gesetztes XDG_CONFIG_HOME liegt die Sicherung unter `~/.config/pinkstaros/backups/1.1.2/`. Jede Datei wird pro Version einmal gesichert. Die Sicherung enthält persönliche Einstellungen und bleibt lokal.

Für die Wiederherstellung zuerst abmelden und die aktuelle Datei separat sichern. Dann die gewünschte Datei aus dem Versionsordner als derselbe Benutzer zurückkopieren. Bereits vor dem ersten Start verlorene Einstellungen kann Orbit daraus nicht rekonstruieren.

Bei gültigem TOML mit einzelnen unbekannten oder fehlerhaften Feldern liest Orbit die übrigen gültigen Felder eines Abschnitts weiter. Desktop, Eingabe und Hintergrund verweigern das Speichern über eine neuere Schemaversion. Unbekannte Felder können beim Neuschreiben entfallen und bleiben in der Sicherung erhalten.

## Akku und Eingabe

Die Leiste liest beim Warten auf UPower den ersten verfügbaren Systemakku direkt aus Linux. Sobald UPower antwortet, liefert es den gemeinsamen Ladestand und die Restzeit. Änderungen der Tastenwiederholung behalten die Tastaturbelegung und den Sperrzustand bei.

Kreisbewegungen enden bei einem großen Positionssprung oder beim Wechsel in die Mitte. Nach mehreren Fingern beginnt die nächste Kreisbewegung erst nach dem Abheben. Orbit versucht bei Verbindungsfehlern erneut, den Touchpad-Dienst zu erreichen.

Das Debian-Paket orbit-touchpad empfiehlt [Zenit ab 1.0.0](https://github.com/MadeByMoritz/Zenit/releases/tag/v1.0.0). APT berücksichtigt die Empfehlung, wenn das Paket in einer Paketquelle oder im selben Installationsauftrag verfügbar ist und Empfehlungen aktiviert sind. Auf dem unterstützten Panasonic CF-SV9 aktiviert Zenit bei Bedarf das vorhandene Kernelmodul hid_rmi. Die Einstellungen für Geschwindigkeit und Kreis-Scrolling bleiben beim Benutzer.
