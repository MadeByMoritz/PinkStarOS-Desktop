// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Keyboard layouts, key repeat and the compositor's shortcuts.

use std::rc::Rc;

use orbit_i18n::tr;
use orbit_kit::widgets::{
    Button, Column, ComboBox, Label, LabelStyle, ListView, Slider, Switch, TextField, VecModel,
    VecRow,
};
use orbit_kit::{Action, ActionKind, App, WidgetId};
use orbit_settings::{InputSettings, Keyboard as KeyboardSettings};

use super::{
    list_current, list_height, min_width, select_row, set_disabled, set_rows, set_text, Ctx, Page,
};
use crate::backend::command_words;
use crate::model::shortcuts::{self, Combo, Row};
use crate::model::xkb::{self, Layout};
use crate::model::xkboptions::{self, Choice};
use crate::ui::form::Builder;
use crate::ui::widgets::capture::KeyCapture;
use crate::ui::widgets::keybed::Keybed;

const DELAY: (f64, f64, f64) = (150.0, 1000.0, 50.0);
const RATE: (f64, f64, f64) = (10.0, 60.0, 5.0);
const WIDE: f32 = 320.0;
const SHORTCUT_ROWS: usize = 8;

/// The variant of layout `i`; the list may be shorter than the layouts.
pub fn variant(k: &KeyboardSettings, i: usize) -> &str {
    k.variants.get(i).map_or("", String::as_str)
}

/// Variants padded to one per layout, so moving and removing keep pairs.
fn pairs(k: &KeyboardSettings) -> Vec<(String, String)> {
    k.layouts
        .iter()
        .enumerate()
        .map(|(i, l)| (l.clone(), variant(k, i).to_owned()))
        .collect()
}

fn store(k: &mut KeyboardSettings, pairs: Vec<(String, String)>) {
    let (layouts, mut variants): (Vec<String>, Vec<String>) = pairs.into_iter().unzip();
    while variants.last().is_some_and(String::is_empty) {
        variants.pop();
    }
    k.layouts = layouts;
    k.variants = variants;
}

/// Makes layout `i` the first, the one active after login.
pub fn move_first(k: &mut KeyboardSettings, i: usize) {
    let mut p = pairs(k);
    if i < p.len() {
        let item = p.remove(i);
        p.insert(0, item);
        store(k, p);
    }
}

/// Removes layout `i`; the last one stays.
pub fn remove(k: &mut KeyboardSettings, i: usize) {
    let mut p = pairs(k);
    if p.len() > 1 && i < p.len() {
        p.remove(i);
        store(k, p);
    }
}

/// Adds a layout at the end unless it is there already.
pub fn add(k: &mut KeyboardSettings, name: &str) -> bool {
    if k.layouts.iter().any(|l| l == name) {
        return false;
    }
    let mut p = pairs(k);
    p.push((name.to_owned(), String::new()));
    store(k, p);
    true
}

pub fn set_variant(k: &mut KeyboardSettings, i: usize, v: &str) {
    let mut p = pairs(k);
    if let Some(slot) = p.get_mut(i) {
        slot.1 = v.to_owned();
        store(k, p);
    }
}

fn ms(v: u32) -> String {
    format!("{v} ms")
}

fn per_second(v: u32) -> String {
    tr!("{n} pro Sekunde", n = v)
}

/// The list rows; the topic stands only in the first row of its block,
/// which reads as a grouped list.
fn shortcut_rows(rows: &[Row]) -> Vec<VecRow> {
    let mut last = None;
    rows.iter()
        .map(|r| {
            let topic = if last == Some(r.group) {
                String::new()
            } else {
                r.group.title().to_owned()
            };
            last = Some(r.group);
            VecRow::new(&[topic, r.label.clone(), r.combo_label()]).dimmed(r.combos.is_empty())
        })
        .collect()
}

fn target_label(name: &str) -> &str {
    match name {
        "" => tr("Standard"),
        "NoSymbol" => tr("Deaktivieren"),
        "Prior" => tr("Bild auf · Page Up"),
        "Next" => tr("Bild ab · Page Down"),
        "ISO_Level3_Shift" => "AltGr",
        _ => name,
    }
}
fn filtered_targets(query: &str) -> Vec<String> {
    let query = query.trim();
    let normalize = |s: &str| s.to_lowercase().replace([' ', '_', '-'], "");
    let q = normalize(query);
    let mut names: Vec<_> = orbit_settings::key_targets()
        .iter()
        .filter(|n| {
            q.is_empty() || normalize(n).contains(&q) || normalize(target_label(n)).contains(&q)
        })
        .cloned()
        .collect();
    if !q.is_empty() {
        if orbit_settings::valid_target(query) && !names.iter().any(|name| name == query) {
            names.insert(0, query.to_owned());
        }
        names.sort_by_key(|name| {
            if name == query {
                0
            } else if normalize(name) == q {
                1
            } else if normalize(name).starts_with(&q) {
                2
            } else {
                3
            }
        });
    }
    names
}

#[derive(Default)]
pub struct Keyboard {
    tabs: Option<WidgetId>,
    board: Option<WidgetId>,
    summary: Option<WidgetId>,
    preview: Option<WidgetId>,
    physical: Option<WidgetId>,
    source: Option<WidgetId>,
    target: Option<WidgetId>,
    filter: Option<WidgetId>,
    assign: Option<WidgetId>,
    codes: Vec<u32>,
    targets: Vec<String>,
    layouts: Option<Rc<[Layout]>>,
    list: Option<WidgetId>,
    first: Option<WidgetId>,
    remove: Option<WidgetId>,
    variant: Option<WidgetId>,
    /// Variant names offered for the selected layout, "" first.
    variants: Vec<String>,
    add_choice: Option<WidgetId>,
    add: Option<WidgetId>,
    per_window: Option<WidgetId>,
    num_lock: Option<WidgetId>,
    delay: Option<WidgetId>,
    delay_label: Option<WidgetId>,
    rate: Option<WidgetId>,
    rate_label: Option<WidgetId>,
    file: Vec<(String, String)>,
    rows: Vec<Row>,
    shortcuts: Option<WidgetId>,
    lookup: Option<WidgetId>,
    lookup_label: Option<WidgetId>,
    capture: Option<WidgetId>,
    reset: Option<WidgetId>,
    disable: Option<WidgetId>,
    reset_all: Option<WidgetId>,
    /// Choices among the XKB options with their widgets.
    options: Vec<(Choice, WidgetId)>,
    /// Desktop file IDs behind the programs a shortcut can start.
    programs: Vec<String>,
    program: Option<WidgetId>,
    command: Option<WidgetId>,
    custom: Option<WidgetId>,
}

impl Keyboard {
    fn known(&self) -> &[Layout] {
        self.layouts.as_deref().unwrap_or_default()
    }

    fn layout_rows(&self, k: &KeyboardSettings) -> Vec<VecRow> {
        k.layouts
            .iter()
            .enumerate()
            .map(|(i, l)| {
                let text = xkb::describe(self.known(), l, variant(k, i));
                VecRow::new(&[text]).icon("input-keyboard")
            })
            .collect()
    }

    /// Shows the layouts of `k` and selects row `select`.
    fn show_layouts(&mut self, app: &mut App, k: &KeyboardSettings, select: usize) {
        let Some(list) = self.list else {
            return;
        };
        set_rows(app, list, self.layout_rows(k));
        list_height(app, list, k.layouts.len().clamp(2, 5), false);
        select_row(
            app,
            list,
            Some(select.min(k.layouts.len().saturating_sub(1))),
        );
        self.refresh_keys(app, k);
        self.show_variants(app, k);
    }

    /// Fills the variant choice for the selected layout.
    fn show_variants(&mut self, app: &mut App, k: &KeyboardSettings) {
        let i = self.list.and_then(|l| list_current(app, l)).unwrap_or(0);
        let name = k.layouts.get(i).cloned().unwrap_or_default();
        let current = variant(k, i).to_owned();
        let layout = self.known().iter().find(|l| l.name == name).cloned();
        let mut labels = vec![tr("Standard").to_owned()];
        self.variants = vec![String::new()];
        if let Some(l) = layout {
            for (v, d) in &l.variants {
                self.variants.push(v.clone());
                labels.push(d.clone());
            }
        }
        if !current.is_empty() && !self.variants.contains(&current) {
            self.variants.push(current.clone());
            labels.push(current.clone());
        }
        let selected = self.variants.iter().position(|v| *v == current);
        if let Some(id) = self.variant {
            app.with_widget::<ComboBox, _>(id, |w, cx| {
                w.set_items(cx, &labels, selected);
            });
            set_disabled(app, id, self.variants.len() < 2);
        }
        if let Some(id) = self.first {
            set_disabled(app, id, i == 0);
        }
        if let Some(id) = self.remove {
            set_disabled(app, id, k.layouts.len() < 2);
        }
    }

    fn selected_row(&self, app: &App) -> Option<&Row> {
        self.shortcuts
            .and_then(|l| list_current(app, l))
            .and_then(|i| self.rows.get(i))
    }

    fn show_shortcut(&self, app: &mut App) {
        let row = self.selected_row(app).cloned();
        if let Some(id) = self.capture {
            let text = row.as_ref().map(Row::combo_label).unwrap_or_default();
            let text = if row.as_ref().is_some_and(|r| r.combos.is_empty()) {
                String::new()
            } else {
                text
            };
            app.with_widget::<KeyCapture, _>(id, |w, cx| w.set_text(cx, &text));
            set_disabled(app, id, row.is_none());
        }
        if let Some(id) = self.reset {
            set_disabled(app, id, row.as_ref().is_none_or(|r| r.is_default));
        }
        if let Some(id) = self.disable {
            set_disabled(app, id, row.as_ref().is_none_or(|r| r.combos.is_empty()));
        }
        if let Some(id) = self.reset_all {
            set_disabled(app, id, self.rows.iter().all(|r| r.is_default));
        }
    }

    /// Writes shortcut edits and shows the result.
    fn edit(&mut self, app: &mut App, cx: &mut Ctx<'_>, edits: &[shortcuts::Edit]) {
        if edits.is_empty() {
            return;
        }
        if let Err(e) = cx.backend.edit_keys(edits) {
            cx.note(tr!("Nicht gespeichert: {fehler}", fehler = e));
        }
        self.file = cx.backend.key_bindings();
        self.rows = shortcuts::rows(&self.file);
        if let Some(list) = self.shortcuts {
            set_rows(app, list, shortcut_rows(&self.rows));
        }
        self.show_shortcut(app);
    }

    fn record(&mut self, app: &mut App, cx: &mut Ctx<'_>, config: &str) {
        let Some(row) = self.selected_row(app).cloned() else {
            return;
        };
        if config.is_empty() {
            let edits = shortcuts::disable(&self.file, &row.action);
            self.edit(app, cx, &edits);
            return;
        }
        let combo = match Combo::parse(config) {
            Ok(c) => c,
            Err(e) => {
                cx.note(e);
                return;
            }
        };
        let taken = shortcuts::conflict(&self.file, &combo, &row.action);
        let edits = shortcuts::assign(&self.file, &row.action, &combo);
        self.edit(app, cx, &edits);
        self.tell_taken(cx, &combo, taken, &row.label);
    }

    fn build_layouts(&mut self, b: &mut Builder<'_>, page: WidgetId, k: &KeyboardSettings) {
        let s = b.section(page, tr("Belegung"));
        let row = b.row(s, "kb.layouts");
        let list = b.add(
            row,
            ListView::new(VecModel::new(self.layout_rows(k))).placeholder(tr("Keine Belegung")),
        );
        min_width(b.app, list, WIDE);
        self.list = Some(list);
        let line = b.line(row);
        self.first = Some(b.add(line, Button::new(tr("Als erste verwenden"))));
        self.remove = Some(b.add(line, Button::new(tr("Entfernen"))));
        b.hint(
            row,
            tr("Die erste Belegung gilt nach der Anmeldung. Super und Leertaste wechseln sie."),
        );

        let row = b.row(s, "kb.variant");
        let variant = b.add(row, ComboBox::new(&[tr("Standard")]).width(WIDE));
        self.variant = Some(variant);

        let row = b.row(s, "kb.add");
        let line = b.line(row);
        let names: Vec<&str> = self
            .known()
            .iter()
            .map(|l| l.description.as_str())
            .collect();
        let initial = self
            .known()
            .iter()
            .position(|l| k.layouts.first() == Some(&l.name))
            .unwrap_or(0);
        self.add_choice = Some(b.add(line, ComboBox::new(&names).selected(initial).width(WIDE)));
        self.add = Some(b.add(line, Button::new(tr("Hinzufügen"))));
        let row = b.row(s, "kb.per_window");
        self.per_window = Some(b.add(row, Switch::new("").on(k.layout_per_window)));
        b.hint(
            row,
            tr("Beim Wechsel des Fensters kommt die Belegung zurück, die dort galt."),
        );
        let row = b.row(s, "kb.numlock");
        self.num_lock = Some(b.add(row, Switch::new("").on(k.num_lock)));
        self.show_layouts(b.app, k, 0);
    }

    fn build_repeat(&mut self, b: &mut Builder<'_>, page: WidgetId, k: &KeyboardSettings) {
        let s = b.section(page, tr("Tastenwiederholung"));
        let row = b.row(s, "kb.delay");
        let line = b.line(row);
        let delay = b.add(
            line,
            Slider::new(DELAY.0, DELAY.1, f64::from(k.repeat_delay)).step(DELAY.2),
        );
        min_width(b.app, delay, 240.0);
        self.delay = Some(delay);
        self.delay_label =
            Some(b.add(line, Label::new(&ms(k.repeat_delay)).style(LabelStyle::Dim)));

        let row = b.row(s, "kb.rate");
        let line = b.line(row);
        let rate = b.add(
            line,
            Slider::new(RATE.0, RATE.1, f64::from(k.repeat_rate)).step(RATE.2),
        );
        min_width(b.app, rate, 240.0);
        self.rate = Some(rate);
        self.rate_label = Some(b.add(
            line,
            Label::new(&per_second(k.repeat_rate)).style(LabelStyle::Dim),
        ));

        let row = b.row(s, "kb.test");
        b.add(
            row,
            TextField::new("")
                .placeholder(tr("Zum Ausprobieren hier tippen"))
                .width(WIDE),
        );
    }

    fn build_keys(&mut self, b: &mut Builder<'_>, page: WidgetId, k: &KeyboardSettings) {
        let s = b.section(page, tr("Besondere Tasten"));
        for (key, choice, hint) in [
            ("kb.switch", xkboptions::SWITCH, tr("Wechselt zwischen den Belegungen aus der Liste oben.")),
            ("kb.compose", xkboptions::COMPOSE, tr("Nacheinander gedrückt ergibt sie mit zwei weiteren Tasten ein Zeichen, zum Beispiel Compose, o, c ein ©.")),
            ("kb.caps", xkboptions::CAPS, ""),
        ] {
            let row = b.row(s, key);
            let combo = ComboBox::new(&choice.labels()).width(WIDE);
            let id = b.add(row, combo);
            // A value from the file that is not on the list stays unnamed.
            super::set_choice(b.app, id, choice.index(&k.options));
            if !hint.is_empty() {
                b.hint(row, hint);
            }
            self.options.push((choice, id));
        }
    }

    /// The form for a shortcut that starts a program or a command.
    fn build_custom(&mut self, b: &mut Builder<'_>, s: WidgetId, cx: &mut Ctx<'_>, layout: &str) {
        let mut programs: Vec<(String, String)> = cx
            .backend
            .apps()
            .in_menu()
            .map(|a| (a.name.clone(), a.id.clone()))
            .collect();
        programs.sort_by_key(|(name, _)| name.to_lowercase());
        let (mut names, mut ids): (Vec<String>, Vec<String>) = programs.into_iter().unzip();
        names.insert(0, tr("Eigener Befehl").to_owned());
        ids.insert(0, String::new());
        self.programs = ids;
        let row = b.row(s, "kb.custom");
        self.program = Some(b.add(row, ComboBox::new(&names).selected(0).width(WIDE)));
        let field = b.add(
            row,
            TextField::new("").placeholder(tr("Befehl")).width(WIDE),
        );
        self.command = Some(field);
        self.custom = Some(b.add(
            row,
            KeyCapture::new("", layout).placeholder(tr("Hier klicken und Tasten drücken")),
        ));
        b.hint(
            row,
            tr("Programm oder Befehl wählen, dann ins Feld darunter klicken und die Tasten drücken. Danach steht es in der Liste oben; Abschalten entfernt es wieder."),
        );
    }

    /// Gives the program or command of the form the keys `config`.
    fn add_custom(&mut self, app: &mut App, cx: &mut Ctx<'_>, config: &str) {
        let clear = |app: &mut App, id: Option<WidgetId>| {
            if let Some(id) = id {
                app.with_widget::<KeyCapture, _>(id, |w, cx| w.set_text(cx, ""));
            }
        };
        clear(app, self.custom);
        if config.is_empty() {
            return;
        }
        let program = self
            .program
            .and_then(|id| app.widget::<ComboBox>(id))
            .and_then(ComboBox::selection)
            .and_then(|i| self.programs.get(i).cloned())
            .unwrap_or_default();
        let action = if program.is_empty() {
            let text = self
                .command
                .and_then(|id| app.widget::<TextField>(id))
                .map(|f| f.text().trim().to_owned())
                .unwrap_or_default();
            if text.is_empty() {
                cx.note(tr("Erst einen Befehl eingeben oder ein Programm wählen."));
                return;
            }
            command_words(&text).map(|w| orbit_ipc::Action::Spawn(w).to_string())
        } else {
            cx.backend.launch_action(&program)
        };
        let (action, combo) = match (action, Combo::parse(config)) {
            (Ok(a), Ok(c)) => (a, c),
            (Err(e), _) | (_, Err(e)) => {
                cx.note(e);
                return;
            }
        };
        let taken = shortcuts::conflict(&self.file, &combo, &action);
        let edits = shortcuts::assign(&self.file, &action, &combo);
        self.edit(app, cx, &edits);
        let at = self.rows.iter().position(|r| r.action == action);
        if let Some(list) = self.shortcuts {
            select_row(app, list, at);
        }
        self.show_shortcut(app);
        if let Some(id) = self.command {
            app.with_widget::<TextField, _>(id, |w, cx| w.set_text(cx, ""));
        }
        self.tell_taken(cx, &combo, taken, &shortcuts::action_label(&action));
    }

    fn tell_taken(&self, cx: &mut Ctx<'_>, combo: &Combo, taken: Option<String>, new: &str) {
        if let Some(other) = taken {
            cx.note(tr!(
                "{kombination} gehörte zu „{alt}“ und gilt jetzt für „{neu}“.",
                kombination = combo.label(),
                alt = shortcuts::action_label(&other),
                neu = new
            ));
        }
    }

    fn build_shortcuts(
        &mut self,
        b: &mut Builder<'_>,
        page: WidgetId,
        cx: &mut Ctx<'_>,
        k: &KeyboardSettings,
    ) {
        let s = b.section(page, tr("Tastenkürzel"));
        let find = b.line(s);
        let first = k.layouts.first().map_or("de", String::as_str);
        self.lookup = Some(b.add(
            find,
            KeyCapture::new("", first).placeholder(tr("Kürzel prüfen")),
        ));
        self.lookup_label = Some(b.add(
            find,
            Label::new(tr("Tasten drücken, um die Aktion zu sehen.")),
        ));
        let list = b.add(
            s,
            ListView::new(VecModel::new(shortcut_rows(&self.rows))).columns(vec![
                Column::new(tr("Bereich"), 152.0),
                Column::new(tr("Aktion"), 232.0),
                Column::new(tr("Tastenkürzel"), 168.0),
            ]),
        );
        list_height(b.app, list, SHORTCUT_ROWS, true);
        b.mark("kb.shortcuts", list);
        self.shortcuts = Some(list);
        let line = b.line(s);
        let layout = k.layouts.first().map_or("de", String::as_str);
        self.capture = Some(b.add(line, KeyCapture::new("", layout)));
        self.reset = Some(b.add(line, Button::new(tr("Zurücksetzen"))));
        self.disable = Some(b.add(line, Button::new(tr("Abschalten"))));
        self.reset_all = Some(b.add(line, Button::new(tr("Alle zurücksetzen"))));
        b.hint(
            s,
            tr("Aktion wählen, ins Feld klicken und die neue Tastenkombination drücken. Eine Tastenkombination, die schon zu einer anderen Aktion gehört, wechselt zur gewählten Aktion; die Statuszeile nennt die Aktion, die sie verliert. Änderungen gelten sofort."),
        );
        self.build_custom(b, s, cx, layout);
        select_row(b.app, list, Some(0));
        self.show_shortcut(b.app);
    }
}

impl Keyboard {
    fn build_editor(&mut self, b: &mut Builder<'_>, s: WidgetId, k: &KeyboardSettings) {
        self.summary = Some(b.add(s, Label::new("").style(LabelStyle::Bold)));
        let mut board = Keybed::default();
        board.load(k, 0);
        let id = b.add(s, board);
        self.board = Some(id);
        b.mark("kb.remap", id);
        self.preview = Some(b.add(
            s,
            Label::new(tr("Eine Taste auf der Tastatur auswählen.")).style(LabelStyle::Bold),
        ));
        let keys = k.key_names();
        self.codes = keys.iter().map(|(code, _)| *code).collect();
        let names: Vec<_> = keys.into_iter().map(|(_, name)| name).collect();
        let line = b.line(s);
        let source = b.add(line, ComboBox::new(&names).width(265.0));
        b.app
            .with_widget::<ComboBox, _>(source, |w, cx| w.set_selected(cx, None));
        self.source = Some(source);
        self.physical = Some(
            b.add(
                line,
                KeyCapture::new("", "")
                    .physical()
                    .placeholder(tr("Taste drücken")),
            ),
        );
        self.targets = orbit_settings::key_targets().to_vec();
        let labels: Vec<_> = self.targets.iter().map(|n| target_label(n)).collect();
        let line = b.line(s);
        self.filter = Some(
            b.add(
                line,
                TextField::new("")
                    .placeholder(tr("Zieltaste suchen"))
                    .width(170.0),
            ),
        );
        self.target = Some(b.add(line, ComboBox::new(&labels).width(212.0)));
        self.assign = Some(b.add(
            line,
            Button::new(tr("Zuweisen")).kind(orbit_kit::widgets::ButtonKind::Default),
        ));
        b.hint(s,tr("Taste auswählen oder drücken. Standard entfernt die Zuordnung für alle Belegungen."));

        if let Some(id) = self.assign {
            set_disabled(b.app, id, true);
        }
        self.refresh_keys(b.app, k);
    }
    fn preview_change(&self, app: &mut App) {
        let get = |id: Option<WidgetId>| app.widget::<ComboBox>(id?)?.selection();
        let code = get(self.source).and_then(|i| self.codes.get(i)).copied();
        let target = get(self.target).unwrap_or(usize::MAX);
        let mut before = None;
        let mut changed = false;
        if let Some(id) = self.board {
            app.with_widget::<Keybed, _>(id, |w, cx| {
                w.selected = code;
                changed = code.is_some_and(|n| w.mapped(n));
                before = code.and_then(|n| w.caption(n));
                cx.request_paint();
            });
        }
        if let Some(id) = self.assign {
            set_disabled(
                app,
                id,
                code.is_none() || target >= self.targets.len() || (!changed && target == 0),
            );
        }
        if let Some(id) = self.preview {
            let label = if let Some(n) = code {
                let current = before.unwrap_or_else(|| format!("#{n}"));
                let name = self
                    .targets
                    .get(target)
                    .map_or(tr("Keine Treffer"), |n| target_label(n));
                if target == 0 && !changed || current == name {
                    format!("{}   ·   {current}", tr("Ausgewählte Taste"))
                } else {
                    format!("{current}   →   {name}")
                }
            } else {
                tr("Eine Taste auf der Tastatur auswählen.").into()
            };
            set_text(app, id, &label);
        }
    }
    fn filter_targets(&mut self, app: &mut App, query: &str, current: Option<&str>) {
        let Some(id) = self.target else { return };
        self.targets = filtered_targets(query);
        if let Some(name) = current
            .filter(|n| orbit_settings::valid_target(n) && !self.targets.iter().any(|t| t == n))
        {
            self.targets.push(name.to_owned());
        }
        let labels: Vec<_> = self.targets.iter().map(|n| target_label(n)).collect();
        let index = current
            .and_then(|name| self.targets.iter().position(|t| t == name))
            .unwrap_or(0);
        app.with_widget::<ComboBox, _>(id, |w, cx| w.set_items(cx, &labels, Some(index)));
        self.preview_change(app);
    }
    fn refresh_target(&mut self, app: &mut App, cx: &mut Ctx<'_>) {
        let k = cx.load::<InputSettings>().keyboard;
        let current = self
            .source
            .and_then(|id| app.widget::<ComboBox>(id))
            .and_then(ComboBox::selection)
            .and_then(|i| self.codes.get(i))
            .and_then(|code| k.remap.get(&code.to_string()));
        if let Some(id) = self.filter {
            app.with_widget::<TextField, _>(id, |w, cx| w.set_text(cx, ""));
        }
        self.filter_targets(app, "", current.map(String::as_str));
    }
    fn refresh_keys(&mut self, app: &mut App, k: &KeyboardSettings) {
        let Some(id) = self.source else { return };
        let keys = k.key_names();
        let group = self.list.and_then(|id| list_current(app, id)).unwrap_or(0);
        if let Some(board) = self.board {
            app.with_widget::<Keybed, _>(board, |w, cx| {
                w.load(k, group as u32);
                cx.request_paint();
            });
        }
        if let Some(summary) = self.summary {
            let name = k.layouts.get(group).map_or("", String::as_str);
            let title = xkb::describe(self.known(), name, variant(k, group));
            set_text(
                app,
                summary,
                &format!("{}   ·   {}", tr("Eigene Tastenbelegung"), title),
            );
        }
        self.codes = keys.iter().map(|(code, _)| *code).collect();
        let names: Vec<_> = keys.into_iter().map(|(_, name)| name).collect();
        app.with_widget::<ComboBox, _>(id, |w, cx| w.set_items(cx, &names, w.selection()));
    }
}
impl Page for Keyboard {
    fn reveal(&mut self, app: &mut App, key: &str) {
        let index = match key {
            "kb.remap" => 1,
            "kb.shortcuts" | "kb.custom" => 2,
            _ => 0,
        };
        if let Some(id) = self.tabs {
            app.with_widget::<orbit_kit::widgets::Tabs, _>(id, |w, cx| w.select(cx, index));
        }
    }
    fn build(&mut self, b: &mut Builder<'_>, page: WidgetId, cx: &mut Ctx<'_>) {
        let k = cx.load::<InputSettings>().keyboard;
        let file = cx.backend.key_bindings();
        *self = Keyboard {
            layouts: Some(cx.backend.layouts()),
            rows: shortcuts::rows(&file),
            file,
            ..Keyboard::default()
        };
        let tabs = b.add(
            page,
            orbit_kit::widgets::Tabs::new()
                .tab(tr("Tastatur"))
                .tab(tr("Layout anpassen"))
                .tab(tr("Tastenkürzel")),
        );
        self.tabs = Some(tabs);
        let column = || {
            orbit_kit::layout::Flex::column()
                .spacing(12.0)
                .cross(orbit_kit::layout::CrossAlign::Stretch)
        };
        let page = b.add(tabs, column());
        let editor = b.add(tabs, column());
        let shortcuts = b.add(tabs, column());
        self.build_layouts(b, page, &k);
        self.build_repeat(b, page, &k);
        self.build_keys(b, page, &k);
        self.build_editor(b, editor, &k);
        self.build_shortcuts(b, shortcuts, cx, &k);
    }

    fn action(&mut self, app: &mut App, cx: &mut Ctx<'_>, a: &Action) -> bool {
        let src = Some(a.source);
        let selected = self.list.and_then(|l| list_current(app, l)).unwrap_or(0);
        match &a.kind {
            ActionKind::TextChanged(value) if src == self.filter => {
                self.filter_targets(app, value, None)
            }
            ActionKind::Selected(_) if src == self.target => self.preview_change(app),
            ActionKind::Selected(Some(code)) if src == self.board => {
                let index = self.codes.iter().position(|n| *n == *code as u32);
                if let Some(id) = self.source {
                    app.with_widget::<ComboBox, _>(id, |w, cx| w.set_selected(cx, index));
                }
                self.refresh_target(app, cx);
            }
            ActionKind::TextChanged(value) if src == self.physical => {
                let index = value
                    .parse::<u32>()
                    .ok()
                    .and_then(|code| self.codes.iter().position(|c| *c == code));
                if let Some(id) = self.source {
                    app.with_widget::<ComboBox, _>(id, |w, cx| w.set_selected(cx, index));
                }
                self.refresh_target(app, cx);
            }
            ActionKind::Selected(_) if src == self.source => self.refresh_target(app, cx),
            ActionKind::Clicked if src == self.assign => {
                let get = |id: Option<WidgetId>| app.widget::<ComboBox>(id?)?.selection();
                if let (Some(code), Some(target)) = (
                    get(self.source).and_then(|i| self.codes.get(i)),
                    get(self.target).and_then(|i| self.targets.get(i)),
                ) {
                    let code = code.to_string();
                    if let Some(s) = cx.save::<InputSettings>(|s| {
                        if target.is_empty() {
                            s.keyboard.remap.remove(&code);
                        } else {
                            s.keyboard.remap.insert(code, target.clone());
                        }
                    }) {
                        self.refresh_keys(app, &s.keyboard);
                        self.preview_change(app);
                    }
                }
            }
            ActionKind::Selected(_) if src == self.list => {
                let k = cx.load::<InputSettings>().keyboard;
                self.refresh_keys(app, &k);
                self.show_variants(app, &k);
            }
            ActionKind::Clicked if src == self.first => {
                if let Some(s) = cx.save::<InputSettings>(|s| move_first(&mut s.keyboard, selected))
                {
                    self.show_layouts(app, &s.keyboard, 0);
                }
            }
            ActionKind::Clicked if src == self.remove => {
                if let Some(s) = cx.save::<InputSettings>(|s| remove(&mut s.keyboard, selected)) {
                    self.show_layouts(app, &s.keyboard, selected.saturating_sub(1));
                }
            }
            ActionKind::Selected(Some(i)) if src == self.variant => {
                let v = self.variants.get(*i).cloned().unwrap_or_default();
                if let Some(s) =
                    cx.save::<InputSettings>(|s| set_variant(&mut s.keyboard, selected, &v))
                {
                    self.show_layouts(app, &s.keyboard, selected);
                }
            }
            ActionKind::Clicked if src == self.add => {
                let choice = self
                    .add_choice
                    .and_then(|id| app.widget::<ComboBox>(id))
                    .and_then(ComboBox::selection);
                let Some(name) = choice
                    .and_then(|i| self.known().get(i))
                    .map(|l| l.name.clone())
                else {
                    return true;
                };
                let mut added = false;
                if let Some(s) = cx.save::<InputSettings>(|s| added = add(&mut s.keyboard, &name)) {
                    let last = s.keyboard.layouts.len().saturating_sub(1);
                    self.show_layouts(app, &s.keyboard, last);
                }
                if !added {
                    cx.note(tr("Diese Belegung steht schon in der Liste."));
                }
            }
            ActionKind::Toggled(on) if src == self.per_window => {
                cx.save::<InputSettings>(|s| s.keyboard.layout_per_window = *on);
            }
            ActionKind::Toggled(on) if src == self.num_lock => {
                cx.save::<InputSettings>(|s| s.keyboard.num_lock = *on);
            }
            ActionKind::ValueChanged(v) if src == self.delay => {
                let v = v.round() as u32;
                cx.save::<InputSettings>(|s| s.keyboard.repeat_delay = v);
                if let Some(id) = self.delay_label {
                    set_text(app, id, &ms(v));
                }
            }
            ActionKind::ValueChanged(v) if src == self.rate => {
                let v = v.round() as u32;
                cx.save::<InputSettings>(|s| s.keyboard.repeat_rate = v);
                if let Some(id) = self.rate_label {
                    set_text(app, id, &per_second(v));
                }
            }
            ActionKind::Selected(Some(i))
                if self.options.iter().any(|(_, id)| Some(*id) == src) =>
            {
                if let Some((choice, _)) = self.options.iter().find(|(_, id)| Some(*id) == src) {
                    cx.save::<InputSettings>(|s| {
                        s.keyboard.options = choice.set(&s.keyboard.options, *i);
                    });
                }
            }
            ActionKind::Selected(Some(i)) if src == self.program => {
                if let Some(id) = self.command {
                    super::set_hidden(app, id, *i != 0);
                }
            }
            ActionKind::TextChanged(config) if src == self.custom => {
                let config = config.clone();
                self.add_custom(app, cx, &config);
            }
            ActionKind::Selected(_) if src == self.shortcuts => self.show_shortcut(app),
            ActionKind::Activated(_) if src == self.shortcuts => {
                if let Some(id) = self.capture {
                    app.set_focus(Some(id));
                }
            }
            ActionKind::TextChanged(config) if src == self.lookup => {
                let found = Combo::parse(config)
                    .ok()
                    .and_then(|combo| self.rows.iter().position(|row| row.combos.contains(&combo)));
                if let Some(id) = self.lookup_label {
                    set_text(
                        app,
                        id,
                        found.map_or(tr("In Orbit nicht belegt"), |i| self.rows[i].label.as_str()),
                    );
                }
                if let (Some(list), Some(i)) = (self.shortcuts, found) {
                    select_row(app, list, Some(i));
                    self.show_shortcut(app);
                }
            }
            ActionKind::TextChanged(config) if src == self.capture => {
                let config = config.clone();
                self.record(app, cx, &config);
            }
            ActionKind::Cancelled if src == self.capture => self.show_shortcut(app),
            ActionKind::Clicked if src == self.reset => {
                if let Some(row) = self.selected_row(app).cloned() {
                    let edits = shortcuts::reset(&self.file, &row.action);
                    self.edit(app, cx, &edits);
                }
            }
            ActionKind::Clicked if src == self.reset_all => {
                let edits = shortcuts::reset_all(&self.file);
                self.edit(app, cx, &edits);
                cx.note(tr("Alle Tastenkürzel entsprechen wieder dem Standard."));
            }
            ActionKind::Clicked if src == self.disable => {
                if let Some(row) = self.selected_row(app).cloned() {
                    let edits = shortcuts::disable(&self.file, &row.action);
                    self.edit(app, cx, &edits);
                }
            }
            _ => return false,
        }
        true
    }

    fn refresh(&mut self, _app: &mut App, _cx: &mut Ctx<'_>) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kb(layouts: &[&str], variants: &[&str]) -> KeyboardSettings {
        KeyboardSettings {
            layouts: layouts.iter().map(|s| (*s).to_owned()).collect(),
            variants: variants.iter().map(|s| (*s).to_owned()).collect(),
            ..KeyboardSettings::default()
        }
    }

    #[test]
    fn variants_move_with_their_layouts() {
        let mut k = kb(&["de", "us"], &["nodeadkeys"]);
        move_first(&mut k, 1);
        assert_eq!(k.layouts, ["us", "de"]);
        assert_eq!(k.variants, ["", "nodeadkeys"]);
        move_first(&mut k, 1);
        assert_eq!(k.variants, ["nodeadkeys"]);
    }

    #[test]
    fn the_last_layout_stays() {
        let mut k = kb(&["de", "us"], &["", "intl"]);
        remove(&mut k, 0);
        assert_eq!(k.layouts, ["us"]);
        assert_eq!(k.variants, ["intl"]);
        remove(&mut k, 0);
        assert_eq!(k.layouts, ["us"]);
    }

    #[test]
    fn layouts_are_added_once_and_variants_set() {
        let mut k = kb(&["de"], &[]);
        assert!(add(&mut k, "us"));
        assert!(!add(&mut k, "us"));
        assert_eq!(k.layouts, ["de", "us"]);
        set_variant(&mut k, 1, "intl");
        assert_eq!(k.variants, ["", "intl"]);
        set_variant(&mut k, 1, "");
        assert!(k.variants.is_empty());
        assert_eq!(variant(&k, 5), "");
    }

    #[test]
    fn targets_are_searchable() {
        for (q, name) in [
            ("Page Down", "Next"),
            ("Page Up", "Prior"),
            ("AltGr", "ISO_Level3_Shift"),
            ("F13", "F13"),
            ("XF86AudioMute", "XF86AudioMute"),
            ("U20AC", "U20AC"),
        ] {
            assert_eq!(filtered_targets(q).first().map(String::as_str), Some(name));
        }
        assert!(filtered_targets("bad }").is_empty());
    }
    #[test]
    fn disabled_shortcuts_are_dimmed() {
        let file = vec![("Super+Return".to_owned(), "none".to_owned())];
        let rows = shortcuts::rows(&file);
        let vr = shortcut_rows(&rows);
        assert_eq!(
            vr[0],
            VecRow::new(&["Programme", "Terminal öffnen", "Aus"]).dimmed(true)
        );
        assert_eq!(vr[1].cells.first().map(String::as_str), Some(""));
    }
}
