---
name: pinkstaros-zielgeraet
description: Zielgerät für PinkStarOS ist ein Panasonic-Laptop, der Entwicklungs-Laptop ist nur Notbehelf
metadata:
  type: project
---

Moritz (15.12.2026): Das OS kommt auf einen Panasonic-Laptop, der am Freitag 18.12.2026 ankommen soll. Der jetzige Ubuntu-Laptop ist "nicht die perfekte Testumgebung" (systemd-networkd statt NetworkManager, kein BlueZ, PulseAudio statt PipeWire).
**Why:** Echte Abnahme (Login als root auf VT, WLAN, Bluetooth, PipeWire, RAM-Optimierung) soll dort passieren.
**How to apply:** Ungeprüftes sammeln (Liste ~/.config/pinkstar-dev/manual-tests.md) und für den Panasonic-Test aufheben; Moritz prüft am Ende alles von Hand nacheinander. RAM-Optimierung erst im fertigen Zustand. Agenten sollen selbst erkannte Schwächen beheben statt nur melden. Siehe [[pinkstaros-arbeitsweise]].
