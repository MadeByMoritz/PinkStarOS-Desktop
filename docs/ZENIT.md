# Zenit in Orbit

Die Orbit-Kit-Seite „Treiber und Firmware“ öffnet sich über das Startmenü, die Einstellungssuche oder `orbit-settings zenit`. Zenit ab 1.1 liefert mit `zenit manage plan` einen lokalen Bericht im Format zenit-manager-v1. Der Scan läuft ohne Administratorrechte im Hintergrund. Bei einer inkompatiblen Version bleibt die Seite mit einem Hinweis erreichbar.

Die systemweiten Aktionen laufen über pkexec mit festem Programmpfad und einer festen Auswahl von Befehlen. Zenit ermittelt die Paketnamen selbst. Die Automatik ist zunächst aus. Sie prüft nach Aktivierung beim Systemstart und im Abstand von sechs Stunden. Die Wiederherstellung entfernt nur den letzten Satz neu installierter Pakete und schaltet die Automatik aus. Der Versionsstand muss noch übereinstimmen.

Die persönliche SV9-Empfehlung ändert vier Werte in input.toml. Sie aktiviert die automatische Erkennung runder Touchpads, stellt das Scrolltempo auf 1, deaktiviert Rand-Scrolling und blendet Eingaben während des Tippens aus. Die vorherigen Werte lassen sich bis zum Verlassen der Seite wiederherstellen.

Für die Vorschau mit Beispieldaten `orbit-settings zenit --demo --lang de` oder `orbit-settings zenit --demo --lang en` verwenden. Im Vorschaumodus bleiben systemweite Änderungen gesperrt.

## BIOS und Laptop-Profile ab Zenit 1.2

Die Seite zeigt erkannte Plattformmodule und das passende Prozessorpaket. Über die Einstellung `zenit.bios` lässt sich die Systemfirmware getrennt vom Treiberplan prüfen. Der Bericht verwendet den lokalen fwupd-Katalog. Der Komet-Assistent kann Metadaten nach Rückfrage aktualisieren. Er verlangt vor dem Update die Eingabe UPDATE. Nur fwupd entscheidet über die endgültige Freigabe. Der automatische Paketdienst ruft diese Funktion niemals auf.

Bei fehlender Unterstützung die Herstellerdokumentation für das genaue Modell prüfen. Eine leere Angebotsliste kann auch durch fehlende oder alte Metadaten entstehen. Die Paketwiederherstellung kann ein BIOS-Update nicht zurücknehmen.

## Zenit 1.3

Über „Prüfverlauf“ zeigt Orbit die letzte automatische Prüfung und auf Wunsch bis zu 20 Einträge in UTC. Der Kopierknopf übernimmt den Automatikstatus und die Mengen aus dem aktuellen Scan. Paketnamen, Zeitstempel, BIOS-Daten und Hardwarekennungen bleiben außen vor.

Die APT-Vorschau zeigt geplante Versionen vor dem Anwenden. Bei nicht auflösbaren Abhängigkeiten, zusätzlichen Änderungen oder veralteten Rücknahmedaten blendet Orbit die betroffene Paketaktion aus. Nach einer Korrektur der Paketquellen die Hardwareprüfung erneut starten.
