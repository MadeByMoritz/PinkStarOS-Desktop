# Farben

Alle Farben, mit denen der PinkStarOS-Desktop gestaltet ist. Grundsatz: dunkle
Flächen in Schwarz und Graphit, helle Schrift, Pink nur als Akzent.

![Farbtafel](colors.svg)

Die Werte stehen im Code an diesen Stellen; dort wird geändert, diese Seite
folgt:

| Bereich | Datei |
|---|---|
| Widget-Kit (alle Programme, Leiste, Startmenü) | `crates/pinkstar-kit/src/theme.rs` |
| Fensterrahmen des Compositors | `crates/pinkstar-comp/src/deco/theme.rs` |
| Zustandsfarben, GTK- und Qt-Theme | `assets/themes/tokens.toml` |
| Komet (Terminal) | `crates/pinkstar-term/src/color.rs` |

## Marke

Aus dem PinkStarOS-Branding (`farben.css`). Pink ist Akzent, nie Fläche.

| Name | Hex | Verwendung |
|---|---|---|
| Pink | `#FF3D81` | Akzent: Fokus, Auswahlrand, Standardknopf, Schalter, Regler, Fortschritt, Stern, Linie am aktiven Fenster |
| Pink hell | `#FFC4D3` | Lichtseite von Pink-Verläufen |
| Pink dunkel | `#C13A5C` | Schattenseite von Pink-Verläufen |
| Pink heiß | `#FF8FB3` | Schließen-Knopf beim Überfahren, Links |
| Wein | `#7A1535` | Kontur des Sterns, abgedunkelt im Kopf des Startmenüs |
| Tinte | `#0B0B0F` | tiefstes Schwarz: Konturen, Unterkante der Titelleiste |
| Grau | `#6E6E7E` | Kontur beim Überfahren |
| Hellgrau | `#C4C4D2` | Glas-Mitte, Titeltext inaktiver Fenster |
| Weiß | `#FFFFFF` | Text auf Auswahl, Glyphen |

## Graphit (Fensterrahmen und Flächen)

Die dunkle Rampe, aus der Titelleisten, Leiste und Fensterflächen gebaut sind.

| Name | Hex | Verwendung |
|---|---|---|
| Graphit hell | `#4A4A56` | helle Kante (Bevel), inaktive Auswahl |
| Graphit oben | `#3A3A44` | Oberkante von Titelleiste und Leiste |
| Graphit Fläche | `#2A2A32` | Tafeln, Knopfmitte |
| Graphit Mitte | `#1C1C22` | Mitte der Titelleiste |
| Fenster | `#222229` | Hintergrund von Fenstern und Dialogen |
| Leiste unten | `#24242B` | Unterkante von Kopfleisten |
| Feld | `#131318` | Eingabefelder, Listen |
| Feld Wechselzeile | `#18181E` | jede zweite Listenzeile |
| Überfahren | `#2E2E37` | Zeile unter dem Mauszeiger |
| Tooltip | `#16161B` | Tooltips |
| Kante dunkel | `#0F0F13` | dunkle Kante (Bevel) |
| Erhaben oben | `#52525E` | Oberkante plastischer Knöpfe |
| Knopf oben | `#5A5A68` | Fensterknöpfe, oben |
| Knopf unten | `#14141A` | Fensterknöpfe, unten |
| Glas oben | `#F4F4F8` | Glasverlauf, oben |
| Glas unten | `#8A8A98` | Glasverlauf, unten |

## Text

| Name | Hex | Verwendung |
|---|---|---|
| Text | `#F2F2F6` | normaler Text |
| Text gedimmt | `#9A9AA8` | Nebentext, Beschriftungen |
| Text gesperrt | `#5E5E6C` | deaktivierte Elemente |

## Zustände

Gedeckte Töne, die neben Pink nicht schreien.

| Name | Hex | Verwendung |
|---|---|---|
| Erfolg | `#4FB37A` | Erfolgsmeldungen, Pegel im grünen Bereich |
| Warnung | `#E8A33D` | Warnungen |
| Fehler | `#FF3D81` | Fehler (das Pink der Marke) |
| Link | `#FF8FB3` | Links |
| Link besucht | `#C9A0B4` | besuchte Links |

## Komet (Terminal)

Farbschema des Terminals: fast schwarzer Grund, helle Schrift, Pink als Cursor.

| Name | Hex | Verwendung |
|---|---|---|
| Hintergrund | `#101015` | Terminal-Hintergrund |
| Schrift | `#E6E3EB` | Terminal-Schrift |
| Cursor | `#FF3D81` | Cursor und Akzent |
| Auswahl | `#5C2340` | markierter Text |
| Suchtreffer | `#8A5A12` | Treffer der Suche |
| ANSI 0 Schwarz | `#1E1E26` |  |
| ANSI 1 Rot | `#E8596E` |  |
| ANSI 2 Grün | `#7DD3A0` |  |
| ANSI 3 Gelb | `#F0C674` |  |
| ANSI 4 Blau | `#6FA8F2` |  |
| ANSI 5 Magenta | `#C88CF0` |  |
| ANSI 6 Cyan | `#5ECFD6` |  |
| ANSI 7 Weiß | `#C8C5D0` |  |
| ANSI 8 Schwarz hell | `#4C4B5A` |  |
| ANSI 9 Rot hell | `#FF7D90` |  |
| ANSI 10 Grün hell | `#A3E8BE` |  |
| ANSI 11 Gelb hell | `#FFDB99` |  |
| ANSI 12 Blau hell | `#98C2FF` |  |
| ANSI 13 Magenta hell | `#DDB0FF` |  |
| ANSI 14 Cyan hell | `#8DE6EB` |  |
| ANSI 15 Weiß hell | `#F5F3F8` |  |

## Verläufe

| Element | Verlauf von oben nach unten |
|---|---|
| Titelleiste, Leiste | `#3A3A44` → `#1C1C22` → `#0B0B0F`, darüber eine helle Glanzlinie |
| Plastischer Knopf | `#52525E` → `#3A3A44` → `#222229`, Kante hell `#4A4A56`, Kante dunkel `#0F0F13` |
| Fensterknopf | `#5A5A68` → `#2A2A32` → `#14141A` |
| Akzent (Standardknopf, Balken, Stern) | `#FFC4D3` → `#FF3D81` → `#C13A5C`, Kontur `#7A1535` |
| Glas | `#F4F4F8` → `#C4C4D2` → `#8A8A98` |

Der Hintergrund ohne Bild ist ein Verlauf von Schwarz nach Graphit.
