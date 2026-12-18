# Zenit in Orbit

Die Orbit-Kit-Seite „Treiber und Firmware“ öffnet sich über das Startmenü, die Einstellungssuche oder `orbit-settings zenit`. Zenit ab 1.1 liefert mit `zenit manage plan` einen lokalen Bericht im Format zenit-manager-v1. Der Scan läuft ohne Administratorrechte im Hintergrund. Bei einer inkompatiblen Version bleibt die Seite mit einem Hinweis erreichbar.

Die systemweiten Aktionen laufen über pkexec mit festem Programmpfad und einer festen Auswahl von Befehlen. Zenit ermittelt die Paketnamen selbst. Die Automatik ist zunächst aus. Sie prüft nach Aktivierung beim Systemstart und im Abstand von sechs Stunden. Die Wiederherstellung entfernt nur den letzten Satz neu installierter Pakete und schaltet die Automatik aus. Der Versionsstand muss noch übereinstimmen.

Die persönliche SV9-Empfehlung ändert vier Werte in input.toml. Sie aktiviert die automatische Erkennung runder Touchpads, stellt das Scrolltempo auf 1, deaktiviert Rand-Scrolling und blendet Eingaben während des Tippens aus. Die vorherigen Werte lassen sich bis zum Verlassen der Seite wiederherstellen.

Für die Vorschau mit Beispieldaten `orbit-settings zenit --demo --lang de` oder `orbit-settings zenit --demo --lang en` verwenden. Im Vorschaumodus bleiben systemweite Änderungen gesperrt.
