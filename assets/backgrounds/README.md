<!-- SPDX-License-Identifier: LicenseRef-MOL-1.0 -->
# Hintergründe

Die fünfzehn Retro-Hintergründe von PinkStarOS, jeder in drei
Seitenverhältnissen:

| Seitenverhältnis | Größe |
|---|---|
| 16:9 | 3840 × 2160 |
| 16:10 | 3840 × 2400 |
| 4:3 | 2880 × 2160 |

Die Dateien heißen `pinkstaros-retro-<motiv>-<breite>x<höhe>.jpg`. Alles vor
der Größe ist das Motiv: Der Desktop wählt bei jeder Anmeldung ein Motiv und
zeigt pro Bildschirm die Variante mit dem nächstliegenden Seitenverhältnis
(siehe `crates/pinkstar-settings/src/background`). Installiert liegen die Bilder
in `/usr/share/backgrounds/pinkstaros/`; eigene Bilder gehören nach
`~/.local/share/pinkstaros/backgrounds/`.

## Herkunft

Aus dem PinkStarOS-Repo (<https://github.com/MadeByMoritz/PinkStarOS>),
Ordner `branding/logos/08-hintergruende/retro/` (Stand `7da6c2d`), dort mit
`build_retro.py` erzeugt. Die Originale sind zusammen 28,8 MiB groß und damit
unter der Grenze von 120 MiB; sie liegen deshalb unverändert in voller
Auflösung hier. Kopiert und geprüft (Seitenverhältnis, jedes Motiv in allen
drei Formaten) hat sie

    cargo run -p pinkstar-settings --release --example prepare_backgrounds -- \
        <PinkStarOS>/branding/logos/08-hintergruende/retro assets/backgrounds

Wird die Grenze einmal überschritten, rechnet dasselbe Werkzeug die Bilder
auf 2560 (16:9, 16:10) bzw. 2048 Pixel Breite (4:3) herunter, JPEG-Qualität 90.

## Lizenz

© Moritz Eckhard Nickel. Die Bilder stehen unter der Moritz Open License 1.0,
siehe [MOL1.0.txt](MOL1.0.txt).

Abweichung von der Quelle: Das Motiv `perlen` ist hier neu erzeugt. Im Original
verdeckten Kugeln die Unterzeile des Logos, und die unscharfen Kugeln hatten
eckige Ränder. Die Korrektur am Bau-Skript muss noch in die Quelle zurück.
