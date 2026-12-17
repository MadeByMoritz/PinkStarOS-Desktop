// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! What the desktop remembers and what programs may do.

use orbit_i18n::tr;
use orbit_kit::widgets::{Button, Column, ListView, Switch, VecModel, VecRow};
use orbit_kit::{Action, ActionKind, App, WidgetId};
use orbit_settings::DesktopSettings;

use super::{list_current, list_height, set_disabled, set_on, set_rows, Ctx, Page};
use crate::backend::privacy::{Access, Order, Permission, Privacy as State};
use crate::backend::{Done, Job};
use crate::ui::form::Builder;

#[derive(Default)]
pub struct Privacy {
    state: State,
    loaded: bool,
    /// Names and icons for the rows, in the order of the permissions.
    names: Vec<(String, Option<String>)>,
    clipboard: Option<WidgetId>,
    remember: Option<WidgetId>,
    clear: Option<WidgetId>,
    list: Option<WidgetId>,
    allow: Option<WidgetId>,
    forget: Option<WidgetId>,
}

fn access_name(access: Access) -> &'static str {
    match access {
        Access::Camera => tr("Kamera"),
        Access::Microphone => tr("Mikrofon"),
        Access::Speakers => tr("Lautsprecher"),
        Access::Location => tr("Standort"),
        Access::Screenshot => tr("Bildschirmfotos"),
        Access::Background => tr("Im Hintergrund laufen"),
        Access::Notifications => tr("Benachrichtigungen"),
        Access::Wallpaper => tr("Hintergrundbild ändern"),
    }
}

impl Privacy {
    fn rows(&self) -> Vec<VecRow> {
        self.state
            .permissions
            .iter()
            .zip(&self.names)
            .map(|(p, (name, icon))| {
                let state = if p.allowed {
                    tr("Erlaubt")
                } else {
                    tr("Verboten")
                };
                VecRow::new(&[name.as_str(), access_name(p.access), state])
                    .icon(icon.as_deref().unwrap_or("application-x-executable"))
                    .dimmed(!p.allowed)
            })
            .collect()
    }

    fn current(&self, app: &App) -> Option<&Permission> {
        self.state.permissions.get(list_current(app, self.list?)?)
    }

    /// Points the controls below the list at the selected permission.
    fn follow(&self, app: &mut App) {
        let now = self.current(app).cloned();
        if let Some(id) = self.allow {
            // A place is allowed with an accuracy only the program knows.
            let fixed = now.as_ref().is_none_or(|p| p.access == Access::Location);
            set_disabled(app, id, fixed);
            set_on(app, id, now.as_ref().is_some_and(|p| p.allowed));
        }
        if let Some(id) = self.forget {
            set_disabled(app, id, now.is_none());
        }
    }

    fn take(&mut self, cx: &mut Ctx<'_>, state: State) {
        let apps = cx.backend.apps();
        self.names = state
            .permissions
            .iter()
            .map(|p| {
                let file = format!("{}.desktop", p.app);
                match apps.list.iter().find(|a| a.id == file) {
                    Some(a) => (a.name.clone(), a.icon.clone()),
                    None if p.app.is_empty() => (tr("Ohne Namen").to_owned(), None),
                    None => (p.app.clone(), None),
                }
            })
            .collect();
        self.state = state;
        self.loaded = true;
    }

    fn show(&self, app: &mut App) {
        if let Some(list) = self.list {
            set_rows(app, list, self.rows());
        }
        if let Some(id) = self.remember {
            set_disabled(app, id, self.state.remember.is_none());
            set_on(app, id, self.state.remember.unwrap_or(false));
        }
        self.follow(app);
    }
}

impl Page for Privacy {
    fn build(&mut self, b: &mut Builder<'_>, page: WidgetId, cx: &mut Ctx<'_>) {
        let history = cx.load::<DesktopSettings>().clipboard.history;
        let s = b.section(page, tr("Verlauf"));
        let row = b.row(s, "privacy.clipboard");
        self.clipboard = Some(b.add(row, Switch::new(tr("Kopiertes merken")).on(history)));
        b.hint(
            row,
            tr("Super+V zeigt die letzten Kopien. Sie liegen nur im Arbeitsspeicher und verschwinden beim Abmelden; Passwörter aus Passwortverwaltungen werden nie gemerkt."),
        );
        let row = b.row(s, "privacy.recent");
        self.remember = Some(b.add(row, Switch::new(tr("Geöffnete Dateien merken"))));
        self.clear = Some(b.add(row, Button::new(tr("Liste leeren"))));
        b.hint(
            row,
            tr("Programme bieten diese Dateien unter „Zuletzt geöffnet“ an."),
        );

        let s = b.section(page, tr("Programme"));
        let row = b.row(s, "privacy.apps");
        let list = b.add(
            row,
            ListView::new(VecModel::new(self.rows()))
                .columns(vec![
                    Column::new(tr("Programm"), 200.0),
                    Column::new(tr("Zugriff"), 160.0),
                    Column::new(tr("Status"), 96.0),
                ])
                .placeholder(tr("Bisher hat kein Programm um etwas gebeten.")),
        );
        list_height(b.app, list, 6, true);
        self.list = Some(list);
        let line = b.line(row);
        self.allow = Some(b.add(line, Switch::new(tr("Erlaubt"))));
        self.forget = Some(b.add(line, Button::new(tr("Vergessen"))));
        b.hint(
            row,
            tr("Hier steht, was Programme über den Desktop erfragt haben. Vergessen heißt: Das Programm fragt beim nächsten Mal wieder. Programme aus Debian-Paketen können Kamera und Mikrofon auch ohne Frage öffnen."),
        );
        if !self.loaded {
            cx.out.jobs.push(Job::Privacy(Order::Load));
        }
        self.show(b.app);
    }

    fn action(&mut self, app: &mut App, cx: &mut Ctx<'_>, a: &Action) -> bool {
        let src = Some(a.source);
        let order = match &a.kind {
            ActionKind::Toggled(on) if src == self.clipboard => {
                cx.save::<DesktopSettings>(|d| d.clipboard.history = *on);
                return true;
            }
            ActionKind::Toggled(on) if src == self.remember => Some(Order::Remember(*on)),
            ActionKind::Clicked if src == self.clear => {
                cx.note(tr("Die Liste ist leer."));
                Some(Order::ClearRecent)
            }
            ActionKind::Selected(_) if src == self.list => {
                self.follow(app);
                None
            }
            ActionKind::Activated(_) if src == self.list => None,
            ActionKind::Toggled(on) if src == self.allow => {
                self.current(app).cloned().map(|p| Order::Allow(p, *on))
            }
            ActionKind::Clicked if src == self.forget => {
                self.current(app).cloned().map(Order::Forget)
            }
            _ => return false,
        };
        cx.out.jobs.extend(order.map(Job::Privacy));
        true
    }

    fn done(&mut self, app: &mut App, cx: &mut Ctx<'_>, done: &Done) {
        match done {
            Done::Privacy(Ok(state)) => self.take(cx, state.clone()),
            Done::Privacy(Err(e)) => cx.note(e.clone()),
            _ => return,
        }
        self.show(app);
    }

    fn refresh(&mut self, _app: &mut App, _cx: &mut Ctx<'_>) {}
}
