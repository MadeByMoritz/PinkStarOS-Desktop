// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Do not disturb, how long notifications stay and which applications may
//! show them.

use orbit_i18n::tr;
use std::collections::BTreeSet;

use orbit_kit::widgets::{Column, ComboBox, Label, ListView, Switch, VecModel, VecRow};
use orbit_kit::{Action, ActionKind, App, WidgetId};
use orbit_settings::DesktopSettings;

use super::display::{time_at, time_index, times};
use super::{list_current, list_height, set_disabled, set_on, set_rows, Ctx, Page};
use crate::model::format;
use crate::ui::form::Builder;

/// Display times offered, in seconds.
const TIMEOUTS: [u32; 6] = [3, 5, 8, 10, 15, 30];

/// The ID notifications carry: the desktop file name without `.desktop`.
pub fn notify_id(desktop_id: &str) -> &str {
    desktop_id.strip_suffix(".desktop").unwrap_or(desktop_id)
}

fn timeout_index(s: u32) -> usize {
    TIMEOUTS
        .iter()
        .enumerate()
        .min_by_key(|(_, x)| x.abs_diff(s))
        .map_or(1, |(i, _)| i)
}

struct Entry {
    id: String,
    name: String,
    icon: Option<String>,
}

#[derive(Default)]
pub struct Notifications {
    entries: Vec<Entry>,
    muted: BTreeSet<String>,
    dnd: Option<WidgetId>,
    timeout: Option<WidgetId>,
    quiet: Option<WidgetId>,
    from: Option<WidgetId>,
    until: Option<WidgetId>,
    locked: Option<WidgetId>,
    list: Option<WidgetId>,
    allow: Option<WidgetId>,
}

impl Notifications {
    fn rows(&self) -> Vec<VecRow> {
        self.entries
            .iter()
            .map(|e| {
                let muted = self.muted.contains(&e.id);
                let state = if muted { tr("Stumm") } else { tr("Erlaubt") };
                let row = VecRow::new(&[e.name.as_str(), state]).dimmed(muted);
                match &e.icon {
                    Some(icon) => row.icon(icon),
                    None => row.icon("application-x-executable"),
                }
            })
            .collect()
    }

    /// Point the switch at the selected application.
    fn follow(&self, app: &mut App) {
        let (Some(list), Some(allow)) = (self.list, self.allow) else {
            return;
        };
        let entry = list_current(app, list).and_then(|i| self.entries.get(i));
        set_disabled(app, allow, entry.is_none());
        if let Some(e) = entry {
            set_on(app, allow, !self.muted.contains(&e.id));
        }
    }

    fn set_allowed(&mut self, app: &mut App, cx: &mut Ctx<'_>, index: usize, allowed: bool) {
        let Some(e) = self.entries.get(index) else {
            return;
        };
        let id = e.id.clone();
        cx.save::<DesktopSettings>(|d| d.notifications.set_muted(&id, !allowed));
        if allowed {
            self.muted.remove(&id);
        } else {
            self.muted.insert(id);
        }
        if let Some(list) = self.list {
            set_rows(app, list, self.rows());
        }
        self.follow(app);
    }
}

impl Page for Notifications {
    fn build(&mut self, b: &mut Builder<'_>, page: WidgetId, cx: &mut Ctx<'_>) {
        let n = cx.load::<DesktopSettings>().notifications;
        let s = b.section(page, tr("Benachrichtigungen"));
        let row = b.row(s, "notify.dnd");
        self.dnd = Some(b.add(row, Switch::new("").on(n.do_not_disturb)));
        b.hint(
            row,
            tr("Neue Benachrichtigungen landen still in der Liste der Leiste."),
        );
        let row = b.row(s, "notify.timeout");
        let labels: Vec<String> = TIMEOUTS.iter().map(|s| format::seconds(*s)).collect();
        self.timeout = Some(b.add(
            row,
            ComboBox::new(&labels).selected(timeout_index(n.timeout_seconds)),
        ));

        let row = b.row(s, "notify.quiet");
        let line = b.line(row);
        self.quiet = Some(b.add(line, Switch::new("").on(n.quiet_hours)));
        let times = times();
        b.add(line, Label::new(tr("von")));
        let from = ComboBox::new(&times).selected(time_index(&n.quiet_from));
        self.from = Some(b.add(line, from.width(96.0)));
        b.add(line, Label::new(tr("bis")));
        let until = ComboBox::new(&times).selected(time_index(&n.quiet_until));
        self.until = Some(b.add(line, until.width(96.0)));
        let row = b.row(s, "notify.lock");
        self.locked = Some(b.add(row, Switch::new("").on(n.on_lock_screen)));
        b.hint(
            row,
            tr("Genannt werden nur die Programme, nie der Inhalt der Meldungen."),
        );

        let mut entries: Vec<Entry> = cx
            .backend
            .apps()
            .list
            .iter()
            .map(|a| Entry {
                id: notify_id(&a.id).to_owned(),
                name: a.name.clone(),
                icon: a.icon.clone(),
            })
            .collect();
        entries.sort_by_key(|e| e.name.to_lowercase());
        self.entries = entries;
        self.muted = n.muted.iter().cloned().collect();

        let s = b.section(page, tr("Programme"));
        let row = b.row(s, "notify.apps");
        let list = b.add(
            row,
            ListView::new(VecModel::new(self.rows()))
                .columns(vec![
                    Column::new(tr("Programm"), 216.0),
                    Column::new(tr("Benachrichtigungen"), 160.0),
                ])
                .placeholder(tr("Kein Programm gefunden")),
        );
        list_height(b.app, list, 7, true);
        self.list = Some(list);
        let allow = b.add(row, Switch::new(tr("Darf Benachrichtigungen zeigen")));
        b.app.update_props(allow, |p| p.disabled = true);
        self.allow = Some(allow);
    }

    fn action(&mut self, app: &mut App, cx: &mut Ctx<'_>, a: &Action) -> bool {
        let src = Some(a.source);
        match &a.kind {
            ActionKind::Toggled(on) if src == self.dnd => {
                cx.save::<DesktopSettings>(|d| d.notifications.do_not_disturb = *on);
            }
            ActionKind::Selected(Some(i)) if src == self.timeout => {
                let s = TIMEOUTS.get(*i).copied().unwrap_or(5);
                cx.save::<DesktopSettings>(|d| d.notifications.timeout_seconds = s);
            }
            ActionKind::Toggled(on) if src == self.quiet => {
                cx.save::<DesktopSettings>(|d| d.notifications.quiet_hours = *on);
            }
            ActionKind::Selected(Some(i)) if src == self.from => {
                cx.save::<DesktopSettings>(|d| d.notifications.quiet_from = time_at(*i));
            }
            ActionKind::Selected(Some(i)) if src == self.until => {
                cx.save::<DesktopSettings>(|d| d.notifications.quiet_until = time_at(*i));
            }
            ActionKind::Toggled(on) if src == self.locked => {
                cx.save::<DesktopSettings>(|d| d.notifications.on_lock_screen = *on);
            }
            ActionKind::Selected(_) if src == self.list => self.follow(app),
            ActionKind::Activated(i) if src == self.list => {
                let allowed = self
                    .entries
                    .get(*i)
                    .is_some_and(|e| self.muted.contains(&e.id));
                self.set_allowed(app, cx, *i, allowed);
            }
            ActionKind::Toggled(on) if src == self.allow => {
                if let Some(i) = self.list.and_then(|l| list_current(app, l)) {
                    self.set_allowed(app, cx, i, *on);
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

    #[test]
    fn ids_lose_the_desktop_suffix() {
        assert_eq!(notify_id("org.example.Mail.desktop"), "org.example.Mail");
        assert_eq!(notify_id("plain"), "plain");
    }

    #[test]
    fn timeouts_snap_to_the_offered_ones() {
        assert_eq!(timeout_index(5), 1);
        assert_eq!(timeout_index(9), 2);
        assert_eq!(timeout_index(120), TIMEOUTS.len() - 1);
    }
}
