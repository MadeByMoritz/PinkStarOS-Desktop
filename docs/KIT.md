# Widget-Kit für App-Autoren

`crates/orbit-kit` zeichnet alle Oberflächen von PinkStarOS auf der CPU
(tiny-skia, cosmic-text, resvg). Diese Seite reicht, um ein Programm zu
bauen; Einzelheiten stehen in den Doc-Kommentaren. Den Look zeigen die
Galeriebilder (`cargo run --release -p orbit-kit --example gallery`,
Ausgabe in `dist/kit/`).

## Grundgerüst

```rust
use orbit_kit::wayland::{self, WindowDesc};
use orbit_kit::{geom::Size, layout::Flex, widgets::Button, ActionKind};

fn main() -> Result<(), wayland::Error> {
    wayland::run(|rt| {
        let mut ok = None;
        let w = rt.open_window(
            WindowDesc::toplevel("Titel", "org.pinkstaros.Beispiel", Size::new(480.0, 320.0)),
            |app| {
                let root = app.add(Flex::column().spacing(8.0));
                ok = Some(app.add_child(root, Button::new("&OK")));
                app.set_root(root);
            },
        )?;
        rt.on_action(w, move |rt, a| {
            if Some(a.source) == ok && a.kind == ActionKind::Clicked {
                rt.quit();
            }
        });
        Ok(())
    })
}
```

- Ein Prozess, eine Ereignisschleife (`wayland::run`), beliebig viele
  Fenster. Ohne Ereignisse schläft der Prozess: keine Timer, kein Polling.
- `App` ist der Widget-Baum eines Fensters: `add`, `add_child`, `set_root`,
  `update_props` (flex, min, max, hidden, disabled, tooltip),
  `with_widget::<T, _>(id, |w, cx| …)` zum Ändern eines Widgets.
- Widgets melden sich über `Action { source, kind }` (`ActionKind`:
  Clicked, Toggled, ValueChanged, TextChanged, Submitted, Selected,
  Activated, Menu, Resized, Dropped, Expanded, Cancelled, Sorted,
  ContextMenu).
- `&` im Text macht den folgenden Buchstaben zur Alt-Taste (Mnemonic) in
  Knöpfen, Menüs, Tabs, Labels mit Buddy und den fertigen Dialogen.

## Fenster, Popups, Layer

- `WindowDesc::toplevel`, `WindowDesc::layer` (Leisten, Docks, Hintergrund),
  `WindowKind::Lock` (Sperrbildschirm). `min_size` setzen.
- `rt.on_state(w, |rt, s| …)` meldet Größe, Fokus, Vollbild, Maximiert und
  `suspended` (Fenster unsichtbar; der Compositor setzt es erst mit
  xdg-shell 6). `rt.window_state(w)`, `rt.set_fullscreen(w, bool)`,
  `rt.minimize(w)`, `rt.set_title`, `rt.resize`, `rt.on_close`.
- Popups (Menüs, Klapplisten, Farbpalette, Dialoge, Tooltips) öffnen mit
  `app.open_popup(widget, Placement::…)` oder `cx.open_popup` und werden
  eigene xdg-Popup-Flächen mit Grab (Serial des auslösenden Klicks).
  Klick daneben, Escape und Fokusverlust schließen sie auch dann, wenn ein
  Compositor den Grab ignoriert. Tooltips: `Props::tooltip`.
- Tasten, die kein Widget nimmt, laufen zum Wurzel-Widget hoch:
  `Shortcuts` als Wurzel macht daraus `ActionKind::Menu(befehl)`, so teilen
  sich Menü, Werkzeugleiste und Tastatur einen Befehls-Handler.

## Ereignisquellen und Worker

- `rt.add_timer(dauer, |rt| Repeat::After(..))` für Abtastungen; Timer bei
  Pause mit `rt.remove_source` entfernen statt leer laufen lassen.
- `rt.spawn(arbeit, |rt, ergebnis| …)` führt Langsames (Dekodieren, /proc,
  Sensoren) auf einem eigenen Thread aus und liefert das Ergebnis in der
  Schleife ab. Für dauerhafte Worker `rt.channel` (Sender in den Thread)
  oder `rt.poster()`.
- `rt.add_fd` für Sockets und Pipes, `rt.inject` für Tests.

## Theme-Regeln

- Nur Theme-Slots verwenden (`theme.palette`, `metrics`, `fonts`), keine
  eigenen Farben. Maße auf dem 4-px-Raster; Haarlinien über `p.hair()`.
- Pink ist Akzent, keine Fläche: Standardknopf mit pinkem Innenrand,
  gewählte Tabs mit pinkem Unterstrich und Glimmen, Auswahl in Listen als
  dunkles Glas mit pinkem Rand (`Theme::row_selection`), ohne Fokus
  schwächer, im inaktiven Fenster graphit.
- Schriften: Moritz Beat für die Oberfläche, Moritz Pulse für Überschriften
  (`fonts.heading`, `FontSpec::display(größe, fett)`), Moritz Code für
  Zahlen und Code (`fonts.mono`).
- Plastik über `theme.plastic(PlasticKind, VisualState)` und
  `p.plastic`; Senken über `p.sunken`; Panels über `p.raised`.

## Vorlesen

Mit `theme.speak` (Einstellung „Bildschirmleser“) liest das Kit vor, was den
Fokus hat: Beschriftung, Art, Zustand, danach nur noch, was sich ändert. Ein
eigenes Widget, das den Fokus nimmt, liefert dafür `Widget::speech`. Ohne
eigenen Namen nimmt das Kit die Beschriftung davor. `App::announce` und
`Runtime::say` sprechen, was kein Fokus verrät. Gesprochen wird über `spd-say`.

## Widgets

| Widget | Kurz |
|---|---|
| `Label` | Text, Stile Normal/Bold/Dim/Small/Heading, Umbruch, Buddy-Mnemonic |
| `Button` | Knopf; Arten Normal, Default, Toggle, Tool, ToolToggle |
| `CheckBox`, `Radio`/`RadioGroup`, `Switch` | Schalter |
| `TextField`, `TextArea` | Eingabe mit Auswahl, Undo, IME, Zwischenablage |
| `SpinBox` (`NumberFormat`) | Zahlenfeld mit Stepper, Dezimalkomma, Suffix |
| `ColorField` | Farbknopf mit Palette und Hex-Eingabe, meldet `#rrggbb` |
| `Calendar` (`Date`) | Monatsblatt ab Montag, Pfeile/Bild-Tasten, meldet Tage seit 1970 |
| `ComboBox` | Klappliste |
| `Slider`, `ProgressBar`, `Spinner` | Werte und Fortschritt |
| `ListView` (`ListModel`, `VecModel`, `Column`) | Tabelle mit sortier- und ziehbaren Spalten, Mehrfachauswahl, Drag and Drop, optionaler Baumspalte (`tree(true)`, `ListModel::depth`/`expander`) |
| `TreeView` (`TreeItem`) | Baum mit Linien, Lazy-Kindern, Drops und Drag-Quellen (`TreeItem::drag`) |
| `IconGrid` | Symbolraster mit Umbruch der Namen |
| `Chart` (`ChartRange`) | Laufender Linien-/Flächenverlauf mit Raster, mehrere Reihen |
| `ImageCanvas` (`ZoomPan`, `mip_chain`) | Bildfläche: Einpassen, Zoom um den Mauspunkt, Ziehen, 100 % pixelgenau |
| `Tabs` | Reiter über Seiten, Strg+Tab |
| `Splitter`, `ScrollArea`, `GroupBox`, `Separator`, `Image` | Aufbau |
| `MenuBar`, `Menu`, `MenuItem` | Menüleiste, Kontextmenüs, Kürzelanzeige |
| `Dialog` | Dialog-Layout: Inhalt über gleich breiten Knöpfen, Enter/Escape |
| `MessageDialog` (`MessageKind`) | Frage/Warnung/Fehler/Info mit Theme-Symbol und Knopfreihe |
| `AboutDialog` (`AboutInfo`) | Über-Dialog mit Symbol, Name in Pulse, Version, Lizenz |
| `Shortcuts` | Fensterweite Tastenkürzel als Befehle |
| `Tooltip` | über `Props::tooltip`, als eigene Popup-Fläche |
| `layout::Flex`, `Wrap` (bricht um), `Grid`, `Spacer` | Layout; `Surface` für Fenster-/Panel-Grund |
