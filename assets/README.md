<!-- SPDX-License-Identifier: LicenseRef-MOL-1.0 -->
# Assets

Handgezeichnete Quellen für Zeiger und später Icons. Alle Assets in diesem
Verzeichnis stehen wie der Code unter der Moritz Open License 1.0, siehe
[LICENSE](../LICENSE).

## Mauszeiger

Die Zeiger liegen als SVG in `cursors/src/` (Zeichenfläche 32x32 Einheiten,
Kanten auf ganzen Einheiten). `cursors/cursors.toml` legt fest, welche SVGs
übereinander einen Zeiger ergeben, wo der Hotspot liegt, welche Aliasnamen er
bekommt und welche Zeiger gedreht oder animiert werden.

    cargo run -p xtask-assets --release -- cursors --preview

schreibt das Xcursor-Theme nach `dist/cursors/PinkStarOS/` in den Größen 24,
32, 48, 64 und 96 px, dazu die Kontaktbögen `dist/cursors/preview.png` und
`dist/cursors/preview-frames.png`. Das Werkzeug rendert jede Größe direkt,
setzt den Schlagschatten selbst darunter, verbreitert die Kontur bei 24 px auf
1 px und verschiebt jeden Zeiger um Bruchteile eines Pixels, bis die Kanten auf
dem Pixelraster liegen. Der Ladestern dreht sich in 18 Bildern um 72 Grad;
Verlauf und Glanz bleiben dabei stehen. Wo die große Zeichnung bei 24 px zu
fein wird, nennt das Manifest unter `small` eigene, auf dem 24-px-Raster
gezeichnete Quellen (`viewBox="0 0 24 24"`).

Im Kontaktbogen stehen alle Größen 1:1 nebeneinander, Markierungen am Rand
zeigen Zeile und Spalte des Hotspots. Das gestrichelt umrahmte Bild am Ende ist
die 24-px-Variante, dreifach vergrößert ohne Glättung.

Zum Ausprobieren:

    cp -a dist/cursors/PinkStarOS ~/.local/share/icons/
    XCURSOR_THEME=PinkStarOS XCURSOR_SIZE=24 <programm>

Erzeugte Dateien unter `dist/` werden nicht eingecheckt.
