# Handy-App: Plan

Eine App für Android, die Handy und Desktop verbindet. Sie wird später und
in einem eigenen Repository gebaut. Dieses Dokument hält fest, was sie
können soll und was dem Desktop dafür noch fehlt.

Schon da, ohne App: Dateien am USB-Kabel (`orbit-mtp`).

## Was sie können soll

| Funktion | Richtung | Wie |
|---|---|---|
| Meldungen des Handys am Desktop, dort antworten und wegwischen | Handy → Desktop | `NotificationListenerService` |
| Zwischenablage teilen | beide | am Handy nur, wenn die App vorn ist oder über die Tastatur/Kachel: Android lässt Apps im Hintergrund nicht lesen |
| Dateien und Links schicken | beide | Teilen-Menü am Handy, „Senden an“ im Dateimanager |
| Handy-Bildschirm als Fenster am Desktop, bedienbar | Handy → Desktop | `MediaProjection` (H.264), Bedienung über `AccessibilityService` |
| Maus und Tastatur gehen über den Bildschirmrand aufs Handy | Desktop → Handy | wie Universal Control, siehe unten |
| Desktop als Touchpad und Tastatur vom Handy aus bedienen | Handy → Desktop | für Beamer und Fernseher |
| Desktop mit dem Handy entsperren | Handy → Desktop | Signatur über eine Zufallszahl, kein Passwort |
| Anrufe: anzeigen, stummschalten, Ton über den Desktop | beide | Ton über Bluetooth (HFP, macht PipeWire) |
| Musik des Handys steuern, Akkustand, Handy klingeln lassen | beide | `MediaSession`, kurze Nachrichten |
| Kamera des Handys als Webcam | Handy → Desktop | H.264 in einen PipeWire-Knoten |

Nicht möglich ohne Root: Mitteilungen fremder Apps vollständig nachbauen,
in Banking-Apps tippen, geschützte Inhalte spiegeln.

## Verbindung

- Ein Dienst `orbit-handy` in der Sitzung. Er gehört nicht in den
  Compositor: der darf nicht an Netzdaten hängen.
- Finden über mDNS (`_orbit-handy._tcp`), ohne gemeinsames Netz über
  Bluetooth LE. Kein Server im Internet.
- Koppeln einmal mit QR-Code (`widgets/qr.rs` ist da): Er trägt den
  öffentlichen Schlüssel des Desktops. Danach TLS 1.3, beide Seiten kennen
  den Schlüssel der anderen; fremde Geräte kommen nicht hinein.
- Nachrichten als CBOR mit Versionsnummer, Bild und Ton als eigene
  Ströme (QUIC), damit ein Video die Tastatur nicht aufhält.
- Jede Funktion einzeln abschaltbar, auf beiden Seiten. Entsperren und
  Bedienen sind ab Werk aus.

## Was im Desktop schon da ist

| Gebraucht | Vorhanden |
|---|---|
| Meldungen mit Knöpfen | `orbit-notifyd`; eine Antwort als Text fehlt |
| Tasten tippen | IPC `Key` (für die Bildschirmtastatur gebaut) |
| Zwischenablage lesen und setzen | `ext-data-control` im Compositor |
| Bildschirm abgreifen | `orbit-screencast`, Encoder in `orbit-cast/media.rs` |
| Zweiter Bildschirm ohne Monitor | IPC `VirtualOutput` |
| Wach bleiben während der Verbindung | IPC `Present` |
| Sperren und Zustand der Sperre | Aktion `lock`, Ereignisse `locked`, `unlocked` |

## Was dem Compositor fehlt

1. **Rand, der Eingaben weitergibt.** IPC `Barrier { output, edge, from,
   to }`: Drückt der Zeiger gegen dieses Stück Rand, gehen Maus und Tasten
   als Ereignisse an die Verbindung, bis sie `Release { position }` ruft.
   Der Zeiger ist so lange unsichtbar, Kürzel des Desktops ruhen. Endet die
   Verbindung, ist alles sofort zurück. Vorlage ist das Portal
   `InputCapture`; es sollte gleich mit entstehen, dann geht auch
   Input Leap.
2. **Zeiger bewegen.** IPC `Pointer { dx, dy | x, y, button, scroll }`
   neben `Key`, mit denselben Grenzen: nicht, solange gesperrt ist. Besser
   noch das Portal `RemoteDesktop` mit libei, das andere Programme auch
   nutzen.
3. **Text eingeben, der nicht auf der Tastatur liegt.** Das Handy schickt
   Wörter und Emoji, keine Tasten. `inject_text_keysyms` von Smithay kann
   das; es fehlt der IPC-Aufruf.
4. **Entsperren von außen.** Der Compositor nimmt nur vom Sperrprogramm ein
   Ende der Sperre an, und so soll es bleiben. `orbit-lock` braucht deshalb
   einen zweiten Weg neben PAM: Es stellt `orbit-handy` eine Zufallszahl und
   prüft die Signatur mit dem beim Koppeln hinterlegten Schlüssel. Nur nach
   einer ersten Anmeldung mit Passwort.
5. **Erkennbar sein.** Solange das Handy den Bildschirm sieht oder
   bedient, steht das Symbol für Freigaben in der Leiste (`Shared` bekommt
   einen Eintrag für Eingaben), mit „Beenden“.

## Reihenfolge

1. Koppeln, Meldungen, Zwischenablage, Dateien: braucht nichts Neues im
   Compositor.
2. Handy-Bildschirm als Fenster; Bedienung auf dem Handy.
3. Punkt 1 bis 3 von oben, dann Maus und Tastatur über den Rand.
4. Entsperren, Webcam.
