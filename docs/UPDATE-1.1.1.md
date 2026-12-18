# Orbit DE 1.1.1

## Einstellungen → Ton → Systemtöne

Die Lautstärke der Systemtöne gilt relativ zum aktuellen Ausgabegerät. Bei einer Änderung der Ausgabelautstärke ertönt nach einer kurzen Pause ein Ton. Die Stummschaltung, ein Pegel von null und der Wechsel des Ausgabegeräts bleiben still.

Für die Lautstärke und für das Verbinden und Trennen von USB-Geräten, Bluetooth-Geräten und Netzteil stehen fünf Klänge und „Aus“ zur Wahl. „Hörprobe“ spielt den gewählten Klang ab. „Nicht stören“ unterdrückt die Gerätetöne. Beim Anmelden wird der vorhandene Zustand ohne Ton übernommen.

USB-Ereignisse kommen von udev, Bluetooth-Verbindungen von BlueZ. Beim Netzteil zählt der von UPower gemeldete Wechsel zwischen Akku- und Netzbetrieb. Bei einem USB-C-Dock können mehrere Ereignisse zusammenfallen.

## Übertragung mit Super+K

Bei Google Cast haben aktuelle Tonpakete Vorrang vor wartenden Bildern. Orbit begrenzt die Warteschlangen und Nachsendungen. Bestätigt der Empfänger das älteste Bild innerhalb des Wiedergabefensters von 400 ms nicht, fordert Orbit vom Encoder ein neues Schlüsselbild an. Die Audioquelle für Google Cast und Miracast überspringt Rückstände nach längeren Pausen.

## Über PinkStarOS

Die Orbit-DE-Version steht neben den Systemdaten und in der kopierten Systemübersicht.
