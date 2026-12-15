<!-- SPDX-License-Identifier: LicenseRef-MOL-1.0 -->
# Assets

Handgezeichnete Quellen für Mauszeiger, Icons und Avatare. Alle Assets in diesem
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

## Icons

Das Icon-Theme folgt der freedesktop Icon Theme Specification. Die Quellen
liegen in `icons/src/`. Die großen Symbole sind auf 256x256 Einheiten als
plastische Objekte gezeichnet (Dreiviertelansicht, Verläufe, Glanz, Lichtkante,
Bodenschatten). Für kleine Größen gibt es eigene, auf dem Pixelraster
gezeichnete Varianten (`name.16.svg`, `.24`, `.32`, `.48`); das Werkzeug nimmt
bei jeder Größe die kleinste passende Variante, sonst die große Zeichnung. Die
Aktionssymbole sind direkt auf dem 16-px-Raster gezeichnet.

`icons/icons.toml` setzt jedes Symbol aus Bausteinen zusammen (Ordner,
Dokumentblatt, Abzeichen, Lautsprecher, Signalbögen) und vergibt die
Aliasnamen. Die Konturbreite pro Größe und der Schlagschatten (ab 32 px) kommen
aus dem Manifest.

    cargo run -p xtask-assets --release -- icons --preview

schreibt `dist/icons/PinkStarOS/` mit PNGs in 16 bis 256 px, `scalable/` als
SVG und `index.theme` (`Inherits=hicolor`), dazu die Avatare aus
`icons/avatars/` als 256-px-PNG nach `dist/icons/avatars/`. Danach prüft das
Werkzeug, dass jeder Name in jeder Größe gefunden wird und unbekannte Namen bei
`application-octet-stream`, `applications-other` oder `image-missing` landen.
Die Kontaktbögen `dist/icons/preview-<kontext>.png` (16 bis 64 px, 16 px
dreifach vergrößert) und `preview-<kontext>-128.png` zeigen jedes Symbol auf
hellem und dunklem Grund.

Wiederkehrende Bausteine liegen in eigenen Verzeichnissen: `parts/` (Ordner,
Blatt, Lautsprecher, Kugel), `badges/` (Abzeichen unten rechts), `emblems/`
(Prägungen auf Ordnern), `battery/` (Ladestand und Gesicht je Stufe). Kurze
Etiketten wie `PY` oder `MP3` erzeugt das Werkzeug selbst (`label` im Manifest,
eingebaute Strichschrift). Bis 24 px setzt es eine Lichtkante in jede Form und
hellt dunkle Konturen auf. Beim Bauen meldet es, welche Namen der Icon Naming
Specification fehlen.

Farben: Graphit, Schwarz, Grau und Weiß; Pink nur für den PinkStar und als
kleiner Akzent, Gelb, Rot, Blau und Grün nur für Warnung, Fehler, Info und
Akku.

## Gesamt-Theme

    cargo run -p xtask-assets --release -- theme

baut Zeiger und Icons und legt beides in `dist/theme/PinkStarOS/` zusammen
(Icons plus `cursors/`). Installieren:

    cp -a dist/theme/PinkStarOS ~/.local/share/icons/
